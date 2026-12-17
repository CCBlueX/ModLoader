#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

use rstest::rstest;
#[cfg(target_os = "linux")]
use tempfile::Builder;

#[cfg(target_os = "linux")]
use crate::attach::os::{connect, parse_libjvm_map};
use crate::attach::{request, result};
#[cfg(target_os = "linux")]
use crate::namespace::Namespace;

/// @agent claude-fable-5-2
#[test]
fn sizes_the_request() {
    assert_eq!(
        b"2\x0018\0load\0instrument\0a\0".as_slice(),
        request("load", &["instrument", "a"])
    );
}

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
#[rstest]
#[case("0\nreturn code: 0\n", None)]
#[case("0\nreturn code: 102\n", Some("failed to start"))]
#[case("101\nunknown version", Some("older than 24"))]
#[case("", Some("without an answer"))]
fn reads_the_agent_return_code(#[case] reply: &str, #[case] expected_error: Option<&str>) {
    match expected_error {
        None => assert!(result(reply).is_ok()),
        Some(needle) => assert!(result(reply).unwrap_err().to_string().contains(needle)),
    }
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
#[test]
fn finds_libjvm_mapping_at_offset_zero() {
    let maps = "\
7f0000001000-7f0000002000 r--p 00000000 08:01 1 /opt/notlibjvm.so
7f0000003000-7f0000004000 r-xp 00001000 08:01 2 /opt/jdk/lib/server/libjvm.so
7f0000005000-7f0000006000 r--p 00000000 08:01 3 /opt/my jdk/lib/server/libjvm.so
";
    assert_eq!(
        Some((0x7f0000005000, PathBuf::from("/opt/my jdk/lib/server/libjvm.so"))),
        parse_libjvm_map(maps)
    );
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
#[cfg(target_os = "linux")]
#[test]
fn attaches_with_disable_attach_mechanism() {
    let source = Builder::new().suffix(".java").tempfile().unwrap();
    fs::write(
        source.path(),
        "class Hold { public static void main(String[] a) throws Exception { System.out.println(\"ready\"); System.out.flush(); Thread.sleep(30000); } }\n",
    )
    .unwrap();
    let mut child = Command::new("java")
        .args(["-Xmx64m", "-XX:+DisableAttachMechanism"])
        .arg(source.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!("ready\n", line);
    let result = connect(&Namespace::of(child.id()));
    let _ = child.kill();
    let _ = child.wait();
    assert!(result.is_ok(), "{result:?}");
}
