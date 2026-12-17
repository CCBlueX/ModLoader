//! Loads mods into a running Minecraft, for launchers and other tools.
//!
//! [`ModLoader`] talks to the loader inside an instance and [`Jvm::all`] finds instances this process did not start.
//! No Java is started: the game's own JVM runs the agent in `modloader.jar`. Every call blocks until the game has
//! answered.
//!
//! ```no_run
//! # let process = std::process::Command::new("java").spawn()?;
//! let loader = modloader::ModLoader::new(process.id(), "modloader.jar");
//! let instance = loader.instance()?;
//! println!("Minecraft {} in {}", instance.version, instance.directory.display());
//! // One load: the mods start together, as at the game's start, with the property set before any of them runs.
//! let loaded = loader.load(&["mods/library.jar", "mods/mymod.jar"], &[("mymod.folder", "/data/mymod")])?;
//! for loaded in &loaded.mods {
//!     println!("{} runs on {}", loaded.id, loaded.framework);
//! }
//! loader.unload("mymod")?;
//! // What the game is doing meanwhile, a line per step, for a load that takes a minute.
//! let loader = loader.with_progress(|step| println!("{step}"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod agent;
mod attach;
#[cfg(target_os = "linux")]
mod elf;
mod inject;
mod jvm;
mod namespace;
mod protocol;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod win;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::{fmt, fs, io, thread};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use tempfile::TempPath;
use thiserror::Error;

use crate::agent::{Progress, extract_native_agent, tail, utf8};
use crate::namespace::Namespace;
use crate::protocol::{Request, format_options, parse};

pub use crate::jvm::Jvm;
pub use crate::protocol::{Instance, Loaded, Mod};

/// The crate's version; an agent jar fits when its major.minor is the same.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why a request did not go through.
///
/// @agent claude-fable-5-2
#[derive(Debug, Error)]
pub enum Error {
    /// The game's JVM could not be reached or did not run the agent.
    #[error(transparent)]
    Attach(#[from] io::Error),
    /// The loader in the game said no. Its log has the stack trace.
    #[error("{0}")]
    Refused(String),
}

/// How a request reaches the game's JVM.
///
/// @agent deepseek-v4.1-flash
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    /// HotSpot's attach listener only.
    Attach,
    /// HotSpot's attach listener, with native loading where it cannot be reached.
    AttachOrInject,
    /// Native loading only.
    Inject,
}

/// The loader inside one running instance, on Java 25 or later.
///
/// @agent claude-fable-5-2
/// @agent gemini-4-neon
/// @agent kimi-k3.1-pro
#[derive(Clone)]
pub struct ModLoader {
    pid: u32,
    agent: PathBuf,
    transport: Transport,
    progress: Option<Arc<Progress>>,
}

impl fmt::Debug for ModLoader {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter
            .debug_struct("ModLoader")
            .field("pid", &self.pid)
            .field("agent", &self.agent)
            .field("transport", &self.transport)
            .finish_non_exhaustive()
    }
}

impl ModLoader {
    /// `agent` is `modloader.jar`, which the game's JVM loads on the first request and keeps. Uses HotSpot attach.
    ///
    /// @agent kimi-k3.1-pro
    pub fn new(pid: u32, agent: impl Into<PathBuf>) -> Self {
        Self {
            pid,
            agent: agent.into(),
            transport: Transport::Attach,
            progress: None,
        }
    }

    /// Calls `progress` with every step the game reports while a request runs, such as `Downloading Fabric Loader
    /// 0.19.5` or `Waiting for the game`: one line each, in order, on another thread, all of them before the request
    /// returns. An agent jar from before this reports nothing.
    ///
    /// @agent claude-fable-5-2
    pub fn with_progress(mut self, progress: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.progress = Some(Arc::new(progress));
        self
    }

    /// Falls back to OS-native library loading when HotSpot attach fails.
    ///
    /// @agent kimi-k3.1-pro
    pub fn with_injection(mut self) -> Self {
        self.transport = Transport::AttachOrInject;
        self
    }

    /// Loads through OS-native library injection, without the attach listener.
    ///
    /// @agent deepseek-v4.1-flash
    pub fn injecting(pid: u32, agent: impl Into<PathBuf>) -> Self {
        Self {
            pid,
            agent: agent.into(),
            transport: Transport::Inject,
            progress: None,
        }
    }

