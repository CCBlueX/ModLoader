//! OS dynamic linker helper for pinning native libraries that cannot safely unmap.

#[cfg(unix)]
use std::ffi::CString;
#[cfg(windows)]
use std::iter::once;
#[cfg(windows)]
use std::ptr::null_mut;

#[cfg(unix)]
use libc::{RTLD_LAZY, RTLD_NODELETE, RTLD_NOLOAD, dlclose, dlopen};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};

/// Marks an already-loaded native library so later dlclose/FreeLibrary calls keep it mapped in memory.
///
/// @agent gemini-4-neon
#[cfg(unix)]
pub fn pin_library(path: &str) -> bool {
    let Ok(c_path) = CString::new(path) else {
        return false;
    };
    let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_LAZY | RTLD_NOLOAD | RTLD_NODELETE) };
    if handle.is_null() {
        return false;
    }
    // Balance our dlopen refcount; RTLD_NODELETE remains set on the link map.
    unsafe { dlclose(handle) };
    true
}

/// @agent gemini-4-neon
#[cfg(windows)]
pub fn pin_library(path: &str) -> bool {
    let wide: Vec<u16> = path.encode_utf16().chain(once(0)).collect();
    let mut module = null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, wide.as_ptr(), &mut module) != 0 }
}
