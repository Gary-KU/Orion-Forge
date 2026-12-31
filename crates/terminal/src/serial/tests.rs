use super::*;

#[cfg(windows)]
#[test]
fn windows_dcb_uses_rts_handshake_preserves_other_bits_and_never_toggles_rts() {
    for original in [0, (3 << 12) | (1 << 2), 0x8000_0003, u32::MAX] {
        let mut dcb = serial2::os::windows::DCB {
            _bitfield: original,
            BaudRate: 1_500_000,
            ..Default::default()
        };
        config::windows_rts_cts(&mut dcb);
        assert_eq!((dcb._bitfield >> 12) & 3, 2);
        assert_ne!(dcb._bitfield & (1 << 2), 0);
        assert_eq!((dcb._bitfield ^ original) & !((3 << 12) | (1 << 2)), 0);
        assert_eq!(dcb.BaudRate, 1_500_000);
    }
    let (term, _) = test_session();
    let link = term.screen.serial.get().unwrap();
    link.state.lock().config.flow_control = FlowControl::RtsCts;
    for on in [true, false] {
        assert!(term.serial_control(SerialControl::Rts(on)).is_err());
    }
}

impl DeviceWriter for &mut Vec<u8> {
    fn set_line(&self, _: SerialControl) -> io::Result<()> {
        Ok(())
    }
}
impl DeviceWriter for io::Sink {
    fn set_line(&self, _: SerialControl) -> io::Result<()> {
        Ok(())
    }
}

fn test_session() -> (Terminal, Receiver<Vec<u8>>) {
    test_session_size(Size(80, 6))
}

