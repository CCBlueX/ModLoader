//! Extracting the host platform's native JVMTI agent from `modloader.jar` and tailing progress updates.

use std::env;
use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
#[cfg(unix)]
use std::fs::Permissions;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, copy};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use tempfile::NamedTempFile;
use zip::ZipArchive;

pub(crate) type Progress = dyn Fn(&str) + Send + Sync;

/// Hands every complete line the game appends to `file` to `progress`, until `done` closes and the rest is read.
///
/// @agent claude-fable-5-2
pub(crate) fn tail(file: &Path, done: &Receiver<()>, progress: &Progress) {
    let mut lines = None;
    let mut pending = Vec::new();
    loop {
        let is_done = done.recv_timeout(Duration::from_millis(100)) != Err(RecvTimeoutError::Timeout);
        if lines.is_none() {
            lines = File::open(file).ok();
        }
        if let Some(lines) = &mut lines {
            let _ = lines.read_to_end(&mut pending);
        }
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            progress(String::from_utf8_lossy(&pending[..end]).trim_end_matches('\r'));
            pending.drain(..=end);
        }
        if is_done {
            return;
        }
    }
}

/// Extracts the host platform's native JVMTI agent from `modloader.jar` to a CRC-named temp file so the JVM
/// reuses one loaded copy across requests and an already-mapped file is never overwritten in place.
///
/// @agent gemini-4-neon
pub(crate) fn extract_native_agent(jar: &Path) -> io::Result<PathBuf> {
    let file = File::open(jar)?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| io::Error::other(format!("cannot read {}: {e}", jar.display())))?;
    let entry_name = format!("lib/native/{OS}-{ARCH}/{DLL_PREFIX}modloader_agent{DLL_SUFFIX}");
    let mut entry = archive.by_name(&entry_name).map_err(|_| {
        io::Error::other(format!(
            "{} has no native agent for {OS}-{ARCH} ({entry_name})",
            jar.display()
        ))
    })?;
    let crc = entry.crc32();
    let size = entry.size();
    let dir = env::temp_dir();
    let target = dir.join(format!("{DLL_PREFIX}modloader_agent-{crc:08x}{DLL_SUFFIX}"));
    if fs::metadata(&target).is_ok_and(|meta| meta.len() == size) {
        return Ok(target);
    }
    let mut staged = NamedTempFile::new_in(&dir)?;
    copy(&mut entry, &mut staged)?;
    #[cfg(unix)]
    fs::set_permissions(staged.path(), Permissions::from_mode(0o700))?;
    match staged.persist_noclobber(&target) {
        Ok(_) => Ok(target),
        Err(err) if err.error.kind() == ErrorKind::AlreadyExists => Ok(target),
        Err(err) => Err(err.error),
    }
}

/// @agent claude-fable-5-2
pub(crate) fn utf8(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other(format!("{} is not UTF-8, which the JVM takes paths in", path.display())))
}
