//! Minimal JNI and JVMTI C ABI bindings matching OpenJDK 25's jni.h and jvmti.h.

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::transmute;
use std::ptr::null_mut;
use std::slice::from_raw_parts;

#[cfg(unix)]
use libc::{RTLD_DEFAULT, dlsym};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

pub type jboolean = u8;
pub type jbyte = i8;
pub type jchar = u16;
pub type jshort = i16;
pub type jint = i32;
pub type jlong = i64;
pub type jfloat = f32;
pub type jdouble = f64;
pub type jsize = jint;

pub type jobject = *mut c_void;
pub type jclass = jobject;
pub type jthrowable = jobject;
pub type jstring = jobject;
pub type jarray = jobject;
pub type jobjectArray = jarray;
pub type jbyteArray = jarray;
pub type jweak = jobject;
pub type jthread = jobject;
pub type jmethodID = *mut c_void;
pub type jfieldID = *mut c_void;
pub type jvmtiError = jint;
pub type jvmtiEvent = jint;
pub type jvmtiEventMode = jint;
pub type jvmtiHeapReferenceKind = jint;

pub const JNI_FALSE: jboolean = 0;
pub const JNI_TRUE: jboolean = 1;
pub const JNI_OK: jint = 0;
pub const JNI_ERR: jint = -1;
pub const JNI_EDETACHED: jint = -2;
pub const JNI_VERSION_21: jint = 0x0015_0000;

pub const JVMTI_VERSION_9: jint = 0x3009_0000;
pub const JVMTI_VERSION_11: jint = 0x300B_0000;
pub const JVMTI_VERSION_21: jint = 0x3015_0000;

pub const JVMTI_ERROR_NONE: jvmtiError = 0;
pub const JVMTI_ERROR_UNMODIFIABLE_CLASS: jvmtiError = 79;

pub const JVMTI_ENABLE: jvmtiEventMode = 1;
pub const JVMTI_DISABLE: jvmtiEventMode = 0;
pub const JVMTI_EVENT_CLASS_FILE_LOAD_HOOK: jvmtiEvent = 54;

pub const JVMTI_VISIT_OBJECTS: jint = 0x100;
pub const JVMTI_VISIT_ABORT: jint = 0x8000;

pub const JVMTI_HEAP_REFERENCE_CLASS: jvmtiHeapReferenceKind = 1;
pub const JVMTI_HEAP_REFERENCE_FIELD: jvmtiHeapReferenceKind = 2;
pub const JVMTI_HEAP_REFERENCE_ARRAY_ELEMENT: jvmtiHeapReferenceKind = 3;
pub const JVMTI_HEAP_REFERENCE_CLASS_LOADER: jvmtiHeapReferenceKind = 4;
pub const JVMTI_HEAP_REFERENCE_STATIC_FIELD: jvmtiHeapReferenceKind = 8;
pub const JVMTI_HEAP_REFERENCE_JNI_GLOBAL: jvmtiHeapReferenceKind = 21;
pub const JVMTI_HEAP_REFERENCE_SYSTEM_CLASS: jvmtiHeapReferenceKind = 22;
pub const JVMTI_HEAP_REFERENCE_MONITOR: jvmtiHeapReferenceKind = 23;
pub const JVMTI_HEAP_REFERENCE_STACK_LOCAL: jvmtiHeapReferenceKind = 24;
pub const JVMTI_HEAP_REFERENCE_JNI_LOCAL: jvmtiHeapReferenceKind = 25;
pub const JVMTI_HEAP_REFERENCE_THREAD: jvmtiHeapReferenceKind = 26;

/// @agent gemini-4-neon
#[repr(C)]
#[derive(Copy, Clone)]
pub union JValue {
    pub z: jboolean,
    pub b: jbyte,
    pub c: jchar,
    pub s: jshort,
    pub i: jint,
    pub j: jlong,
    pub f: jfloat,
    pub d: jdouble,
    pub l: jobject,
}

