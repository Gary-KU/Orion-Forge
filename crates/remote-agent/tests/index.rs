//! A private local login, never SSH. Run with e.g. TMPDIR on a Linux
//! filesystem supporting mode 0700. No project or tool settings are inherited.
#![cfg(target_os = "linux")]
use forge_tools::transport::ToolProcess;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

fn start(home: &Path, mode: &str) -> ToolProcess {
    // Running the cross-compiled tests in WSL leaves the Cargo path in
    // Windows form. Resolve only the adjacent, locally built test agent.
    let cargo = Path::new(env!("CARGO_BIN_EXE_forge-remote-agent"));
    let exe = if cargo.is_absolute() {
        cargo.to_owned()
    } else {
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("forge-remote-agent")
    };
    let mut command = Command::new(exe);
    command
        .arg(mode)
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/nonexistent")
        .env("TMPDIR", home);
    ToolProcess::spawn(&mut command).unwrap()
}
fn exchange(process: &ToolProcess, prefix: &[u8], value: Value) -> Value {
    let mut frame = prefix.to_vec();
    serde_json::to_writer(&mut frame, &value).unwrap();
    process.send(frame).unwrap();
    let bytes = process.recv(Duration::from_secs(8)).unwrap();
    serde_json::from_slice(bytes.strip_prefix(prefix).unwrap()).unwrap()
}
fn fixture() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("ft-index-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

#[test]
fn git_uses_only_bound_project_over_read_only_managed_pipe() {
    if rustix::process::geteuid().is_root() || !Path::new("/usr/bin/git").is_file() {
        eprintln!("Non-root Linux and /usr/bin/git required for Git stdio fixture");
        return;
    }
    let temp = fixture();
    let home = temp.path();
    let root = home.join("repo");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("/usr/bin/git")
            .current_dir(&root)
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["init", "-q", "-b", "main"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("main.c"), "int main(void) {}\n").unwrap();
    let agent = start(home, "--index-stdio");
    let ask = |id: u64, query: Value| {
        let paths = forge_remote::toolchain::Paths::default();
        let value = exchange(
            &agent,
            b"",
            json!({"version":2,"id":id,"scope":{"login":home,"root":root,"paths":paths},"action":{"Git":query}}),
        );
        assert_eq!(value["id"], id);
        value["result"].clone()
    };
    let status = ask(1, json!("Status"));
    let body = &status["Ok"]["Git"]["Status"];
    assert_eq!(body["branch"], "main", "{status}");
    assert_eq!(body["files"][0]["path"], "main.c", "{status}");
    let diff = ask(2, json!({"Diff":{"path":"main.c"}}));
    assert!(
        diff["Ok"]["Git"]["Diff"]
            .as_str()
            .unwrap()
            .contains("+int main(void)")
    );
    let denied = ask(3, json!({"Diff":{"path":"../main.c"}}));
    assert!(denied["Err"].is_string());
    let denied = ask(4, json!({"Log":{"limit":301,"skip":0}}));
    assert!(denied["Err"].is_string());
    assert!(!root.join(".git/index.lock").exists());
}

#[test]
fn missing_metadata_falls_back_to_private_tags_over_one_pipe() {
    if rustix::process::geteuid().is_root() {
        eprintln!("Non-root Linux user required to exercise index permissions");
        return;
    }
    let temp = fixture();
    let home = temp.path();
    let root = home.join("project");
    let module = root.join("drivers");
    fs::create_dir_all(&module).unwrap();
    let mut tags = String::new();
    for file in ["App Main.java", "base.c", "rockchip.dtsi"] {
        fs::write(module.join(file), "\nprobe\n").unwrap();
        tags.push_str(&format!(
            "probe\tdrivers/{file}\t2;\"\tf\tsignature:(int id)\n"
        ));
    }
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    let cache = home.join(".local/share/forgeterm/index").join(hash);
    fs::create_dir_all(&cache).unwrap();
    let index = cache.join("tags");
    fs::write(&index, tags).unwrap();
    fs::set_permissions(index, fs::Permissions::from_mode(0o600)).unwrap();
    let agent = start(home, "--index-stdio");
    let ask = |id: u64, action: Value| {
        let paths = forge_remote::toolchain::Paths::default();
        let value = exchange(
            &agent,
            b"",
            json!({"version":2,"id":id,"scope":{"login":home,"root":root,"paths":paths},"action":action}),
        );
        assert_eq!(value["id"], id);
        value["result"].clone()
    };
    let probe = ask(1, json!("Probe"));
    assert_eq!(
        probe["Ok"]["Probe"]["arch"],
        std::env::consts::ARCH,
        "{probe}"
    );
    for (n, (file, hint)) in [
        ("App Main.java", "Android.bp"),
        ("base.c", "SOONG_GEN_COMPDB"),
        ("rockchip.dtsi", ""),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = ask(
            2 + n as u64,
            json!({"Definition":{"file":format!("drivers/{file}"),"symbol":"probe","doc":if hint.is_empty(){Value::Null}else{json!({"text":"\nprobe\n","row":1,"col":2})}}}),
        );
        let result = &reply["Ok"]["Matches"];
        assert_eq!(result["source"], "Ctags", "{reply}");
        assert!(result["note"].as_str().unwrap().contains(hint));
        assert_eq!(result["items"].as_array().unwrap().len(), 3);
        assert_eq!(result["items"][0]["line"], 2);
    }
    let outline = ask(5, json!({"Outline":"drivers/base.c"}));
    assert_eq!(
        outline["Ok"]["Matches"]["items"].as_array().unwrap().len(),
        1
    );
    let fuzzy = ask(6, json!({"Fuzzy":"prb"}));
    assert_eq!(fuzzy["Ok"]["Matches"]["items"].as_array().unwrap().len(), 3);
    assert!(ask(7, json!({"Build":"../"}))["Err"].is_string());
    assert!(!root.join("tags").exists());
}

#[test]
#[ignore = "requires an explicitly trusted FORGETERM_TEST_CTAGS and FORGETERM_TEST_CTAGS_VERSION"]
fn offline_real_binary_self_test_and_removal() {
    assert!(!rustix::process::geteuid().is_root());
    let temp = fixture();
    let home = temp.path();
    let binary = fs::read(std::env::var_os("FORGETERM_TEST_CTAGS").unwrap()).unwrap();
    let version = std::env::var("FORGETERM_TEST_CTAGS_VERSION").unwrap();
    let file = |path: &str, bytes: &[u8]| json!({"path":path,"size":bytes.len(),"sha256":format!("{:x}",Sha256::digest(bytes))});
    let entry = file("bin/ctags", &binary);
    let extra = b"isolated test fixture";
    let m = json!({"name":"ctags","version":version,"entry":"bin/ctags","arch":std::env::consts::ARCH,"sha256":entry["sha256"],"files":[entry,file("COPYING",extra)]});
    let agent = start(home, "--install-stdio");
    let staged = exchange(
        &agent,
        b"FTI1",
        json!({"Stage":{"login":home,"manifest":m}}),
    );
    let token = staged["Ready"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("{staged}"));
    assert!(token.len() == 24 && token.bytes().all(|c| c.is_ascii_alphanumeric()));
    let tools = home.join(forge_remote::bundle::MANAGED);
    let stage = tools.join(format!(".staging-{token}"));
    // Stand in for SFTP. All publication, self-test and removal are real.
    let payload = stage.join("payload");
    fs::write(&payload, [binary.as_slice(), extra].concat()).unwrap();
    fs::set_permissions(payload, fs::Permissions::from_mode(0o600)).unwrap();
    let result = exchange(&agent, b"FTI1", json!({"Publish":token}));
    assert_eq!(result, "Complete");
    assert!(!stage.exists());
    let bin = tools.join("ctags").join(&version).join("bin/ctags");
    assert_eq!(fs::read(&bin).unwrap(), binary);
    assert_eq!(forge_remote::bundle::managed(home, "ctags").len(), 1);
    let remove = |login: &Path| {
        exchange(
            &start(home, "--install-stdio"),
            b"FTI1",
            json!({"Remove":{"tool":"ctags","version":version,"login":login}}),
        )
    };
    assert_eq!(remove(&home.join("other"))["Failed"], "Restricted");
    assert!(bin.exists());
    assert_eq!(remove(home), "Complete");
    assert!(!bin.exists());
}
