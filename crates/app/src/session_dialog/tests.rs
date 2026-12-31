use super::{Field, Form, Intent, Kind, Plan, Target, ports};

#[test]
fn traversal_wraps_without_editing_the_hidden_field_or_running_a_stale_action() {
    use super::navigation::List;
    let mut f = Form::new(Kind::Ssh, 1);
    let mut value = "build".to_string();
    f.nav.order.borrow_mut().extend([
        Intent::Focus(Field::Address),
        Intent::List(List::Hosts),
        Intent::Focus(Field::User),
        Intent::Connect,
    ]);
    f.nav.lengths[List::Hosts as usize].set(15);
    f.cycle(false, &mut value);
    assert!(!f.editable());
    f.insert(&mut value, "x");
    assert_eq!(value, "build");
    assert!(f.nav.move_row("end"));
    assert_eq!(f.nav.row, 14);
    assert!(f.nav.selected().is_none());
    f.nav
        .rendered
        .replace(Some(Intent::Alias("host".to_string())));
    assert!(matches!(f.nav.selected(), Some(Intent::Alias(_))));
    assert!(f.nav.move_row("up"));
    assert!(f.nav.selected().is_none());
    f.cycle(false, &mut value);
    assert!(f.editable());
    assert_eq!(f.active, Field::User);
    f.cycle(false, &mut value);
    assert!(matches!(f.nav.selected(), Some(Intent::Connect)));
    f.cycle(false, &mut value);
    assert_eq!(value, "build");
    f.cycle(true, &mut value);
    assert!(matches!(f.nav.selected(), Some(Intent::Connect)));
    f.nav.order.borrow_mut().clear();
    assert!(f.nav.selected().is_none());
}

#[test]
fn port_click_tracks_identity_across_device_changes_and_offline_presets() {
    let mut f = Form::new(Kind::Serial, 1);
    let mut text = String::new();
    let port = |name: &str, present| ports::Port {
        name: name.into(),
        present,
        description: Some("USB UART".into()),
    };
    let (a, b) = if cfg!(windows) {
        ("COM2", "COM10")
    } else {
        ("/dev/ttyUSB2", "/dev/ttyUSB10")
    };
    f.ports = Some(Ok(vec![port(a, true), port(b, false)]));
    let click = Intent::Port(b.into());
    f.ports = Some(Ok(vec![port(b, true), port(a, false)]));
    f.change(click, &mut text);
    assert_eq!(text, b);
    f.ports = Some(Ok(vec![port(a, false)]));
    f.change(Intent::Port(b.into()), &mut text);
    assert!(f.plan().unwrap_err().contains("重新选择"));
    f.change(Intent::Port(a.into()), &mut text);
    let Plan::Device(Target::Serial(config)) = f.plan().unwrap() else {
        panic!()
    };
    assert_eq!(config.port, a);
}

#[test]
fn picking_an_alias_resets_overrides_and_preserves_per_protocol_options() {
    let mut f = Form::new(Kind::Ssh, 1);
    let mut value = String::from("old");
    f.cycle(false, &mut value);
    value.push_str("other-user");
    f.cycle(false, &mut value);
    value.push_str("2222");
    for action in [
        Intent::Terminal("vt100"),
        Intent::Keepalive(0),
        Intent::Timeout(30),
        Intent::Alias("build".into()),
    ] {
        f.change(action, &mut value);
    }
    assert_eq!(f.plan(), Ok(Plan::Ssh("build".into())));
    f.change(Intent::Page(Kind::Shell), &mut value);
    assert_eq!(f.terminal(), "xterm-256color");
    f.change(Intent::Terminal("xterm"), &mut value);
    let dir = tempfile::tempdir().unwrap();
    f.choose_directory(&mut value, "replaced");
    f.choose_directory(&mut value, dir.path().to_str().unwrap());
    f.change(Intent::Page(Kind::Ssh), &mut value);
    assert_eq!(f.terminal(), "vt100");
    assert_eq!((f.ssh.timeout, f.ssh.keepalive), (30, 0));
    assert_eq!(value, "build");
    f.change(Intent::Page(Kind::Shell), &mut value);
    assert_eq!(value, dir.path().to_str().unwrap());
    assert_eq!(f.extras().terminal, "xterm");
    assert!(f.extras().validate(&Target::Shell(1)).is_ok());
}

