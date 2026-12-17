//! Native JVMTI agent loaded directly into a running Minecraft JVM.

mod jvmti;
mod os;
mod refs;

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::{self, File};
use std::io::{self, Read, copy};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::ptr::null_mut;
use std::slice::from_raw_parts;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;
use std::{env, process};

use zip::ZipArchive;

#[cfg(target_os = "linux")]
use libc::free;

use crate::jvmti::{
    Env, JNI_ERR, JNI_FALSE, JNI_OK, JNI_TRUE, JNIEnv, JNINativeMethod, JVMTI_DISABLE, JVMTI_ENABLE, JVMTI_ERROR_NONE,
    JVMTI_ERROR_UNMODIFIABLE_CLASS, JVMTI_EVENT_CLASS_FILE_LOAD_HOOK, JVMTI_HEAP_REFERENCE_ARRAY_ELEMENT,
    JVMTI_HEAP_REFERENCE_CLASS, JVMTI_HEAP_REFERENCE_CLASS_LOADER, JVMTI_HEAP_REFERENCE_FIELD,
    JVMTI_HEAP_REFERENCE_JNI_GLOBAL, JVMTI_HEAP_REFERENCE_JNI_LOCAL, JVMTI_HEAP_REFERENCE_MONITOR,
    JVMTI_HEAP_REFERENCE_STACK_LOCAL, JVMTI_HEAP_REFERENCE_STATIC_FIELD, JVMTI_HEAP_REFERENCE_SYSTEM_CLASS,
    JVMTI_HEAP_REFERENCE_THREAD, JVMTI_VERSION_11, JVMTI_VERSION_21, JVMTI_VISIT_ABORT, JVMTI_VISIT_OBJECTS, JValue,
    JavaVM, Jvmti, JvmtiCapabilities, JvmtiClassDefinition, JvmtiEnv, JvmtiEventCallbacks, JvmtiHeapCallbacks,
    created_vm, jboolean, jbyteArray, jclass, jint, jlong, jobject, jobjectArray, jsize, jstring,
    jvmtiHeapReferenceKind,
};

/// Persistent Java ModLoader handle kept across attach calls until modloader.jar changes.
///
/// @agent gemini-4-neon
struct AgentState {
    loader: usize,
    loader_version: Option<SystemTime>,
}

impl AgentState {
    const fn new() -> Self {
        Self {
            loader: 0,
            loader_version: None,
        }
    }
}

/// Thread-local capture target used while RetransformClasses fires ClassFileLoadHook.
///
/// @agent gemini-4-neon
struct Capture {
    target: usize,
    bytes: Option<Vec<u8>>,
}

/// Collector passed through JVMTI FollowReferences user_data to find direct retainers of a ClassLoader.
///
/// @agent gemini-4-neon
struct RetainerCollector {
    limit: usize,
    next_tag: jlong,
    root_kinds: Vec<jvmtiHeapReferenceKind>,
    referrer_tags: Vec<(jvmtiHeapReferenceKind, jlong)>,
}

static RUNTIME: OnceLock<Jvmti> = OnceLock::new();
static AGENT: Mutex<AgentState> = Mutex::new(AgentState::new());
static CAPTURE_LOCK: Mutex<()> = Mutex::new(());
static UNPACK_COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

/// Runs one request on HotSpot's attach listener.
///
/// # Safety
///
/// HotSpot must pass a valid JVM pointer and a NUL-terminated options string.
///
/// @agent gemini-4-neon
/// @agent kimi-k3.1-pro
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Agent_OnAttach(vm: *mut JavaVM, options: *const c_char, _reserved: *mut c_void) -> jint {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { request_entry(vm, options) }));
    match result {
        Ok(code) => code,
        Err(_) => JNI_ERR,
    }
}

/// Finds the JVM, attaches the calling native thread, and runs one request.
///
/// `options` holds three lines: answer file path, modloader.jar path, and the loader's JSON request.
///
/// # Safety
///
/// `options` must be a valid NUL-terminated string that stays alive until this function returns.
///
/// @agent kimi-k3.1-pro
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ModLoader_Load(options: *const c_char) -> jint {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { load_entry(options) }));
    match result {
        Ok(code) => code,
        Err(_) => JNI_ERR,
    }
}

/// Frees a request buffer allocated by the game's C library after running it.
///
/// # Safety
///
/// `options` must come from `malloc` in this process and must not be freed by the caller.
///
/// @agent kimi-k3.1-pro
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ModLoader_LoadOwned(options: *mut c_char) -> jint {
    let result = unsafe { ModLoader_Load(options) };
    unsafe { free(options.cast()) };
    result
}

