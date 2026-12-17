//! Typed errors returned inside the native agent and rendered to plain-text answers on failure.

use std::ffi::NulError;
use std::path::{Path, PathBuf};
use std::{io, result};

use thiserror::Error;
use zip::result::ZipError;

use crate::abi::{jint, jvmtiError};
use crate::jni::Env;
use crate::jvmti::Jvmti;

pub(crate) type Result<T> = result::Result<T, Error>;

/// Failure during native agent setup, jar unpacking, or loader invocation.
///
/// @agent gemini-4-neon
#[derive(Debug, Error)]
pub(crate) enum Error {
    #[error("{op} {}: {source}", path.display())]
    Io {
        op: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot read {}: {source}", path.display())]
    Zip {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    #[error("cannot read {entry}: {source}")]
    ZipEntry {
        entry: String,
        #[source]
        source: ZipError,
    },
    #[error("{entry} is missing from {}", jar.display())]
    MissingZipEntry { entry: String, jar: PathBuf },
    #[error("unsafe archive path: {0}")]
    UnsafeArchivePath(String),
    #[error("no jar in {}", .0.display())]
    NoJar(PathBuf),
    #[error("non-UTF-8 path: {}", .0.display())]
    NonUtf8Path(PathBuf),
    #[error("invalid path {path}: {source}")]
    InvalidPath {
        path: String,
        #[source]
        source: NulError,
    },
    #[error("{context} ({code})")]
    JvmtiEnv { context: &'static str, code: jint },
    #[error("{op} failed: {name}")]
    Jvmti { op: &'static str, name: String },
    #[error("{0}")]
    Jni(&'static str),
    #[error("{0}")]
    JavaException(String),
    #[error("java.lang.IllegalStateException: no Minecraft in this JVM")]
    NoMinecraft,
}

impl Error {
    pub(crate) fn io(op: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            op,
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) unsafe fn jvmti(jvmti: Jvmti, op: &'static str, err: jvmtiError) -> Self {
        Self::Jvmti {
            op,
            name: unsafe { jvmti.error_name(err) },
        }
    }

    pub(crate) unsafe fn jni_or_exception(env: Env, fallback: &'static str) -> Self {
        match unsafe { env.take_exception() } {
            Some(exc) => Self::JavaException(exc),
            None => Self::Jni(fallback),
        }
    }
}