fn test_session_size(size: Size) -> (Terminal, Receiver<Vec<u8>>) {
    let (sender, rx) = sync_channel(8);
    let input = Input {
        sender,
        pending: Arc::default(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let screen = Screen::new(size, &input, notify);
    screen
        .serial
        .get_or_init(|| Link::new(&screen, "COM17".into()));
    (
        Terminal {
            screen,
            master: Arc::default(),
            remote: Arc::default(),
            killer: None,
            input,
            wakeups,
            size,
        },
        rx,
    )
}

#[test]
fn enumerated_ports_are_strict_deduplicated_and_numerically_sorted() {
    let ports = [
        "COM10",
        "com1",
        "COM0",
        "COM2",
        "COM01",
        "CoM2",
        "COM4096",
        "COM4097",
        "COM1:",
        "LPT7",
        "串口",
        "/dev/ttyUSB0",
        r"\\.\COM6",
        "COM8\n",
    ];
    assert_eq!(
        sorted_ports(ports.into_iter()),
        ["COM0", "COM1", "COM2", "COM10", "COM4096"]
    );
    assert!(sorted_ports(std::iter::empty()).is_empty());
}

#[test]
fn unix_serial_ports_are_local_naturally_sorted_and_deduplicated() {
    let names = [
        "/dev/ttyUSB10",
        "/dev/ttyUSB2",
        "/dev/ttyUSB2",
        "/dev/ttyACM0",
        "/dev/cu.usbserial-32",
        "/dev/null",
        "/dev/tty1",
        "/dev/ttyUSB../ttyS1",
        "/tmp/ttyS1",
        "/dev/ttyS\n",
    ];
    assert_eq!(
        sorted_unix_ports(names.into_iter()),
        [
            "/dev/cu.usbserial-32",
            "/dev/ttyACM0",
            "/dev/ttyUSB2",
            "/dev/ttyUSB10"
        ]
    );
}

#[cfg(windows)]
#[test]
fn accepts_com_names_only_and_bounds_baud() {
    fn validate(port: &str, baud: u32) -> Result<String, String> {
        let c = SerialConfig {
            port: port.into(),
            baud,
            ..Default::default()
        };
        c.validate()?;
        Ok(c.port.to_ascii_uppercase())
    }
    assert_eq!(validate("com12", 115_200).unwrap(), "COM12");
    assert!(validate("COM4096", 1_500_000).is_ok());
    assert_eq!(validate("com0", 9600).unwrap(), "COM0");
    for port in [
        "",
        "COM",
        "COM00",
        "COM01",
        "COM4097",
        "COM+3",
        "COM1:",
        "COM1\n",
        r"\\.\COM1",
        "LPT1",
        "test.txt",
    ] {
        assert!(validate(port, 115_200).is_err(), "{port:?}");
    }
    for baud in [0, 49, 12_000_001, u32::MAX] {
        assert!(validate("COM1", baud).is_err());
    }
}

#[test]
fn config_defaults_protocol_and_driver_limits() {
    let port = if cfg!(windows) {
        "COM8"
    } else {
        "/dev/ttyUSB0"
    };
    let mut config = SerialConfig {
        port: port.into(),
        ..Default::default()
    };
    assert_eq!(config.baud, 115_200);
    assert_eq!(config.protocol(), "8N1");
    assert!(config.auto_reconnect && !config.local_echo && !config.rts && !config.dtr);
    assert_eq!(config.flow_control, FlowControl::None);
    assert_eq!(config.line_ending, LineEnding::Cr);
    config.validate().unwrap();
    config.data_bits = 7;
    config.parity = Parity::Even;
    config.stop_bits = StopBits::Two;
    config.flow_control = FlowControl::XonXoff;
    assert_eq!(config.protocol(), "7E2");
    config.validate().unwrap();
    config.parity = Parity::Odd;
    assert_eq!(config.protocol(), "7O2");
    for bits in [0, 4, 9, 255] {
        config.data_bits = bits;
        assert!(config.validate().is_err());
    }
    config.data_bits = 8;
    config.flow_control = FlowControl::RtsCts;
    config.rts = true;
    assert!(config.validate().is_err());
    config.rts = false;
    config.dtr = true;
    config.validate().unwrap();
}

#[test]
fn command_newlines_are_coalesced_but_hex_is_byte_exact_and_bounded() {
    let (mut t, rx) = test_session();
    for ending in [LineEnding::Cr, LineEnding::Lf, LineEnding::CrLf] {
        t.screen
            .serial
            .get()
            .unwrap()
            .state
            .lock()
            .config
            .line_ending = ending;
        assert!(t.send(b"one\r\ntwo\rthree\n"));
        let sep = ending.bytes();
        assert_eq!(
            rx.try_recv().unwrap(),
            [b"one".as_slice(), sep, b"two", sep, b"three", sep].concat()
        );
        assert!(t.send(b"\r"));
        assert_eq!(rx.try_recv().unwrap(), sep);
        let binary = [0, 13, 10, 10, 13, 255];
        assert!(t.send_raw(&binary));
        assert_eq!(rx.try_recv().unwrap(), binary);
    }
    assert!(!t.send(&vec![b'\r'; crate::MAX_INPUT / 2 + 1]));
    assert!(rx.try_recv().is_err());
}

#[test]
fn line_controls_are_applied_once_with_feedback_and_hardware_rts_protection() {
    #[derive(Default)]
    struct Signals(Mutex<Vec<SerialControl>>);
    impl Write for Signals {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl DeviceWriter for Signals {
        fn set_line(&self, pin: SerialControl) -> io::Result<()> {
            self.0.lock().push(pin);
            if pin == SerialControl::Rts(true) {
                Err(ErrorKind::Unsupported.into())
            } else {
                Ok(())
            }
        }
    }
    let (t, _) = test_session();
    let dev = Signals::default();
    let mut applied = (false, false);
    let link = t.screen.serial.get().unwrap();
    sync_lines(&dev, &t.screen, link, &mut applied);
    assert!(dev.0.lock().is_empty());
    t.serial_control(SerialControl::Dtr(true)).unwrap();
    t.serial_control(SerialControl::Rts(true)).unwrap();
    for _ in 0..2 {
        sync_lines(&dev, &t.screen, link, &mut applied);
    }
    assert_eq!(
        *dev.0.lock(),
        [SerialControl::Dtr(true), SerialControl::Rts(true)]
    );
    let cfg = t.serial_config().unwrap();
    assert!(cfg.dtr && !cfg.rts);
    assert!(t.take_io_error().unwrap().contains("RTS"));
    link.state.lock().config.flow_control = FlowControl::RtsCts;
    assert!(t.serial_control(SerialControl::Rts(true)).is_err());
}

#[test]
fn local_echo_never_generates_control_replies_and_stays_out_of_receive_log() {
    let (t, replies) = test_session();
    let link = t.screen.serial.get().unwrap();
    let mut bytes = Vec::new();
    let msg = "rk3566\r\n中文\x1b[6n".as_bytes();
    for echo_enabled in [false, true] {
        t.serial_control(SerialControl::LocalEcho(echo_enabled))
            .unwrap();
        let (tx, rx) = sync_channel(1);
        tx.send(msg.to_vec()).unwrap();
        drop(tx);
        bytes.clear();
        pump_input(
            &mut bytes,
            &rx,
            &AtomicUsize::new(msg.len()),
            &t.screen,
            link,
            (false, false),
        )
        .unwrap();
        assert_eq!(bytes, msg);
        assert_eq!(
            t.recent_rows().join("\n").contains("rk3566\n中文"),
            echo_enabled
        );
        assert!(replies.try_recv().is_err());
        let rows = link.log.since(0);
        assert!(rows.pending.is_none() && rows.lines.is_empty());
    }
}

#[test]
fn worker_unwind_preserves_the_serial_generation_gate() {
    let (mut term, rx) = test_session();
    let old = term.serial_generation().unwrap();
    let screen = term.screen.clone();
    let worker = thread::spawn(move || {
        let link = screen.serial.get().unwrap();
        link.lost(&screen);
        let _guard = link.state.lock();
        panic!("simulated supervisor failure after disconnect");
    });
    assert!(worker.join().is_err());
    assert!(!term.send_raw_for(b"offline", Some(old)));
    term.serial_control(SerialControl::Reconnect).unwrap();
    let link = term.screen.serial.get().unwrap();
    assert_eq!(
        link.reopen(&term.screen, Duration::ZERO, |_| Ok(())),
        Some(())
    );
    assert!(!term.send_raw_for(b"stale", Some(old)));
    assert!(term.send_raw_for(b"fresh", term.serial_generation()));
    assert_eq!(rx.try_recv().unwrap(), b"fresh");
}

#[test]
fn reconnect_discards_a_stale_open_and_manual_disconnect_blocks_commands() {
    let (mut t, rx) = test_session();
    let link = t.screen.serial.get().unwrap();
    link.state.lock().config.auto_reconnect = false;
    assert_eq!(t.serial_state(), Some(SerialState::Connected));
    link.lost(&t.screen);
    assert_eq!(t.serial_state(), Some(SerialState::Disconnected));
    assert!(!t.serial_reconnecting());
    assert!(!t.send_raw(&[0x42]));
    assert!(t.paste("ignored", false).is_err());
    assert!(rx.try_recv().is_err());
    t.serial_control(SerialControl::Reconnect).unwrap();
    assert_eq!(t.serial_state(), Some(SerialState::Waiting));
    let link = t.screen.serial.get().unwrap();
    let mut attempt = 0;
    let result = link.reopen(&t.screen, Duration::from_secs(5), |cfg| {
        attempt += 1;
        assert_eq!(cfg.port, "COM17");
        if attempt == 1 {
            t.serial_control(SerialControl::Disconnect).unwrap();
            t.serial_control(SerialControl::Reconnect).unwrap();
        }
        Ok(attempt)
    });
    assert_eq!(result, Some(2));
    assert_eq!(t.serial_state(), Some(SerialState::Connected));
    t.serial_control(SerialControl::Disconnect).unwrap();
    assert!(t.serial_control(SerialControl::Dtr(true)).is_err());
    assert!(!t.exited() && !link.log.since(0).ended);
}

#[test]
fn delayed_submissions_expire_on_unplug_and_retry_controls_are_atomic() {
    let (mut term, rx) = test_session();
    let link = term.screen.serial.get().unwrap();
    let old = term.serial_generation().unwrap();
    link.lost(&term.screen);
    let offline = term.serial_generation().unwrap();
    assert_ne!(offline, old);
    term.serial_control(SerialControl::StopRetry).unwrap();
    assert_eq!(term.serial_state(), Some(SerialState::Disconnected));
    term.serial_control(SerialControl::Reconnect).unwrap();
    let waiting = term.serial_generation().unwrap();
    assert!(
        link.reopen(&term.screen, Duration::ZERO, |_| Ok(()))
            .is_some()
    );
    let live = term.serial_generation();
    for pending in [old, offline, waiting] {
        assert!(
            !term
                .screen
                .queue_input_for(Some(pending), || panic!("stale input reached UART"))
        );
    }
    for action in [SerialControl::Reconnect, SerialControl::StopRetry] {
        term.serial_control(action).unwrap();
        assert_eq!(term.serial_generation(), live);
        assert_eq!(term.serial_state(), Some(SerialState::Connected));
    }
    assert!(!term.send_for(b"cmd", Some(old)));
    assert!(!term.send_raw_for(b"hex", Some(offline)));
    assert!(term.paste_for("paste", false, Some(waiting)).is_err());
    assert!(rx.try_recv().is_err());
    assert!(term.send_for(b"cmd", live));
    assert_eq!(rx.try_recv().unwrap(), b"cmd");
    assert!(term.send_raw_for(b"hex\r", live));
    assert_eq!(rx.try_recv().unwrap(), b"hex\r");
    term.paste_for("paste", false, live).unwrap();
    assert_eq!(rx.try_recv().unwrap(), b"paste");
}

#[test]
fn a_read_finishing_after_disconnect_must_not_reach_the_parser() {
    struct LateRead<'a>(&'a Terminal);
    impl Read for LateRead<'_> {
        fn read(&mut self, mut buf: &mut [u8]) -> io::Result<usize> {
            self.0.serial_control(SerialControl::Disconnect).unwrap();
            buf.write(b"late")
        }
    }
    let (term, _) = test_session();
    let reader = SerialReader {
        screen: &term.screen,
        reader: LateRead(&term),
        link: term.screen.serial.get().unwrap(),
    };
    term.screen.read_stream(reader, false).unwrap();
    assert!(!term.recent_rows().join("").contains("late"));
    assert!(term.serial_log().unwrap().since(0).pending.is_none());
}

#[test]
fn short_write_then_immediate_reconnect_drops_tail_and_old_queue() {
    struct Writer {
        screen: Arc<Screen>,
        bytes: Arc<Mutex<Vec<u8>>>,
        unplug: bool,
    }
    impl DeviceWriter for Writer {
        fn set_line(&self, _: SerialControl) -> io::Result<()> {
            Ok(())
        }
    }
    impl Write for Writer {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.bytes.lock().push(data[0]);
            if std::mem::take(&mut self.unplug) {
                let link = self.screen.serial.get().unwrap();
                link.control(&self.screen, SerialControl::Disconnect)
                    .unwrap();
                link.control(&self.screen, SerialControl::Reconnect)
                    .unwrap();
            }
            Ok(1)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Reader {
        started: Instant,
        screen: Arc<Screen>,
        input: Option<Input>,
        received: Arc<Mutex<Vec<u8>>>,
    }
    impl Read for Reader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            assert!(self.started.elapsed() < Duration::from_secs(3));
            if let Some(input) = self.input.take() {
                assert!(self.screen.queue_input_for(None, || input.enqueue(b"NEW")));
            }
            if self.received.lock().len() >= 3 {
                self.screen.exited.store(true, Ordering::Release);
                return Ok(0);
            }
            thread::sleep(Duration::from_millis(1));
            Err(ErrorKind::TimedOut.into())
        }
    }
    let (mut term, rx) = test_session();
    assert!(term.send(b"OLD1"));
    assert!(term.send(b"OLD2"));
    let old = Arc::new(Mutex::new(Vec::new()));
    let new = Arc::new(Mutex::new(Vec::new()));
    let pair = |unplug: bool| {
        (
            Reader {
                started: Instant::now(),
                screen: term.screen.clone(),
                input: (!unplug).then(|| term.input.clone()),
                received: new.clone(),
            },
            Writer {
                screen: term.screen.clone(),
                bytes: if unplug { old.clone() } else { new.clone() },
                unplug,
            },
        )
    };
    let pending = &term.input.pending;
    supervise(
        &term.screen,
        rx,
        pending,
        (false, false),
        pair(true),
        |_| {
            assert_eq!(pending.load(Ordering::Relaxed), 0);
            // At 50 baud even a single byte takes longer than the poll interval.
            term.screen.serial.get().unwrap().state.lock().config.baud = 50;
            Ok(pair(false))
        },
        Duration::ZERO,
    );
    assert_eq!(&*old.lock(), b"O");
    assert_eq!(&*new.lock(), b"NEW");
    assert_eq!(pending.load(Ordering::Relaxed), 0);
}

