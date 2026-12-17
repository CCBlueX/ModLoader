use std::collections::HashMap;
use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, OS};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::{Arc, Mutex, mpsc};
use std::{process, thread};

use serde_json::{Value, from_str, json};
use tempfile::NamedTempFile;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::ModLoader;
use crate::agent::{extract_native_agent, tail};
use crate::namespace::Namespace;
use crate::protocol::Request;

/// @agent claude-fable-5-2
#[test]
fn tails_complete_lines_until_done() {
    let file = NamedTempFile::new().unwrap().into_temp_path();
    let mut game = OpenOptions::new().append(true).open(&file).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (done, is_done) = mpsc::channel::<()>();
    let (step, stepped) = mpsc::channel::<()>();
    let (path, lines) = (file.to_path_buf(), seen.clone());
    let reader = thread::spawn(move || {
        tail(&path, &is_done, &move |line| {
            lines.lock().unwrap().push(line.to_string());
            let _ = step.send(());
        })
    });

    game.write_all("Reading 2 jars\nDownloading Fabric Lo".as_bytes())
        .unwrap();
    stepped.recv().unwrap();
    assert_eq!(vec!["Reading 2 jars"], *seen.lock().unwrap());
    game.write_all("ader 0.19.5\r\nStarting möd\nhalf".as_bytes()).unwrap();
    drop(done);
    reader.join().unwrap();
    assert_eq!(
        vec!["Reading 2 jars", "Downloading Fabric Loader 0.19.5", "Starting möd"],
        *seen.lock().unwrap()
    );
}

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
#[test]
fn names_a_progress_file_only_when_asked() {
    let game = Namespace::of(process::id());
    let mut request = Request::load(Vec::new(), HashMap::new());
    let silent = ModLoader::new(process::id(), "modloader.jar");
    assert!(silent.progress_file(&game, &mut request).unwrap().is_none());
    let encoded: Value = from_str(&request.to_json().unwrap()).unwrap();
    assert!(encoded.get("progress").is_none());

    let lines = silent
        .with_progress(|_| {})
        .progress_file(&game, &mut request)
        .unwrap()
        .unwrap();
    let encoded: Value = from_str(&request.to_json().unwrap()).unwrap();
    assert_eq!(json!(lines.to_str().unwrap()), encoded["progress"]);
    assert!(!lines.exists());
}

/// @agent claude-fable-5-2
#[test]
fn extracts_and_reuses_native_agent_by_crc() {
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
