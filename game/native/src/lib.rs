//! Native JVMTI agent loaded directly into a running Minecraft JVM.

mod abi;
mod error;
mod jni;
mod jvmti;
mod loader;
mod natives;
mod os;
mod refs;
#[cfg(test)]
mod tests;

use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;
use std::{fs, io, process};

#[cfg(target_os = "linux")]
use libc::free;

use crate::abi::{
    JNI_ERR, JNI_OK, JVMTI_ERROR_NONE, JVMTI_VERSION_11, JVMTI_VERSION_21, JavaVM, JvmtiCapabilities,
    JvmtiEventCallbacks, jint, jobject,
};
use crate::error::{Error, Result};
use crate::jni::Env;
use crate::jvmti::{Jvmti, created_vm};
use crate::loader::{close_loader, invoke_apply, start_loader};
use crate::natives::class_file_load_hook;

/// Persistent Java ModLoader handle kept across attach calls until modloader.jar changes.
///
/// @agent gemini-4-neon
struct AgentState {
    loader: usize,
    loader_version: Option<SystemTime>,
}

impl AgentState {
    const fn new() -> Self {
        Self {
            loader: 0,
            loader_version: None,
        }
    }
}

/// Detaches a native OS thread attached via `AttachCurrentThreadAsDaemon` before it exits.
///
/// @agent gemini-4-neon
struct DetachOnDrop {
    vm: *mut JavaVM,
}

impl Drop for DetachOnDrop {
    fn drop(&mut self) {
        unsafe {
            let _ = ((*(*self.vm).functions).DetachCurrentThread)(self.vm);
        }
    }
}

static RUNTIME: OnceLock<Jvmti> = OnceLock::new();
static AGENT: Mutex<AgentState> = Mutex::new(AgentState::new());

/// Runs one request on HotSpot's attach listener.
///
/// # Safety
///
/// HotSpot must pass a valid JVM pointer and a NUL-terminated options string.
///
/// @agent gemini-4-neon
/// @agent kimi-k3.1-pro
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Agent_OnAttach(vm: *mut JavaVM, options: *const c_char, _reserved: *mut c_void) -> jint {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { request_entry(vm, options) }));
    match result {
        Ok(code) => code,
        Err(_) => JNI_ERR,
    }
}

/// Finds the JVM, attaches the calling native thread, and runs one request.
///
/// `options` holds three lines: answer file path, modloader.jar path, and the loader's JSON request.
///
/// # Safety
///
/// `options` must be a valid NUL-terminated string that stays alive until this function returns.
///
/// @agent kimi-k3.1-pro
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ModLoader_Load(options: *const c_char) -> jint {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe { load_entry(options) }));
    match result {
        Ok(code) => code,
        Err(_) => JNI_ERR,
    }
}

/// Frees a request buffer allocated by the game's C library after running it.
///
/// # Safety
///
/// `options` must come from `malloc` in this process and must not be freed by the caller.
///
/// @agent kimi-k3.1-pro
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ModLoader_LoadOwned(options: *mut c_char) -> jint {
    let result = unsafe { ModLoader_Load(options) };
    unsafe { free(options.cast()) };
    result
}

/// Splits the three-line native agent request envelope: answer file, modloader.jar, and JSON request.
///
/// @agent gemini-4-neon
pub(crate) fn parse_options(raw: &str) -> Option<(&str, &str, &str)> {
    let mut parts = raw.splitn(3, '\n');
    Some((parts.next()?, parts.next()?, parts.next()?))
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
unsafe fn load_entry(options: *const c_char) -> jint {
    if options.is_null() {
        return JNI_ERR;
    }
    let raw = unsafe { CStr::from_ptr(options) }.to_string_lossy();
    let Some((answer_path, _, _)) = parse_options(&raw) else {
        return JNI_ERR;
    };

    let vm = match unsafe { created_vm() } {
        Ok(vm) => vm,
        Err(error) => {
            let _ = write_answer(Path::new(answer_path), &format!("cannot find the game's JVM ({error})"));
            return JNI_OK;
        }
    };
    unsafe { request_entry(vm, options) }
}

/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
unsafe fn request_entry(vm: *mut JavaVM, options: *const c_char) -> jint {
    if vm.is_null() || options.is_null() {
        return JNI_ERR;
    }
    let raw = unsafe { CStr::from_ptr(options) }.to_string_lossy();
    let Some((answer_path, jar_path, request)) = parse_options(&raw) else {
        return JNI_ERR;
    };
    let (env, attached) = match unsafe { Jvmti::get_jni_env(vm) } {
        Ok(result) => result,
        Err(error) => {
            let _ = write_answer(
                Path::new(answer_path),
                &format!("cannot attach the native thread to the JVM ({error})"),
            );
            return JNI_OK;
        }
    };
    let _detach = if attached { Some(DetachOnDrop { vm }) } else { None };

    let answer = {
        let mut state = AGENT.lock().unwrap_or_else(PoisonError::into_inner);
        match unsafe { handle_request(vm, env, &mut state, Path::new(jar_path), request) } {
            Ok(text) => text,
            Err(error) => error.to_string(),
        }
    };

    if write_answer(Path::new(answer_path), &answer).is_err() {
        return JNI_ERR;
    }
    JNI_OK
}

/// Publishes the answer in one rename so the launcher never reads a partial request result.
///
/// @agent kimi-k3.1-pro
pub(crate) fn write_answer(answer: &Path, text: &str) -> io::Result<()> {
    let name = answer
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("the answer path has no UTF-8 file name"))?;
    let temporary = answer.with_file_name(format!(".{name}.{}.tmp", process::id()));
    fs::write(&temporary, text)?;
    fs::rename(temporary, answer)
}

