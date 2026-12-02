//! OS dynamic linker queries for checking whether a native library is mapped and pinning one that cannot unmap.

/// Marks an already-loaded native library so later dlclose/FreeLibrary calls keep it mapped in memory.
///
/// @agent gemini-4-neon
#[cfg(unix)]
pub fn pin_library(path: &str) -> bool {
    use std::ffi::CString;

    use libc::{RTLD_LAZY, RTLD_NODELETE, RTLD_NOLOAD, dlclose, dlopen};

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
    use std::iter::once;
    use std::ptr::null_mut;

    use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};

    let wide: Vec<u16> = path.encode_utf16().chain(once(0)).collect();
    let mut module = null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, wide.as_ptr(), &mut module) != 0 }
}

/// Whether the dynamic linker currently has `path` mapped in this process.
///
/// @agent gemini-4-neon
#[cfg(unix)]
pub fn is_library_loaded(path: &str) -> bool {
    use std::ffi::CString;

    use libc::{RTLD_LAZY, RTLD_NOLOAD, dlclose, dlopen};

    let Ok(c_path) = CString::new(path) else {
        return false;
    };
    let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_LAZY | RTLD_NOLOAD) };
    if handle.is_null() {
        return false;
    }
    unsafe { dlclose(handle) };
    true
}

/// @agent gemini-4-neon
#[cfg(windows)]
pub fn is_library_loaded(path: &str) -> bool {
    use std::iter::once;

    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    let wide: Vec<u16> = path.encode_utf16().chain(once(0)).collect();
    unsafe { !GetModuleHandleW(wide.as_ptr()).is_null() }
}
