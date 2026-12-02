//! Loads the native agent into a running JVM without using its attach listener.

#[cfg(target_os = "linux")]
#[path = "inject/linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "inject/macos.rs"]
mod os;
#[cfg(windows)]
#[path = "inject/windows.rs"]
mod os;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::namespace::Namespace;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// Starts a native request and reads its complete answer.
///
/// @agent kimi-k3.1-pro
pub fn load_native_agent(game: &Namespace, library: &str, options: &str, answer: &Path) -> io::Result<String> {
    let _injection = os::start(game, library, options)?;
    wait_answer(answer)
}

/// @agent kimi-k3.1-pro
fn wait_answer(answer: &Path) -> io::Result<String> {
    let deadline = Instant::now() + ANSWER_TIMEOUT;
    loop {
        match fs::read_to_string(answer) {
            Ok(text) => return Ok(text),
            Err(error) if error.kind() == ErrorKind::NotFound && Instant::now() < deadline => {
                sleep(Duration::from_millis(10));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(io::Error::other(format!(
                    "the native agent did not answer within {} seconds",
                    ANSWER_TIMEOUT.as_secs()
                )));
            }
            Err(error) => return Err(error),
        }
    }
}
