//! Opt-in real-console test. Run the same binary with and without the bundled
//! ConPTY pair. Only the private child's console receives input or mode changes.
use super::host;
use crate::Terminal;
use std::{
    env,
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::HANDLE, System::Console::*};

const CHILD: &str = "__forge_private_conpty_probe__";
const PASTE: &str = "paste 0123";
const SIZE: (i16, i16) = (103, 29);
const TICK: Duration = Duration::from_millis(5);
const STEPS: [&str; 6] = ["keys", "arrows", "ctrl-left", "paste", "resize", "dsr"];

// Legacy console clients expect virtual keys, not a literal string of CSI
// bytes. Distinguish them even if a raw VT reader would see identical bytes.
#[derive(Debug, PartialEq)]
enum Key {
    Char(u16),
    Arrow(u16, bool),
}

fn receive(input: HANDLE, expected: &[Key]) -> &'static str {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut keys = Vec::new();
    while Instant::now() < deadline {
        let mut events = [INPUT_RECORD::default(); 32];
        let mut count = 0;
        // SAFETY: this is the only reader in the child. The event buffer has
        // capacity for the requested count and only initialized slots are read.
        unsafe {
            if GetNumberOfConsoleInputEvents(input, &mut count) == 0 {
                return "io-error";
            }
            if count == 0 {
                thread::sleep(TICK);
                continue;
            }
            if ReadConsoleInputW(input, events.as_mut_ptr(), events.len() as u32, &mut count) == 0 {
                return "io-error";
            }
            for record in &events[..count as usize] {
                if u32::from(record.EventType) != KEY_EVENT {
                    continue;
                }
                let key = record.Event.KeyEvent;
                if key.bKeyDown == 0 {
                    continue;
                }
                let ch = key.uChar.UnicodeChar;
                let ctrl = key.dwControlKeyState & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0;
                for _ in 0..key.wRepeatCount {
                    match key.wVirtualKeyCode {
                        vk @ (0x25 | 0x27) => keys.push(Key::Arrow(vk, ctrl)),
                        _ if ch != 0 => keys.push(Key::Char(ch)),
                        _ => (),
                    }
                }
            }
        }
        if keys.len() >= expected.len() {
            return if keys == expected { "ok" } else { "mismatch" };
        }
    }
    "timeout"
}

fn chars(text: &str) -> Vec<Key> {
    text.encode_utf16().map(Key::Char).collect()
}

fn resized(output: HANDLE) -> &'static str {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    while Instant::now() < deadline {
        // SAFETY: valid writable structure and the child's console handle.
        if unsafe { GetConsoleScreenBufferInfo(output, &mut info) } == 0 {
            return "io-error";
        }
        let r = info.srWindow;
        if (r.Right - r.Left + 1, r.Bottom - r.Top + 1) == SIZE {
            return "ok";
        }
        thread::sleep(TICK);
    }
    "timeout"
}

#[test]
#[ignore = "private child of conpty_flags_compatibility"]
fn console_child() {
    // --ignored by itself must never affect a developer's real console.
    if !env::args().any(|arg| arg == CHILD) {
        return;
    }
    // SAFETY: inherited handles belong to this private ConPTY only. All
    // writable arguments are initialized stack values with the Win32 ABI.
    let (input, output) = unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        assert_ne!(GetConsoleMode(output, &mut mode), 0);
        assert_ne!(
            SetConsoleMode(
                output,
                mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING
            ),
            0
        );
        assert_ne!(SetConsoleMode(input, 0), 0);
        (input, output)
    };

    for step in STEPS {
        println!("\r\nFT-{step}-ready|");
        let result = match step {
            "keys" => receive(input, &chars("az09")),
            "arrows" => receive(input, &[Key::Arrow(0x25, false), Key::Arrow(0x27, false)]),
            "ctrl-left" => receive(input, &[Key::Arrow(0x25, true)]),
            "paste" => receive(input, &chars(PASTE)),
            "resize" => resized(output),
            "dsr" => {
                // SAFETY: only this child's console is switched to VT input.
                assert_ne!(
                    unsafe { SetConsoleMode(input, ENABLE_VIRTUAL_TERMINAL_INPUT) },
                    0
                );
                print!("\x1b[4;9H\x1b[6n");
                io::stdout().flush().unwrap();
                receive(input, &chars("\x1b[4;9R"))
            }
            _ => unreachable!(),
        };
        println!("\r\nFT-{step}={result}|");
    }
}

fn wait_for(term: &Terminal, prefix: &str) -> Result<String, &'static str> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        // PTY reads may split a status, and CUP may leave trailing cells.
        let exited = term.exited();
        for row in term.recent_rows() {
            if let Some((_, tail)) = row.split_once(prefix)
                && let Some((status, _)) = tail.split_once('|')
            {
                return Ok(status.to_owned());
            }
        }
        if exited {
            return Err("child-exited");
        }
        thread::sleep(TICK);
    }
    Err("timeout")
}

