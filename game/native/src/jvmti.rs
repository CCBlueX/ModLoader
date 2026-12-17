//! Thin wrapper over a JvmtiEnv pointer and JVM invocation discovery.

use std::ffi::{CStr, c_char, c_void};
use std::mem::transmute;
use std::ptr::null_mut;
use std::slice::from_raw_parts;

#[cfg(unix)]
use libc::{RTLD_DEFAULT, dlsym};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

use crate::abi::{
    JNI_EDETACHED, JNI_ERR, JNI_FALSE, JNI_OK, JNI_VERSION_21, JNINativeInterface, JVMTI_ERROR_NONE,
    JVMTI_SLOT_ADD_CAPABILITIES, JVMTI_SLOT_ADD_MODULE_EXPORTS, JVMTI_SLOT_ADD_MODULE_OPENS,
    JVMTI_SLOT_ADD_TO_BOOTSTRAP_CLASS_LOADER_SEARCH, JVMTI_SLOT_ADD_TO_SYSTEM_CLASS_LOADER_SEARCH,
    JVMTI_SLOT_DEALLOCATE, JVMTI_SLOT_FORCE_GARBAGE_COLLECTION, JVMTI_SLOT_GET_CLASS_LOADER,
    JVMTI_SLOT_GET_CLASS_LOADER_CLASSES, JVMTI_SLOT_GET_CLASS_SIGNATURE, JVMTI_SLOT_GET_ERROR_NAME,
    JVMTI_SLOT_GET_JNI_FUNCTION_TABLE, JVMTI_SLOT_GET_LOADED_CLASSES, JVMTI_SLOT_GET_TAG,
    JVMTI_SLOT_IS_MODIFIABLE_CLASS, JVMTI_SLOT_REDEFINE_CLASSES, JVMTI_SLOT_RETRANSFORM_CLASSES,
    JVMTI_SLOT_SET_EVENT_CALLBACKS, JVMTI_SLOT_SET_EVENT_NOTIFICATION_MODE, JVMTI_SLOT_SET_JNI_FUNCTION_TABLE,
    JVMTI_SLOT_SET_TAG, JavaVM, JvmtiCapabilities, JvmtiClassDefinition, JvmtiEnv, JvmtiEventCallbacks, jboolean,
    jclass, jint, jlong, jobject, jsize, jthread, jvmtiError, jvmtiEvent, jvmtiEventMode,
};
use crate::jni::Env;

macro_rules! jvmti_fn {
    ($jvmti:expr, $slot:expr, $ty:ty) => {{
        let ptr = (*(*$jvmti).functions).slots[$slot];
        transmute::<*mut c_void, $ty>(ptr)
    }};
}

/// Thin wrapper over a JvmtiEnv pointer.
///
/// @agent gemini-4-neon
#[derive(Copy, Clone)]
pub struct Jvmti(pub *mut JvmtiEnv);

unsafe impl Send for Jvmti {}
unsafe impl Sync for Jvmti {}

/// Finds the game's JVM through the invocation API exported by libjvm.
///
/// @agent kimi-k3.1-pro
pub unsafe fn created_vm() -> Result<*mut JavaVM, jint> {
    type GetCreatedJavaVMs = unsafe extern "system" fn(*mut *mut JavaVM, jsize, *mut jsize) -> jint;

    #[cfg(unix)]
    let address = unsafe { dlsym(RTLD_DEFAULT, c"JNI_GetCreatedJavaVMs".as_ptr()) };
    #[cfg(windows)]
    let address = {
        let module = unsafe { GetModuleHandleA(c"jvm.dll".as_ptr().cast()) };
        if module.is_null() {
            null_mut()
        } else {
            unsafe { GetProcAddress(module, c"JNI_GetCreatedJavaVMs".as_ptr().cast()) }
                .map_or(null_mut(), |function| function as *mut c_void)
        }
    };
    if address.is_null() {
        return Err(JNI_ERR);
    }

    let get_created = unsafe { transmute::<*mut c_void, GetCreatedJavaVMs>(address) };
    let mut vm = null_mut();
    let mut count = 0;
    let error = unsafe { get_created(&mut vm, 1, &mut count) };
    if error == JNI_OK && count > 0 && !vm.is_null() {
        Ok(vm)
    } else {
        Err(error)
    }
}

