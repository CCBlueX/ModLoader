use std::fs;

use crate::tests::TestDir;
use crate::{parse_options, write_answer};

/// @agent gemini-4-neon
#[test]
fn parses_three_line_options_envelope() {
    assert_eq!(
        Some(("/tmp/ans", "/opt/modloader.jar", r#"{"command":"instance"}"#)),
        parse_options("/tmp/ans\n/opt/modloader.jar\n{\"command\":\"instance\"}")
    );
    assert_eq!(
        Some(("/tmp/ans", "/opt/modloader.jar", "{\"a\":1}\nextra")),
        parse_options("/tmp/ans\n/opt/modloader.jar\n{\"a\":1}\nextra")
    );
    assert_eq!(None, parse_options("/tmp/ans\n/opt/modloader.jar"));
    assert_eq!(None, parse_options(""));
}

/// @agent gemini-4-neon
#[test]
fn writes_answer_atomically_without_leaving_temp_files() {
    let dir = TestDir::new("answer");
    let answer = dir.path().join("answer.json");
    write_answer(&answer, r#"{"mods":[]}"#).unwrap();
    assert_eq!(r#"{"mods":[]}"#, fs::read_to_string(&answer).unwrap());

    write_answer(&answer, r#"{"error":"refused"}"#).unwrap();
    assert_eq!(r#"{"error":"refused"}"#, fs::read_to_string(&answer).unwrap());

    let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(vec![answer.file_name().unwrap().to_os_string()], entries);
}
