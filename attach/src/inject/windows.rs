//! Windows: LoadLibraryW and the agent entry point each run on a new remote thread.

use std::ffi::{CStr, CString, c_void};
use std::io;
use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;
use std::slice::from_raw_parts;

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

use crate::namespace::Namespace;

/// Keeps the platform's injection resources alive until the answer arrives.
///
/// @agent kimi-k3.1-pro
pub struct Injection;

/// Loads the native agent and runs its request to completion.
///
/// @agent kimi-k3.1-pro
pub fn start(game: &Namespace, library: &str, options: &str) -> io::Result<Injection> {
    let pid = game.host();
    let access =
        PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE;
    let process = owned(unsafe { OpenProcess(access, 0, pid) })?;
    let kernel = module(pid, "kernel32.dll")?;
    let load_library = module_base(&kernel)? + exported_offset(&kernel, c"LoadLibraryW")?;

    let wide: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
    let wide_bytes = unsafe { from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let options = CString::new(options).map_err(|_| io::Error::other("the loader request contains a NUL"))?;
    let allocation = wide_bytes.len() + options.as_bytes_with_nul().len();
    let remote = unsafe {
        VirtualAllocEx(
            process.as_raw_handle(),
            ptr::null(),
            allocation,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    if remote.is_null() {
        return Err(io::Error::last_os_error());
    }

    let loaded = (|| {
        unsafe {
            call(process.as_raw_handle(), load_library, remote, wide_bytes)?;
        }
        let name = Path::new(library)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::other("the native agent path has no UTF-8 file name"))?;
        let agent = module(pid, name).map_err(|_| io::Error::other("LoadLibraryW could not load the native agent"))?;
        let entry = module_base(&agent)? + exported_offset(&agent, c"ModLoader_Load")?;
        let remote_options = (remote as usize + wide_bytes.len()) as *mut c_void;
        let status = unsafe {
            call(
                process.as_raw_handle(),
                entry,
                remote_options,
                options.as_bytes_with_nul(),
            )?
        };
        if status != 0 {
            return Err(io::Error::other(format!(
                "the native agent failed to start with {status}"
            )));
        }
        Ok(())
    })();
    unsafe {
        VirtualFreeEx(process.as_raw_handle(), remote, 0, MEM_RELEASE);
    }
    loaded?;
    Ok(Injection)
}

/// Runs `function(argument)` on a new thread of the process, with `bytes` at `argument`, and returns its status.
///
/// @agent kimi-k3.1-pro
unsafe fn call(process: HANDLE, function: usize, argument: *mut c_void, bytes: &[u8]) -> io::Result<u32> {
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

/// Finds one loaded module by file name.
///
/// @agent kimi-k3.1-pro
fn module(pid: u32, name: &str) -> io::Result<MODULEENTRY32W> {
    let snapshot = loop {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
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
    if found {
        Ok(module)
    } else {
        Err(io::Error::other(format!("process {pid} has no loaded {name}")))
    }
}

/// @agent kimi-k3.1-pro
fn module_base(module: &MODULEENTRY32W) -> io::Result<usize> {
    if module.modBaseAddr.is_null() {
        Err(io::Error::other("the loaded module has no base address"))
    } else {
        Ok(module.modBaseAddr as usize)
    }
}

/// Finds an export's offset without running the module's code in this process.
///
/// @agent kimi-k3.1-pro
fn exported_offset(module: &MODULEENTRY32W, name: &CStr) -> io::Result<usize> {
    let library = unsafe { LoadLibraryExW(module.szExePath.as_ptr(), ptr::null_mut(), DONT_RESOLVE_DLL_REFERENCES) };
    if library.is_null() {
        return Err(io::Error::last_os_error());
    }
    let function = unsafe { GetProcAddress(library, name.as_ptr().cast()) };
    let offset = function.map(|function| function as usize - library as usize);
    unsafe {
        FreeLibrary(library);
    }
    offset.ok_or_else(|| io::Error::other(format!("{} has no export", text(&module.szExePath))))
}

/// @agent kimi-k3.1-pro
fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

/// @agent kimi-k3.1-pro
fn text(units: &[u16]) -> String {
    let length = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..length])
}