#[test]
fn long_progress_rewrites_preserve_older_timestamps_and_every_log_record() {
    let (term, _) = test_session();
    let log = term.serial_log().unwrap();
    let mut parser: crate::Processor = crate::Processor::default();
    let mut receive = |bytes: &[u8], ms: u64| {
        parser.advance(&mut *term.screen.term.lock(), bytes);
        log.receive_at(bytes, ms);
    };
    term.set_serial_timestamps(true);
    receive(b"header\r\n", 11);
    receive(b"10%\r20%\r30%\r40%\r50%\r", 22);
    receive(b"60%", 33);
    assert_eq!(
        &term.snapshot().serial_timestamps[..2],
        &[Some(11), Some(33)]
    );
    receive(b"\r\n", 44);
    assert_eq!(
        &term.snapshot().serial_timestamps[..2],
        &[Some(11), Some(33)]
    );
    assert_eq!(log.since(0).lines.len(), 7);
}

#[test]
fn closing_a_disconnected_tab_stops_the_parked_supervisor() {
    let (t, _) = test_session();
    t.serial_control(SerialControl::Disconnect).unwrap();
    let screen = t.screen.clone();
    let (tx, rx) = sync_channel(1);
    let task = thread::spawn(move || {
        let res: Option<()> = screen
            .serial
            .get()
            .unwrap()
            .reopen(&screen, Duration::ZERO, |_| {
                panic!("must stay disconnected")
            });
        tx.send(res).unwrap();
    });
    drop(t);
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), None);
    task.join().unwrap();
}

