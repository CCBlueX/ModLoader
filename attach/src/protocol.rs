//! Wire request payloads, response records, and native agent envelope formatting shared with the Java loader.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, json};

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

/// @agent gemini-4-neon
pub(crate) fn instance_request() -> Value {
    json!({ "command": "instance" })
}

/// @agent gemini-4-neon
pub(crate) fn load_request(items: Vec<String>, properties: HashMap<&str, &str>) -> Value {
    json!({ "command": "load", "items": items, "properties": properties })
}

/// @agent gemini-4-neon
pub(crate) fn unload_request(id: &str) -> Value {
    json!({ "command": "unload", "item": id })
}

/// @agent gemini-4-neon
pub(crate) fn list_request() -> Value {
    json!({ "command": "list" })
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
