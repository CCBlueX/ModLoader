//! Tracks JNI GlobalRefs anchored to ModClassLoaders so leaked native refs can be released on unload.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::transmute;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{OnceLock, PoisonError, RwLock};

use crate::abi::{JNI_SLOT_DELETE_GLOBAL_REF, JNI_SLOT_NEW_GLOBAL_REF, JNIEnv, JNINativeInterface, JVMTI_ERROR_NONE, jobject};
use crate::jni::Env;
use crate::jvmti::Jvmti;

type NewGlobalRefFn = unsafe extern "system" fn(*mut JNIEnv, jobject) -> jobject;
type DeleteGlobalRefFn = unsafe extern "system" fn(*mut JNIEnv, jobject);

/// Original JNI GlobalRef functions and the dedicated tagging JVMTI environment.
///
/// @agent gemini-4-neon
struct Hook {
    tag_jvmti: Jvmti,
    class_class: usize,
    global_table: usize,
    orig_new: NewGlobalRefFn,
    orig_delete: DeleteGlobalRefFn,
}

/// Live GlobalRef pointers grouped by their owning tracked ClassLoader tag.
///
/// @agent gemini-4-neon
#[derive(Default)]
struct Tracker {
    refs_by_ptr: HashMap<usize, i64>,
    by_loader: HashMap<i64, HashSet<usize>>,
}

static HOOK: OnceLock<Hook> = OnceLock::new();
static TRACKER: OnceLock<RwLock<Tracker>> = OnceLock::new();
static ACTIVE_LOADERS: AtomicUsize = AtomicUsize::new(0);
static TRACKED_REFS: AtomicUsize = AtomicUsize::new(0);
static NEXT_TAG: AtomicI64 = AtomicI64::new(1);

thread_local! {
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
}

/// @agent gemini-4-neon
struct ReentryGuard;

impl ReentryGuard {
    fn enter() -> Self {
        IN_HOOK.set(true);
        Self
    }
}

impl Drop for ReentryGuard {
    fn drop(&mut self) {
        IN_HOOK.set(false);
    }
}

/// Wraps JNI NewGlobalRef and DeleteGlobalRef via JVMTI SetJNIFunctionTable once per agent load.
///
/// @agent gemini-4-neon
pub unsafe fn install(env: Env, jvmti: Jvmti, tag_jvmti: Jvmti) -> Result<(), String> {
    if HOOK.get().is_some() {
        return Ok(());
    }
    let table_ptr = unsafe { jvmti.get_jni_function_table() }
        .map_err(|e| format!("GetJNIFunctionTable failed: {}", unsafe { jvmti.error_name(e) }))?;
    let mut table: JNINativeInterface = unsafe { *table_ptr };
    unsafe { jvmti.deallocate(table_ptr.cast()) };

    let orig_new: NewGlobalRefFn = unsafe { transmute(table.slots[JNI_SLOT_NEW_GLOBAL_REF]) };
    let orig_delete: DeleteGlobalRefFn = unsafe { transmute(table.slots[JNI_SLOT_DELETE_GLOBAL_REF]) };

    let local_class = unsafe { env.find_class(c"java/lang/Class") };
    if local_class.is_null() {
        return Err("FindClass(java/lang/Class) returned null".to_string());
    }
    let class_class = unsafe { orig_new(env.0, local_class) };
    unsafe { env.delete_local_ref(local_class) };
    if class_class.is_null() {
        return Err("NewGlobalRef(java/lang/Class) returned null".to_string());
    }

    let global_table = unsafe { (*env.0).functions as usize };
    let _ = TRACKER.set(RwLock::new(Tracker::default()));
    let _ = HOOK.set(Hook {
        tag_jvmti,
        class_class: class_class as usize,
        global_table,
        orig_new,
        orig_delete,
    });

    table.slots[JNI_SLOT_NEW_GLOBAL_REF] = hooked_new_global_ref as *mut c_void;
    table.slots[JNI_SLOT_DELETE_GLOBAL_REF] = hooked_delete_global_ref as *mut c_void;
    let err = unsafe { jvmti.set_jni_function_table(&table) };
    if err != JVMTI_ERROR_NONE {
        return Err(format!("SetJNIFunctionTable failed: {}", unsafe { jvmti.error_name(err) }));
    }
    Ok(())
}

/// Patches a thread-private JNINativeInterface copy (e.g. LWJGL's ThreadLocalUtil table on the render thread)
/// cloned from HotSpot's global table before SetJNIFunctionTable ran.
///
/// @agent gemini-4-neon
pub unsafe fn hook_current_thread(env: Env) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    let table = unsafe { (*env.0).functions as *mut JNINativeInterface };
    if table.is_null() || table as usize == hook.global_table {
        return;
    }
    let slots = unsafe { &mut (*table).slots };
    if slots[JNI_SLOT_NEW_GLOBAL_REF] == hook.orig_new as *mut c_void
        && slots[JNI_SLOT_DELETE_GLOBAL_REF] == hook.orig_delete as *mut c_void
    {
        slots[JNI_SLOT_NEW_GLOBAL_REF] = hooked_new_global_ref as *mut c_void;
        slots[JNI_SLOT_DELETE_GLOBAL_REF] = hooked_delete_global_ref as *mut c_void;
    }
}

/// Creates a GlobalRef using the unhooked JNI function for the agent's own internal handles.
///
/// @agent gemini-4-neon
pub unsafe fn orig_new_global_ref(env: Env, obj: jobject) -> jobject {
    if let Some(hook) = HOOK.get() {
        unsafe { (hook.orig_new)(env.0, obj) }
    } else {
        unsafe { env.new_global_ref(obj) }
    }
}

