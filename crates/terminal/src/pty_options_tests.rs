use super::Terminal;

#[test]
fn unsupported_term_is_rejected_before_launch() {
    for term in [
        "",
        "XTERM",
        "xterm ",
        "vt100\n",
        "xterm\0",
        "screen",
        "xterm;echo hi",
    ] {
        let error = Terminal::spawn_with_term(
            "not-a-program",
            &[],
            &std::env::temp_dir(),
            (80, 12),
            term,
            false,
        )
        .err();
        assert_eq!(error.as_deref(), Some("不支持的 TERM 类型"));
    }
}

#[test]
fn child_receives_only_its_own_term_and_start_directory() {
    use std::time::{Duration, Instant};
    let parent_cwd = std::env::current_dir().unwrap();
    let parent_term = std::env::var_os("TERM");
    #[cfg(windows)]
    let (program, args) = (
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe"),
        ["/d", "/q", "/k"].map(String::from),
    );
    #[cfg(not(windows))]
    let (program, args) = (
        std::path::PathBuf::from("/bin/sh"),
        ["-c", r#"printf 'FTTERM=%s#\n' "$TERM"; pwd -P"#].map(String::from),
    );
    for term in Terminal::TERM_NAMES {
        let dir = tempfile::Builder::new()
            .prefix("ft pty ")
            .tempdir()
            .unwrap();
        let leaf = dir.path().file_name().unwrap().to_str().unwrap();
        let child = Terminal::spawn_with_term(
            program.to_str().unwrap(),
            &args,
            dir.path(),
            (256, 16),
            term,
            term == "xterm",
        )
        .unwrap();
        // A PTY command builder quotes multi-word argv for CreateProcessW.
        // cmd /c reparses those quotes as shell syntax. Send fixed commands
        // to interactive cmd instead, exactly as a terminal would.
        #[cfg(windows)]
        let child = {
            let mut child = child;
            assert!(child.send(b"echo FTTERM=%TERM%#\rcd\rexit\r"));
            child
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !child.exited() {
            assert!(Instant::now() < deadline, "test PTY did not exit");
            std::thread::sleep(Duration::from_millis(5));
        }
        let frame = child.snapshot();
        let text: String = frame
            .lines
            .iter()
            .flatten()
            .map(|run| run.text.as_str())
            .collect();
        assert!(text.contains(&format!("FTTERM={term}#")), "{text}");
        assert!(text.contains(leaf), "{text}");
    }
    assert_eq!(std::env::current_dir().unwrap(), parent_cwd);
    assert_eq!(std::env::var_os("TERM"), parent_term);
}