#[test]
fn receive_timestamps_follow_scroll_and_soft_wrap_without_changing_vt_or_selection() {
    let (t, _) = test_session();
    let link = t.screen.serial.get().unwrap();
    let mut parser: crate::Processor = crate::Processor::default();
    let mut feed = |data: &[u8], ms: u64| {
        parser.advance(&mut *t.screen.term.lock(), data);
        link.log.receive_at(data, ms);
    };
    feed(b"\x1b[31mboot", 101);
    feed(b"ing\x1b[0m\r\n", 202);
    let line = "X".repeat(95);
    feed(line.as_bytes(), 303);
    feed(b"\r\nready", 404);
    assert!(!t.serial_timestamps());
    let plain = t.snapshot();
    assert!(plain.serial_timestamps.is_empty());
    t.set_serial_timestamps(true);
    let mut current = crate::Frame::default();
    t.update_frame(&mut current);
    assert_eq!(current.lines, plain.lines);
    assert_eq!(
        &current.serial_timestamps[..4],
        &[Some(101), Some(303), None, Some(404)]
    );
    assert_eq!(
        current.selected_text((0, 0), (3, 5)),
        format!("booting\r\n{line}\r\nready")
    );
    assert_eq!(crate::serial_timestamp(90_123_004), "[01:02:03.004]");
    feed(b"\r\none\r\ntwo\r\nthree\r\n", 505);
    t.screen.term.lock().scroll_display(crate::Scroll::Delta(2));
    let back = t.snapshot();
    assert_eq!(
        &back.serial_timestamps[..4],
        &[Some(101), Some(303), None, Some(404)]
    );
    t.set_serial_timestamps(false);
    t.update_frame(&mut current);
    assert!(current.serial_timestamps.is_empty());
}