impl Jvmti {
    pub unsafe fn add_capabilities(self, caps: &JvmtiCapabilities) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_ADD_CAPABILITIES,
                unsafe extern "system" fn(*mut JvmtiEnv, *const JvmtiCapabilities) -> jvmtiError
            );
            f(self.0, caps)
        }
    }

    pub unsafe fn set_event_callbacks(self, callbacks: &JvmtiEventCallbacks) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_SET_EVENT_CALLBACKS,
                unsafe extern "system" fn(*mut JvmtiEnv, *const JvmtiEventCallbacks, jint) -> jvmtiError
            );
            f(self.0, callbacks, size_of::<JvmtiEventCallbacks>() as jint)
        }
    }

    pub unsafe fn set_event_notification_mode(
        self,
        mode: jvmtiEventMode,
        event: jvmtiEvent,
        thread: jthread,
    ) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_SET_EVENT_NOTIFICATION_MODE,
                unsafe extern "system" fn(*mut JvmtiEnv, jvmtiEventMode, jvmtiEvent, jthread) -> jvmtiError
            );
            f(self.0, mode, event, thread)
        }
    }

    pub unsafe fn deallocate(self, mem: *mut u8) {
        if mem.is_null() {
            return;
        }
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_DEALLOCATE,
                unsafe extern "system" fn(*mut JvmtiEnv, *mut u8) -> jvmtiError
            );
            f(self.0, mem);
        }
    }

    pub unsafe fn error_name(self, err: jvmtiError) -> String {
        let mut name: *mut c_char = null_mut();
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_ERROR_NAME,
                unsafe extern "system" fn(*mut JvmtiEnv, jvmtiError, *mut *mut c_char) -> jvmtiError
            );
            if f(self.0, err, &mut name) == JVMTI_ERROR_NONE && !name.is_null() {
                let text = CStr::from_ptr(name).to_string_lossy().into_owned();
                self.deallocate(name.cast());
                return text;
            }
        }
        format!("JVMTI_ERROR({err})")
    }

    pub unsafe fn get_class_signature(self, cls: jclass) -> Option<String> {
        let mut sig: *mut c_char = null_mut();
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_CLASS_SIGNATURE,
                unsafe extern "system" fn(*mut JvmtiEnv, jclass, *mut *mut c_char, *mut *mut c_char) -> jvmtiError
            );
            if f(self.0, cls, &mut sig, null_mut()) == JVMTI_ERROR_NONE && !sig.is_null() {
                let text = CStr::from_ptr(sig).to_string_lossy().into_owned();
                self.deallocate(sig.cast());
                return Some(text);
            }
        }
        None
    }

    pub unsafe fn get_class_loader(self, cls: jclass) -> Result<jobject, jvmtiError> {
        let mut loader = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_CLASS_LOADER,
                unsafe extern "system" fn(*mut JvmtiEnv, jclass, *mut jobject) -> jvmtiError
            );
            f(self.0, cls, &mut loader)
        };
        if err == JVMTI_ERROR_NONE { Ok(loader) } else { Err(err) }
    }

    pub unsafe fn get_loaded_classes(self) -> Result<Vec<jclass>, jvmtiError> {
        let mut count: jint = 0;
        let mut classes: *mut jclass = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_LOADED_CLASSES,
                unsafe extern "system" fn(*mut JvmtiEnv, *mut jint, *mut *mut jclass) -> jvmtiError
            );
            f(self.0, &mut count, &mut classes)
        };
        if err != JVMTI_ERROR_NONE {
            return Err(err);
        }
        let result = if count > 0 && !classes.is_null() {
            unsafe { from_raw_parts(classes, count as usize).to_vec() }
        } else {
            Vec::new()
        };
        unsafe { self.deallocate(classes.cast()) };
        Ok(result)
    }

    pub unsafe fn get_class_loader_classes(self, loader: jobject) -> Result<Vec<jclass>, jvmtiError> {
        let mut count: jint = 0;
        let mut classes: *mut jclass = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_CLASS_LOADER_CLASSES,
                unsafe extern "system" fn(*mut JvmtiEnv, jobject, *mut jint, *mut *mut jclass) -> jvmtiError
            );
            f(self.0, loader, &mut count, &mut classes)
        };
        if err != JVMTI_ERROR_NONE {
            return Err(err);
        }
        let result = if count > 0 && !classes.is_null() {
            unsafe { from_raw_parts(classes, count as usize).to_vec() }
        } else {
            Vec::new()
        };
        unsafe { self.deallocate(classes.cast()) };
        Ok(result)
    }

    pub unsafe fn is_modifiable_class(self, cls: jclass) -> Result<bool, jvmtiError> {
        let mut modifiable = JNI_FALSE;
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_IS_MODIFIABLE_CLASS,
                unsafe extern "system" fn(*mut JvmtiEnv, jclass, *mut jboolean) -> jvmtiError
            );
            f(self.0, cls, &mut modifiable)
        };
        if err == JVMTI_ERROR_NONE {
            Ok(modifiable != JNI_FALSE)
        } else {
            Err(err)
        }
    }

    pub unsafe fn redefine_classes(self, defs: &[JvmtiClassDefinition]) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_REDEFINE_CLASSES,
                unsafe extern "system" fn(*mut JvmtiEnv, jint, *const JvmtiClassDefinition) -> jvmtiError
            );
            f(self.0, defs.len() as jint, defs.as_ptr())
        }
    }

    pub unsafe fn retransform_classes(self, classes: &[jclass]) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_RETRANSFORM_CLASSES,
                unsafe extern "system" fn(*mut JvmtiEnv, jint, *const jclass) -> jvmtiError
            );
            f(self.0, classes.len() as jint, classes.as_ptr())
        }
    }

    pub unsafe fn add_module_exports(self, module: jobject, pkg: &CStr, to: jobject) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_ADD_MODULE_EXPORTS,
                unsafe extern "system" fn(*mut JvmtiEnv, jobject, *const c_char, jobject) -> jvmtiError
            );
            f(self.0, module, pkg.as_ptr(), to)
        }
    }

    pub unsafe fn add_module_opens(self, module: jobject, pkg: &CStr, to: jobject) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_ADD_MODULE_OPENS,
                unsafe extern "system" fn(*mut JvmtiEnv, jobject, *const c_char, jobject) -> jvmtiError
            );
            f(self.0, module, pkg.as_ptr(), to)
        }
    }

    pub unsafe fn add_to_bootstrap_class_loader_search(self, segment: &CStr) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_ADD_TO_BOOTSTRAP_CLASS_LOADER_SEARCH,
                unsafe extern "system" fn(*mut JvmtiEnv, *const c_char) -> jvmtiError
            );
            f(self.0, segment.as_ptr())
        }
    }

    pub unsafe fn add_to_system_class_loader_search(self, segment: &CStr) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_ADD_TO_SYSTEM_CLASS_LOADER_SEARCH,
                unsafe extern "system" fn(*mut JvmtiEnv, *const c_char) -> jvmtiError
            );
            f(self.0, segment.as_ptr())
        }
    }

    pub unsafe fn get_jni_function_table(self) -> Result<*mut JNINativeInterface, jvmtiError> {
        let mut table: *mut JNINativeInterface = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_JNI_FUNCTION_TABLE,
                unsafe extern "system" fn(*mut JvmtiEnv, *mut *mut JNINativeInterface) -> jvmtiError
            );
            f(self.0, &mut table)
        };
        if err == JVMTI_ERROR_NONE { Ok(table) } else { Err(err) }
    }

    pub unsafe fn set_jni_function_table(self, table: *const JNINativeInterface) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_SET_JNI_FUNCTION_TABLE,
                unsafe extern "system" fn(*mut JvmtiEnv, *const JNINativeInterface) -> jvmtiError
            );
            f(self.0, table)
        }
    }

    pub unsafe fn force_gc(self) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_FORCE_GARBAGE_COLLECTION,
                unsafe extern "system" fn(*mut JvmtiEnv) -> jvmtiError
            );
            f(self.0)
        }
    }

    pub unsafe fn get_tag(self, object: jobject) -> Result<jlong, jvmtiError> {
        let mut tag: jlong = 0;
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_TAG,
                unsafe extern "system" fn(*mut JvmtiEnv, jobject, *mut jlong) -> jvmtiError
            );
            f(self.0, object, &mut tag)
        };
        if err == JVMTI_ERROR_NONE { Ok(tag) } else { Err(err) }
    }

    pub unsafe fn set_tag(self, object: jobject, tag: jlong) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_SET_TAG,
                unsafe extern "system" fn(*mut JvmtiEnv, jobject, jlong) -> jvmtiError
            );
            f(self.0, object, tag)
        }
    }

    pub unsafe fn get_env(vm: *mut JavaVM, version: jint) -> Result<Self, jint> {
        let mut env: *mut c_void = null_mut();
        let err = unsafe { ((*(*vm).functions).GetEnv)(vm, &mut env, version) };
        if err == JNI_OK && !env.is_null() {
            Ok(Self(env.cast()))
        } else {
            Err(err)
        }
    }

    /// @agent kimi-k3.1-pro
    /// @agent gemini-4-neon
    pub unsafe fn get_jni_env(vm: *mut JavaVM) -> Result<(Env, bool), jint> {
        let mut env: *mut c_void = null_mut();
        let mut err = unsafe { ((*(*vm).functions).GetEnv)(vm, &mut env, JNI_VERSION_21) };
        let mut attached = false;
        if err == JNI_EDETACHED {
            err = unsafe { ((*(*vm).functions).AttachCurrentThreadAsDaemon)(vm, &mut env, null_mut()) };
            attached = err == JNI_OK;
        }
        if err == JNI_OK && !env.is_null() {
            Ok((Env(env.cast()), attached))
        } else {
            if attached {
                let _ = unsafe { ((*(*vm).functions).DetachCurrentThread)(vm) };
            }
            Err(err)
        }
    }
}
