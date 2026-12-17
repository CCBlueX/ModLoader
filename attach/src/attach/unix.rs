//! Linux and macOS: the JVM listens on a Unix socket in its temporary directory. It opens the socket when it gets
//! SIGQUIT while a file there names its process id.

#[cfg(target_os = "linux")]
use std::ffi::OsStr;
#[cfg(target_os = "macos")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io;
#[cfg(target_os = "macos")]
use std::os::unix::ffi::OsStringExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::FileExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use libc::{_CS_DARWIN_USER_TEMP_DIR, PATH_MAX, confstr};
use libc::{SIGQUIT, geteuid, kill, pid_t};
#[cfg(target_os = "linux")]
use object::{File as ObjectFile, Object, ObjectSegment, ObjectSymbol, ReadCache};

use crate::namespace::Namespace;

/// @agent claude-fable-5-2
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
pub fn connect(game: &Namespace) -> io::Result<UnixStream> {
    let (host, pid) = (game.host(), game.pid());
    let directory = game.tmp().unwrap_or_else(temp_directory);
    let socket = directory.join(format!(".java_pid{pid}"));
    if !socket.exists() {
        check_handles_quit(host)?;
        // A JVM started with -XX:+DisableAttachMechanism ignores the trigger until its flag is cleared.
        #[cfg(target_os = "linux")]
        enable_attach(game)?;
        let trigger = directory.join(format!(".attach_pid{pid}"));
        File::create(&trigger)?;
        let opened = if unsafe { kill(host as pid_t, SIGQUIT) } == 0 {
            // The JDK's own tools give the JVM this long.
            let deadline = Instant::now() + Duration::from_secs(10);
            while !socket.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
        let _ = fs::remove_file(&trigger);
        opened?;
        if !socket.exists() {
            return Err(io::Error::other(format!(
                "process {host} did not open {}; it is no JVM, or one running with -XX:+DisableAttachMechanism that could not be cleared",
                socket.display()
            )));
        }
    }
    // The directory is shared, so the name alone proves nothing.
    if fs::metadata(&socket)?.uid() != unsafe { geteuid() } {
        return Err(io::Error::other(format!(
            "{} belongs to another user",
            socket.display()
        )));
    }
    UnixStream::connect(&socket)
}

/// SIGQUIT ends a process that does not handle it. A JVM does, unless it runs with -Xrs.
///
/// @agent claude-fable-5-2
#[cfg(target_os = "linux")]
fn check_handles_quit(pid: u32) -> io::Result<()> {
    let status =
        fs::read_to_string(format!("/proc/{pid}/status")).map_err(|_| io::Error::other(format!("no process {pid}")))?;
    let caught = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or(0);
    if caught & (1 << (SIGQUIT - 1)) == 0 {
        return Err(io::Error::other(format!(
            "process {pid} is no JVM that takes attach requests"
        )));
    }
    Ok(())
}

/// @agent claude-fable-5-2
#[cfg(not(target_os = "linux"))]
fn check_handles_quit(_pid: u32) -> io::Result<()> {
    Ok(())
}

/// Clears the JVM's `DisableAttachMechanism` flag, which otherwise keeps the SIGQUIT trigger from starting the
/// attach listener. The flag is a C++ global in libjvm, found through the unstripped symbol table of the file the
/// process mapped, and flipped through `/proc/<pid>/mem`.
///
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
fn enable_attach(game: &Namespace) -> io::Result<()> {
    let host = game.host();
    let Some((start, path)) = libjvm(host) else {
        return Ok(());
    };
    let file = game.file(&path);
    let Some(address) = symbol_address(&file, start, "DisableAttachMechanism") else {
        return Ok(());
    };
    let Ok(mem) = OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!("/proc/{host}/mem"))
    else {
        return Ok(());
    };

    let mut flag = [0u8; 1];
    if mem.read_exact_at(&mut flag, address).is_err() {
        return Ok(());
    }
    if flag[0] != 1 {
        return Ok(());
    }
    mem.write_all_at(&[0], address)?;
    mem.read_exact_at(&mut flag, address)?;
    if flag[0] != 0 {
        return Err(io::Error::other(format!(
            "process {host} kept DisableAttachMechanism set at {address:#x}"
        )));
    }
    Ok(())
}

