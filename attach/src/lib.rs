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
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod attach;
mod inject;
mod namespace;

use std::collections::HashMap;
use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
use std::fs::{self, File};
use std::io::{self, ErrorKind, copy};
use std::path::{Path, PathBuf};
use std::{env, fmt};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, json};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tempfile::NamedTempFile;
use thiserror::Error;
use zip::ZipArchive;

use crate::namespace::Namespace;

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
#[derive(Debug, Clone)]
pub struct ModLoader {
    pid: u32,
    agent: PathBuf,
    transport: Transport,
}

/// The instance a [`ModLoader`] talks to.
///
/// @agent claude-fable-5-2
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    /// Minecraft's own version, such as `26.3`.
    pub version: String,
    /// The game directory; of a dedicated server, its working directory.
    pub directory: PathBuf,
    /// `Fabric`, `Quilt`, `NeoForge` or `Forge`, also when ModLoader brought it in. Empty in a game without any.
    pub frameworks: Vec<String>,
    pub is_client: bool,
}

/// What [`ModLoader::load`] did with the jars it was given.
///
/// @agent claude-fable-5-2
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Loaded {
    /// The jars that were loaded. Mods bundled in them and mods a framework brought in are not listed.
    pub mods: Vec<Mod>,
    /// The jars that were not needed: the game, an earlier load or an earlier jar of this load had the mod.
    pub present: Vec<Mod>,
    /// What the user should know: jars and mixins left out, a framework brought in.
    pub notes: Vec<String>,
}

/// A mod and the jar it came from.
///
/// @agent claude-fable-5-2
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mod {
    pub id: String,
    /// `Fabric`, `Quilt`, `NeoForge` or `Forge`.
    pub framework: String,
    pub path: PathBuf,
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
        }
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
        }
    }

    pub fn instance(&self) -> Result<Instance, Error> {
        self.request(json!({ "command": "instance" }))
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
        self.request(json!({ "command": "load", "items": items, "properties": properties }))
    }

    /// Unloads a mod loaded through ModLoader and returns what the user should know about it.
    pub fn unload(&self, id: &str) -> Result<Vec<String>, Error> {
        #[derive(Deserialize)]
        struct Unloaded {
            notes: Vec<String>,
        }
        let unloaded: Unloaded = self.request(json!({ "command": "unload", "item": id }))?;
        Ok(unloaded.notes)
    }

    /// The mods loaded through ModLoader, not those the game started with.
    pub fn mods(&self) -> Result<Vec<Mod>, Error> {
        #[derive(Deserialize)]
        struct LoadedMods {
            mods: Vec<Mod>,
        }
        let loaded: LoadedMods = self.request(json!({ "command": "list" }))?;
        Ok(loaded.mods)
    }

    /// @agent kimi-k3.1-pro
    /// @agent deepseek-v4.1-flash
    fn request<T: DeserializeOwned>(&self, request: Value) -> Result<T, Error> {
        let game = Namespace::of(self.pid);
        let (answer, answer_in_game) = game.exchange()?;
        let native = extract_native_agent(&self.agent)?;
        let native = game.share(&native)?;
        let jar = game.share(&self.agent)?;
        // Read by Agent_OnAttach or ModLoader_Load: answer file, modloader.jar, then the JSON request.
        let options = format!("{}\n{}\n{request}", utf8(&answer_in_game)?, utf8(&jar)?);
        fs::remove_file(&answer)?;
        if self.transport != Transport::Inject {
            match attach::load_native_agent(&game, utf8(&native)?, &options) {
                Ok(()) => return parse(&fs::read_to_string(&answer)?),
                Err(error) if self.transport == Transport::Attach => return Err(error.into()),
                Err(_) => {}
            }
        }
        // The failed attach wrote no answer; only one from an earlier request may linger.
        let _ = fs::remove_file(&answer);
        parse(&inject::load_native_agent(&game, utf8(&native)?, &options, &answer)?)
    }
}