fn probe(flags: u32) -> Result<Vec<String>, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let module = module_path!().split_once("::").unwrap().1;
    let args = [
        "--exact".into(),
        format!("{module}::console_child"),
        "--ignored".into(),
        "--nocapture".into(),
        "--test-threads=1".into(),
        "--skip".into(),
        CHILD.into(),
    ];
    let mut term = host::with_test_flags(flags, || {
        Terminal::spawn(exe.to_str().unwrap(), &args, exe.parent().unwrap(), 90, 24)
    })?;
    {
        // A loaded DLL alone cannot prove that the bundled host started.
        let guard = term.master.lock().unwrap();
        let master: &dyn portable_pty::MasterPty = guard.as_deref().unwrap();
        let actual = master.downcast_ref::<super::Master>().unwrap();
        if !std::ptr::eq(actual.api, host::modern().unwrap_or(&host::SYSTEM)) {
            return Err("unexpected OS fallback".into());
        }
    }
    let mut results = Vec::new();
    for step in STEPS {
        wait_for(&term, &format!("FT-{step}-ready")).map_err(|e| format!("{step} ready: {e}"))?;
        let sent = match step {
            "keys" => term.send(b"az09"),
            "arrows" => term.send(b"\x1b[D\x1b[C"),
            "ctrl-left" => term.send(b"\x1b[1;5D"),
            "paste" => term.paste(PASTE, false).is_ok(),
            "resize" => {
                term.resize(SIZE.0 as u16, SIZE.1 as u16);
                true
            }
            "dsr" => true, // Only the console host or ForgeTerm may reply.
            _ => unreachable!(),
        };
        if !sent {
            return Err(format!("{step} input rejected"));
        }
        let status = wait_for(&term, &format!("FT-{step}=")).map_err(|e| format!("{step}: {e}"))?;
        results.push(format!("{step}={status}"));
    }
    Ok(results)
}

#[test]
#[ignore = "real ConPTY comparison; run with --ignored --nocapture"]
fn conpty_flags_compatibility() {
    let backend = if host::bundled() { "bundled" } else { "system" };
    let mut production_ok = false;
    for flags in [0, 4, 7] {
        let summary = match probe(flags) {
            Ok(results) => {
                if flags == 0 {
                    production_ok = results.iter().all(|s| s.ends_with("=ok"));
                }
                results.join(" ")
            }
            Err(e) => format!("probe failed: {e}"),
        };
        eprintln!("ConPTY host={backend} flags={flags} {summary}");
    }
    assert!(
        production_ok,
        "production ConPTY flags=0 failed ({backend})"
    );
}

#[test]
fn pipe_capacity_and_non_inheritable_handles() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT},
        System::Pipes::GetNamedPipeInfo,
    };
    let (r, w) = super::pipe().unwrap();
    let (mut inbound, mut outbound) = (0, 0);
    for file in [&r, &w] {
        let mut flags = 0;
        // SAFETY: both owned pipe handles are live and the flags are writable.
        assert_ne!(
            unsafe { GetHandleInformation(file.as_raw_handle(), &mut flags) },
            0
        );
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
    }
    // SAFETY: the two output pointers are initialized and disjoint.
    let ok = unsafe {
        GetNamedPipeInfo(
            r.as_raw_handle(),
            std::ptr::null_mut(),
            &mut outbound,
            &mut inbound,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0);
    eprintln!(
        "ConPTY pipe requested={} in={inbound} out={outbound}",
        super::PIPE_BYTES
    );
    assert!(inbound.max(outbound) >= super::PIPE_BYTES);
}

#[test]
fn drop_reaps_a_running_console_and_closes_the_reader() {
    let exe = std::path::PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
    let term = Terminal::spawn(
        exe.to_str().unwrap(),
        &["/d".into()],
        &env::current_dir().unwrap(),
        90,
        24,
    )
    .unwrap();
    let screen = std::sync::Arc::downgrade(&term.screen);
    let master = term.master.clone();
    drop(term);
    let deadline = Instant::now() + Duration::from_secs(8);
    while master.lock().unwrap().is_some() || screen.strong_count() > 0 {
        assert!(Instant::now() < deadline, "leaked master or live reader");
        thread::sleep(TICK);
    }
}

#[test]
fn exited_tab_keeps_scrollback_without_keeping_writer_alive() {
    let exe = std::path::PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
    let mut term = Terminal::spawn(
        exe.to_str().unwrap(),
        &["/d".into()],
        &env::current_dir().unwrap(),
        90,
        24,
    )
    .unwrap();
    // Only the writer drops its pending counter while we retain the tab.
    // Poll its ownership without waking a stranded receiver from this test.
    let holders = std::sync::Arc::strong_count(&term.input.pending);
    assert!(term.send(b"echo retains-output\rexit\r"));
    let deadline = Instant::now() + Duration::from_secs(8);
    while !term.exited()
        || term.master.lock().unwrap().is_some()
        || std::sync::Arc::strong_count(&term.input.pending) >= holders
    {
        assert!(
            Instant::now() < deadline,
            "writer failed to leave after EOF"
        );
        thread::sleep(TICK);
    }
    let rows = term.recent_rows();
    assert!(
        rows.iter().any(|line| line.trim() == "retains-output"),
        "{rows:?}"
    );
}
