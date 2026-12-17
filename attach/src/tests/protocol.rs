use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, from_str, json, to_string};

use crate::Error;
use crate::protocol::{Instance, Loaded, Mod, Request, format_options, parse};

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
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

/// @agent claude-fable-5-2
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

/// @agent gemini-4-neon
#[test]
fn pins_wire_request_payloads_and_native_envelope() {
    assert_eq!(
        json!({ "command": "instance" }),
        from_str::<Value>(&Request::instance().to_json().unwrap()).unwrap()
    );
    assert_eq!(
        json!({ "command": "list" }),
        from_str::<Value>(&Request::list().to_json().unwrap()).unwrap()
    );
    assert_eq!(
        json!({ "command": "unload", "item": "example" }),
        from_str::<Value>(&Request::unload("example").to_json().unwrap()).unwrap()
    );

    let mut props = HashMap::new();
    props.insert("modloader.directory", "/data/modloader");
    let load = Request::load(vec!["/mods/a.jar".to_string(), "/mods/b.jar".to_string()], props);
    let expected_load = json!({
        "command": "load",
        "items": ["/mods/a.jar", "/mods/b.jar"],
        "properties": { "modloader.directory": "/data/modloader" }
    });
    let raw_load = load.to_json().unwrap();
    assert_eq!(expected_load, from_str::<Value>(&raw_load).unwrap());

    let envelope = format_options("/tmp/answer.txt", "/opt/modloader.jar", &raw_load);
    let mut lines = envelope.splitn(3, '\n');
    assert_eq!(Some("/tmp/answer.txt"), lines.next());
    assert_eq!(Some("/opt/modloader.jar"), lines.next());
    assert_eq!(expected_load, from_str::<Value>(lines.next().unwrap()).unwrap());

    let round_trip_instance = Instance {
        version: "26.3".to_string(),
        directory: Path::new("/games/mc").to_path_buf(),
        frameworks: vec!["Fabric".to_string()],
        is_client: true,
    };
    assert_eq!(
        json!({
            "version": "26.3",
            "directory": "/games/mc",
            "frameworks": ["Fabric"],
            "isClient": true
        }),
        from_str::<Value>(&to_string(&round_trip_instance).unwrap()).unwrap()
    );

    let round_trip_loaded = Loaded {
        mods: vec![Mod {
            id: "example".to_string(),
            framework: "Fabric".to_string(),
            path: Path::new("/mods/example.jar").to_path_buf(),
        }],
        present: vec![],
        notes: vec!["brought in Fabric".to_string()],
    };
    assert_eq!(
        json!({
            "mods": [{ "id": "example", "framework": "Fabric", "path": "/mods/example.jar" }],
            "present": [],
            "notes": ["brought in Fabric"]
        }),
        from_str::<Value>(&to_string(&round_trip_loaded).unwrap()).unwrap()
    );
}