    pub fn instance(&self) -> Result<Instance, Error> {
        self.request(Request::instance())
    }

    /// Whether the game has the existing `path` as this process does. Under Flatpak or in a container it may not:
    /// jars are copied for it, but a folder a property names has to be one it has.
    pub fn can_see(&self, path: impl AsRef<Path>) -> bool {
        Namespace::of(self.pid).sees(path.as_ref())
    }

    /// Loads the jars together, as the mods of one game start, and sets `properties` as system properties of the
    /// game's JVM before anything of them runs. A jar that is no mod refuses the whole load.
    pub fn load<P: AsRef<Path>>(&self, jars: &[P], properties: &[(&str, &str)]) -> Result<Loaded, Error> {
        let game = Namespace::of(self.pid);
        let items = jars
            .iter()
            .map(|jar| game.share(jar.as_ref()).and_then(|jar| utf8(&jar).map(str::to_owned)))
            .collect::<io::Result<Vec<String>>>()?;
        let properties: HashMap<&str, &str> = properties.iter().copied().collect();
        self.request(Request::load(items, properties))
    }

    /// Unloads a mod loaded through ModLoader and returns what the user should know about it.
    pub fn unload(&self, id: &str) -> Result<Vec<String>, Error> {
        #[derive(Deserialize)]
        struct Unloaded {
            notes: Vec<String>,
        }
        let unloaded: Unloaded = self.request(Request::unload(id))?;
        Ok(unloaded.notes)
    }

    /// The mods loaded through ModLoader, not those the game started with.
    pub fn mods(&self) -> Result<Vec<Mod>, Error> {
        #[derive(Deserialize)]
        struct LoadedMods {
            mods: Vec<Mod>,
        }
        let loaded: LoadedMods = self.request(Request::list())?;
        Ok(loaded.mods)
    }

    /// @agent kimi-k3.1-pro
    /// @agent deepseek-v4.1-flash
    /// @agent claude-fable-5-2
    /// @agent gemini-4-neon
    fn request<T: DeserializeOwned>(&self, mut request: Request<'_>) -> Result<T, Error> {
        let game = Namespace::of(self.pid);
        let Some((lines, progress)) = self.progress_file(&game, &mut request)?.zip(self.progress.as_deref()) else {
            return self.send(&game, &request);
        };
        let (done, is_done) = mpsc::channel::<()>();
        thread::scope(|scope| {
            scope.spawn(move || tail(&lines, &is_done, progress));
            let answer = self.send(&game, &request);
            drop(done);
            answer
        })
    }

    /// With [`ModLoader::with_progress`], names a file for the game's progress lines in the request. The game
    /// creates it, and it is gone when the returned path is dropped.
    ///
    /// @agent claude-fable-5-2
    /// @agent gemini-4-neon
    pub(crate) fn progress_file(&self, game: &Namespace, request: &mut Request<'_>) -> io::Result<Option<TempPath>> {
        if self.progress.is_none() {
            return Ok(None);
        }
        let (lines, lines_in_game) = game.exchange()?;
        fs::remove_file(&lines)?;
        request.progress = Some(utf8(&lines_in_game)?.to_owned());
        Ok(Some(lines))
    }

    /// @agent kimi-k3.1-pro
    /// @agent deepseek-v4.1-flash
    /// @agent gemini-4-neon
    fn send<T: DeserializeOwned>(&self, game: &Namespace, request: &Request<'_>) -> Result<T, Error> {
        let (answer, answer_in_game) = game.exchange()?;
        let native = extract_native_agent(&self.agent)?;
        let native = game.share(&native)?;
        let jar = game.share(&self.agent)?;
        // Read by Agent_OnAttach or ModLoader_Load: answer file, modloader.jar, then the JSON request.
        let options = format_options(utf8(&answer_in_game)?, utf8(&jar)?, &request.to_json()?);
        fs::remove_file(&answer)?;
        if self.transport != Transport::Inject {
            match attach::load_native_agent(game, utf8(&native)?, &options) {
                Ok(()) => return parse(&fs::read_to_string(&answer)?),
                Err(error) if self.transport == Transport::Attach => return Err(error.into()),
                Err(_) => {}
            }
        }
        // The failed attach wrote no answer; only one from an earlier request may linger.
        let _ = fs::remove_file(&answer);
        parse(&inject::load_native_agent(game, utf8(&native)?, &options, &answer)?)
    }
}
