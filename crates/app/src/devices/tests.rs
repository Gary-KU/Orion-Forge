use super::*;
use std::fs;

fn serial() -> Device {
    Device {
        extras: Default::default(),
        name: "开发板".into(),
        group: Some("实验室/RK3566".into()),
        target: Target::Serial(SerialConfig {
            port: if cfg!(windows) {
                "COM7"
            } else {
                "/dev/ttyUSB7"
            }
            .into(),
            baud: 1_500_000,
            data_bits: 7,
            parity: Parity::Even,
            stop_bits: StopBits::Two,
            flow_control: FlowControl::XonXoff,
            dtr: true,
            rts: true,
            auto_reconnect: false,
            local_echo: true,
            line_ending: LineEnding::CrLf,
        }),
    }
}
fn telnet() -> Device {
    Device {
        extras: Default::default(),
        name: "Telnet QA".into(),
        group: None,
        target: Target::Telnet {
            host: "::1".into(),
            port: 2323,
        },
    }
}
#[test]
fn complete_serial_and_telnet_settings_roundtrip_without_touching_legacy_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = b"ForgeTerm/1\t1\nssh\tdev\tbuild-host\n";
    fs::write(root.join("profiles.tsv"), old).unwrap();
    let mut lib = Library::from_result(Library::read_at(root));
    assert!(lib.error.is_none() && lib.items.is_empty());
    for d in [serial(), telnet()] {
        lib.update(root, None, Some(d)).unwrap();
    }
    let before = Library::read_at(root).unwrap();
    assert_eq!(before, [serial(), telnet()]);
    assert!(before[0].badge().ends_with(" · 1.5M"));
    assert_eq!(before[1].detail(), "Telnet · [::1]:2323");
    let mut renamed = serial();
    renamed.name = "RK3566".into();
    renamed.group = Some("新分组".into());
    lib.update(root, Some("开发板"), Some(renamed.clone()))
        .unwrap();
    lib.update(root, Some("Telnet QA"), None).unwrap();
    assert_eq!(Library::read_at(root).unwrap(), [renamed]);
    assert_eq!(fs::read(root.join("profiles.tsv")).unwrap(), old);
}

#[test]
fn legacy_telnet_name_can_be_loaded_and_repaired_but_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let old = Device {
        target: Target::Telnet {
            host: "board_01".into(),
            port: 23,
        },
        ..telnet()
    };
    let mut raw = MAGIC.to_vec();
    serde_json::to_writer(&mut raw, &[old.clone(), serial()]).unwrap();
    raw.push(b'\n');
    fs::write(dir.path().join(FILE), &raw).unwrap();
    let mut lib = Library::from_result(Library::read_at(dir.path()));
    assert_eq!(lib.entries(), &[old.clone(), serial()]);
    assert!(old.validate().is_err());
    assert!(
        lib.update(dir.path(), Some(&old.name), Some(old.clone()))
            .is_err()
    );
    assert_eq!(fs::read(dir.path().join(FILE)).unwrap(), raw);
    lib.update(dir.path(), Some(&old.name), Some(telnet()))
        .unwrap();
    assert_eq!(Library::read_at(dir.path()).unwrap(), [telnet(), serial()]);
}

#[test]
fn extra_fields_roundtrip_and_reject_cross_protocol_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::default();
    let mut shell = Device {
        name: "工位".into(),
        group: Some("开发/本地".into()),
        target: Target::Shell(1),
        extras: Extras {
            description: "构建环境".into(),
            directory: dir.path().to_str().unwrap().into(),
            terminal: "vt100".into(),
            ..Default::default()
        },
    };
    lib.update(dir.path(), None, Some(shell.clone())).unwrap();
    assert_eq!(Library::read_at(dir.path()).unwrap(), [shell.clone()]);
    let mut bad = shell.clone();
    bad.extras.directory = dir.path().join("missing").display().to_string();
    assert!(
        lib.update(dir.path(), Some(&shell.name), Some(bad))
            .is_err()
    );
    assert_eq!(Library::read_at(dir.path()).unwrap(), [shell.clone()]);
    let mut tel = telnet();
    tel.extras = shell.extras.clone();
    assert!(tel.validate().is_err());
    tel.extras.directory.clear();
    tel.extras.telnet_timeout = 0;
    assert!(tel.validate().is_err());
    tel.extras.telnet_timeout = 30;
    lib.update(dir.path(), None, Some(tel.clone())).unwrap();
    assert!(Library::read_at(dir.path()).unwrap().contains(&tel));
    for invalid in ["relative", "//network/share", "/tmp/../bad", "\n"] {
        shell.extras.directory = invalid.into();
        assert!(shell.validate().is_err());
    }
    shell.extras.directory.clear();
    shell.extras.terminal = "xterm -e".into();
    assert!(shell.validate().is_err());
    let old = serde_json::to_string(&telnet()).unwrap();
    assert!(!old.contains("extras"));
    assert_eq!(
        serde_json::from_str::<Device>(&old).unwrap().extras,
        Extras::default()
    );
}