impl JValue {
    pub fn obj(l: jobject) -> Self {
        Self { l }
    }
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JNINativeMethod {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub fnPtr: *mut c_void,
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JavaVM {
    pub functions: *const JNIInvokeInterface,
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JNIInvokeInterface {
    pub reserved0: *mut c_void,
    pub reserved1: *mut c_void,
    pub reserved2: *mut c_void,
    pub DestroyJavaVM: unsafe extern "system" fn(*mut JavaVM) -> jint,
    pub AttachCurrentThread: unsafe extern "system" fn(*mut JavaVM, *mut *mut c_void, *mut c_void) -> jint,
    pub DetachCurrentThread: unsafe extern "system" fn(*mut JavaVM) -> jint,
    pub GetEnv: unsafe extern "system" fn(*mut JavaVM, *mut *mut c_void, jint) -> jint,
    pub AttachCurrentThreadAsDaemon: unsafe extern "system" fn(*mut JavaVM, *mut *mut c_void, *mut c_void) -> jint,
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JNIEnv {
    pub functions: *const JNINativeInterface,
}

/// Complete 236-slot JNI function table, required as a whole by SetJNIFunctionTable.
///
/// @agent gemini-4-neon
#[repr(C)]
#[derive(Copy, Clone)]
pub struct JNINativeInterface {
    pub slots: [*mut c_void; 236],
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JvmtiEnv {
    pub functions: *const JvmtiInterface,
}

/// Complete 156-slot JVMTI 21 function table.
///
/// @agent gemini-4-neon
#[repr(C)]
pub struct JvmtiInterface {
    pub slots: [*mut c_void; 156],
}

/// 128-bit JVMTI capability bitfield layout (verified against OpenJDK 25 jvmti.h).
///
/// @agent gemini-4-neon
#[repr(C)]
#[derive(Default)]
pub struct JvmtiCapabilities {
    pub words: [u32; 4],
}

impl JvmtiCapabilities {
    pub fn for_modloader() -> Self {
        // Bit 0: can_tag_objects, bit 9: can_redefine_classes, bit 37 (word 1 bit 5): can_retransform_classes.
        Self {
            words: [(1 << 0) | (1 << 9), 1 << 5, 0, 0],
        }
    }

    pub fn tag_only() -> Self {
        Self {
            words: [1 << 0, 0, 0, 0],
        }
    }
}

/// @agent gemini-4-neon
#[repr(C)]
pub struct JvmtiClassDefinition {
    pub klass: jclass,
    pub class_byte_count: jint,
    pub class_bytes: *const u8,
}

pub type ClassFileLoadHookFn = unsafe extern "system" fn(
    jvmti_env: *mut JvmtiEnv,
    jni_env: *mut JNIEnv,
    class_being_redefined: jclass,
    loader: jobject,
    name: *const c_char,
    protection_domain: jobject,
    class_data_len: jint,
    class_data: *const u8,
    new_class_data_len: *mut jint,
    new_class_data: *mut *mut u8,
);

/// 39-slot jvmtiEventCallbacks table; slot 4 is ClassFileLoadHook.
///
/// @agent gemini-4-neon
#[repr(C)]
pub struct JvmtiEventCallbacks {
    pub slots: [*mut c_void; 39],
}

impl Default for JvmtiEventCallbacks {
    fn default() -> Self {
        Self {
            slots: [null_mut(); 39],
        }
    }
}

pub type HeapReferenceCallbackFn = unsafe extern "system" fn(
    reference_kind: jvmtiHeapReferenceKind,
    reference_info: *const c_void,
    class_tag: jlong,
    referrer_class_tag: jlong,
    size: jlong,
    tag_ptr: *mut jlong,
    referrer_tag_ptr: *mut jlong,
    length: jint,
    user_data: *mut c_void,
) -> jint;

/// 16-slot jvmtiHeapCallbacks table; slot 1 is heap_reference_callback.
///
/// @agent gemini-4-neon
#[repr(C)]
pub struct JvmtiHeapCallbacks {
    pub slots: [*mut c_void; 16],
}

impl Default for JvmtiHeapCallbacks {
    fn default() -> Self {
        Self {
            slots: [null_mut(); 16],
        }
    }
}

pub const JNI_SLOT_DEFINE_CLASS: usize = 5;
pub const JNI_SLOT_FIND_CLASS: usize = 6;
pub const JNI_SLOT_THROW_NEW: usize = 14;
pub const JNI_SLOT_EXCEPTION_OCCURRED: usize = 15;
pub const JNI_SLOT_EXCEPTION_DESCRIBE: usize = 16;
pub const JNI_SLOT_EXCEPTION_CLEAR: usize = 17;
pub const JNI_SLOT_PUSH_LOCAL_FRAME: usize = 19;
pub const JNI_SLOT_POP_LOCAL_FRAME: usize = 20;
pub const JNI_SLOT_NEW_GLOBAL_REF: usize = 21;
pub const JNI_SLOT_DELETE_GLOBAL_REF: usize = 22;
pub const JNI_SLOT_DELETE_LOCAL_REF: usize = 23;
pub const JNI_SLOT_IS_SAME_OBJECT: usize = 24;
pub const JNI_SLOT_NEW_OBJECT_A: usize = 30;
pub const JNI_SLOT_GET_OBJECT_CLASS: usize = 31;
pub const JNI_SLOT_GET_METHOD_ID: usize = 33;
pub const JNI_SLOT_CALL_OBJECT_METHOD_A: usize = 36;
pub const JNI_SLOT_CALL_VOID_METHOD_A: usize = 63;
pub const JNI_SLOT_GET_STATIC_METHOD_ID: usize = 113;
pub const JNI_SLOT_CALL_STATIC_OBJECT_METHOD_A: usize = 116;
pub const JNI_SLOT_NEW_STRING_UTF: usize = 167;
pub const JNI_SLOT_GET_STRING_UTF_CHARS: usize = 169;
pub const JNI_SLOT_RELEASE_STRING_UTF_CHARS: usize = 170;
pub const JNI_SLOT_GET_ARRAY_LENGTH: usize = 171;
pub const JNI_SLOT_NEW_OBJECT_ARRAY: usize = 172;
pub const JNI_SLOT_GET_OBJECT_ARRAY_ELEMENT: usize = 173;
pub const JNI_SLOT_SET_OBJECT_ARRAY_ELEMENT: usize = 174;
pub const JNI_SLOT_NEW_BYTE_ARRAY: usize = 176;
pub const JNI_SLOT_GET_BYTE_ARRAY_REGION: usize = 200;
pub const JNI_SLOT_SET_BYTE_ARRAY_REGION: usize = 208;
pub const JNI_SLOT_REGISTER_NATIVES: usize = 215;
pub const JNI_SLOT_UNREGISTER_NATIVES: usize = 216;
pub const JNI_SLOT_NEW_WEAK_GLOBAL_REF: usize = 226;
pub const JNI_SLOT_DELETE_WEAK_GLOBAL_REF: usize = 227;
pub const JNI_SLOT_EXCEPTION_CHECK: usize = 228;

pub const JVMTI_SLOT_SET_EVENT_NOTIFICATION_MODE: usize = 1;
pub const JVMTI_SLOT_GET_CURRENT_THREAD: usize = 17;
pub const JVMTI_SLOT_IS_MODIFIABLE_CLASS: usize = 44;
pub const JVMTI_SLOT_DEALLOCATE: usize = 46;
pub const JVMTI_SLOT_GET_CLASS_SIGNATURE: usize = 47;
pub const JVMTI_SLOT_GET_CLASS_LOADER: usize = 56;
pub const JVMTI_SLOT_GET_LOADED_CLASSES: usize = 77;
pub const JVMTI_SLOT_GET_CLASS_LOADER_CLASSES: usize = 78;
pub const JVMTI_SLOT_REDEFINE_CLASSES: usize = 86;
pub const JVMTI_SLOT_ADD_MODULE_EXPORTS: usize = 94;
pub const JVMTI_SLOT_ADD_MODULE_OPENS: usize = 95;
pub const JVMTI_SLOT_GET_TAG: usize = 105;
pub const JVMTI_SLOT_SET_TAG: usize = 106;
pub const JVMTI_SLOT_FORCE_GARBAGE_COLLECTION: usize = 107;
pub const JVMTI_SLOT_GET_OBJECTS_WITH_TAGS: usize = 113;
pub const JVMTI_SLOT_FOLLOW_REFERENCES: usize = 114;
pub const JVMTI_SLOT_SET_JNI_FUNCTION_TABLE: usize = 119;
pub const JVMTI_SLOT_GET_JNI_FUNCTION_TABLE: usize = 120;
pub const JVMTI_SLOT_SET_EVENT_CALLBACKS: usize = 121;
pub const JVMTI_SLOT_GET_ERROR_NAME: usize = 127;
pub const JVMTI_SLOT_ADD_CAPABILITIES: usize = 141;
pub const JVMTI_SLOT_ADD_TO_BOOTSTRAP_CLASS_LOADER_SEARCH: usize = 148;
pub const JVMTI_SLOT_ADD_TO_SYSTEM_CLASS_LOADER_SEARCH: usize = 150;
pub const JVMTI_SLOT_RETRANSFORM_CLASSES: usize = 151;

macro_rules! jni_fn {
    ($env:expr, $slot:expr, $ty:ty) => {{
        let ptr = (*(*$env).functions).slots[$slot];
        transmute::<*mut c_void, $ty>(ptr)
    }};
}

macro_rules! jvmti_fn {
    ($jvmti:expr, $slot:expr, $ty:ty) => {{
        let ptr = (*(*$jvmti).functions).slots[$slot];
        transmute::<*mut c_void, $ty>(ptr)
    }};
}

/// Thin wrapper over a JNIEnv pointer.
///
/// @agent gemini-4-neon
/// @agent deepseek-v4.1-flash
#[derive(Copy, Clone)]
pub struct Env(pub *mut JNIEnv);

impl Env {
    pub unsafe fn define_class(self, name: &CStr, loader: jobject, bytes: &[u8]) -> jclass {
        let Ok(len) = jsize::try_from(bytes.len()) else {
            return null_mut();
        };
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_DEFINE_CLASS,
                unsafe extern "system" fn(*mut JNIEnv, *const c_char, jobject, *const jbyte, jsize) -> jclass
            );
            f(self.0, name.as_ptr(), loader, bytes.as_ptr().cast(), len)
        }
    }

    pub unsafe fn find_class(self, name: &CStr) -> jclass {
        unsafe {
            let f = jni_fn!(self.0, JNI_SLOT_FIND_CLASS, unsafe extern "system" fn(*mut JNIEnv, *const c_char) -> jclass);
            f(self.0, name.as_ptr())
        }
    }

    pub unsafe fn throw_new(self, class_name: &CStr, message: &str) {
        unsafe {
            let cls = self.find_class(class_name);
            if cls.is_null() {
                return;
            }
            let c_msg = CString::new(message.replace('\0', " ")).unwrap_or_default();
            let f = jni_fn!(
                self.0,
                JNI_SLOT_THROW_NEW,
                unsafe extern "system" fn(*mut JNIEnv, jclass, *const c_char) -> jint
            );
            f(self.0, cls, c_msg.as_ptr());
            self.delete_local_ref(cls);
        }
    }

    pub unsafe fn exception_occurred(self) -> jthrowable {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_EXCEPTION_OCCURRED,
                unsafe extern "system" fn(*mut JNIEnv) -> jthrowable
            );
            f(self.0)
        }
    }

    pub unsafe fn exception_describe(self) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_EXCEPTION_DESCRIBE,
                unsafe extern "system" fn(*mut JNIEnv)
            );
            f(self.0)
        }
    }

    pub unsafe fn exception_clear(self) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_EXCEPTION_CLEAR,
                unsafe extern "system" fn(*mut JNIEnv)
            );
            f(self.0)
        }
    }

    pub unsafe fn exception_check(self) -> bool {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_EXCEPTION_CHECK,
                unsafe extern "system" fn(*mut JNIEnv) -> jboolean
            );
            f(self.0) != JNI_FALSE
        }
    }

    pub unsafe fn push_local_frame(self, capacity: jint) -> jint {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_PUSH_LOCAL_FRAME,
                unsafe extern "system" fn(*mut JNIEnv, jint) -> jint
            );
            f(self.0, capacity)
        }
    }

    pub unsafe fn pop_local_frame(self, result: jobject) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_POP_LOCAL_FRAME,
                unsafe extern "system" fn(*mut JNIEnv, jobject) -> jobject
            );
            f(self.0, result)
        }
    }

    pub unsafe fn new_global_ref(self, obj: jobject) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_NEW_GLOBAL_REF,
                unsafe extern "system" fn(*mut JNIEnv, jobject) -> jobject
            );
            f(self.0, obj)
        }
    }

    pub unsafe fn delete_global_ref(self, gref: jobject) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_DELETE_GLOBAL_REF,
                unsafe extern "system" fn(*mut JNIEnv, jobject)
            );
            f(self.0, gref)
        }
    }

    pub unsafe fn new_weak_global_ref(self, obj: jobject) -> jweak {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_NEW_WEAK_GLOBAL_REF,
                unsafe extern "system" fn(*mut JNIEnv, jobject) -> jweak
            );
            f(self.0, obj)
        }
    }

    pub unsafe fn delete_weak_global_ref(self, wref: jweak) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_DELETE_WEAK_GLOBAL_REF,
                unsafe extern "system" fn(*mut JNIEnv, jweak)
            );
            f(self.0, wref)
        }
    }

    pub unsafe fn delete_local_ref(self, obj: jobject) {
        if obj.is_null() {
            return;
        }
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_DELETE_LOCAL_REF,
                unsafe extern "system" fn(*mut JNIEnv, jobject)
            );
            f(self.0, obj)
        }
    }

    pub unsafe fn is_same_object(self, a: jobject, b: jobject) -> bool {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_IS_SAME_OBJECT,
                unsafe extern "system" fn(*mut JNIEnv, jobject, jobject) -> jboolean
            );
            f(self.0, a, b) != JNI_FALSE
        }
    }

    pub unsafe fn get_object_class(self, obj: jobject) -> jclass {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_GET_OBJECT_CLASS,
                unsafe extern "system" fn(*mut JNIEnv, jobject) -> jclass
            );
            f(self.0, obj)
        }
    }

    pub unsafe fn get_method_id(self, cls: jclass, name: &CStr, sig: &CStr) -> jmethodID {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_GET_METHOD_ID,
                unsafe extern "system" fn(*mut JNIEnv, jclass, *const c_char, *const c_char) -> jmethodID
            );
            f(self.0, cls, name.as_ptr(), sig.as_ptr())
        }
    }

    pub unsafe fn get_static_method_id(self, cls: jclass, name: &CStr, sig: &CStr) -> jmethodID {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_GET_STATIC_METHOD_ID,
                unsafe extern "system" fn(*mut JNIEnv, jclass, *const c_char, *const c_char) -> jmethodID
            );
            f(self.0, cls, name.as_ptr(), sig.as_ptr())
        }
    }

    pub unsafe fn new_object(self, cls: jclass, ctor: jmethodID, args: &[JValue]) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_NEW_OBJECT_A,
                unsafe extern "system" fn(*mut JNIEnv, jclass, jmethodID, *const JValue) -> jobject
            );
            f(self.0, cls, ctor, args.as_ptr())
        }
    }

    pub unsafe fn call_object_method(self, obj: jobject, method: jmethodID, args: &[JValue]) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_CALL_OBJECT_METHOD_A,
                unsafe extern "system" fn(*mut JNIEnv, jobject, jmethodID, *const JValue) -> jobject
            );
            f(self.0, obj, method, args.as_ptr())
        }
    }

    pub unsafe fn call_void_method(self, obj: jobject, method: jmethodID, args: &[JValue]) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_CALL_VOID_METHOD_A,
                unsafe extern "system" fn(*mut JNIEnv, jobject, jmethodID, *const JValue)
            );
            f(self.0, obj, method, args.as_ptr())
        }
    }

    pub unsafe fn call_static_object_method(self, cls: jclass, method: jmethodID, args: &[JValue]) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_CALL_STATIC_OBJECT_METHOD_A,
                unsafe extern "system" fn(*mut JNIEnv, jclass, jmethodID, *const JValue) -> jobject
            );
            f(self.0, cls, method, args.as_ptr())
        }
    }

    pub unsafe fn new_string_utf(self, value: &str) -> jstring {
        let c = CString::new(value.replace('\0', "")).unwrap_or_default();
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_NEW_STRING_UTF,
                unsafe extern "system" fn(*mut JNIEnv, *const c_char) -> jstring
            );
            f(self.0, c.as_ptr())
        }
    }

    pub unsafe fn get_string(self, value: jstring) -> Option<String> {
        if value.is_null() {
            return None;
        }
        unsafe {
            let get = jni_fn!(
                self.0,
                JNI_SLOT_GET_STRING_UTF_CHARS,
                unsafe extern "system" fn(*mut JNIEnv, jstring, *mut jboolean) -> *const c_char
            );
            let release = jni_fn!(
                self.0,
                JNI_SLOT_RELEASE_STRING_UTF_CHARS,
                unsafe extern "system" fn(*mut JNIEnv, jstring, *const c_char)
            );
            let chars = get(self.0, value, null_mut());
            if chars.is_null() {
                return None;
            }
            let text = CStr::from_ptr(chars).to_string_lossy().into_owned();
            release(self.0, value, chars);
            Some(text)
        }
    }

    pub unsafe fn get_array_length(self, array: jarray) -> jsize {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_GET_ARRAY_LENGTH,
                unsafe extern "system" fn(*mut JNIEnv, jarray) -> jsize
            );
            f(self.0, array)
        }
    }

    pub unsafe fn new_object_array(self, len: jsize, elem: jclass, init: jobject) -> jobjectArray {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_NEW_OBJECT_ARRAY,
                unsafe extern "system" fn(*mut JNIEnv, jsize, jclass, jobject) -> jobjectArray
            );
            f(self.0, len, elem, init)
        }
    }

    pub unsafe fn get_object_array_element(self, array: jobjectArray, index: jsize) -> jobject {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_GET_OBJECT_ARRAY_ELEMENT,
                unsafe extern "system" fn(*mut JNIEnv, jobjectArray, jsize) -> jobject
            );
            f(self.0, array, index)
        }
    }

    pub unsafe fn set_object_array_element(self, array: jobjectArray, index: jsize, value: jobject) {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_SET_OBJECT_ARRAY_ELEMENT,
                unsafe extern "system" fn(*mut JNIEnv, jobjectArray, jsize, jobject)
            );
            f(self.0, array, index, value)
        }
    }

    pub unsafe fn new_byte_array(self, bytes: &[u8]) -> jbyteArray {
        unsafe {
            let new = jni_fn!(
                self.0,
                JNI_SLOT_NEW_BYTE_ARRAY,
                unsafe extern "system" fn(*mut JNIEnv, jsize) -> jbyteArray
            );
            let set = jni_fn!(
                self.0,
                JNI_SLOT_SET_BYTE_ARRAY_REGION,
                unsafe extern "system" fn(*mut JNIEnv, jbyteArray, jsize, jsize, *const jbyte)
            );
            let len = bytes.len() as jsize;
            let array = new(self.0, len);
            if !array.is_null() && len > 0 {
                set(self.0, array, 0, len, bytes.as_ptr().cast());
            }
            array
        }
    }

    pub unsafe fn read_byte_array(self, array: jbyteArray) -> Vec<u8> {
        unsafe {
            let len = self.get_array_length(array) as usize;
            let mut buf = vec![0u8; len];
            if len > 0 {
                let get = jni_fn!(
                    self.0,
                    JNI_SLOT_GET_BYTE_ARRAY_REGION,
                    unsafe extern "system" fn(*mut JNIEnv, jbyteArray, jsize, jsize, *mut jbyte)
                );
                get(self.0, array, 0, len as jsize, buf.as_mut_ptr().cast());
            }
            buf
        }
    }

    pub unsafe fn register_natives(self, cls: jclass, methods: &[JNINativeMethod]) -> jint {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_REGISTER_NATIVES,
                unsafe extern "system" fn(*mut JNIEnv, jclass, *const JNINativeMethod, jint) -> jint
            );
            f(self.0, cls, methods.as_ptr(), methods.len() as jint)
        }
    }

    pub unsafe fn unregister_natives(self, cls: jclass) -> jint {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_UNREGISTER_NATIVES,
                unsafe extern "system" fn(*mut JNIEnv, jclass) -> jint
            );
            f(self.0, cls)
        }
    }

    /// Formats and clears a pending exception (printing its stack trace to stderr, as Agent.java did).
    pub unsafe fn take_exception(self) -> Option<String> {
        unsafe {
            let exc = self.exception_occurred();
            if exc.is_null() {
                return None;
            }
            self.exception_clear();
            let cls = self.get_object_class(exc);
            let print = self.get_method_id(cls, c"printStackTrace", c"()V");
            if !print.is_null() {
                self.call_void_method(exc, print, &[]);
                self.exception_clear();
            }
            let to_string = self.get_method_id(cls, c"toString", c"()Ljava/lang/String;");
            let text = if !to_string.is_null() {
                let str_obj = self.call_object_method(exc, to_string, &[]);
                self.exception_clear();
                let s = self.get_string(str_obj);
                self.delete_local_ref(str_obj);
                s
            } else {
                None
            };
            self.delete_local_ref(cls);
            self.delete_local_ref(exc);
            Some(text.unwrap_or_else(|| "unknown Java exception".to_string()))
        }
    }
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

    pub unsafe fn get_current_thread(self) -> Result<jthread, jvmtiError> {
        let mut thread = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_CURRENT_THREAD,
                unsafe extern "system" fn(*mut JvmtiEnv, *mut jthread) -> jvmtiError
            );
            f(self.0, &mut thread)
        };
        if err == JVMTI_ERROR_NONE { Ok(thread) } else { Err(err) }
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

    pub unsafe fn follow_references(
        self,
        callbacks: &JvmtiHeapCallbacks,
        user_data: *mut c_void,
    ) -> jvmtiError {
        unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_FOLLOW_REFERENCES,
                unsafe extern "system" fn(
                    *mut JvmtiEnv,
                    jint,
                    jclass,
                    jobject,
                    *const JvmtiHeapCallbacks,
                    *const c_void,
                ) -> jvmtiError
            );
            f(self.0, 0, null_mut(), null_mut(), callbacks, user_data)
        }
    }

    pub unsafe fn get_objects_with_tags(self, tags: &[jlong]) -> Result<Vec<(jobject, jlong)>, jvmtiError> {
        let mut count: jint = 0;
        let mut objects: *mut jobject = null_mut();
        let mut found_tags: *mut jlong = null_mut();
        let err = unsafe {
            let f = jvmti_fn!(
                self.0,
                JVMTI_SLOT_GET_OBJECTS_WITH_TAGS,
                unsafe extern "system" fn(
                    *mut JvmtiEnv,
                    jint,
                    *const jlong,
                    *mut jint,
                    *mut *mut jobject,
                    *mut *mut jlong,
                ) -> jvmtiError
            );
            f(
                self.0,
                tags.len() as jint,
                tags.as_ptr(),
                &mut count,
                &mut objects,
                &mut found_tags,
            )
        };
        if err != JVMTI_ERROR_NONE {
            return Err(err);
        }
        let mut result = Vec::with_capacity(count.max(0) as usize);
        if count > 0 && !objects.is_null() && !found_tags.is_null() {
            unsafe {
                let objs = from_raw_parts(objects, count as usize);
                let ts = from_raw_parts(found_tags, count as usize);
                for (&obj, &tag) in objs.iter().zip(ts.iter()) {
                    result.push((obj, tag));
                }
            }
        }
        unsafe {
            self.deallocate(objects.cast());
            self.deallocate(found_tags.cast());
        }
        Ok(result)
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