/// The first mapping of the JVM's `libjvm.so` and the path the process mapped, if this is a HotSpot JVM.
///
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
fn libjvm(host: u32) -> Option<(u64, PathBuf)> {
    let maps = fs::read_to_string(format!("/proc/{host}/maps")).ok()?;
    parse_libjvm_map(&maps)
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
fn parse_libjvm_map(maps: &str) -> Option<(u64, PathBuf)> {
    maps.lines().find_map(|line| {
        let mut fields = line.splitn(6, ' ');
        let range = fields.next()?;
        fields.next()?;
        let offset = fields.next()?;
        fields.next()?;
        fields.next()?;
        let path = fields.next()?.trim();
        if u64::from_str_radix(offset, 16) != Ok(0) || Path::new(path).file_name() != Some(OsStr::new("libjvm.so")) {
            return None;
        }
        let start = u64::from_str_radix(range.split_once('-')?.0, 16).ok()?;
        Some((start, PathBuf::from(path)))
    })
}

/// The virtual address of a defined symbol in the mapped ELF file.
///
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
fn symbol_address(file: &Path, start: u64, name: &str) -> Option<u64> {
    let cache = ReadCache::new(File::open(file).ok()?);
    let elf = ObjectFile::parse(&cache).ok()?;
    let symbol = elf
        .symbols()
        .find(|symbol| symbol.is_definition() && symbol.name() == Ok(name))?
        .address();
    let vaddr = elf
        .segments()
        .find(|segment| segment.file_range().0 == 0)
        .map_or(0, |segment| segment.address());
    Some(start.wrapping_sub(vaddr).wrapping_add(symbol))
}

/// HotSpot's choice on macOS is the user's temporary directory, whatever TMPDIR says.
///
/// @agent claude-fable-5-2
#[cfg(target_os = "macos")]
fn temp_directory() -> PathBuf {
    let mut path = vec![0u8; PATH_MAX as usize];
    let length = unsafe { confstr(_CS_DARWIN_USER_TEMP_DIR, path.as_mut_ptr().cast(), path.len()) };
    if length == 0 || length > path.len() {
        return PathBuf::from("/tmp");
    }
    // The length counts the terminating zero.
    path.truncate(length - 1);
    PathBuf::from(OsString::from_vec(path))
}

/// @agent claude-fable-5-2
#[cfg(not(target_os = "macos"))]
fn temp_directory() -> PathBuf {
    PathBuf::from("/tmp")
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use tempfile::Builder;

    use super::{connect, parse_libjvm_map};
    use crate::namespace::Namespace;

    #[test]
    fn finds_libjvm_mapping_at_offset_zero() {
        let maps = "\
7f0000001000-7f0000002000 r--p 00000000 08:01 1 /opt/notlibjvm.so
7f0000003000-7f0000004000 r-xp 00001000 08:01 2 /opt/jdk/lib/server/libjvm.so
7f0000005000-7f0000006000 r--p 00000000 08:01 3 /opt/my jdk/lib/server/libjvm.so
";
        assert_eq!(
            Some((0x7f0000005000, PathBuf::from("/opt/my jdk/lib/server/libjvm.so"))),
            parse_libjvm_map(maps)
        );
    }

    #[test]
    fn attaches_with_disable_attach_mechanism() {
        let source = Builder::new().suffix(".java").tempfile().unwrap();
        fs::write(
            source.path(),
            "class Hold { public static void main(String[] a) throws Exception { System.out.println(\"ready\"); System.out.flush(); Thread.sleep(30000); } }\n",
        )
        .unwrap();
        let mut child = Command::new("java")
            .args(["-Xmx64m", "-XX:+DisableAttachMechanism"])
            .arg(source.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!("ready\n", line);
        let result = connect(&Namespace::of(child.id()));
        let _ = child.kill();
        let _ = child.wait();
        assert!(result.is_ok(), "{result:?}");
    }
}