/// Extracts the host platform's native JVMTI agent from `modloader.jar` to a CRC-named temp file so the JVM
/// reuses one loaded copy across requests and an already-mapped file is never overwritten in place.
///
/// @agent gemini-4-neon
fn extract_native_agent(jar: &Path) -> io::Result<PathBuf> {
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
    {
        use std::fs::Permissions;
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(staged.path(), Permissions::from_mode(0o700))?;
    }
    match staged.persist_noclobber(&target) {
        Ok(_) => Ok(target),
        Err(err) if err.error.kind() == ErrorKind::AlreadyExists => Ok(target),
        Err(err) => Err(err.error),
    }
}

/// The loader answers JSON, with `error` when it refuses. An agent that could not start it answers plain text.
///
/// @agent claude-fable-5-2
fn parse<T: DeserializeOwned>(answer: &str) -> Result<T, Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Answer<T> {
        Refusal { error: String },
        Done(T),
    }
    match from_str(answer) {
        Ok(Answer::Done(done)) => Ok(done),
        Ok(Answer::Refusal { error }) => Err(Error::Refused(error)),
        Err(_) => Err(Error::Refused(answer.to_string())),
    }
}

/// @agent claude-fable-5-2
fn utf8(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other(format!("{} is not UTF-8, which the JVM takes paths in", path.display())))
}

/// A running Java process this user can see.
///
/// @agent claude-fable-5-2
#[derive(Debug, Clone)]
pub struct Jvm {
    pub pid: u32,
    pub command: Vec<String>,
}

impl Jvm {
    pub fn all() -> Vec<Jvm> {
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
        );
        system
            .processes()
            .values()
            // Linux lists every thread as a process of its own.
            .filter(|process| process.thread_kind().is_none())
            .filter(|process| {
                process
                    .name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with("java")
            })
            .map(|process| Jvm {
                pid: process.pid().as_u32(),
                command: process
                    .cmd()
                    .iter()
                    .map(|argument| argument.to_string_lossy().into_owned())
                    .collect(),
            })
            .collect()
    }

    /// Whether the command line names Minecraft or a mod framework, as the main classes and jars of vanilla, Fabric,
    /// Quilt, NeoForge and Forge launches do.
    pub fn is_minecraft(&self) -> bool {
        let command = self.command.join(" ").to_ascii_lowercase();
        ["minecraft", "fabric", "quilt", "forge"]
            .iter()
            .any(|name| command.contains(name))
    }

    /// Whether native loading applies to this JVM; its attach listener settings do not matter.
    ///
    /// @agent kimi-k3.1-pro
    pub fn is_attachable(&self) -> bool {
        true
    }

    /// The value after `name` on the command line, such as `--gameDir` or `--version`.
    pub fn argument(&self, name: &str) -> Option<&str> {
        let at = self.command.iter().position(|argument| argument == name)?;
        self.command.get(at + 1).map(String::as_str)
    }
}

/// The process id and the command line without its class paths, which run over many lines.
impl fmt::Display for Jvm {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{} ", self.pid)?;
        for argument in self.command.iter().filter(|argument| argument.len() <= 100) {
            write!(formatter, " {argument}")?;
        }
        Ok(())
    }
}

