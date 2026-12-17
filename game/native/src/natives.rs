//! JNI native methods registered on `net.ccbluex.modloader.Jvm` and the ClassFileLoadHook callback.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use std::slice::from_raw_parts;
use std::sync::{Mutex, PoisonError};

use crate::abi::{
    JNI_FALSE, JNI_OK, JNI_TRUE, JNIEnv, JNINativeMethod, JVMTI_DISABLE, JVMTI_ENABLE, JVMTI_ERROR_NONE,
    JVMTI_ERROR_UNMODIFIABLE_CLASS, JVMTI_EVENT_CLASS_FILE_LOAD_HOOK, JvmtiClassDefinition, JvmtiEnv, jboolean,
    jbyteArray, jclass, jint, jobject, jobjectArray, jsize, jstring,
};
use crate::error::{Error, Result};
use crate::jni::Env;
use crate::{os, refs, runtime};

/// Thread-local capture target used while RetransformClasses fires ClassFileLoadHook.
///
/// @agent gemini-4-neon
struct Capture {
    target: usize,
    bytes: Option<Vec<u8>>,
}

static CAPTURE_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

/// Registers every native method declared on `net.ccbluex.modloader.Jvm`.
///
/// @agent gemini-4-neon
pub(crate) unsafe fn register_jvm_natives(env: Env, jvm_cls: jclass) -> Result<()> {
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
            name: c"forceGc".as_ptr(),
            signature: c"()V".as_ptr(),
            fnPtr: jvm_force_gc as *mut c_void,
        },
    ];
    if unsafe { env.register_natives(jvm_cls, &methods) } != JNI_OK {
        return Err(unsafe { Error::jni_or_exception(env, "RegisterNatives failed") });
    }
    Ok(())
}

/// @agent gemini-4-neon
pub(crate) unsafe extern "system" fn class_file_load_hook(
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
    if let Err(err) = unsafe { refs::track_class_loader(loader) } {
        unsafe { env.throw_new(c"java/lang/IllegalStateException", &err.to_string()) };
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
unsafe extern "system" fn jvm_force_gc(_raw_env: *mut JNIEnv, _cls: jclass) {
    if let Ok(jvmti) = runtime() {
        let _ = unsafe { jvmti.force_gc() };
    }
}
