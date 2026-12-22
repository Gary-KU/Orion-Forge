use super::{Form, Intent, Kind, Plan, Target, ports};
use forge_terminal::{FlowControl, LineEnding, Parity, StopBits};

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
        description: None,
    }]));
    let mut text = String::new();
    for intent in [
        Intent::Port(0),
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