#[test]
fn editing_ssh_favorite_keeps_original_snapshot_and_description() {
    let item = super::Profile {
        name: "Kernel".into(),
        group: Some("Boards/RK".into()),
        destination: "dev@builder:2201".into(),
        sftp: false,
        settings: forge_remote::profiles::SshSettings {
            terminal: "xterm".into(),
            description: "编译机".into(),
            ..Default::default()
        },
    };
    let mut f = Form::from_ssh(item.clone());
    assert_eq!(f.plan(), Ok(Plan::Ssh(item.destination.clone())));
    assert_eq!(f.ssh_settings(), item.settings);
    assert_eq!(f.value(Field::Address), "builder");
    assert_eq!(f.value(Field::User), "dev");
    assert_eq!(f.value(Field::SshPort), "2201");
    let mut value = f.value(Field::Address).to_owned();
    f.change(Intent::Focus(Field::SshPort), &mut value);
    f.insert(&mut value, "2222");
    f.flush(&value);
    assert_eq!(f.plan(), Ok(Plan::Ssh("dev@builder:2222".into())));
    f.change(Intent::Focus(Field::Description), &mut value);
    f.insert(&mut value, "开发板");
    f.flush(&value);
    assert_eq!(f.ssh_settings().description, "开发板");
    assert_eq!(
        f.identity().unwrap(),
        (item.name.clone(), item.group.clone())
    );
    assert_eq!(f.original_ssh, Some(item));
}

use forge_terminal::{FlowControl, LineEnding, Parity, StopBits};

#[test]
fn ssh_favorite_is_save_first_and_group_selection_cannot_retarget_a_connection() {
    let mut form = Form::ssh_favorite(Some("RK3566/板卡".into()));
    let mut current = "board.invalid".to_owned();
    assert!(form.save() && form.save_on_enter());
    assert!(!form.can_switch_protocol());
    form.change(Intent::Page(Kind::Serial), &mut current);
    form.change(Intent::SaveToggle, &mut current);
    assert!(form.save() && form.kind == Kind::Ssh);
    form.change(Intent::Focus(super::Field::Name), &mut current);
    form.insert(&mut current, "调试板");
    form.change(Intent::Focus(super::Field::Group), &mut current);
    assert_eq!(current, "RK3566/板卡");
    form.change(Intent::Group("RK3566/串口".into()), &mut current);
    assert_eq!(
        form.identity().unwrap(),
        ("调试板".into(), Some("RK3566/串口".into()))
    );
    form.change(Intent::Group(String::new()), &mut current);
    assert_eq!(form.identity().unwrap(), ("调试板".into(), None));
    assert_eq!(form.plan(), Ok(Plan::Ssh("board.invalid".into())));
    let ordinary = Form::new(Kind::Ssh, 1);
    assert!(!ordinary.save_on_enter() && ordinary.can_switch_protocol());
}

#[test]
fn rejected_insert_blocks_old_host_until_that_field_is_corrected() {
    let mut f = Form::new(Kind::Ssh, 1);
    let mut current = "old".to_owned();
    f.selected = true;
    for bad in ["new\n", "bad\u{202e}", &"a".repeat(1025)] {
        f.insert(&mut current, bad);
        assert_eq!(current, "old");
        f.flush(&current);
        assert!(f.plan().unwrap_err().contains("SSH 主机"));
    }
    f.change(Intent::SaveToggle, &mut current);
    f.insert(&mut current, "favorite");
    f.flush(&current);
    assert!(f.identity().is_ok() && f.plan().is_err());
    f.change(Intent::Page(Kind::Telnet), &mut current);
    f.insert(&mut current, "other");
    f.flush(&current);
    assert!(f.plan().is_ok());
    f.change(Intent::Page(Kind::Ssh), &mut current);
    assert!(f.plan().is_err());
    f.change(Intent::Focus(super::Field::Address), &mut current);
    f.insert(&mut current, "new");
    f.flush(&current);
    assert_eq!(f.plan(), Ok(Plan::Ssh("new".into())));
}