/// Splits the three-line native agent request envelope: answer file, modloader.jar, and JSON request.
///
/// @agent gemini-4-neon
fn parse_options(raw: &str) -> Option<(&str, &str, &str)> {
    let mut parts = raw.splitn(3, '\n');
    Some((parts.next()?, parts.next()?, parts.next()?))
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
unsafe fn load_entry(options: *const c_char) -> jint {
    if options.is_null() {
        return JNI_ERR;
    }
    let raw = unsafe { CStr::from_ptr(options) }.to_string_lossy();
    let Some((answer_path, _, _)) = parse_options(&raw) else {
        return JNI_ERR;
    };

    let vm = match unsafe { created_vm() } {
        Ok(vm) => vm,
        Err(error) => {
            let _ = write_answer(Path::new(answer_path), &format!("cannot find the game's JVM ({error})"));
            return JNI_OK;
        }
    };
    unsafe { request_entry(vm, options) }
}

/// Detaches a native OS thread attached via `AttachCurrentThreadAsDaemon` before it exits.
///
/// @agent gemini-4-neon
struct DetachOnDrop {
    vm: *mut JavaVM,
}

impl Drop for DetachOnDrop {
    fn drop(&mut self) {
        unsafe {
            let _ = ((*(*self.vm).functions).DetachCurrentThread)(self.vm);
        }
    }
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
unsafe fn request_entry(vm: *mut JavaVM, options: *const c_char) -> jint {
    if vm.is_null() || options.is_null() {
        return JNI_ERR;
    }
    let raw = unsafe { CStr::from_ptr(options) }.to_string_lossy();
    let Some((answer_path, jar_path, request)) = parse_options(&raw) else {
        return JNI_ERR;
    };
    let (env, attached) = match unsafe { Jvmti::get_jni_env(vm) } {
        Ok(result) => result,
        Err(error) => {
            let _ = write_answer(Path::new(answer_path), &format!("cannot attach the native thread to the JVM ({error})"));
            return JNI_OK;
        }
    };
    let _detach = if attached { Some(DetachOnDrop { vm }) } else { None };

    let answer = {
        let mut state = AGENT.lock().unwrap_or_else(PoisonError::into_inner);
        match unsafe { handle_request(vm, env, &mut state, Path::new(jar_path), request) } {
            Ok(text) => text,
            Err(message) => message,
        }
    };

    if write_answer(Path::new(answer_path), &answer).is_err() {
        return JNI_ERR;
    }
    JNI_OK
}

/// Publishes the answer in one rename so the launcher never reads a partial request result.
///
/// @agent kimi-k3.1-pro
fn write_answer(answer: &Path, text: &str) -> io::Result<()> {
    let name = answer
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("the answer path has no UTF-8 file name"))?;
    let temporary = answer.with_file_name(format!(".{name}.{}.tmp", process::id()));
    fs::write(&temporary, text)?;
    fs::rename(temporary, answer)
}

/// @agent gemini-4-neon
unsafe fn ensure_runtime(vm: *mut JavaVM, env: Env) -> Result<Jvmti, String> {
    if let Some(&jvmti) = RUNTIME.get() {
        return Ok(jvmti);
    }
    let jvmti = unsafe { Jvmti::get_env(vm, JVMTI_VERSION_21) }
        .or_else(|_| unsafe { Jvmti::get_env(vm, JVMTI_VERSION_11) })
        .map_err(|e| format!("cannot obtain JVMTI environment ({e})"))?;

    let caps = JvmtiCapabilities::for_modloader();
    let err = unsafe { jvmti.add_capabilities(&caps) };
    if err != JVMTI_ERROR_NONE {
        return Err(format!("AddCapabilities failed: {}", unsafe { jvmti.error_name(err) }));
    }

    let mut callbacks = JvmtiEventCallbacks::default();
    callbacks.slots[4] = class_file_load_hook as *mut c_void;
    let err = unsafe { jvmti.set_event_callbacks(&callbacks) };
    if err != JVMTI_ERROR_NONE {
        return Err(format!("SetEventCallbacks failed: {}", unsafe { jvmti.error_name(err) }));
    }

    // Separate JVMTI environment keeps ClassLoader tracking tags isolated from heap-walk tags.
    let tag_jvmti = unsafe { Jvmti::get_env(vm, JVMTI_VERSION_21) }
        .or_else(|_| unsafe { Jvmti::get_env(vm, JVMTI_VERSION_11) })
        .map_err(|e| format!("cannot obtain tagging JVMTI environment ({e})"))?;
    let tag_caps = JvmtiCapabilities::tag_only();
    let err = unsafe { tag_jvmti.add_capabilities(&tag_caps) };
    if err != JVMTI_ERROR_NONE {
        return Err(format!(
            "AddCapabilities(tag) failed: {}",
            unsafe { tag_jvmti.error_name(err) }
        ));
    }

    unsafe { refs::install(env, jvmti, tag_jvmti) }?;
    let _ = RUNTIME.set(jvmti);
    Ok(jvmti)
}

/// @agent gemini-4-neon
unsafe fn handle_request(
    vm: *mut JavaVM,
    env: Env,
    state: &mut AgentState,
    jar: &Path,
    request: &str,
) -> Result<String, String> {
    let jvmti = unsafe { ensure_runtime(vm, env) }?;
    let version = fs::metadata(jar)
        .and_then(|meta| meta.modified())
        .map_err(|e| format!("cannot read {}: {e}", jar.display()))?;

    if state.loader == 0 || state.loader_version != Some(version) {
        if state.loader != 0 {
            let old = state.loader as jobject;
            unsafe { close_loader(env, old) };
            unsafe { refs::orig_delete_global_ref(env, old) };
            state.loader = 0;
            state.loader_version = None;
        }
        let started = unsafe { start_loader(env, jvmti, jar) }?;
        state.loader = started as usize;
        state.loader_version = Some(version);
    }

    unsafe { invoke_apply(env, state.loader as jobject, request) }
}

/// @agent gemini-4-neon
unsafe fn close_loader(env: Env, loader: jobject) {
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return;
    }
    let cls = unsafe { env.get_object_class(loader) };
    if !cls.is_null() {
        let close = unsafe { env.get_method_id(cls, c"close", c"()V") };
        if !close.is_null() {
            unsafe { env.call_void_method(loader, close, &[]) };
        }
        let _ = unsafe { env.take_exception() };
    }
    unsafe { env.pop_local_frame(null_mut()) };
}

/// @agent gemini-4-neon
unsafe fn invoke_apply(env: Env, loader: jobject, request: &str) -> Result<String, String> {
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let result = unsafe { invoke_apply_inner(env, loader, request) };
    unsafe { env.pop_local_frame(null_mut()) };
    result
}

