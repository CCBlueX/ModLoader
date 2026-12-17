//! Wire request payloads, response records, and native agent envelope formatting shared with the Java loader.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{from_str, to_string};

use crate::Error;

/// The instance a [`ModLoader`](crate::ModLoader) talks to.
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

/// What [`ModLoader::load`](crate::ModLoader::load) did with the jars it was given.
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

/// JSON request matching Java's `ModLoader.Request` record.
///
/// @agent gemini-4-neon
#[derive(Serialize)]
pub(crate) struct Request<'a> {
    #[serde(flatten)]
    command: Command<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) progress: Option<String>,
}

/// @agent gemini-4-neon
#[derive(Serialize)]
#[serde(tag = "command", rename_all = "lowercase")]
enum Command<'a> {
    Instance,
    Load {
        items: Vec<String>,
        properties: HashMap<&'a str, &'a str>,
    },
    Unload {
        item: &'a str,
    },
    List,
}

impl<'a> Request<'a> {
    pub(crate) fn instance() -> Self {
        Self::new(Command::Instance)
    }

    pub(crate) fn load(items: Vec<String>, properties: HashMap<&'a str, &'a str>) -> Self {
        Self::new(Command::Load { items, properties })
    }

    pub(crate) fn unload(item: &'a str) -> Self {
        Self::new(Command::Unload { item })
    }

    pub(crate) fn list() -> Self {
        Self::new(Command::List)
    }

    fn new(command: Command<'a>) -> Self {
        Self {
            command,
            progress: None,
        }
    }

    pub(crate) fn to_json(&self) -> io::Result<String> {
        to_string(self).map_err(io::Error::other)
    }
}

/// Formats the three-line native agent request envelope: answer file, modloader.jar, then the JSON request.
///
/// @agent gemini-4-neon
pub(crate) fn format_options(answer: &str, jar: &str, request_json: &str) -> String {
    format!("{answer}\n{jar}\n{request_json}")
}

/// The loader answers JSON, with `error` when it refuses. An agent that could not start it answers plain text.
///
/// @agent claude-fable-5-2
pub(crate) fn parse<T: DeserializeOwned>(answer: &str) -> Result<T, Error> {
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