#[test]
fn pty_failure_keeps_endpoint_but_retry_does_not_duplicate_ssh_favorite() {
    let mut f = Form::new(Kind::Ssh, 1);
    let mut current = "test@localhost:2222".to_owned();
    f.change(Intent::SaveToggle, &mut current);
    f.insert(&mut current, "build");
    f.flush(&current);
    f.editing = Some("build".into());
    f.busy = super::form::Busy::Saving;
    f.launch_failed(&mut current, "PTY unavailable".into());
    assert_eq!(current, "test@localhost:2222");
    assert!(!f.save() && !f.is_saving() && f.editing.is_none());
    assert!(f.error.as_deref().unwrap().contains("会话已保存"));
    assert_eq!(f.plan(), Ok(Plan::Ssh(current.clone())));
    f.change(Intent::SaveToggle, &mut current);
    assert_eq!(current, "build");
}

#[test]
fn independent_paste_failures_and_ordinary_validation_retry() {
    let mut f = Form::new(Kind::Telnet, 1);
    let mut current = "board".to_owned();
    f.insert(&mut current, "bad\n");
    f.cycle(false, &mut current);
    f.insert(&mut current, "99\t");
    f.cycle(true, &mut current);
    f.insert(&mut current, "new");
    f.flush(&current);
    assert!(f.plan().unwrap_err().contains("端口"));
    f.cycle(false, &mut current);
    f.insert(&mut current, "0");
    f.flush(&current);
    assert!(f.plan().is_err());
    f.flush("23");
    assert!(f.plan().is_ok());
}

#[test]
fn switching_protocol_preserves_edits_but_never_leaks_identity() {
    let mut f = Form::new(Kind::Ssh, 1);
    let mut input = "test@localhost:22".to_owned();
    f.change(Intent::SaveToggle, &mut input);
    input.push_str("本机");
    f.change(Intent::Page(Kind::Telnet), &mut input);
    assert!(input.is_empty() && !f.save());
    input.push_str("::1");
    f.cycle(false, &mut input);
    assert_eq!(input, "23");
    assert_eq!(
        f.plan().unwrap(),
        Plan::Device(Target::Telnet {
            host: "::1".into(),
            port: 23
        })
    );
    f.change(Intent::Page(Kind::Ssh), &mut input);
    assert_eq!(input, "test@localhost:22");
    assert_eq!(f.identity().unwrap(), ("本机".into(), None));
}

#[test]
fn selected_ssh_destinations_roundtrip_bracketed_and_bare_addresses() {
    let mut f = Form::new(Kind::Ssh, 1);
    let mut text = String::new();
    for dest in [
        "dev@[::1]:022",
        "[::1]",
        "dev@::1",
        "192.0.2.2",
        "builder:2222",
        "u@host",
    ] {
        f.change(Intent::Alias(dest.into()), &mut text);
        f.flush(&text);
        assert_eq!(f.plan(), Ok(Plan::Ssh(dest.into())));
    }
}

#[test]
fn ssh_alias_and_ipv6_use_the_existing_destination_validator() {
    let mut f = Form::new(Kind::Ssh, 1);
    f.flush("alias");
    assert_eq!(f.plan(), Ok(Plan::Ssh("alias".into())));
    let mut input = "::1".into();
    f.cycle(false, &mut input);
    input.push_str("dev");
    f.cycle(false, &mut input);
    f.flush("2222");
    assert_eq!(f.plan(), Ok(Plan::Ssh("dev@[::1]:2222".into())));
    for bad in ["22 -o", "0", "65536", "2:3"] {
        f.flush(bad);
        assert!(f.plan().is_err());
    }
}

#[test]
fn telnet_options_roundtrip_without_mutating_ssh() {
    let mut f = Form::new(Kind::Telnet, 1);
    let mut text = String::from("board");
    f.change(Intent::Timeout(60), &mut text);
    f.change(Intent::Terminal("vt100"), &mut text);
    let Plan::Device(target) = f.plan().unwrap() else {
        panic!()
    };
    let saved = super::Device {
        name: "local".into(),
        group: None,
        target,
        extras: f.extras(),
    };
    f.change(Intent::Page(Kind::Ssh), &mut text);
    assert_eq!((f.terminal(), f.ssh.timeout), ("xterm-256color", 10));
    let restored = Form::from_device(saved, false);
    assert_eq!(
        (restored.terminal(), restored.telnet_timeout),
        ("vt100", 60)
    );
}

#[test]
fn telnet_has_no_command_or_port_smuggling() {
    let mut f = Form::new(Kind::Telnet, 1);
    for bad in [
        "host:22",
        "1:2:3:4:5:6:7",
        "[host]",
        "dev@server",
        "host --flags",
        "[::1]:99",
        "-o",
        "",
        "dev/pass",
        "board_01",
        "a..b",
        "ab-",
        &"z".repeat(64),
    ] {
        f.flush(bad);
        assert!(f.plan().is_err(), "{bad}");
    }
}

