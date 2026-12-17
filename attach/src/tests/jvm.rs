use rstest::rstest;

use crate::Jvm;

/// @agent claude-fable-5-2
fn jvm(command: &[&str]) -> Jvm {
    Jvm {
        pid: 1,
        command: command.iter().map(|argument| argument.to_string()).collect(),
    }
}

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
#[rstest]
#[case("--gameDir", Some("/home/me/.minecraft"))]
#[case("--demo", None)]
#[case("--version", None)]
fn finds_the_value_after_an_argument(#[case] flag: &str, #[case] expected: Option<&str>) {
    let game = jvm(&[
        "java",
        "net.minecraft.client.main.Main",
        "--gameDir",
        "/home/me/.minecraft",
        "--demo",
    ]);
    assert_eq!(expected, game.argument(flag));
}

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
#[rstest]
#[case(&["java", "net.minecraft.client.main.Main"])]
#[case(&["java", "-XX:+DisableAttachMechanism", "net.minecraft.client.main.Main"])]
fn ignores_attach_listener_settings(#[case] command: &[&str]) {
    assert!(jvm(command).is_attachable());
}

/// @agent claude-fable-5-2
/// @agent gemini-4-neon
#[rstest]
#[case(&["java", "-cp", "/libs/fabric-loader.jar", "net.fabricmc.loader.impl.launch.knot.KnotClient"], true)]
#[case(&["javaw.exe", "net.neoforged.fml.startup.Client"], true)]
#[case(&["java", "-jar", "server.jar", "--gameDir", "C:\\Users\\me\\.minecraft"], true)]
#[case(&["java", "-jar", "gradle-wrapper.jar", "build"], false)]
fn tells_games_from_other_java(#[case] command: &[&str], #[case] expected: bool) {
    assert_eq!(expected, jvm(command).is_minecraft());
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
