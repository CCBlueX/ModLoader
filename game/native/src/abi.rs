//! Minimal JNI and JVMTI C ABI definitions matching OpenJDK 25's jni.h and jvmti.h.

#![allow(non_camel_case_types, non_snake_case)]

use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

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
pub type jthread = jobject;
pub type jmethodID = *mut c_void;
pub type jvmtiError = jint;
pub type jvmtiEvent = jint;
pub type jvmtiEventMode = jint;

pub const JNI_FALSE: jboolean = 0;
pub const JNI_TRUE: jboolean = 1;
pub const JNI_OK: jint = 0;
pub const JNI_ERR: jint = -1;
pub const JNI_EDETACHED: jint = -2;
pub const JNI_VERSION_21: jint = 0x0015_0000;

pub const JVMTI_VERSION_11: jint = 0x300B_0000;
pub const JVMTI_VERSION_21: jint = 0x3015_0000;

pub const JVMTI_ERROR_NONE: jvmtiError = 0;
pub const JVMTI_ERROR_UNMODIFIABLE_CLASS: jvmtiError = 79;

pub const JVMTI_ENABLE: jvmtiEventMode = 1;
pub const JVMTI_DISABLE: jvmtiEventMode = 0;
pub const JVMTI_EVENT_CLASS_FILE_LOAD_HOOK: jvmtiEvent = 54;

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

pub const JNI_SLOT_DEFINE_CLASS: usize = 5;
pub const JNI_SLOT_FIND_CLASS: usize = 6;
pub const JNI_SLOT_THROW_NEW: usize = 14;
pub const JNI_SLOT_EXCEPTION_OCCURRED: usize = 15;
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
pub const JNI_SLOT_EXCEPTION_CHECK: usize = 228;

pub const JVMTI_SLOT_SET_EVENT_NOTIFICATION_MODE: usize = 1;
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
pub const JVMTI_SLOT_SET_JNI_FUNCTION_TABLE: usize = 119;
pub const JVMTI_SLOT_GET_JNI_FUNCTION_TABLE: usize = 120;
pub const JVMTI_SLOT_SET_EVENT_CALLBACKS: usize = 121;
pub const JVMTI_SLOT_GET_ERROR_NAME: usize = 127;
pub const JVMTI_SLOT_ADD_CAPABILITIES: usize = 141;
pub const JVMTI_SLOT_ADD_TO_BOOTSTRAP_CLASS_LOADER_SEARCH: usize = 148;
pub const JVMTI_SLOT_ADD_TO_SYSTEM_CLASS_LOADER_SEARCH: usize = 150;
pub const JVMTI_SLOT_RETRANSFORM_CLASSES: usize = 151;
