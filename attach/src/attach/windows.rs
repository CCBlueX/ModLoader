//! Windows: a thread started in the JVM's process calls its `JVM_EnqueueOperation_v2` with the name of a pipe, which
//! the JVM then opens for the request and the reply.

use std::ffi::CString;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{io, process, ptr};

use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeA, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::namespace::Namespace;
use crate::win::{self, RemoteMemory};

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
pub fn connect(game: &Namespace) -> io::Result<File> {
    let pid = game.host();
    let process = win::open_process(pid)?;
    let enqueue = enqueue_address(pid)?;

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let name = CString::new(format!(r"\\.\pipe\javatool{}-{unique}", process::id())).expect("no zero in the name");
    // shortcut: default pipe security, so an elevated caller cannot reach a game that is not elevated; give the pipe
    // the security descriptor the JDK's attach uses when that comes up
    let pipe = win::owned(unsafe {
        CreateNamedPipeA(
            name.as_ptr().cast(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            8192,
            0,
            ptr::null(),
        )
    })?;

    let bytes = name.as_bytes_with_nul();
    let status = {
        let remote = RemoteMemory::alloc(&process, bytes.len())?;
        // The JVM copied the name before the call returned; remote frees on block exit.
        unsafe { win::call(process.as_raw_handle(), enqueue, remote.as_ptr(), bytes)? }
    };
    match status {
        0 => {}
        100 => {
            return Err(io::Error::other(format!(
                "process {pid} runs with -XX:+DisableAttachMechanism"
            )));
        }
        code => {
            return Err(io::Error::other(format!(
                "the JVM did not take the attach request: {code}"
            )));
        }
    }

    // The JVM may have opened the pipe already, which counts as connected.
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) } == 0
        && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED
    {
        return Err(io::Error::last_os_error());
    }
    Ok(File::from(pipe))
}

/// Where `JVM_EnqueueOperation_v2` is in the process: where its jvm.dll sits, plus where the function sits in the
/// DLL, taken from a mapping of the same file here. No code has to be written into the JVM this way.
///
/// @agent claude-fable-5-2
/// @agent gemini-4-neon
fn enqueue_address(pid: u32) -> io::Result<usize> {
    let jvm = win::module(pid, "jvm.dll")?
        .ok_or_else(|| io::Error::other(format!("process {pid} has no jvm.dll, so it is no JVM")))?;
    let offset = win::exported_offset(&jvm, c"JVM_EnqueueOperation_v2")?.ok_or_else(|| {
        io::Error::other("the game's Java is older than 24, the first to take this attach protocol")
    })?;
    Ok(win::module_base(&jvm)? + offset)
}
