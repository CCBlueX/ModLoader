//! Linux x86-64: ptrace calls dlopen and starts the request on a new pthread.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use libc::{
    PTRACE_ATTACH, PTRACE_CONT, PTRACE_DETACH, PTRACE_GETREGS, PTRACE_POKEUSER, PTRACE_SETREGS, SIGSTOP, SIGTRAP,
    WIFSTOPPED, WSTOPSIG, c_int, pid_t, ptrace, user, user_regs_struct, waitpid,
};
use object::{File as ObjectFile, Object, ObjectSegment, ObjectSymbol, ReadCache};

use crate::namespace::Namespace;

/// Keeps the platform's injection resources alive until the answer arrives.
///
/// @agent kimi-k3.1-pro
pub struct Injection;

/// Starts the native agent and returns once its request thread exists.
///
/// @agent kimi-k3.1-pro
pub fn start(game: &Namespace, library: &str, options: &str) -> io::Result<Injection> {
    let dlopen = find_function(game, "dlopen")?;
    let dlsym = find_function(game, "dlsym")?;
    let malloc = find_function(game, "malloc")?;
    let free = find_function(game, "free")?;
    let pthread_create = find_function(game, "pthread_create")?;

    let library = CString::new(library).map_err(|_| io::Error::other("the native agent path contains a NUL"))?;
    let options = CString::new(options).map_err(|_| io::Error::other("the loader request contains a NUL"))?;
    let symbol = c"ModLoader_LoadOwned";
    let mut strings = Vec::from(library.as_bytes_with_nul());
    strings.extend_from_slice(symbol.to_bytes_with_nul());

    let mut process = Process::attach(game)?;
    let remote_library = process.stack + 0x4000;
    let remote_symbol = remote_library + library.as_bytes_with_nul().len() as u64;
    process.write(remote_library, &strings)?;

    let handle = process.call(dlopen, &[remote_library, 2])?;
    if handle == 0 {
        return Err(io::Error::other("dlopen could not load the native agent"));
    }
    let remote_options = process.call(malloc, &[options.as_bytes_with_nul().len() as u64])?;
    if remote_options == 0 {
        return Err(io::Error::other("malloc failed in the game"));
    }

    let started = (|| {
        process.write(remote_options, options.as_bytes_with_nul())?;
        let entry = process.call(dlsym, &[handle, remote_symbol])?;
        if entry == 0 {
            return Err(io::Error::other(
                "the native agent has no ModLoader_LoadOwned entry point",
            ));
        }
        let thread = process.stack + 0x100;
        let status = process.call(pthread_create, &[thread, 0, entry, remote_options])?;
        if status != 0 {
            return Err(io::Error::other(format!("pthread_create failed with {status}")));
        }
        Ok(())
    })();
    if started.is_err() {
        let _ = process.call(free, &[remote_options]);
    }
    started?;
    Ok(Injection)
}

/// A stopped thread whose original state is restored when the loader is done.
///
/// @agent kimi-k3.1-pro
struct Process {
    pid: pid_t,
    memory: File,
    original: user_regs_struct,
    stack: u64,
    armed: bool,
}

impl Process {
    fn attach(game: &Namespace) -> io::Result<Self> {
        let pid = game.host() as pid_t;
        if unsafe { ptrace(PTRACE_ATTACH, pid, 0, 0) } == -1 {
            return Err(io::Error::last_os_error());
        }
        if let Err(error) = stop(pid, SIGSTOP) {
            unsafe {
                ptrace(PTRACE_DETACH, pid, 0, 0);
            }
            return Err(error);
        }
        let attached = (|| {
            let memory = OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!("/proc/{pid}/mem"))?;
            let mut original: user_regs_struct = unsafe { mem::zeroed() };
            if unsafe { ptrace(PTRACE_GETREGS, pid, 0, &mut original) } == -1 {
                return Err(io::Error::last_os_error());
            }
            if original.rsp < 0x10000 {
                return Err(io::Error::other("the game thread has no room for native calls"));
            }
            let stack = ((original.rsp - 0x10000) & !0xf) | 8;
            let process = Self {
                pid,
                memory,
                original,
                stack,
                armed: false,
            };
            process.write(stack, &original.rip.to_ne_bytes())?;
            Ok(process)
        })();
        if attached.is_err() {
            unsafe {
                ptrace(PTRACE_DETACH, pid, 0, 0);
            }
        }
        attached
    }

    fn call(&mut self, function: u64, arguments: &[u64]) -> io::Result<u64> {
        let mut registers = self.registers()?;
        registers.rip = function;
        registers.rsp = self.stack;
        registers.orig_rax = u64::MAX;
        for (index, &argument) in arguments.iter().enumerate() {
            match index {
                0 => registers.rdi = argument,
                1 => registers.rsi = argument,
                2 => registers.rdx = argument,
                3 => registers.rcx = argument,
                _ => return Err(io::Error::other("too many arguments for a native call")),
            }
        }
        if unsafe { ptrace(PTRACE_SETREGS, self.pid, 0, &registers) } == -1 {
            return Err(io::Error::last_os_error());
        }

        self.debug_register(0, self.original.rip)?;
        self.debug_register(7, 1)?;
        self.armed = true;
        let called = (|| {
            if unsafe { ptrace(PTRACE_CONT, self.pid, 0, 0) } == -1 {
                return Err(io::Error::last_os_error());
            }
            stop(self.pid, SIGTRAP)?;
            let registers = self.registers()?;
            Ok(registers.rax)
        })();
        let disarmed = self.debug_register(7, 0);
        self.armed = false;
        match (called, disarmed) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
        }
    }

    fn registers(&self) -> io::Result<user_regs_struct> {
        let mut registers: user_regs_struct = unsafe { mem::zeroed() };
        if unsafe { ptrace(PTRACE_GETREGS, self.pid, 0, &mut registers) } == -1 {
            return Err(io::Error::last_os_error());
        }
        if registers.rip != self.original.rip + 1 && registers.rip != self.original.rip {
            return Err(io::Error::other(format!(
                "the game thread stopped at {:#x}, not at the native call return",
                registers.rip
            )));
        }
        Ok(registers)
    }

    fn debug_register(&self, index: usize, value: u64) -> io::Result<()> {
        let offset = mem::offset_of!(user, u_debugreg) + index * size_of::<u64>();
        if unsafe { ptrace(PTRACE_POKEUSER, self.pid, offset, value) } == -1 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn write(&self, address: u64, bytes: &[u8]) -> io::Result<()> {
        self.memory.write_all_at(bytes, address)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.debug_register(7, 0);
        }
        unsafe {
            ptrace(PTRACE_SETREGS, self.pid, 0, &self.original);
            ptrace(PTRACE_DETACH, self.pid, 0, 0);
        }
    }
}