#[test]
fn shell_identifiers_are_closed_and_platform_neutral() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::default();
    for id in 1..=4 {
        let d = Device {
            extras: Default::default(),
            name: format!("shell-{id}"),
            group: None,
            target: Target::Shell(id),
        };
        lib.update(dir.path(), None, Some(d)).unwrap();
    }
    assert_eq!(Library::read_at(dir.path()).unwrap(), lib.items);
    for id in [0, 5, 255] {
        assert!(
            Device {
                extras: Default::default(),
                name: "unsupported".into(),
                group: None,
                target: Target::Shell(id)
            }
            .validate()
            .is_err()
        );
    }
    assert!(serde_json::from_str::<Target>(r#"{"shell":"cmd.exe /c arbitrary"}"#).is_err());
    assert!(serde_json::from_str::<Target>(r#"{"shell":{"program":"bash"}}"#).is_err());
}

#[test]
fn stale_edits_and_duplicate_names_fail_but_unrelated_changes_merge() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut a = Library::default();
    let mut b = Library::default();
    a.update(path, None, Some(serial())).unwrap();
    b.update(path, None, Some(telnet())).unwrap();
    assert_eq!(b.items, [serial(), telnet()]);
    let mut duplicate = serial();
    duplicate.name = "telnet qa".into();
    assert!(b.update(path, None, Some(duplicate.clone())).is_err());
    assert!(b.update(path, Some("开发板"), Some(duplicate)).is_err());
    let mut changed = serial();
    changed.group = None;
    a.update(path, Some("开发板"), Some(changed.clone()))
        .unwrap();
    assert!(b.update(path, Some("开发板"), None).is_err());
    assert!(b.update(path, Some("开发板"), Some(serial())).is_err());
    assert_eq!(Library::read_at(path).unwrap(), [changed, telnet()]);
}

#[test]
fn held_lock_and_corrupt_data_never_advance_or_replace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let guard = layout::lock(root, true).unwrap();
    let mut lib = Library::default();
    assert!(lib.update(root, None, Some(serial())).is_err());
    assert!(lib.items.is_empty() && !root.join(FILE).exists());
    drop(guard);
    let file = root.join(FILE);
    for raw in [
        "ForgeTerm/Devices/2\n[]\n",
        "ForgeTerm/Devices/1\n[]",
        "ForgeTerm/Devices/1\n[{\"name\":\"bad\",\"target\":{\"telnet\":{\"host\":\"board\",\"port\":23,\"password\":\"x\"}}}]\n",
        "ForgeTerm/1\t1\nssh\tdev\tbuild-host\n",
    ] {
        fs::write(&file, raw).unwrap();
        assert!(Library::read_at(root).is_err());
        assert!(lib.update(root, None, Some(serial())).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    }
}

#[test]
fn malformed_endpoints_groups_and_extra_serial_fields_are_rejected() {
    for host in [
        "",
        "name:passwd@lab",
        "[::1]",
        "host:23",
        "-unsafe",
        "-o evil",
        "localhost\n",
        "host;action",
    ] {
        let d = Device {
            target: Target::Telnet {
                host: host.into(),
                port: 23,
            },
            ..telnet()
        };
        assert!(d.validate().is_err(), "{host}");
    }
    for group in ["", "../dev", "a//b", "RK\t3566", "four/levels/are/bad"] {
        assert!(
            Device {
                group: Some(group.into()),
                ..serial()
            }
            .validate()
            .is_err()
        );
    }
    let mut input = serde_json::to_value(serial()).unwrap();
    input["target"]["serial"]["command"] = "extra".into();
    assert!(serde_json::from_value::<Device>(input).is_err());
    assert_eq!(baud_label(115_200), "115.2k");
    assert_eq!(baud_label(115_201), "115201");
}