/// @agent claude-fable-5-2
#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Error, Instance, Jvm, Loaded, parse};

    fn jvm(command: &[&str]) -> Jvm {
        Jvm {
            pid: 1,
            command: command.iter().map(|argument| argument.to_string()).collect(),
        }
    }

    #[test]
    fn tells_refusals_from_answers() {
        let loaded: Loaded = parse(
            r#"{"mods":[{"id":"a","framework":"Fabric","path":"/mods/a.jar"}],"present":[],"notes":["left out: b"]}"#,
        )
        .unwrap();
        assert_eq!("a", loaded.mods[0].id);
        assert_eq!(Path::new("/mods/a.jar"), loaded.mods[0].path);
        assert!(loaded.present.is_empty());
        assert_eq!(vec!["left out: b"], loaded.notes);

        let refused = |answer| match parse::<Loaded>(answer) {
            Err(Error::Refused(message)) => message,
            other => panic!("{other:?}"),
        };
        assert_eq!("not a mod", refused(r#"{"error":"not a mod"}"#));
        assert_eq!(
            "java.io.IOException: disk full",
            refused("java.io.IOException: disk full")
        );
    }

    #[test]
    fn reads_the_instance() {
        let instance: Instance =
            parse(r#"{"version":"26.3","directory":"/home/me/.minecraft","frameworks":["Fabric"],"isClient":true}"#)
                .unwrap();
        assert_eq!("26.3", instance.version);
        assert_eq!(Path::new("/home/me/.minecraft"), instance.directory);
        assert_eq!(vec!["Fabric"], instance.frameworks);
        assert!(instance.is_client);
    }

    #[test]
    fn finds_the_value_after_an_argument() {
        let game = jvm(&[
            "java",
            "net.minecraft.client.main.Main",
            "--gameDir",
            "/home/me/.minecraft",
            "--demo",
        ]);
        assert_eq!(Some("/home/me/.minecraft"), game.argument("--gameDir"));
        assert_eq!(None, game.argument("--demo"));
        assert_eq!(None, game.argument("--version"));
    }

    #[test]
    fn ignores_attach_listener_settings() {
        assert!(jvm(&["java", "net.minecraft.client.main.Main"]).is_attachable());
        assert!(jvm(&["java", "-XX:+DisableAttachMechanism", "net.minecraft.client.main.Main"]).is_attachable());
    }

    #[test]
    fn tells_games_from_other_java() {
        assert!(
            jvm(&[
                "java",
                "-cp",
                "/libs/fabric-loader.jar",
                "net.fabricmc.loader.impl.launch.knot.KnotClient"
            ])
            .is_minecraft()
        );
        assert!(jvm(&["javaw.exe", "net.neoforged.fml.startup.Client"]).is_minecraft());
        assert!(jvm(&["java", "-jar", "server.jar", "--gameDir", "C:\\Users\\me\\.minecraft"]).is_minecraft());
        assert!(!jvm(&["java", "-jar", "gradle-wrapper.jar", "build"]).is_minecraft());
    }

    #[test]
    fn leaves_class_paths_out_of_the_summary() {
        let class_path = "/libs/a.jar:".repeat(20);
        assert_eq!(
            "1  java -cp Main",
            jvm(&["java", "-cp", &class_path, "Main"]).to_string()
        );
    }

    #[test]
    fn extracts_and_reuses_native_agent_by_crc() {
        use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
        use std::fs::{self, File};
        use std::io::Write;

        use tempfile::NamedTempFile;
        use zip::ZipWriter;
        use zip::write::SimpleFileOptions;

        use super::extract_native_agent;

        let jar = NamedTempFile::new().unwrap();
        let payload = b"fake-native-agent-binary-for-unit-test";
        {
            let mut zip = ZipWriter::new(File::create(jar.path()).unwrap());
            let entry = format!("lib/native/{OS}-{ARCH}/{DLL_PREFIX}modloader_agent{DLL_SUFFIX}");
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(payload).unwrap();
            zip.finish().unwrap();
        }

        let first = extract_native_agent(jar.path()).unwrap();
        let second = extract_native_agent(jar.path()).unwrap();
        assert_eq!(first, second);
        assert_eq!(payload.as_slice(), fs::read(&first).unwrap().as_slice());
        let _ = fs::remove_file(&first);

        let empty_jar = NamedTempFile::new().unwrap();
        {
            let zip = ZipWriter::new(File::create(empty_jar.path()).unwrap());
            zip.finish().unwrap();
        }
        assert!(extract_native_agent(empty_jar.path()).is_err());
    }
}