#[test]
fn timestamps_skip_local_echo_and_account_for_carriage_return_rewrites() {
    let (t, _) = test_session();
    let link = t.screen.serial.get().unwrap();
    t.set_serial_timestamps(true);
    let mut parser: crate::Processor = crate::Processor::default();
    let mut feed = |data: &[u8], stamp: u64| {
        parser.advance(&mut *t.screen.term.lock(), data);
        link.log.receive_at(data, stamp);
    };
    feed(b"header\r\n", 11);
    echo(&t.screen, b"local\r\n");
    feed(b"10%\r", 22);
    feed(b"90%\r\n", 33);
    feed(b"done", 44);
    assert_eq!(
        &t.snapshot().serial_timestamps[..4],
        &[Some(11), None, Some(33), Some(44)]
    );
    feed(b"\x1b[?1049h", 55);
    assert!(t.snapshot().serial_timestamps.is_empty());
}

#[test]
fn idle_timeout_then_input_then_close() {
    struct Quiet(bool);
    impl Read for Quiet {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.0 {
                self.0 = true;
                return Err(ErrorKind::TimedOut.into());
            }
            buf[0] = b'x';
            Ok(1)
        }
    }
    let (term, _) = test_session();
    let mut input = SerialReader {
        reader: Quiet(false),
        screen: &term.screen,
        link: term.screen.serial.get().unwrap(),
    };
    let mut buf = [0];
    assert_eq!(input.read(&mut buf).unwrap(), 1);
    assert_eq!(buf[0], b'x');
    term.screen.exited.store(true, Ordering::Release);
    assert_eq!(input.read(&mut buf).unwrap(), 0);
}

#[test]
fn serial_writer_preserves_bytes_and_releases_budget() {
    let (tx, rx) = sync_channel(2);
    tx.send(b"abc".to_vec()).unwrap();
    tx.send(vec![0, 255]).unwrap();
    drop(tx);
    let pending = AtomicUsize::new(5);
    let mut bytes = Vec::new();
    let (term, _) = test_session();
    pump_input(
        &mut bytes,
        &rx,
        &pending,
        &term.screen,
        term.screen.serial.get().unwrap(),
        (false, false),
    )
    .unwrap();
    assert_eq!(bytes, b"abc\0\xff");
    assert_eq!(pending.load(Ordering::Relaxed), 0);
}

