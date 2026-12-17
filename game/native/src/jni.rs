//! Thin wrapper over a JNIEnv pointer.

use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::transmute;
use std::ptr::null_mut;

use crate::abi::{
    JNI_FALSE, JNI_OK, JNI_SLOT_CALL_OBJECT_METHOD_A, JNI_SLOT_CALL_STATIC_OBJECT_METHOD_A, JNI_SLOT_CALL_VOID_METHOD_A,
    JNI_SLOT_DEFINE_CLASS, JNI_SLOT_DELETE_GLOBAL_REF, JNI_SLOT_DELETE_LOCAL_REF, JNI_SLOT_EXCEPTION_CHECK,
    JNI_SLOT_EXCEPTION_CLEAR, JNI_SLOT_EXCEPTION_OCCURRED, JNI_SLOT_FIND_CLASS, JNI_SLOT_GET_ARRAY_LENGTH,
    JNI_SLOT_GET_BYTE_ARRAY_REGION, JNI_SLOT_GET_METHOD_ID, JNI_SLOT_GET_OBJECT_ARRAY_ELEMENT,
    JNI_SLOT_GET_OBJECT_CLASS, JNI_SLOT_GET_STATIC_METHOD_ID, JNI_SLOT_GET_STRING_UTF_CHARS, JNI_SLOT_IS_SAME_OBJECT,
    JNI_SLOT_NEW_BYTE_ARRAY, JNI_SLOT_NEW_GLOBAL_REF, JNI_SLOT_NEW_OBJECT_A, JNI_SLOT_NEW_OBJECT_ARRAY,
    JNI_SLOT_NEW_STRING_UTF, JNI_SLOT_POP_LOCAL_FRAME, JNI_SLOT_PUSH_LOCAL_FRAME, JNI_SLOT_REGISTER_NATIVES,
    JNI_SLOT_RELEASE_STRING_UTF_CHARS, JNI_SLOT_SET_BYTE_ARRAY_REGION, JNI_SLOT_SET_OBJECT_ARRAY_ELEMENT,
    JNI_SLOT_THROW_NEW, JNI_SLOT_UNREGISTER_NATIVES, JNIEnv, JNINativeMethod, JValue, jarray, jboolean, jbyte,
    jbyteArray, jclass, jint, jmethodID, jobject, jobjectArray, jsize, jstring, jthrowable,
};
use crate::error::{Error, Result};

macro_rules! jni_fn {
    ($env:expr, $slot:expr, $ty:ty) => {{
        let ptr = (*(*$env).functions).slots[$slot];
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
            let f = jni_fn!(
                self.0,
                JNI_SLOT_FIND_CLASS,
                unsafe extern "system" fn(*mut JNIEnv, *const c_char) -> jclass
            );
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

    unsafe fn push_local_frame(self, capacity: jint) -> jint {
        unsafe {
            let f = jni_fn!(
                self.0,
                JNI_SLOT_PUSH_LOCAL_FRAME,
                unsafe extern "system" fn(*mut JNIEnv, jint) -> jint
            );
            f(self.0, capacity)
        }
    }

    unsafe fn pop_local_frame(self, result: jobject) -> jobject {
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

/// RAII guard for a JNI local reference frame; pops with null on drop unless [`LocalFrame::pop`] returns a reference.
///
/// @agent gemini-4-neon
pub(crate) struct LocalFrame {
    env: Env,
    popped: bool,
}

impl LocalFrame {
    /// Pushes a JNI local frame of at least `capacity` slots.
    ///
    /// @agent gemini-4-neon
    pub(crate) unsafe fn push(env: Env, capacity: jint) -> Result<Self> {
        if unsafe { env.push_local_frame(capacity) } != JNI_OK {
            return Err(Error::Jni("PushLocalFrame failed"));
        }
        Ok(Self { env, popped: false })
    }

    /// Pops the frame, promoting `result` into the enclosing frame.
    ///
    /// @agent gemini-4-neon
    pub(crate) unsafe fn pop(mut self, result: jobject) -> jobject {
        self.popped = true;
        unsafe { self.env.pop_local_frame(result) }
    }
}

impl Drop for LocalFrame {
    fn drop(&mut self) {
        if !self.popped {
            unsafe { self.env.pop_local_frame(null_mut()) };
        }
    }
}