#[test]
fn pasted_legacy_port_and_baud_obey_subsequent_preset() {
    let mut f = Form::new(Kind::Serial, 1);
    let port = if cfg!(windows) {
        "COM7"
    } else {
        "/dev/ttyACM0"
    };
    let mut current = format!("{port} 9600");
    f.split_port_paste(&mut current);
    assert_eq!(current, port);
    assert_eq!(f.value(super::Field::Baud), "9600");
    f.change(Intent::Baud(1500000), &mut current);
    let Plan::Device(Target::Serial(config)) = f.plan().unwrap() else {
        panic!()
    };
    assert_eq!((config.port.as_str(), config.baud), (port, 1500000));
}

#[test]
fn rk_preset_choices_are_side_effect_free_and_retain_uart_settings() {
    let mut f = Form::new(Kind::Serial, 1);
    let port = if cfg!(windows) {
        "COM10"
    } else {
        "/dev/ttyUSB0"
    };
    f.ports = Some(Ok(vec![ports::Port {
        name: port.into(),
        present: true,
        description: None,
    }]));
    let mut text = String::new();
    for intent in [
        Intent::Port(port.into()),
        Intent::Baud(1500000),
        Intent::Advanced,
        Intent::Flow(FlowControl::XonXoff),
        Intent::Data(7),
        Intent::Parity(Parity::Even),
        Intent::Stop(StopBits::Two),
        Intent::Dtr,
        Intent::Rts,
        Intent::Echo,
        Intent::Ending(LineEnding::CrLf),
    ] {
        f.change(intent, &mut text)
    }
    let Plan::Device(Target::Serial(c)) = f.plan().unwrap() else {
        panic!()
    };
    assert_eq!(c.protocol(), "7E2");
    assert_eq!(c.baud, 1500000);
    assert_eq!(c.port, port);
    assert!(c.auto_reconnect && c.local_echo && c.dtr && c.rts);
    assert_eq!(c.line_ending, LineEnding::CrLf);
    f.change(Intent::Flow(FlowControl::RtsCts), &mut text);
    f.change(Intent::Rts, &mut text);
    assert!(!f.config.rts);
}

#[test]
fn serial_baud_presets_update_field_and_validate() {
    let mut f = Form::new(Kind::Serial, 1);
    let port = if cfg!(windows) {
        "COM10"
    } else {
        "/dev/ttyUSB0"
    };
    f.ports = Some(Ok(vec![ports::Port {
        name: port.into(),
        present: true,
        description: None,
    }]));
    let mut current = String::new();
    f.change(Intent::Port(port.into()), &mut current);
    for baud in [
        9_600, 115_200, 460_800, 921_600, 1_000_000, 1_500_000, 2_000_000, 3_000_000,
    ] {
        let expected = baud.to_string();
        f.change(Intent::Baud(baud), &mut current);
        assert_eq!(f.active, Field::Baud);
        assert_eq!(current, expected);
        assert_eq!(f.value(Field::Baud), expected);
        let Plan::Device(Target::Serial(config)) = f.plan().unwrap() else {
            panic!("expected serial plan for baud {baud}");
        };
        assert_eq!((config.port.as_str(), config.baud), (port, baud));
    }
}

#[test]
fn custom_baud_validation_respects_bounds() {
    let mut f = Form::new(Kind::Serial, 1);
    let port = if cfg!(windows) {
        "COM10"
    } else {
        "/dev/ttyUSB0"
    };
    f.ports = Some(Ok(vec![ports::Port {
        name: port.into(),
        present: true,
        description: None,
    }]));
    let mut current = String::new();
    f.change(Intent::Port(port.into()), &mut current);
    f.change(Intent::Focus(Field::Baud), &mut current);
    for baud in [50_u32, 12_000_000] {
        current = baud.to_string();
        f.flush(&current);
        let Plan::Device(Target::Serial(config)) = f.plan().unwrap() else {
            panic!("expected valid serial plan for baud {baud}");
        };
        assert_eq!(config.baud, baud);
    }
    for bad in ["49", "12000001"] {
        current = bad.into();
        f.flush(&current);
        let err = f.plan().unwrap_err();
        assert!(err.contains("波特率"), "unexpected error for {bad}: {err}");
    }
}