#[cfg(windows)]
#[test]
fn cancelled_windows_transfer_is_not_an_idle_timeout() {
    struct Cancelled(bool);
    impl Read for Cancelled {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            assert!(!self.0, "driver cancellation must end the current read");
            self.0 = true;
            Err(io::Error::from_raw_os_error(995))
        }
    }
    let (term, _) = test_session();
    let mut input = SerialReader {
        reader: Cancelled(false),
        screen: &term.screen,
        link: term.screen.serial.get().unwrap(),
    };
    assert_eq!(
        input.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::NotConnected
    );
}

#[test]
fn read_failure_retries_same_port_keeps_grid_and_recording_and_resets_parsers() {
    struct Boot(Arc<Screen>, u8);
    impl Read for Boot {
        fn read(&mut self, mut buf: &mut [u8]) -> io::Result<usize> {
            self.1 += 1;
            match self.1 {
                1 => buf.write(b"first boot\r\nunfinished\x1b]52;c;ignored"),
                2 => Err(ErrorKind::BrokenPipe.into()),
                3 => {
                    let link = self.0.serial.get().unwrap();
                    assert!(link.take_notice().unwrap().contains("已重新连接"));
                    assert!(link.log.recording());
                    buf.write(b"\r\nsecond boot\r\n")
                }
                _ => {
                    self.0.exited.store(true, Ordering::Release);
                    Ok(0)
                }
            }
        }
    }
    let (mut term, rx) = test_session();
    let screen = term.screen.clone();
    let pending = term.input.pending.clone();
    let log = term.serial_log().unwrap();
    log.export(io::sink(), true, false, String::new()).unwrap();
    screen.serial.get().unwrap().state.lock().config.baud = 1_500_000;
    let mut attempts = 0;
    supervise(
        &screen,
        rx,
        &pending,
        (false, false),
        (Boot(screen.clone(), 0), io::sink()),
        |config| {
            let (name, baud) = (config.port.as_str(), config.baud);
            attempts += 1;
            assert_eq!((name, baud), ("COM17", 1_500_000));
            assert!(term.serial_reconnecting());
            assert!(!term.exited() && log.recording());
            assert!(!term.send(b"must not replay"));
            assert!(term.paste("nor this", false).is_err());
            if attempts == 1 {
                assert!(term.take_io_error().unwrap().contains("正在重连"));
                return Err(ErrorKind::NotFound.into());
            }
            assert!(term.take_io_error().is_none());
            Ok((Boot(screen.clone(), 2), io::sink()))
        },
        Duration::ZERO,
    );
    assert_eq!(attempts, 2);
    let rows = term.recent_rows().join("\n");
    assert!(rows.contains("first boot") && rows.contains("second boot"));
    let page = log.since(0);
    assert!(page.ended && !page.recording);
    let text: Vec<_> = page.lines.iter().map(|line| &*line.text).collect();
    assert_eq!(text, ["first boot", "unfinished", "", "second boot"]);
}