/// Waits for the attached thread to stop with the expected signal.
///
/// @agent kimi-k3.1-pro
fn stop(pid: pid_t, signal: c_int) -> io::Result<()> {
    let mut status = 0;
    if unsafe { waitpid(pid, &mut status, 0) } == -1 {
        return Err(io::Error::last_os_error());
    }
    if !WIFSTOPPED(status) {
        return Err(io::Error::other(format!("process {pid} exited during native loading")));
    }
    if WSTOPSIG(status) != signal {
        return Err(io::Error::other(format!(
            "process {pid} stopped with signal {}, expected {signal}",
            WSTOPSIG(status)
        )));
    }
    Ok(())
}

/// Finds an exported function in the C library mapped by the game.
///
/// @agent kimi-k3.1-pro
fn find_function(game: &Namespace, name: &str) -> io::Result<u64> {
    let maps = fs::read_to_string(format!("/proc/{}/maps", game.host()))?;
    for line in maps.lines() {
        let Some((start, offset, path)) = parse_mapping(line) else {
            continue;
        };
        if offset != 0 || !is_c_library(&path) {
            continue;
        }
        if let Some(address) = symbol_address(&game.file(&path), start, name) {
            return Ok(address);
        }
    }
    Err(io::Error::other(format!(
        "process {} has no mapped C library exporting {name}",
        game.host()
    )))
}

/// @agent kimi-k3.1-pro
fn is_c_library(path: &Path) -> bool {
    path.file_name().and_then(OsStr::to_str).is_some_and(|name| {
        name.starts_with("libc.")
            || name.starts_with("libc-")
            || name.starts_with("libdl")
            || name.starts_with("libpthread")
    })
}

/// @agent kimi-k3.1-pro
fn parse_mapping(line: &str) -> Option<(u64, u64, PathBuf)> {
    let mut fields = line.splitn(6, ' ');
    let range = fields.next()?;
    fields.next()?;
    let offset = fields.next()?;
    fields.next()?;
    fields.next()?;
    let path = fields.next()?.trim();
    if path.is_empty() {
        return None;
    }
    Some((
        u64::from_str_radix(range.split_once('-')?.0, 16).ok()?,
        u64::from_str_radix(offset, 16).ok()?,
        PathBuf::from(path),
    ))
}

/// The virtual address of an exported symbol in a mapped ELF file.
///
/// @agent kimi-k3.1-pro
fn symbol_address(file: &Path, start: u64, name: &str) -> Option<u64> {
    let cache = ReadCache::new(File::open(file).ok()?);
    let elf = ObjectFile::parse(&cache).ok()?;
    let symbol = elf
        .dynamic_symbols()
        .find(|symbol| symbol.is_definition() && symbol.name() == Ok(name))
        .or_else(|| {
            elf.symbols()
                .find(|symbol| symbol.is_definition() && symbol.name() == Ok(name))
        })?;
    let vaddr = elf
        .segments()
        .find(|segment| segment.file_range().0 == 0)
        .map_or(0, |segment| segment.address());
    Some(start.wrapping_sub(vaddr).wrapping_add(symbol.address()))
}

/// @agent kimi-k3.1-pro
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process;

    use super::{find_function, parse_mapping};
    use crate::namespace::Namespace;

    #[test]
    fn reads_a_library_mapping() {
        let line = "7f0000005000-7f0000006000 r--p 00000000 08:01 3 /opt/my jdk/lib/libc.so.6";
        assert_eq!(
            Some((0x7f0000005000, 0, PathBuf::from("/opt/my jdk/lib/libc.so.6"))),
            parse_mapping(line)
        );
    }

    #[test]
    fn finds_the_c_library_in_this_process() {
        assert!(find_function(&Namespace::of(process::id()), "dlopen").unwrap() != 0);
    }
}
