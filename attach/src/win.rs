//! Shared Windows process, module lookup, and remote-thread call helpers for HotSpot attach and native injection.

use std::ffi::{CStr, c_void};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::{io, mem, ptr};

use windows_sys::Win32::Foundation::{ERROR_BAD_LENGTH, FreeLibrary, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
};
use windows_sys::Win32::System::LibraryLoader::{DONT_RESOLVE_DLL_REFERENCES, GetProcAddress, LoadLibraryExW};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, INFINITE, OpenProcess, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE, WaitForSingleObject,
};

/// Opens a target process with the rights needed to inspect modules, write memory, and run remote threads.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn open_process(pid: u32) -> io::Result<OwnedHandle> {
    let access =
        PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE;
    owned(unsafe { OpenProcess(access, 0, pid) })
}

/// Memory allocated in another process and released on drop.
///
/// @agent gemini-4-neon
pub(crate) struct RemoteMemory<'a> {
    process: &'a OwnedHandle,
    address: *mut c_void,
}

impl<'a> RemoteMemory<'a> {
    /// @agent gemini-4-neon
    pub(crate) fn alloc(process: &'a OwnedHandle, size: usize) -> io::Result<Self> {
        let address = unsafe {
            VirtualAllocEx(
                process.as_raw_handle(),
                ptr::null(),
                size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if address.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { process, address })
    }

    /// @agent gemini-4-neon
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.address
    }
}

impl Drop for RemoteMemory<'_> {
    fn drop(&mut self) {
        unsafe {
            VirtualFreeEx(self.process.as_raw_handle(), self.address, 0, MEM_RELEASE);
        }
    }
}

/// Runs `function(argument)` on a new thread of the process, with `bytes` at `argument`, and returns its exit code.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) unsafe fn call(process: HANDLE, function: usize, argument: *mut c_void, bytes: &[u8]) -> io::Result<u32> {
    unsafe {
        if WriteProcessMemory(process, argument, bytes.as_ptr().cast(), bytes.len(), ptr::null_mut()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let function = mem::transmute::<usize, unsafe extern "system" fn(*mut c_void) -> u32>(function);
        let thread = owned(CreateRemoteThread(
            process,
            ptr::null(),
            0,
            Some(function),
            argument,
            0,
            ptr::null_mut(),
        ))?;
        WaitForSingleObject(thread.as_raw_handle(), INFINITE);
        let mut status = 0;
        if GetExitCodeThread(thread.as_raw_handle(), &mut status) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(status)
    }
}

/// Finds one loaded module in `pid` by case-insensitive file name.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn module(pid: u32, name: &str) -> io::Result<Option<MODULEENTRY32W>> {
    let snapshot = loop {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        // Windows asks for a retry while the process loads or unloads modules.
        if snapshot != INVALID_HANDLE_VALUE || unsafe { GetLastError() } != ERROR_BAD_LENGTH {
            break owned(snapshot)?;
        }
    };
    let mut module: MODULEENTRY32W = unsafe { mem::zeroed() };
    module.dwSize = size_of::<MODULEENTRY32W>() as u32;
    let mut found = unsafe { Module32FirstW(snapshot.as_raw_handle(), &mut module) } != 0;
    while found && !text(&module.szModule).eq_ignore_ascii_case(name) {
        found = unsafe { Module32NextW(snapshot.as_raw_handle(), &mut module) } != 0;
    }
    Ok(found.then_some(module))
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn module_base(module: &MODULEENTRY32W) -> io::Result<usize> {
    if module.modBaseAddr.is_null() {
        Err(io::Error::other("the loaded module has no base address"))
    } else {
        Ok(module.modBaseAddr as usize)
    }
}

/// Finds an export's byte offset in `module` without running its code or loading its imports.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn exported_offset(module: &MODULEENTRY32W, name: &CStr) -> io::Result<Option<usize>> {
    let library = unsafe { LoadLibraryExW(module.szExePath.as_ptr(), ptr::null_mut(), DONT_RESOLVE_DLL_REFERENCES) };
    if library.is_null() {
        return Err(io::Error::last_os_error());
    }
    let function = unsafe { GetProcAddress(library, name.as_ptr().cast()) };
    let offset = function.map(|function| function as usize - library as usize);
    unsafe {
        FreeLibrary(library);
    }
    Ok(offset)
}

/// Wraps a Win32 handle if it is neither null nor `INVALID_HANDLE_VALUE`.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
pub(crate) fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

/// Converts a NUL-terminated UTF-16 buffer into a `String`.
///
/// @agent claude-fable-5-2
/// @agent kimi-k3.1-pro
pub(crate) fn text(units: &[u16]) -> String {
    let length = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..length])
}