/// @agent gemini-4-neon
pub(crate) fn runtime() -> Result<Jvmti> {
    RUNTIME
        .get()
        .copied()
        .ok_or(Error::Jni("JVMTI agent is not initialized"))
}

/// @agent gemini-4-neon
unsafe fn ensure_runtime(vm: *mut JavaVM, env: Env) -> Result<Jvmti> {
    if let Some(&jvmti) = RUNTIME.get() {
        return Ok(jvmti);
    }
    let jvmti = unsafe { Jvmti::get_env(vm, JVMTI_VERSION_21) }
        .or_else(|_| unsafe { Jvmti::get_env(vm, JVMTI_VERSION_11) })
        .map_err(|code| Error::JvmtiEnv {
            context: "cannot obtain JVMTI environment",
            code,
        })?;

    let caps = JvmtiCapabilities::for_modloader();
    let err = unsafe { jvmti.add_capabilities(&caps) };
    if err != JVMTI_ERROR_NONE {
        return Err(unsafe { Error::jvmti(jvmti, "AddCapabilities", err) });
    }

    let mut callbacks = JvmtiEventCallbacks::default();
    callbacks.slots[4] = class_file_load_hook as *mut c_void;
    let err = unsafe { jvmti.set_event_callbacks(&callbacks) };
    if err != JVMTI_ERROR_NONE {
        return Err(unsafe { Error::jvmti(jvmti, "SetEventCallbacks", err) });
    }

    // Separate JVMTI environment keeps ClassLoader tracking tags isolated from heap-walk tags.
    let tag_jvmti = unsafe { Jvmti::get_env(vm, JVMTI_VERSION_21) }
        .or_else(|_| unsafe { Jvmti::get_env(vm, JVMTI_VERSION_11) })
        .map_err(|code| Error::JvmtiEnv {
            context: "cannot obtain tagging JVMTI environment",
            code,
        })?;
    let tag_caps = JvmtiCapabilities::tag_only();
    let err = unsafe { tag_jvmti.add_capabilities(&tag_caps) };
    if err != JVMTI_ERROR_NONE {
        return Err(unsafe { Error::jvmti(tag_jvmti, "AddCapabilities(tag)", err) });
    }

    unsafe { refs::install(env, jvmti, tag_jvmti) }?;
    let _ = RUNTIME.set(jvmti);
    Ok(jvmti)
}

/// @agent gemini-4-neon
unsafe fn handle_request(
    vm: *mut JavaVM,
    env: Env,
    state: &mut AgentState,
    jar: &Path,
    request: &str,
) -> Result<String> {
    let jvmti = unsafe { ensure_runtime(vm, env) }?;
    let version = fs::metadata(jar)
        .and_then(|meta| meta.modified())
        .map_err(|source| Error::io("cannot read", jar, source))?;

    if state.loader == 0 || state.loader_version != Some(version) {
        if state.loader != 0 {
            let old = state.loader as jobject;
            unsafe { close_loader(env, old) };
            unsafe { refs::orig_delete_global_ref(env, old) };
            state.loader = 0;
            state.loader_version = None;
        }
        let started = unsafe { start_loader(env, jvmti, jar) }?;
        state.loader = started as usize;
        state.loader_version = Some(version);
    }

    unsafe { invoke_apply(env, state.loader as jobject, request) }
}
