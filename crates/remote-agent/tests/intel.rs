use forge_remote_agent::intel::{Feature, Reply, query};
use std::{path::Path, process::Command, time::Instant};

fn command(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_forge-remote-agent"));
    cmd.current_dir(root).arg("--intel-stdio");
    cmd
}

#[test]
fn explicit_service_only_even_when_desktop_auto_discovery_is_available() {
    let dir = tempfile::tempdir().unwrap();
    for setting in [None, Some("relative.js"), Some("../other.js")] {
        let mut child = command(dir.path());
        if let Some(path) = setting {
            child.env("FORGETERM_CSS_SERVER", path);
        } else {
            child.env_remove("FORGETERM_CSS_SERVER");
        }
        let error = query(
            child,
            "./src/test.css",
            "a { col",
            0,
            7,
            Feature::Completion,
            || false,
        )
        .unwrap_err();
        assert!(error.contains("FORGETERM_CSS_SERVER"), "{error}");
    }
    assert!(dir.path().read_dir().unwrap().next().is_none());
}

#[test]
fn cancellation_prevents_starting_a_process() {
    let child = Command::new("invalid executable that must never run");
    let error = query(child, "./a.css", "a{}", 0, 0, Feature::Completion, || true).unwrap_err();
    assert!(error.contains("取消"));
}

#[test]
#[ignore = "requires trusted FORGETERM_CSS_SERVER and Node.js on the agent"]
fn agent_to_real_css_server_definition_and_completion() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    // No backing project exists. Only the submitted unsaved snapshot can
    // contain the declaration. The emoji occupies one scalar and two UTF-16 units.
    let source = "/*🙂*/ :root { --accent: red; }\r\n/*🙂*/ .card { color: var(--accent); }";
    let target = query(
        command(dir.path()),
        "./src/test.css",
        source,
        1,
        28,
        Feature::Definition,
        || false,
    )
    .unwrap();
    assert_eq!(target, Reply::Definition(0, 15));
    let definition_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let names = query(
        command(dir.path()),
        "./src/test.css",
        "/*🙂*/ .a { col",
        0,
        14,
        Feature::Completion,
        || false,
    )
    .unwrap();
    assert!(
        matches!(names, Reply::Completions(ref items) if items.iter().any(|name| name == "color"))
    );
    assert!(dir.path().read_dir().unwrap().next().is_none());
    println!(
        "agent CSS LSP child: definition={target:?} completion=color no_files=true definition_ms={definition_ms} completion_ms={}",
        start.elapsed().as_millis()
    );
}
