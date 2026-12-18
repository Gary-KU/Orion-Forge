use forge_remote_agent::{Report, search};
use std::{fs, path::Path, process::Command, time::Instant};

fn command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_forge-remote-agent"));
    command.current_dir(root).arg("--stdio");
    command
}

fn run(root: &Path, query: &str) -> Report {
    search(command(root), "./project", query, || false).expect("valid search")
}

#[test]
fn real_process_unicode_gitignore_links_and_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join(".gitignore"), "ignore.txt\n").unwrap();
    let query = "远程 🌱 $(not-a-command)";
    for f in [".env", "ignore.txt", "key.pem"] {
        fs::write(project.join(f), query).unwrap();
    }
    fs::write(project.join("binary"), format!("{query}\0")).unwrap();
    fs::write(
        project.join("private"),
        format!("{query}{}PRIVATE KEY-----", " ".repeat(9000)),
    )
    .unwrap();
    fs::write(
        project.join("src/main.rs"),
        format!("fn main() {{}}\n\t// {query}"),
    )
    .unwrap();
    fs::write(tmp.path().join("outside.txt"), query).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path().join("outside.txt"), project.join("secret")).unwrap();
    let start = Instant::now();
    let report = run(tmp.path(), query);
    assert_eq!(report.hits.len(), 1);
    let hit = &report.hits[0];
    assert_eq!(hit.path, "src/main.rs");
    assert_eq!(hit.line, 2);
    assert!(hit.preview.contains(query));
    assert!(!hit.preview.contains('\t'));
    println!(
        "agent RPC v1 child: unicode=true ignored=true hidden=true binary=true private=true hits=1 line=2 elapsed_us={}",
        start.elapsed().as_micros()
    );
    fs::write(project.join("many.txt"), "hit\n".repeat(110)).unwrap();
    let report = run(tmp.path(), "hit");
    assert_eq!(report.hits.len(), 100);
    assert!(report.partial);
    assert!(run(tmp.path(), "no occurrence").hits.is_empty());
}

#[test]
fn cancels_and_refuses_unapproved_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("project");
    fs::create_dir(&target).unwrap();
    assert!(search(command(tmp.path()), "./project", "x", || true).is_err());
    assert!(search(command(tmp.path()), "./other", "x", || false).is_err());
    assert!(search(command(tmp.path()), "./project/..", "x", || false).is_err());
    let cancelled = forge_remote_agent::respond(
        tmp.path(),
        br#"{"version":1,"root":"./project","query":"x"}"#,
        || true,
    );
    assert!(
        std::str::from_utf8(&cancelled)
            .unwrap()
            .contains("Cancelled")
    );
}

/// Supply a private, known-host-pinned OpenSSH config with the test-only
/// alias forge-08-test and an isolated directory. Never use real projects.
#[test]
#[ignore = "requires FORGETERM_TEST_AGENT_SSH_CONFIG and an explicit isolated sshd fixture"]
fn remote_exec_over_openssh() {
    let config = std::path::PathBuf::from(
        std::env::var_os("FORGETERM_TEST_AGENT_SSH_CONFIG").expect("fixture SSH config"),
    );
    assert!(config.is_absolute() && config.is_file());
    let spec = forge_remote::search_agent("forge-08-test").unwrap();
    let mut ssh = Command::new(spec.program);
    ssh.arg("-F").arg(config).args(spec.args);
    let start = Instant::now();
    let report = search(ssh, "./project", "目标 🌱", || false).unwrap();
    assert_eq!(report.hits.len(), 1);
    let hit = &report.hits[0];
    assert_eq!((hit.path.as_str(), hit.line), ("check.txt", 2));
    println!(
        "agent RPC v1 over OpenSSH: fixed_exec=true hits=1 line=2 utf8=true elapsed_ms={}",
        start.elapsed().as_millis()
    );
}
