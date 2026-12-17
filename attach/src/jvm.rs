//! Discovery and command-line inspection of running Java processes.

use std::fmt;

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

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