/// @agent gemini-4-neon
unsafe fn invoke_apply_inner(env: Env, loader: jobject, request: &str) -> Result<String, String> {
    let cls = unsafe { env.get_object_class(loader) };
    if cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot read ModLoader class".to_string()));
    }
    let apply = unsafe { env.get_method_id(cls, c"apply", c"(Ljava/lang/Object;)Ljava/lang/Object;") };
    if apply.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ModLoader.apply not found".to_string()));
    }
    let arg = unsafe { env.new_string_utf(request) };
    if arg.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot allocate request string".to_string()));
    }
    let answer_obj = unsafe { env.call_object_method(loader, apply, &[JValue::obj(arg)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    unsafe { env.get_string(answer_obj) }.ok_or_else(|| "ModLoader.apply returned null".to_string())
}

/// Finds the game's class loader, unpacks lib/ from modloader.jar, loads Bridge once, and instantiates ModLoader.
///
/// @agent gemini-4-neon
unsafe fn start_loader(env: Env, jvmti: Jvmti, jar: &Path) -> Result<jobject, String> {
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let started = unsafe { start_loader_inner(env, jvmti, jar) };
    unsafe { env.pop_local_frame(null_mut()) };
    started
}

/// @agent gemini-4-neon
/// @agent deepseek-v4.1-flash
unsafe fn start_loader_inner(env: Env, jvmti: Jvmti, jar: &Path) -> Result<jobject, String> {
    let game_loader = unsafe { find_game_class_loader(env, jvmti) }?;
    let lib = unsafe { unpack_lib(env, jar) }?;
    let boot_jar = first_jar(&lib.join("boot"))?;

    let bridge = unsafe { env.find_class(c"net/ccbluex/modloader/bridge/Bridge") };
    if bridge.is_null() {
        unsafe { env.exception_clear() };
        let c_boot = path_to_cstring(&boot_jar)?;
        let err = unsafe { jvmti.add_to_bootstrap_class_loader_search(&c_boot) };
        if err != JVMTI_ERROR_NONE {
            return Err(format!(
                "AddToBootstrapClassLoaderSearch failed: {}",
                unsafe { jvmti.error_name(err) }
            ));
        }
    } else {
        unsafe { env.delete_local_ref(bridge) };
    }
    unsafe { share_bridge(env, game_loader, &boot_jar) }?;

    let runtime_jars = sorted_jars(&lib.join("runtime"))?;
    let url_cls = unsafe { env.find_class(c"java/net/URL") };
    if url_cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "java.net.URL not found".to_string()));
    }
    let urls = unsafe { env.new_object_array(runtime_jars.len() as jsize, url_cls, null_mut()) };
    if urls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot allocate URL[]".to_string()));
    }
    for (idx, runtime_jar) in runtime_jars.iter().enumerate() {
        let url = unsafe { path_to_java_url(env, runtime_jar) }?;
        unsafe { env.set_object_array_element(urls, idx as jsize, url) };
        unsafe { env.delete_local_ref(url) };
    }

    let ucl_cls = unsafe { env.find_class(c"java/net/URLClassLoader") };
    if ucl_cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "java.net.URLClassLoader not found".to_string()));
    }
    let ucl_ctor = unsafe {
        env.get_method_id(
            ucl_cls,
            c"<init>",
            c"(Ljava/lang/String;[Ljava/net/URL;Ljava/lang/ClassLoader;)V",
        )
    };
    let name = unsafe { env.new_string_utf("modloader") };
    let ucl = unsafe { env.new_object(ucl_cls, ucl_ctor, &[JValue::obj(name), JValue::obj(urls), JValue::obj(game_loader)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }

    let load_class = unsafe { env.get_method_id(ucl_cls, c"loadClass", c"(Ljava/lang/String;)Ljava/lang/Class;") };

    let jvm_name = unsafe { env.new_string_utf("net.ccbluex.modloader.Jvm") };
    let jvm_cls = unsafe { env.call_object_method(ucl, load_class, &[JValue::obj(jvm_name)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    unsafe { register_jvm_natives(env, jvm_cls) }?;

    let loader_name = unsafe { env.new_string_utf("net.ccbluex.modloader.ModLoader") };
    let loader_cls = unsafe { env.call_object_method(ucl, load_class, &[JValue::obj(loader_name)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let loader_ctor = unsafe { env.get_method_id(loader_cls, c"<init>", c"(Ljava/nio/file/Path;)V") };
    if loader_ctor.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ModLoader(Path) not found".to_string()));
    }
    let lib_path = unsafe { path_to_java_path(env, &lib) }?;
    let loader_obj = unsafe { env.new_object(loader_cls, loader_ctor, &[JValue::obj(lib_path)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let global = unsafe { refs::orig_new_global_ref(env, loader_obj) };
    if global.is_null() {
        return Err("NewGlobalRef(ModLoader) returned null".to_string());
    }
    Ok(global)
}

/// Teaches the game's loader the bridge class when it does not delegate to the bootstrap loader.
///
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
unsafe fn share_bridge(env: Env, loader: jobject, boot_jar: &Path) -> Result<(), String> {
    if loader.is_null() {
        return Ok(());
    }
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let result = unsafe { share_bridge_inner(env, loader, boot_jar) };
    unsafe { env.pop_local_frame(null_mut()) };
    result
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
unsafe fn share_bridge_inner(env: Env, loader: jobject, boot_jar: &Path) -> Result<(), String> {
    let loader_cls = unsafe { env.get_object_class(loader) };
    let load_class = unsafe { env.get_method_id(loader_cls, c"loadClass", c"(Ljava/lang/String;)Ljava/lang/Class;") };
    if load_class.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ClassLoader.loadClass not found".to_string()));
    }
    let name = unsafe { env.new_string_utf("net.ccbluex.modloader.bridge.Bridge") };
    let found = unsafe { env.call_object_method(loader, load_class, &[JValue::obj(name)]) };
    if !found.is_null() {
        return Ok(());
    }
    unsafe { env.exception_clear() };

    let bytes = entry_bytes(boot_jar, "net/ccbluex/modloader/bridge/Bridge.class")?;
    let defined = unsafe { env.define_class(c"net/ccbluex/modloader/bridge/Bridge", loader, &bytes) };
    if defined.is_null() {
        return Err(unsafe { env.take_exception() }
            .unwrap_or_else(|| "DefineClass(Bridge) returned null".to_string()));
    }
    Ok(())
}

/// @agent deepseek-v4.1-flash
fn entry_bytes(jar: &Path, name: &str) -> Result<Vec<u8>, String> {
    let file = File::open(jar).map_err(|e| format!("cannot open {}: {e}", jar.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("cannot read {}: {e}", jar.display()))?;
    let mut entry = archive
        .by_name(name)
        .map_err(|_| format!("{name} is missing from {}", jar.display()))?;
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {name} from {}: {e}", jar.display()))?;
    Ok(bytes)
}

/// @agent gemini-4-neon
unsafe fn find_game_class_loader(env: Env, jvmti: Jvmti) -> Result<jobject, String> {
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let classes = match unsafe { jvmti.get_loaded_classes() } {
        Ok(classes) => classes,
        Err(err) => {
            unsafe { env.pop_local_frame(null_mut()) };
            return Err(format!("GetLoadedClasses failed: {}", unsafe { jvmti.error_name(err) }));
        }
    };
    let mut found = false;
    let mut loader = null_mut();
    for cls in classes {
        let Some(sig) = (unsafe { jvmti.get_class_signature(cls) }) else {
            continue;
        };
        if sig == "Lnet/minecraft/client/main/Main;" || sig == "Lnet/minecraft/server/Main;" {
            loader = unsafe { jvmti.get_class_loader(cls) }.unwrap_or(null_mut());
            found = true;
            break;
        }
    }
    let result = unsafe { env.pop_local_frame(loader) };
    if !found {
        return Err("java.lang.IllegalStateException: no Minecraft in this JVM".to_string());
    }
    Ok(result)
}

/// Extracts `lib/` (except `lib/native/`) from `jar` into a temporary directory scheduled for exit cleanup.
///
/// @agent gemini-4-neon
unsafe fn unpack_lib(env: Env, jar: &Path) -> Result<PathBuf, String> {
    let seq = UNPACK_COUNTER.fetch_add(1, Ordering::Relaxed);
    let target = env::temp_dir().join(format!("modloader-{}-{seq}", process::id()));
    unpack_lib_into(jar, &target, &mut |path| unsafe { register_delete_on_exit(env, path) })?;
    Ok(target)
}

/// Extracts `lib/` (except `lib/native/`) from `jar` into `target`, notifying `on_created` in parent-first order.
///
/// @agent gemini-4-neon
fn unpack_lib_into(jar: &Path, target: &Path, on_created: &mut impl FnMut(&Path)) -> Result<(), String> {
    let file = File::open(jar).map_err(|e| format!("cannot open {}: {e}", jar.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("cannot read zip {}: {e}", jar.display()))?;

    fs::create_dir_all(target).map_err(|e| format!("cannot create {}: {e}", target.display()))?;
    on_created(target);

    let mut names: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("cannot read zip entry {i}: {e}"))?;
        let name = entry.name().to_string();
        if name.starts_with("lib/") && name != "lib/" && !name.starts_with("lib/native/") {
            names.push(name);
        }
    }
    names.sort();

    let mut created_dirs: HashSet<PathBuf> = HashSet::new();
    created_dirs.insert(target.to_path_buf());

    for name in names {
        let rel = &name["lib/".len()..];
        let rel_path = Path::new(rel);
        if rel_path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            return Err(format!("unsafe archive path: {name}"));
        }
        let dest = target.join(rel_path);
        if name.ends_with('/') {
            ensure_dir_tracked(target, &dest, &mut created_dirs, on_created)?;
        } else {
            if let Some(parent) = dest.parent() {
                ensure_dir_tracked(target, parent, &mut created_dirs, on_created)?;
            }
            let mut entry = archive
                .by_name(&name)
                .map_err(|e| format!("cannot read {name}: {e}"))?;
            let mut out = File::create(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
            copy(&mut entry, &mut out).map_err(|e| format!("cannot unpack {name}: {e}"))?;
            on_created(&dest);
        }
    }
    Ok(())
}

/// Creates `dir` and notifies `on_created` for each newly created directory in parent-first order.
///
/// @agent gemini-4-neon
fn ensure_dir_tracked(
    root: &Path,
    dir: &Path,
    tracked: &mut HashSet<PathBuf>,
    on_created: &mut impl FnMut(&Path),
) -> Result<(), String> {
    if tracked.contains(dir) {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut cursor = dir.to_path_buf();
    while !tracked.contains(&cursor) && cursor != root {
        missing.push(cursor.clone());
        let Some(parent) = cursor.parent() else {
            break;
        };
        cursor = parent.to_path_buf();
    }
    missing.reverse();
    for path in missing {
        fs::create_dir_all(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        on_created(&path);
        tracked.insert(path);
    }
    Ok(())
}

/// @agent gemini-4-neon
unsafe fn register_delete_on_exit(env: Env, path: &Path) {
    let Some(text) = path.to_str() else {
        return;
    };
    let file_cls = unsafe { env.find_class(c"java/io/File") };
    if file_cls.is_null() {
        unsafe { env.exception_clear() };
        return;
    }
    let ctor = unsafe { env.get_method_id(file_cls, c"<init>", c"(Ljava/lang/String;)V") };
    let delete_on_exit = unsafe { env.get_method_id(file_cls, c"deleteOnExit", c"()V") };
    if !ctor.is_null() && !delete_on_exit.is_null() {
        let s = unsafe { env.new_string_utf(text) };
        let file = unsafe { env.new_object(file_cls, ctor, &[JValue::obj(s)]) };
        if !file.is_null() && !unsafe { env.exception_check() } {
            unsafe { env.call_void_method(file, delete_on_exit, &[]) };
        }
        unsafe { env.delete_local_ref(file) };
        unsafe { env.delete_local_ref(s) };
    }
    unsafe { env.exception_clear() };
    unsafe { env.delete_local_ref(file_cls) };
}

/// @agent gemini-4-neon
unsafe fn path_to_java_url(env: Env, path: &Path) -> Result<jobject, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    let file_cls = unsafe { env.find_class(c"java/io/File") };
    let ctor = unsafe { env.get_method_id(file_cls, c"<init>", c"(Ljava/lang/String;)V") };
    let to_uri = unsafe { env.get_method_id(file_cls, c"toURI", c"()Ljava/net/URI;") };
    let s = unsafe { env.new_string_utf(text) };
    let file = unsafe { env.new_object(file_cls, ctor, &[JValue::obj(s)]) };
    let uri = unsafe { env.call_object_method(file, to_uri, &[]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let uri_cls = unsafe { env.find_class(c"java/net/URI") };
    let to_url = unsafe { env.get_method_id(uri_cls, c"toURL", c"()Ljava/net/URL;") };
    let url = unsafe { env.call_object_method(uri, to_url, &[]) };
    unsafe {
        env.delete_local_ref(uri_cls);
        env.delete_local_ref(uri);
        env.delete_local_ref(file);
        env.delete_local_ref(s);
        env.delete_local_ref(file_cls);
    }
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    Ok(url)
}

/// @agent gemini-4-neon
unsafe fn path_to_java_path(env: Env, path: &Path) -> Result<jobject, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    let path_cls = unsafe { env.find_class(c"java/nio/file/Path") };
    let str_cls = unsafe { env.find_class(c"java/lang/String") };
    let of = unsafe {
        env.get_static_method_id(
            path_cls,
            c"of",
            c"(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;",
        )
    };
    let s = unsafe { env.new_string_utf(text) };
    let empty = unsafe { env.new_object_array(0, str_cls, null_mut()) };
    let java_path = unsafe { env.call_static_object_method(path_cls, of, &[JValue::obj(s), JValue::obj(empty)]) };
    unsafe {
        env.delete_local_ref(empty);
        env.delete_local_ref(s);
        env.delete_local_ref(str_cls);
        env.delete_local_ref(path_cls);
    }
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    Ok(java_path)
}

/// @agent gemini-4-neon
fn first_jar(dir: &Path) -> Result<PathBuf, String> {
    sorted_jars(dir)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no jar in {}", dir.display()))
}

/// @agent gemini-4-neon
fn sorted_jars(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut jars = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?.path();
        if path.is_file() {
            jars.push(path);
        }
    }
    jars.sort();
    Ok(jars)
}

/// @agent gemini-4-neon
fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    CString::new(text).map_err(|e| format!("invalid path {text}: {e}"))
}

/// Registers every native method declared on `net.ccbluex.modloader.Jvm`.
///
/// @agent gemini-4-neon
unsafe fn register_jvm_natives(env: Env, jvm_cls: jclass) -> Result<(), String> {
    let methods = [
        JNINativeMethod {
            name: c"loadedClasses".as_ptr(),
            signature: c"()[Ljava/lang/Class;".as_ptr(),
            fnPtr: jvm_loaded_classes as *mut c_void,
        },
        JNINativeMethod {
            name: c"appendToSystemClassLoaderSearch".as_ptr(),
            signature: c"(Ljava/lang/String;)V".as_ptr(),
            fnPtr: jvm_append_to_system_class_loader_search as *mut c_void,
        },
        JNINativeMethod {
            name: c"openModule".as_ptr(),
            signature: c"(Ljava/lang/Module;Ljava/lang/String;Ljava/lang/Module;)V".as_ptr(),
            fnPtr: jvm_open_module as *mut c_void,
        },
        JNINativeMethod {
            name: c"exportModule".as_ptr(),
            signature: c"(Ljava/lang/Module;Ljava/lang/String;Ljava/lang/Module;)V".as_ptr(),
            fnPtr: jvm_export_module as *mut c_void,
        },
        JNINativeMethod {
            name: c"isModifiableClass".as_ptr(),
            signature: c"(Ljava/lang/Class;)Z".as_ptr(),
            fnPtr: jvm_is_modifiable_class as *mut c_void,
        },
        JNINativeMethod {
            name: c"redefineClasses".as_ptr(),
            signature: c"([Ljava/lang/Class;[[B)V".as_ptr(),
            fnPtr: jvm_redefine_classes as *mut c_void,
        },
        JNINativeMethod {
            name: c"classBytes".as_ptr(),
            signature: c"(Ljava/lang/Class;)[B".as_ptr(),
            fnPtr: jvm_class_bytes as *mut c_void,
        },
        JNINativeMethod {
            name: c"trackClassLoader".as_ptr(),
            signature: c"(Ljava/lang/ClassLoader;)V".as_ptr(),
            fnPtr: jvm_track_class_loader as *mut c_void,
        },
        JNINativeMethod {
            name: c"hookCurrentThread".as_ptr(),
            signature: c"()V".as_ptr(),
            fnPtr: jvm_hook_current_thread as *mut c_void,
        },
        JNINativeMethod {
            name: c"unregisterNatives".as_ptr(),
            signature: c"(Ljava/lang/ClassLoader;)V".as_ptr(),
            fnPtr: jvm_unregister_natives as *mut c_void,
        },
        JNINativeMethod {
            name: c"releaseGlobalRefs".as_ptr(),
            signature: c"(Ljava/lang/ClassLoader;)I".as_ptr(),
            fnPtr: jvm_release_global_refs as *mut c_void,
        },
        JNINativeMethod {
            name: c"pinNativeLibrary".as_ptr(),
            signature: c"(Ljava/lang/String;)Z".as_ptr(),
            fnPtr: jvm_pin_native_library as *mut c_void,
        },
        JNINativeMethod {
            name: c"isNativeLibraryLoaded".as_ptr(),
            signature: c"(Ljava/lang/String;)Z".as_ptr(),
            fnPtr: jvm_is_native_library_loaded as *mut c_void,
        },
        JNINativeMethod {
            name: c"forceGc".as_ptr(),
            signature: c"()V".as_ptr(),
            fnPtr: jvm_force_gc as *mut c_void,
        },
        JNINativeMethod {
            name: c"retainers".as_ptr(),
            signature: c"(Ljava/lang/ClassLoader;I)[Ljava/lang/String;".as_ptr(),
            fnPtr: jvm_retainers as *mut c_void,
        },
    ];
    if unsafe { env.register_natives(jvm_cls, &methods) } != JNI_OK {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "RegisterNatives failed".to_string()));
    }
    Ok(())
}

/// @agent gemini-4-neon
fn runtime() -> Result<Jvmti, &'static str> {
    RUNTIME.get().copied().ok_or("JVMTI agent is not initialized")
}

/// @agent gemini-4-neon
unsafe extern "system" fn class_file_load_hook(
    _jvmti_env: *mut JvmtiEnv,
    jni_env: *mut JNIEnv,
    class_being_redefined: jclass,
    _loader: jobject,
    _name: *const c_char,
    _protection_domain: jobject,
    class_data_len: jint,
    class_data: *const u8,
    _new_class_data_len: *mut jint,
    _new_class_data: *mut *mut u8,
) {
    if jni_env.is_null() || class_being_redefined.is_null() || class_data.is_null() || class_data_len <= 0 {
        return;
    }
    let env = Env(jni_env);
    CAPTURE.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some(capture) = guard.as_mut()
            && unsafe { env.is_same_object(class_being_redefined, capture.target as jobject) }
        {
            capture.bytes = Some(unsafe { from_raw_parts(class_data, class_data_len as usize) }.to_vec());
        }
    });
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_loaded_classes(raw_env: *mut JNIEnv, _cls: jclass) -> jobjectArray {
    let env = Env(raw_env);
    let Ok(jvmti) = runtime() else {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", "JVMTI agent not initialized") };
        return null_mut();
    };
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return null_mut();
    }
    let classes = match unsafe { jvmti.get_loaded_classes() } {
        Ok(classes) => classes,
        Err(err) => {
            unsafe { env.pop_local_frame(null_mut()) };
            let msg = format!("GetLoadedClasses failed: {}", unsafe { jvmti.error_name(err) });
            unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
            return null_mut();
        }
    };
    let class_cls = unsafe { env.find_class(c"java/lang/Class") };
    let array = unsafe { env.new_object_array(classes.len() as jsize, class_cls, null_mut()) };
    if !array.is_null() {
        for (i, cls) in classes.into_iter().enumerate() {
            unsafe { env.set_object_array_element(array, i as jsize, cls) };
        }
    }
    unsafe { env.pop_local_frame(array) }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_append_to_system_class_loader_search(
    raw_env: *mut JNIEnv,
    _cls: jclass,
    path: jstring,
) {
    let env = Env(raw_env);
    let Ok(jvmti) = runtime() else {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", "JVMTI agent not initialized") };
        return;
    };
    let Some(text) = (unsafe { env.get_string(path) }) else {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "path is null") };
        return;
    };
    let Ok(c_path) = CString::new(text) else {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "path contains NUL") };
        return;
    };
    let err = unsafe { jvmti.add_to_system_class_loader_search(&c_path) };
    if err != JVMTI_ERROR_NONE {
        let msg = format!(
            "AddToSystemClassLoaderSearch failed: {}",
            unsafe { jvmti.error_name(err) }
        );
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_open_module(
    raw_env: *mut JNIEnv,
    _cls: jclass,
    module: jobject,
    pkg: jstring,
    to: jobject,
) {
    unsafe { modify_module(Env(raw_env), module, pkg, to, true) };
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_export_module(
    raw_env: *mut JNIEnv,
    _cls: jclass,
    module: jobject,
    pkg: jstring,
    to: jobject,
) {
    unsafe { modify_module(Env(raw_env), module, pkg, to, false) };
}

/// @agent gemini-4-neon
unsafe fn modify_module(env: Env, module: jobject, pkg: jstring, to: jobject, open: bool) {
    let Ok(jvmti) = runtime() else {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", "JVMTI agent not initialized") };
        return;
    };
    let Some(text) = (unsafe { env.get_string(pkg) }) else {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "package is null") };
        return;
    };
    let Ok(c_pkg) = CString::new(text) else {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "package contains NUL") };
        return;
    };
    let err = if open {
        unsafe { jvmti.add_module_opens(module, &c_pkg, to) }
    } else {
        unsafe { jvmti.add_module_exports(module, &c_pkg, to) }
    };
    if err != JVMTI_ERROR_NONE {
        let op = if open { "AddModuleOpens" } else { "AddModuleExports" };
        let msg = format!("{op} failed: {}", unsafe { jvmti.error_name(err) });
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_is_modifiable_class(raw_env: *mut JNIEnv, _cls: jclass, target: jclass) -> jboolean {
    let Ok(jvmti) = runtime() else {
        return JNI_FALSE;
    };
    let _ = raw_env;
    if target.is_null() {
        return JNI_FALSE;
    }
    if unsafe { jvmti.is_modifiable_class(target) }.unwrap_or(false) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_hook_current_thread(raw_env: *mut JNIEnv, _cls: jclass) {
    unsafe { refs::hook_current_thread(Env(raw_env)) };
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_redefine_classes(
    raw_env: *mut JNIEnv,
    _cls: jclass,
    classes: jobjectArray,
    bytes: jobjectArray,
) {
    let env = Env(raw_env);
    let Ok(jvmti) = runtime() else {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", "JVMTI agent not initialized") };
        return;
    };
    if classes.is_null() || bytes.is_null() {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "classes and bytes must be non-null") };
        return;
    }
    let count = unsafe { env.get_array_length(classes) };
    if count != unsafe { env.get_array_length(bytes) } {
        unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "classes and bytes lengths differ") };
        return;
    }
    if count == 0 {
        return;
    }
    if unsafe { env.push_local_frame(count.saturating_mul(2).saturating_add(16)) } != JNI_OK {
        return;
    }

    let mut targets = Vec::with_capacity(count as usize);
    let mut buffers = Vec::with_capacity(count as usize);
    for i in 0..count {
        let cls = unsafe { env.get_object_array_element(classes, i) };
        let arr = unsafe { env.get_object_array_element(bytes, i) };
        if cls.is_null() || arr.is_null() {
            unsafe { env.pop_local_frame(null_mut()) };
            unsafe { env.throw_new(c"java/lang/IllegalArgumentException", "null redefinition entry") };
            return;
        }
        targets.push(cls);
        buffers.push(unsafe { env.read_byte_array(arr) });
    }

    let defs: Vec<JvmtiClassDefinition> = targets
        .iter()
        .zip(buffers.iter())
        .map(|(&klass, buf)| JvmtiClassDefinition {
            klass,
            class_byte_count: buf.len() as jint,
            class_bytes: buf.as_ptr(),
        })
        .collect();

    let err = unsafe { jvmti.redefine_classes(&defs) };
    drop(defs);
    drop(buffers);
    unsafe { env.pop_local_frame(null_mut()) };

    if err != JVMTI_ERROR_NONE {
        let msg = format!("RedefineClasses failed: {}", unsafe { jvmti.error_name(err) });
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_class_bytes(raw_env: *mut JNIEnv, _cls: jclass, target: jclass) -> jbyteArray {
    let env = Env(raw_env);
    let Ok(jvmti) = runtime() else {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", "JVMTI agent not initialized") };
        return null_mut();
    };
    if target.is_null() {
        return null_mut();
    }

    CAPTURE.with(|cell| {
        *cell.borrow_mut() = Some(Capture {
            target: target as usize,
            bytes: None,
        });
    });

    let retransform_err = {
        let _lock = CAPTURE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        // JVMTI requires a null thread for CLASS_FILE_LOAD_HOOK; thread-local CAPTURE scopes it to this thread.
        let enable_err =
            unsafe { jvmti.set_event_notification_mode(JVMTI_ENABLE, JVMTI_EVENT_CLASS_FILE_LOAD_HOOK, null_mut()) };
        if enable_err == JVMTI_ERROR_NONE {
            let err = unsafe { jvmti.retransform_classes(&[target]) };
            let _ = unsafe {
                jvmti.set_event_notification_mode(JVMTI_DISABLE, JVMTI_EVENT_CLASS_FILE_LOAD_HOOK, null_mut())
            };
            err
        } else {
            enable_err
        }
    };

    let captured = CAPTURE.with(|cell| cell.borrow_mut().take().and_then(|c| c.bytes));

    if retransform_err == JVMTI_ERROR_UNMODIFIABLE_CLASS {
        return null_mut();
    }
    if retransform_err != JVMTI_ERROR_NONE {
        let msg = format!("RetransformClasses failed: {}", unsafe { jvmti.error_name(retransform_err) });
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
        return null_mut();
    }
    match captured {
        Some(bytes) => unsafe { env.new_byte_array(&bytes) },
        None => null_mut(),
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_track_class_loader(raw_env: *mut JNIEnv, _cls: jclass, loader: jobject) {
    let env = Env(raw_env);
    if let Err(msg) = unsafe { refs::track_class_loader(loader) } {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &msg) };
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_unregister_natives(raw_env: *mut JNIEnv, _cls: jclass, loader: jobject) {
    let env = Env(raw_env);
    let Ok(jvmti) = runtime() else {
        return;
    };
    if loader.is_null() {
        return;
    }
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return;
    }
    if let Ok(classes) = unsafe { jvmti.get_class_loader_classes(loader) } {
        for cls in classes {
            // GetClassLoaderClasses returns initiated classes too; only unregister classes defined by this loader.
            let defined_by_loader = unsafe { jvmti.get_class_loader(cls) }
                .ok()
                .is_some_and(|def_loader| {
                    let same = !def_loader.is_null() && unsafe { env.is_same_object(def_loader, loader) };
                    unsafe { env.delete_local_ref(def_loader) };
                    same
                });
            if defined_by_loader {
                unsafe { env.unregister_natives(cls) };
                if unsafe { env.exception_check() } {
                    unsafe { env.exception_clear() };
                }
            }
        }
    }
    unsafe { env.pop_local_frame(null_mut()) };
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_release_global_refs(raw_env: *mut JNIEnv, _cls: jclass, loader: jobject) -> jint {
    unsafe { refs::release_global_refs(Env(raw_env), loader) }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_pin_native_library(raw_env: *mut JNIEnv, _cls: jclass, path: jstring) -> jboolean {
    let env = Env(raw_env);
    match unsafe { env.get_string(path) } {
        Some(text) if os::pin_library(&text) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_is_native_library_loaded(raw_env: *mut JNIEnv, _cls: jclass, path: jstring) -> jboolean {
    let env = Env(raw_env);
    match unsafe { env.get_string(path) } {
        Some(text) if os::is_library_loaded(&text) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_force_gc(_raw_env: *mut JNIEnv, _cls: jclass) {
    if let Ok(jvmti) = runtime() {
        let _ = unsafe { jvmti.force_gc() };
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn heap_reference_callback(
    reference_kind: jvmtiHeapReferenceKind,
    _reference_info: *const c_void,
    _class_tag: jlong,
    _referrer_class_tag: jlong,
    _size: jlong,
    tag_ptr: *mut jlong,
    referrer_tag_ptr: *mut jlong,
    _length: jint,
    user_data: *mut c_void,
) -> jint {
    if tag_ptr.is_null() || user_data.is_null() {
        return JVMTI_VISIT_OBJECTS;
    }
    let tag = unsafe { *tag_ptr };
    if tag != 1 || reference_kind == JVMTI_HEAP_REFERENCE_CLASS_LOADER {
        return JVMTI_VISIT_OBJECTS;
    }
    let collector = unsafe { &mut *user_data.cast::<RetainerCollector>() };
    if collector.root_kinds.len() + collector.referrer_tags.len() >= collector.limit {
        return JVMTI_VISIT_ABORT;
    }
    if referrer_tag_ptr.is_null() {
        collector.root_kinds.push(reference_kind);
    } else {
        let existing = unsafe { *referrer_tag_ptr };
        let rtag = if existing > 1 {
            existing
        } else {
            let assigned = collector.next_tag;
            collector.next_tag += 1;
            unsafe { *referrer_tag_ptr = assigned };
            assigned
        };
        collector.referrer_tags.push((reference_kind, rtag));
    }
    JVMTI_VISIT_OBJECTS
}

/// @agent gemini-4-neon
fn ref_kind_name(kind: jvmtiHeapReferenceKind) -> &'static str {
    match kind {
        JVMTI_HEAP_REFERENCE_CLASS => "CLASS",
        JVMTI_HEAP_REFERENCE_FIELD => "FIELD",
        JVMTI_HEAP_REFERENCE_ARRAY_ELEMENT => "ARRAY_ELEMENT",
        JVMTI_HEAP_REFERENCE_CLASS_LOADER => "CLASS_LOADER",
        JVMTI_HEAP_REFERENCE_STATIC_FIELD => "STATIC_FIELD",
        JVMTI_HEAP_REFERENCE_JNI_GLOBAL => "JNI_GLOBAL",
        JVMTI_HEAP_REFERENCE_SYSTEM_CLASS => "SYSTEM_CLASS",
        JVMTI_HEAP_REFERENCE_MONITOR => "MONITOR",
        JVMTI_HEAP_REFERENCE_STACK_LOCAL => "STACK_LOCAL",
        JVMTI_HEAP_REFERENCE_JNI_LOCAL => "JNI_LOCAL",
        JVMTI_HEAP_REFERENCE_THREAD => "THREAD",
        _ => "OTHER",
    }
}

/// @agent gemini-4-neon
unsafe extern "system" fn jvm_retainers(
    raw_env: *mut JNIEnv,
    _cls: jclass,
    loader: jobject,
    limit: jint,
) -> jobjectArray {
    let env = Env(raw_env);
    let str_cls = unsafe { env.find_class(c"java/lang/String") };
    let Ok(jvmti) = runtime() else {
        return unsafe { env.new_object_array(0, str_cls, null_mut()) };
    };
    if loader.is_null() || limit <= 0 {
        return unsafe { env.new_object_array(0, str_cls, null_mut()) };
    }
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return null_mut();
    }

    let _ = unsafe { jvmti.set_tag(loader, 1) };
    let mut collector = RetainerCollector {
        limit: limit as usize,
        next_tag: 2,
        root_kinds: Vec::new(),
        referrer_tags: Vec::new(),
    };
    let mut callbacks = JvmtiHeapCallbacks::default();
    callbacks.slots[1] = heap_reference_callback as *mut c_void;
    let _ = unsafe { jvmti.follow_references(&callbacks, (&mut collector as *mut RetainerCollector).cast()) };
    let _ = unsafe { jvmti.set_tag(loader, 0) };

    let mut descriptions: Vec<String> = collector
        .root_kinds
        .iter()
        .map(|&kind| format!("ROOT:{}", ref_kind_name(kind)))
        .collect();

    if collector.next_tag > 2 {
        let tags: Vec<jlong> = (2..collector.next_tag).collect();
        if let Ok(tagged) = unsafe { jvmti.get_objects_with_tags(&tags) } {
            for (obj, tag) in &tagged {
                let _ = unsafe { jvmti.set_tag(*obj, 0) };
                let obj_cls = unsafe { env.get_object_class(*obj) };
                let sig = if !obj_cls.is_null() {
                    unsafe { jvmti.get_class_signature(obj_cls) }.unwrap_or_else(|| "?".to_string())
                } else {
                    "?".to_string()
                };
                for &(kind, rtag) in &collector.referrer_tags {
                    if rtag == *tag {
                        descriptions.push(format!("{}:{}", ref_kind_name(kind), sig));
                    }
                }
            }
        }
    }

    let str_cls_local = unsafe { env.find_class(c"java/lang/String") };
    let array = unsafe { env.new_object_array(descriptions.len() as jsize, str_cls_local, null_mut()) };
    for (i, text) in descriptions.iter().enumerate() {
        let s = unsafe { env.new_string_utf(text) };
        unsafe { env.set_object_array_element(array, i as jsize, s) };
        unsafe { env.delete_local_ref(s) };
    }
    unsafe { env.pop_local_frame(array) }
}

/// @agent gemini-4-neon
#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::{env, process};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::{entry_bytes, first_jar, parse_options, sorted_jars, unpack_lib_into, write_answer};
    use crate::jvmti::{
        JNINativeInterface, JValue, JvmtiCapabilities, JvmtiEventCallbacks, JvmtiInterface,
    };

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("modloader-native-test-{}-{}-{seq}", process::id(), name));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        for (name, content) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn parses_three_line_options_envelope() {
        assert_eq!(
            Some(("/tmp/ans", "/opt/modloader.jar", r#"{"command":"instance"}"#)),
            parse_options("/tmp/ans\n/opt/modloader.jar\n{\"command\":\"instance\"}")
        );
        assert_eq!(
            Some(("/tmp/ans", "/opt/modloader.jar", "{\"a\":1}\nextra")),
            parse_options("/tmp/ans\n/opt/modloader.jar\n{\"a\":1}\nextra")
        );
        assert_eq!(None, parse_options("/tmp/ans\n/opt/modloader.jar"));
        assert_eq!(None, parse_options(""));
    }

    #[test]
    fn writes_answer_atomically_without_leaving_temp_files() {
        let dir = TestDir::new("answer");
        let answer = dir.path().join("answer.json");
        write_answer(&answer, r#"{"mods":[]}"#).unwrap();
        assert_eq!(r#"{"mods":[]}"#, fs::read_to_string(&answer).unwrap());

        write_answer(&answer, r#"{"error":"refused"}"#).unwrap();
        assert_eq!(r#"{"error":"refused"}"#, fs::read_to_string(&answer).unwrap());

        let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(vec![answer.file_name().unwrap().to_os_string()], entries);
    }

    #[test]
    fn unpacks_lib_skips_native_and_tracks_parents_first() {
        let dir = TestDir::new("unpack");
        let jar = dir.path().join("modloader.jar");
        write_zip(
            &jar,
            &[
                ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n"),
                ("lib/native/linux-x86_64/libmodloader_agent.so", b"elf"),
                ("lib/runtime/b.jar", b"jar-b"),
                ("lib/runtime/a.jar", b"jar-a"),
                ("lib/boot/bridge.jar", b"bridge"),
            ],
        );

        let dest = dir.path().join("unpacked");
        let mut tracked = Vec::new();
        unpack_lib_into(&jar, &dest, &mut |path| tracked.push(path.to_path_buf())).unwrap();

        assert!(!dest.join("native").exists());
        assert_eq!(b"bridge".as_slice(), fs::read(dest.join("boot/bridge.jar")).unwrap().as_slice());
        assert_eq!(
            vec![dest.join("runtime/a.jar"), dest.join("runtime/b.jar")],
            sorted_jars(&dest.join("runtime")).unwrap()
        );
        assert_eq!(dest.join("boot/bridge.jar"), first_jar(&dest.join("boot")).unwrap());
        assert_eq!(b"bridge".as_slice(), entry_bytes(&jar, "lib/boot/bridge.jar").unwrap().as_slice());
        assert!(entry_bytes(&jar, "lib/missing.jar").is_err());

        // Parents must appear before their children so Java's LIFO deleteOnExit removes children first.
        let root_pos = tracked.iter().position(|p| p == &dest).unwrap();
        let boot_pos = tracked.iter().position(|p| p == &dest.join("boot")).unwrap();
        let bridge_pos = tracked.iter().position(|p| p == &dest.join("boot/bridge.jar")).unwrap();
        assert!(root_pos < boot_pos && boot_pos < bridge_pos);
    }

    #[test]
    fn rejects_path_traversal_entries() {
        let dir = TestDir::new("traversal");
        let jar = dir.path().join("evil.jar");
        write_zip(&jar, &[("lib/../escape.jar", b"nope")]);
        let dest = dir.path().join("unpacked");
        let err = unpack_lib_into(&jar, &dest, &mut |_| {}).unwrap_err();
        assert!(err.contains("unsafe archive path"), "{err}");
    }

    #[test]
    fn pins_jvmti_capabilities_and_abi_sizes() {
        assert_eq!([(1 << 0) | (1 << 9), 1 << 5, 0, 0], JvmtiCapabilities::for_modloader().words);
        assert_eq!([1 << 0, 0, 0, 0], JvmtiCapabilities::tag_only().words);
        assert_eq!(16, size_of::<JvmtiCapabilities>());
        assert_eq!(8, size_of::<JValue>());
        assert_eq!(236 * size_of::<*mut c_void>(), size_of::<JNINativeInterface>());
        assert_eq!(156 * size_of::<*mut c_void>(), size_of::<JvmtiInterface>());
        assert_eq!(39 * size_of::<*mut c_void>(), size_of::<JvmtiEventCallbacks>());
    }
}
