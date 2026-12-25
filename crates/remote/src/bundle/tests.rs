use super::*;
fn elf() -> Vec<u8> {
    let mut entry = vec![0; 64];
    entry[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    entry[16] = 3;
    entry[18] = 62;
    entry
}
fn member(path: &str, payload: &[u8]) -> Member {
    Member {
        path: path.into(),
        size: payload.len() as u64,
        sha256: format!("{:x}", Sha256::digest(payload)),
    }
}
fn sample(tool: &str) -> Manifest {
    let bin = member(&format!("bin/{tool}"), &elf());
    let mut m = Manifest {
        name: tool.into(),
        arch: "x86_64".into(),
        version: "19.0.1".into(),
        entry: bin.path.clone(),
        sha256: bin.sha256.clone(),
        files: vec![],
    };
    if tool != "jdtls" {
        m.files.push(bin);
        m.files.push(member(
            if tool == "ctags" {
                "COPYING"
            } else {
                "LICENSE.TXT"
            },
            b"notice",
        ));
        if tool == "clangd" {
            m.files
                .push(member("lib/clang/19/include/stdint.h", b"headers"));
        }
    }
    m
}
#[test]
fn manifests_are_bounded_and_legacy_jdtls_descriptors_cannot_be_installed() {
    for name in ["ctags", "jdtls", "clangd"] {
        let m = sample(name);
        let data = serde_json::to_vec(&m).unwrap();
        assert_eq!(Manifest::parse(&data).unwrap(), m);
        assert_eq!(m.require(name, "x86_64").is_ok(), name != "jdtls");
        assert!(m.require(name, "aarch64").is_err());
    }
    let mut m = sample("clangd");
    m.files.pop();
    assert!(m.validate().is_err());
    let mut m = sample("ctags");
    m.files[0].sha256 = "0".repeat(64);
    assert!(m.validate().is_err());
    let mut m = sample("jdtls");
    m.files.push(member("jdk/bin/java", &elf()));
    assert!(m.validate().is_err());
}
#[test]
fn ctags_can_carry_non_executable_corresponding_source() {
    let mut m = sample("ctags");
    m.files.push(member("SOURCES.tar", b"opaque archive"));
    assert!(m.require("ctags", "x86_64").is_ok());
    assert!(!m.executable("SOURCES.tar"));
    for name in ["SOURCES.tar.sh", "bin/SOURCES.tar", "SOURCES.tar/other"] {
        m.files[2].path = name.into();
        assert!(m.validate().is_err());
    }
}

#[test]
fn path_injection_and_mismatched_content_are_rejected() {
    for leaf in [
        "lib/clang/19/include/../x.h",
        "lib/clang/19/include/LPT1.h",
        "lib/clang/19/include/hidden\\x.h",
        "lib/clang/18/include/x.h",
        "/etc/shadow",
        "lib/clang/19/include//x.h",
        "lib/clang/19/include/a:bin.h",
    ] {
        let mut m = sample("clangd");
        m.files[2].path = leaf.into();
        assert!(m.validate().is_err(), "{leaf}");
    }
    let m = sample("ctags");
    assert!(
        m.files[0]
            .copy_checked(&mut elf().as_slice(), &mut io::sink(), &m)
            .is_ok()
    );
    let mut bad = elf();
    bad[35] = 10;
    assert_eq!(
        m.files[0]
            .copy_checked(&mut bad.as_slice(), &mut io::sink(), &m)
            .unwrap_err(),
        DAMAGED
    );
    bad[18] = 183;
    assert!(verify_elf(&bad, "x86_64").is_err());
    assert!(verify_elf(&bad, "aarch64").is_ok());
}
#[test]
fn config_override_does_not_fall_back_on_damage_and_pins_consent() {
    let base = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("ft-kit-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    let conf = base.join("config");
    let program = base.join("app");
    let m = sample("ctags");
    let bytes = serde_json::to_vec(&m).unwrap();
    let find = || Bundle::find(&conf, &program, "ctags", "x86_64");
    assert!(find().unwrap().is_none());
    for parent in [&program, &conf] {
        let root = parent.join("tools/ctags-linux-x86_64");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("manifest.json"), &bytes).unwrap();
        fs::write(root.join("bin/ctags"), elf()).unwrap();
        fs::write(root.join("COPYING"), b"notice").unwrap();
        let b = find().unwrap().unwrap();
        assert_eq!(b.root, root);
        let mut out = vec![];
        b.snapshot(&mut out).unwrap();
        assert_eq!(out, [elf(), b"notice".to_vec()].concat());
        if parent == &conf {
            fs::write(root.join("manifest.json"), b"{}").unwrap();
            assert!(find().is_err());
            assert!(b.snapshot(&mut io::sink()).is_err());
        }
    }
    fs::remove_dir_all(base).unwrap();
}