#[test]
fn writer_failure_stops_quiet_reader_and_releases_unsent_budget_before_retry() {
    struct Quiet(std::time::Instant);
    impl Read for Quiet {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            assert!(self.0.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
            Err(ErrorKind::TimedOut.into())
        }
    }
    struct Unplugged;
    impl DeviceWriter for Unplugged {
        fn set_line(&self, _: SerialControl) -> io::Result<()> {
            Ok(())
        }
    }
    impl Write for Unplugged {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (mut term, rx) = test_session();
    assert!(term.send(b"one"));
    assert!(term.send(b"two"));
    let screen = term.screen.clone();
    let pending = term.input.pending.clone();
    let mut attempts = 0;
    supervise(
        &screen,
        rx,
        &pending,
        (false, false),
        (Quiet(std::time::Instant::now()), Unplugged),
        |_| {
            attempts += 1;
            assert_eq!(pending.load(Ordering::Relaxed), 0);
            assert!(term.take_io_error().unwrap().contains("写入失败"));
            assert!(term.serial_reconnecting());
            screen.exited.store(true, Ordering::Release);
            Err(ErrorKind::NotFound.into())
        },
        Duration::ZERO,
    );
    assert_eq!(attempts, 1);
    assert!(term.exited());
}

#[test]
fn identical_echo_never_steals_rx_timestamp_even_when_scrolled_past() {
    let (t, _rx) = test_session_size(Size(20, 6));
    let log = &t.screen.serial.get().unwrap().log;
    let mut parser: crate::Processor = crate::Processor::default();
    let mut receive = |bytes: &[u8], ms: u64| {
        parser.advance(&mut *t.screen.term.lock(), bytes);
        log.receive_at(bytes, ms);
    };
    let repeated = b"\x1b[32mfoo\x1b[0m\r\n";
    receive(repeated, 11);
    echo(&t.screen, b"f");
    echo(&t.screen, b"oo");
    t.set_serial_timestamps(true);
    assert_eq!(&t.snapshot().serial_timestamps[..2], &[Some(11), None]);
    echo(&t.screen, b"\r\n");
    receive(b"done\r\n", 22);
    receive(b"123456789012345678901\r\n", 33);
    echo(&t.screen, b"123456789012345678901\r\n");
    receive(b"after", 44);
    let frame = t.snapshot();
    assert_eq!(
        frame.serial_timestamps,
        [Some(22), Some(33), None, None, None, Some(44)]
    );
    assert_eq!(log.since(0).lines.len(), 3);
    t.screen.term.lock().scroll_display(crate::Scroll::Delta(2));
    let back = t.snapshot();
    assert_eq!(
        back.serial_timestamps,
        [Some(11), None, Some(22), Some(33), None, None]
    );
    t.set_serial_timestamps(false);
    assert_eq!(back.lines, t.snapshot().lines);

    // An incoming line that shared a row with echo must not shift the
    // timestamp of an earlier incoming line with identical text.
    t.screen.term.lock().scroll_display(crate::Scroll::Bottom);
    receive(b"\r\nfoo\r\n", 55);
    echo(&t.screen, b"f");
    receive(b"foo\r\n", 66);
    t.set_serial_timestamps(true);
    assert_eq!(&t.snapshot().serial_timestamps[3..5], &[Some(55), None]);
}

#[test]
fn non_serial_terminal_supports_lazy_live_timestamps() {
    let size = Size(80, 6);
    let (sender, _rx) = sync_channel(8);
    let input = Input {
        sender,
        pending: Arc::default(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let screen = Screen::new(size, &input, notify);
    let t = Terminal {
        screen,
        master: Arc::default(),
        remote: Arc::default(),
        killer: None,
        input,
        wakeups,
        size,
    };
    assert!(!t.serial_timestamps());
    assert!(t.session_log().is_none());
    t.set_serial_timestamps(true);
    assert!(t.serial_timestamps());
    let log = t.session_log().expect("timestamp toggle enables log tap");
    let mut parser: crate::Processor = crate::Processor::default();
    let mut feed = |data: &[u8], ms: u64| {
        parser.advance(&mut *t.screen.term.lock(), data);
        log.receive_at(data, ms);
    };
    feed(b"hello ssh\r\n", 1001);
    feed(b"second line", 2002);
    let frame = t.snapshot();
    assert_eq!(&frame.serial_timestamps[..2], &[Some(1001), Some(2002)]);
    t.set_serial_timestamps(false);
    assert!(t.snapshot().serial_timestamps.is_empty());
}

#[test]
fn baud_presets_include_mtk_1m_and_rk() {
    let find = |baud: u32| SERIAL_BAUD_PRESETS.iter().find(|p| p.baud == baud);
    assert_eq!(find(921_600).map(|p| p.tag), Some(Some("MTK")));
    assert_eq!(find(1_000_000).map(|p| p.tag), Some(None));
    assert_eq!(find(1_500_000).map(|p| p.tag), Some(Some("RK")));
}

#[test]
fn validate_baud_enforces_exact_range() {
    for valid in [50, 921_600, 1_000_000, 1_500_000, 12_000_000] {
        assert!(validate_baud(valid).is_ok(), "{valid}");
    }
    for invalid in [0, 49, 12_000_001] {
        assert!(validate_baud(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn serial_control_baud_updates_live_and_offline_and_ignores_unchanged() {
    let (t, _) = test_session();
    let link = t.screen.serial.get().unwrap();
    assert_eq!(t.serial_config().unwrap().baud, 115_200);
    assert_eq!(link.state.lock().pending_baud, None);

    // Reject invalid baud without mutating config or scheduling an update.
    assert!(t.serial_control(SerialControl::Baud(49)).is_err());
    assert!(t.serial_control(SerialControl::Baud(12_000_001)).is_err());
    assert_eq!(t.serial_config().unwrap().baud, 115_200);
    assert_eq!(link.state.lock().pending_baud, None);

    // Unchanged baud is a no-op.
    t.serial_control(SerialControl::Baud(115_200)).unwrap();
    assert_eq!(link.state.lock().pending_baud, None);
    assert!(link.take_notice().is_none());

    // Connected change schedules pending_baud without disconnecting.
    let gen_before = t.serial_generation();
    t.serial_control(SerialControl::Baud(1_500_000)).unwrap();
    assert_eq!(t.serial_state(), Some(SerialState::Connected));
    assert_eq!(t.serial_generation(), gen_before);
    assert_eq!(t.serial_config().unwrap().baud, 1_500_000);
    assert_eq!(link.state.lock().pending_baud, Some(1_500_000));

    // Offline change updates config immediately with notice and clears pending_baud.
    t.serial_control(SerialControl::Disconnect).unwrap();
    let _ = link.take_notice();
    t.serial_control(SerialControl::Baud(921_600)).unwrap();
    assert_eq!(t.serial_state(), Some(SerialState::Disconnected));
    assert_eq!(t.serial_config().unwrap().baud, 921_600);
    assert_eq!(link.state.lock().pending_baud, None);
    assert!(link.take_notice().unwrap().contains("921600"));

    // Waiting state also updates config immediately for the next reconnect attempt.
    t.serial_control(SerialControl::Reconnect).unwrap();
    let _ = link.take_notice();
    t.serial_control(SerialControl::Baud(1_000_000)).unwrap();
    assert_eq!(t.serial_state(), Some(SerialState::Waiting));
    assert_eq!(t.serial_config().unwrap().baud, 1_000_000);
    assert_eq!(link.state.lock().pending_baud, None);
    assert!(link.take_notice().unwrap().contains("1000000"));
}

#[test]
fn sync_baud_applies_live_or_falls_back_to_immediate_reopen() {
    #[derive(Default)]
    struct BaudDevice {
        applied: Mutex<Vec<u32>>,
        fail: bool,
    }
    impl Write for BaudDevice {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl DeviceWriter for BaudDevice {
        fn set_line(&self, _: SerialControl) -> io::Result<()> {
            Ok(())
        }
        fn set_baud(&self, baud: u32) -> io::Result<()> {
            self.applied.lock().push(baud);
            if self.fail {
                Err(ErrorKind::Unsupported.into())
            } else {
                Ok(())
            }
        }
    }

    let (t, _) = test_session();
    let link = t.screen.serial.get().unwrap();
    let log = t.serial_log().unwrap();
    log.export(io::sink(), true, false, String::new()).unwrap();
    t.set_serial_timestamps(true);
    t.serial_control(SerialControl::LocalEcho(true)).unwrap();
    let gen0 = t.serial_generation().unwrap();

    // Live reconfiguration succeeds in place.
    let live = BaudDevice::default();
    let mut block = write_block(&t.serial_config().unwrap());
    t.serial_control(SerialControl::Baud(1_500_000)).unwrap();
    sync_baud(&live, &t.screen, link, &mut block);
    assert_eq!(*live.applied.lock(), [1_500_000]);
    assert_eq!(link.state.lock().pending_baud, None);
    assert_eq!(t.serial_state(), Some(SerialState::Connected));
    assert_eq!(t.serial_generation(), Some(gen0));
    assert_eq!(block, write_block(&t.serial_config().unwrap()));
    assert!(link.take_notice().unwrap().contains("已切换波特率 1500000"));
    assert!(log.recording() && t.serial_timestamps() && t.serial_config().unwrap().local_echo);

    // Unsupported live change triggers immediate reopen without ending session/log.
    let failing = BaudDevice {
        applied: Mutex::default(),
        fail: true,
    };
    t.serial_control(SerialControl::Baud(921_600)).unwrap();
    sync_baud(&failing, &t.screen, link, &mut block);
    assert_eq!(*failing.applied.lock(), [921_600]);
    assert_eq!(link.state.lock().pending_baud, None);
    assert_eq!(t.serial_state(), Some(SerialState::Waiting));
    assert!(link.state.lock().immediate);
    assert_ne!(t.serial_generation(), Some(gen0));
    assert!(link.take_notice().unwrap().contains("921600"));
    assert!(!t.exited() && log.recording() && t.serial_timestamps());
    assert!(t.serial_config().unwrap().local_echo);
}