/// Deletes a GlobalRef using the unhooked JNI function.
///
/// @agent gemini-4-neon
pub unsafe fn orig_delete_global_ref(env: Env, gref: jobject) {
    if gref.is_null() {
        return;
    }
    if let Some(hook) = HOOK.get() {
        unsafe { (hook.orig_delete)(env.0, gref) }
    } else {
        unsafe { env.delete_global_ref(gref) }
    }
}

/// Starts tracking JNI GlobalRefs that reference `loader`, its classes, or instances of its classes.
///
/// @agent gemini-4-neon
pub unsafe fn track_class_loader(loader: jobject) -> Result<(), String> {
    if loader.is_null() {
        return Ok(());
    }
    let Some(hook) = HOOK.get() else {
        return Ok(());
    };
    if let Ok(existing) = unsafe { hook.tag_jvmti.get_tag(loader) }
        && existing > 0
    {
        return Ok(());
    }
    let tag = NEXT_TAG.fetch_add(1, Ordering::Relaxed);
    {
        let mut tracker = tracker().write().unwrap_or_else(PoisonError::into_inner);
        tracker.by_loader.insert(tag, HashSet::new());
    }
    ACTIVE_LOADERS.fetch_add(1, Ordering::Release);
    let err = unsafe { hook.tag_jvmti.set_tag(loader, tag) };
    if err != JVMTI_ERROR_NONE {
        ACTIVE_LOADERS.fetch_sub(1, Ordering::Release);
        let mut tracker = tracker().write().unwrap_or_else(PoisonError::into_inner);
        tracker.by_loader.remove(&tag);
        return Err(format!("SetTag failed: {}", unsafe { hook.tag_jvmti.error_name(err) }));
    }
    Ok(())
}

/// Stops tracking `loader` and deletes every remaining JNI GlobalRef associated with it.
///
/// @agent gemini-4-neon
pub unsafe fn release_global_refs(env: Env, loader: jobject) -> i32 {
    if loader.is_null() {
        return 0;
    }
    let Some(hook) = HOOK.get() else {
        return 0;
    };
    let tag = unsafe { hook.tag_jvmti.get_tag(loader) }.unwrap_or(0);
    if tag <= 0 {
        return 0;
    }
    let _ = unsafe { hook.tag_jvmti.set_tag(loader, 0) };

    let leaked = {
        let mut tracker = tracker().write().unwrap_or_else(PoisonError::into_inner);
        let Some(refs) = tracker.by_loader.remove(&tag) else {
            return 0;
        };
        for ptr in &refs {
            tracker.refs_by_ptr.remove(ptr);
        }
        TRACKED_REFS.fetch_sub(refs.len(), Ordering::Release);
        ACTIVE_LOADERS.fetch_sub(1, Ordering::Release);
        refs
    };

    let count = leaked.len() as i32;
    for ptr in leaked {
        unsafe { (hook.orig_delete)(env.0, ptr as jobject) };
    }
    count
}

/// @agent gemini-4-neon
fn tracker() -> &'static RwLock<Tracker> {
    TRACKER.get_or_init(|| RwLock::new(Tracker::default()))
}

/// @agent gemini-4-neon
unsafe extern "system" fn hooked_new_global_ref(raw_env: *mut JNIEnv, obj: jobject) -> jobject {
    let Some(hook) = HOOK.get() else {
        return unsafe { Env(raw_env).new_global_ref(obj) };
    };
    let gref = unsafe { (hook.orig_new)(raw_env, obj) };
    if gref.is_null() || obj.is_null() || ACTIVE_LOADERS.load(Ordering::Acquire) == 0 || IN_HOOK.get() {
        return gref;
    }
    let _guard = ReentryGuard::enter();
    let env = Env(raw_env);
    let mut tag = unsafe { hook.tag_jvmti.get_tag(obj) }.unwrap_or(0);
    if tag == 0 && !unsafe { env.exception_check() } {
        let cls = unsafe { env.get_object_class(obj) };
        if !cls.is_null() {
            let target_cls = if unsafe { env.is_same_object(cls, hook.class_class as jobject) } {
                obj
            } else {
                cls
            };
            if let Ok(loader) = unsafe { hook.tag_jvmti.get_class_loader(target_cls) }
                && !loader.is_null()
            {
                tag = unsafe { hook.tag_jvmti.get_tag(loader) }.unwrap_or(0);
                unsafe { env.delete_local_ref(loader) };
            }
            unsafe { env.delete_local_ref(cls) };
        }
    }
    if tag > 0 {
        let mut tracker = tracker().write().unwrap_or_else(PoisonError::into_inner);
        if let Some(refs) = tracker.by_loader.get_mut(&tag)
            && refs.insert(gref as usize)
        {
            tracker.refs_by_ptr.insert(gref as usize, tag);
            TRACKED_REFS.fetch_add(1, Ordering::Release);
        }
    }
    gref
}

/// @agent gemini-4-neon
unsafe extern "system" fn hooked_delete_global_ref(raw_env: *mut JNIEnv, gref: jobject) {
    let Some(hook) = HOOK.get() else {
        unsafe { Env(raw_env).delete_global_ref(gref) };
        return;
    };
    if !gref.is_null() && TRACKED_REFS.load(Ordering::Acquire) > 0 {
        let key = gref as usize;
        let present = tracker()
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .refs_by_ptr
            .contains_key(&key);
        if present {
            let mut tracker = tracker().write().unwrap_or_else(PoisonError::into_inner);
            if let Some(tag) = tracker.refs_by_ptr.remove(&key) {
                if let Some(refs) = tracker.by_loader.get_mut(&tag) {
                    refs.remove(&key);
                }
                TRACKED_REFS.fetch_sub(1, Ordering::Release);
            }
        }
    }
    unsafe { (hook.orig_delete)(raw_env, gref) };
}
