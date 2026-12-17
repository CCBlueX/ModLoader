//! Windows: LoadLibraryW and the agent entry point each run on a new remote thread.

use std::ffi::{CStr, CString, c_void};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::slice::from_raw_parts;

use windows_sys::Win32::System::Diagnostics::ToolHelp::MODULEENTRY32W;

use crate::namespace::Namespace;
use crate::win::{self, RemoteMemory};

/// Keeps the platform's injection resources alive until the answer arrives.
///
/// @agent kimi-k3.1-pro
pub struct Injection;

/// Loads the native agent and runs its request to completion.
///
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub fn start(game: &Namespace, library: &str, options: &str) -> io::Result<Injection> {
    let pid = game.host();
    let process = win::open_process(pid)?;
    let kernel = win::module(pid, "kernel32.dll")?
        .ok_or_else(|| io::Error::other(format!("process {pid} has no loaded kernel32.dll")))?;
    let load_library = export_address(&kernel, c"LoadLibraryW")?;

    let wide: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
    let wide_bytes = unsafe { from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let options = CString::new(options).map_err(|_| io::Error::other("the loader request contains a NUL"))?;
    let remote = RemoteMemory::alloc(&process, wide_bytes.len() + options.as_bytes_with_nul().len())?;

    unsafe {
        win::call(process.as_raw_handle(), load_library, remote.as_ptr(), wide_bytes)?;
    }
    let name = Path::new(library)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("the native agent path has no UTF-8 file name"))?;
    let agent = win::module(pid, name)?
        .ok_or_else(|| io::Error::other("LoadLibraryW could not load the native agent"))?;
    let entry = export_address(&agent, c"ModLoader_Load")?;
    let remote_options = (remote.as_ptr() as usize + wide_bytes.len()) as *mut c_void;
    let status = unsafe {
        win::call(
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
    Ok(Injection)
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
fn export_address(module: &MODULEENTRY32W, name: &CStr) -> io::Result<usize> {
    let offset = win::exported_offset(module, name)?
        .ok_or_else(|| io::Error::other(format!("{} has no export", win::text(&module.szExePath))))?;
    Ok(win::module_base(module)? + offset)
}
