use crate::Jvm;

/// @agent claude-fable-5-2
fn jvm(command: &[&str]) -> Jvm {
    Jvm {
        pid: 1,
        command: command.iter().map(|argument| argument.to_string()).collect(),
    }
}

/// @agent claude-fable-5-2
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

/// @agent claude-fable-5-2
#[test]
fn ignores_attach_listener_settings() {
    assert!(jvm(&["java", "net.minecraft.client.main.Main"]).is_attachable());
    assert!(jvm(&["java", "-XX:+DisableAttachMechanism", "net.minecraft.client.main.Main"]).is_attachable());
}

/// @agent claude-fable-5-2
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

/// @agent claude-fable-5-2
#[test]
fn leaves_class_paths_out_of_the_summary() {
    let class_path = "/libs/a.jar:".repeat(20);
    assert_eq!(
        "1  java -cp Main",
        jvm(&["java", "-cp", &class_path, "Main"]).to_string()
    );
}
