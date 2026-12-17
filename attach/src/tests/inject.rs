use std::path::PathBuf;
use std::process;

use crate::elf::parse_mapping;
use crate::inject::os::find_function;
use crate::namespace::Namespace;

/// @agent kimi-k3.1-pro
#[test]
fn reads_a_library_mapping() {
    let line = "7f0000005000-7f0000006000 r--p 00000000 08:01 3 /opt/my jdk/lib/libc.so.6";
    assert_eq!(
        Some((0x7f0000005000, 0, PathBuf::from("/opt/my jdk/lib/libc.so.6"))),
        parse_mapping(line)
    );
}

/// @agent kimi-k3.1-pro
#[test]
fn finds_the_c_library_in_this_process() {
    assert!(find_function(&Namespace::of(process::id()), "dlopen").unwrap() != 0);
}
