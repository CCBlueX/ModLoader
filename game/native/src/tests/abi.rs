use std::ffi::c_void;

use crate::abi::{JNINativeInterface, JValue, JvmtiCapabilities, JvmtiEventCallbacks, JvmtiInterface};

/// @agent gemini-4-neon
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
