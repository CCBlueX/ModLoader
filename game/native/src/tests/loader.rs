use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::loader::{entry_bytes, first_jar, sorted_jars, unpack_lib_into};
use crate::tests::TestDir;

/// @agent gemini-4-neon
fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    for (name, content) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
}

/// @agent gemini-4-neon
#[test]
fn unpacks_lib_skips_native_and_tracks_parents_first() {
    let dir = TestDir::new("unpack");
    let jar = dir.path().join("modloader.jar");
    write_zip(
        &jar,
        &[
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n"),
            ("lib/native/linux-x86_64/libmodloader_agent.so", b"elf"),
            ("lib/runtime/b.jar", b"jar-b"),
            ("lib/runtime/a.jar", b"jar-a"),
            ("lib/boot/bridge.jar", b"bridge"),
        ],
    );

    let dest = dir.path().join("unpacked");
    let mut tracked = Vec::new();
    unpack_lib_into(&jar, &dest, &mut |path| tracked.push(path.to_path_buf())).unwrap();

    assert!(!dest.join("native").exists());
    assert_eq!(b"bridge".as_slice(), fs::read(dest.join("boot/bridge.jar")).unwrap().as_slice());
    assert_eq!(
        vec![dest.join("runtime/a.jar"), dest.join("runtime/b.jar")],
        sorted_jars(&dest.join("runtime")).unwrap()
    );
    assert_eq!(dest.join("boot/bridge.jar"), first_jar(&dest.join("boot")).unwrap());
    assert_eq!(b"bridge".as_slice(), entry_bytes(&jar, "lib/boot/bridge.jar").unwrap().as_slice());
    assert!(entry_bytes(&jar, "lib/missing.jar").is_err());

    // Parents must appear before their children so Java's LIFO deleteOnExit removes children first.
    let root_pos = tracked.iter().position(|p| p == &dest).unwrap();
    let boot_pos = tracked.iter().position(|p| p == &dest.join("boot")).unwrap();
    let bridge_pos = tracked.iter().position(|p| p == &dest.join("boot/bridge.jar")).unwrap();
    assert!(root_pos < boot_pos && boot_pos < bridge_pos);
}

/// @agent gemini-4-neon
#[test]
fn rejects_path_traversal_entries() {
    let dir = TestDir::new("traversal");
    let jar = dir.path().join("evil.jar");
    write_zip(&jar, &[("lib/../escape.jar", b"nope")]);
    let dest = dir.path().join("unpacked");
    let err = unpack_lib_into(&jar, &dest, &mut |_| {}).unwrap_err().to_string();
    assert!(err.contains("unsafe archive path"), "{err}");
}
