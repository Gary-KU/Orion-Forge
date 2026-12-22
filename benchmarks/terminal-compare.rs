//! Standalone Windows PTY probe. Build with rustc. See terminal-comparison.md.
use std::{
    env,
    fs::File,
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Event {
    kind: u32,
    down: i32,
    repeat: u16,
    key: u16,
    scan: u16,
    ch: u16,
    control: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn FreeConsole() -> i32;
    fn AttachConsole(pid: u32) -> i32;
    fn GetConsoleProcessList(ids: *mut u32, n: u32) -> u32;
    fn WriteConsoleInputW(input: isize, events: *const Event, n: u32, num: *mut u32) -> i32;
    fn GetStdHandle(k: u32) -> isize;
    fn GetConsoleMode(h: isize, mode: *mut u32) -> i32;
    fn SetConsoleMode(h: isize, mode: u32) -> i32;
    fn GetConsoleScreenBufferInfo(h: isize, data: *mut i16) -> i32;
    fn WriteFile(h: isize, data: *const u8, n: u32, written: *mut u32, overlapped: isize) -> i32;
    fn GetNumberOfConsoleInputEvents(h: isize, n: *mut u32) -> i32;
    fn ReadConsoleInputW(h: isize, ev: *mut Event, n: u32, num: *mut u32) -> i32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn GetWindowRect(hwnd: isize, r: *mut Rect) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, dc: isize) -> i32;
    fn WindowFromPoint(p: Point) -> isize;
    fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    fn SetProcessDPIAware() -> i32;
    fn SetWindowPos(window: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32)
    -> i32;
    fn IsIconic(window: isize) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetPixel(h: isize, x: i32, y: i32) -> u32;
}

fn check(ret: i32) -> io::Result<()> {
    if ret == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn dispatch(args: &[String]) -> io::Result<()> {
    let shell: u32 = args[2].parse().unwrap();
    let gui: u32 = args[3].parse().unwrap();
    let hwnd: isize = args[4].parse().unwrap();
    let mut owner = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut owner);
    }
    assert_eq!(owner, gui);
    let exe = env::current_exe()?;
    let path = exe.to_str().unwrap();
    let run = &args[5];
    assert!(!path.contains(['%', '!', '"', '\n', '\r']));
    assert!(run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let command = format!("\"{path}\" run {hwnd} {run} {gui}\r");
    let mut events = Vec::new();
    for ch in command.encode_utf16() {
        for down in [1, 0] {
            events.push(Event {
                kind: 1,
                down,
                repeat: 1,
                key: if ch == 13 { 13 } else { 0 },
                ch,
                ..Default::default()
            });
        }
    }
    // Only the private CMD launched by the driver, never global keyboard input.
    unsafe {
        FreeConsole();
        check(AttachConsole(shell)).map_err(|e| io::Error::other(format!("AttachConsole: {e}")))?;
        let mut ids = [0; 4];
        let n = GetConsoleProcessList(ids.as_mut_ptr(), 4) as usize;
        let agent = args.get(6).and_then(|s| s.parse::<u32>().ok());
        let matches = n <= ids.len()
            && ids[..n].contains(&shell)
            && ids[..n].contains(&std::process::id())
            && ids[..n]
                .iter()
                .all(|&id| id == shell || id == std::process::id() || Some(id) == agent);
        assert!(matches, "unexpected console members n={n} {ids:?}");
        let mut count = 0;
        use std::os::windows::io::AsRawHandle;
        let input = File::options().read(true).write(true).open("CONIN$")?;
        check(WriteConsoleInputW(
            input.as_raw_handle() as isize,
            events.as_ptr(),
            events.len() as u32,
            &mut count,
        ))
        .map_err(|e| io::Error::other(format!("WriteConsoleInputW: {e}")))?;
        assert_eq!(count, events.len() as u32);
        FreeConsole();
    }
    Ok(())
}

struct Console {
    input: isize,
    output: isize,
    input_mode: u32,
    output_mode: u32,
}
impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.send(b"\x1b[0m\x1b[?25h\x1b[2J\x1b[H");
        unsafe {
            SetConsoleMode(self.output, self.output_mode);
            SetConsoleMode(self.input, self.input_mode);
        }
    }
}
impl Console {
    fn open() -> io::Result<Self> {
        unsafe {
            let mut c = Self {
                input: GetStdHandle(-10i32 as u32),
                output: GetStdHandle(-11i32 as u32),
                input_mode: 0,
                output_mode: 0,
            };
            check(GetConsoleMode(c.output, &mut c.output_mode))?;
            check(GetConsoleMode(c.input, &mut c.input_mode))?;
            check(SetConsoleMode(c.output, c.output_mode | 5))?;
            check(SetConsoleMode(c.input, (c.input_mode & !6) | 512))?;
            Ok(c)
        }
    }
    fn size(&self) -> io::Result<(usize, usize)> {
        let mut info = [0i16; 11];
        unsafe {
            check(GetConsoleScreenBufferInfo(self.output, info.as_mut_ptr()))?;
        }
        Ok((
            (info[7] - info[5] + 1) as usize,
            (info[8] - info[6] + 1) as usize,
        ))
    }
    fn send(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let mut n = 0;
            unsafe {
                check(WriteFile(
                    self.output,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    &mut n,
                    0,
                ))?;
            }
            if n == 0 {
                return Err(io::Error::other("zero-length console write"));
            }
            bytes = &bytes[n as usize..];
        }
        Ok(())
    }
    fn response(&self) -> io::Result<Option<u128>> {
        self.send(b"\x1b[4;9H")?;
        let expected = b"\x1b[4;9R";
        let mut offset = 0;
        let start = Instant::now();
        self.send(b"\x1b[6n")?;
        let mut events = [Event::default(); 32];
        while start.elapsed() < Duration::from_millis(250) {
            let mut n = 0;
            unsafe {
                check(GetNumberOfConsoleInputEvents(self.input, &mut n))?;
                if n == 0 {
                    thread::yield_now();
                    continue;
                }
                check(ReadConsoleInputW(
                    self.input,
                    events.as_mut_ptr(),
                    events.len() as u32,
                    &mut n,
                ))?;
            }
            for e in &events[..n as usize] {
                if e.kind != 1 || e.down == 0 || e.ch == 0 {
                    continue;
                }
                if e.ch != expected[offset] as u16 {
                    return Ok(None);
                }
                offset += 1;
                if offset == expected.len() {
                    return Ok(Some(start.elapsed().as_micros()));
                }
            }
        }
        Ok(None)
    }
}

struct Screen {
    window: isize,
    dc: isize,
    at: Point,
}
impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(0, self.dc);
        }
    }
}
impl Screen {
    fn new(window: isize) -> io::Result<Self> {
        let mut r = Rect::default();
        unsafe {
            SetProcessDPIAware();
            check(GetWindowRect(window, &mut r))?;
            Ok(Self {
                window,
                dc: GetDC(0),
                at: Point {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                },
            })
        }
    }
    fn pixel(&self) -> Option<u32> {
        unsafe {
            if GetAncestor(WindowFromPoint(self.at), 2) != self.window {
                return None;
            }
            let color = GetPixel(self.dc, self.at.x, self.at.y);
            (color != u32::MAX).then_some(color)
        }
    }
    fn await_color(&self, expected: u32, start: Instant) -> Option<u128> {
        while start.elapsed() < Duration::from_secs(10) {
            if self.pixel()? == expected {
                return Some(start.elapsed().as_micros());
            }
            thread::yield_now();
        }
        None
    }
}

fn marker(color: u8, width: usize, height: usize) -> String {
    let mut cmd = format!("\x1b[0m\x1b[H\x1b[4{color}m");
    let blank = " ".repeat(60);
    let x = (width - 60) / 2 + 1;
    let y = (height - 10) / 2 + 1;
    for i in y..y + 10 {
        cmd.push_str(&format!("\x1b[{i:03};{x:03}H{blank}"));
    }
    cmd.push_str("\x1b[0m\x1b[H");
    cmd
}
fn batch(ansi: bool) -> Vec<u8> {
    let mut block = Vec::new();
    for i in 0..256 {
        let start = if ansi { "\x1b[32m" } else { "" };
        let end = if ansi { "\x1b[0m" } else { "" };
        let mut line = format!("{start} row {i:04}   drivers/gpu/drm/rockchip/vop.c:123: ");
        while line.len() + end.len() < 62 {
            line.push('x');
        }
        line.push_str(end);
        line.push_str("\r\n");
        assert_eq!(line.len(), 64);
        block.extend(line.as_bytes());
    }
    block
}
struct Visible(isize);
impl Drop for Visible {
    fn drop(&mut self) {
        unsafe {
            SetWindowPos(self.0, -2, 0, 0, 0, 0, 0x13);
        }
    }
}
fn run(hwnd: isize, run: &str, out: &mut File) -> io::Result<()> {
    let c = Console::open()?;
    unsafe {
        SetProcessDPIAware();
        if IsIconic(hwnd) != 0 {
            return Err(io::Error::other("window minimized"));
        }
        check(SetWindowPos(hwnd, -1, 100, 70, 1120, 680, 0x10))?;
    }
    let _visible = Visible(hwnd);
    thread::sleep(Duration::from_millis(350));
    let (width, height) = c.size()?;
    writeln!(out, "grid,{width},{height}")?;
    assert!((64..=500).contains(&width) && (10..=200).contains(&height));
    c.send(b"\x1b[?25l\x1b[0m\x1b[2J\x1b[H")?;
    for n in 0..31 {
        if let Some(t) = c.response()? {
            writeln!(out, "dsr,{n},{t}")?;
        } else {
            writeln!(out, "no-dsr")?;
            break;
        }
    }
    let screen = Screen::new(hwnd)?;
    writeln!(
        out,
        "center,{},{},{}",
        screen.at.x,
        screen.at.y,
        unsafe { GetAncestor(WindowFromPoint(screen.at), 2) } == hwnd
    )?;
    let markers = [marker(1, width, height), marker(2, width, height)];
    let mut colors = [None; 2];
    for i in [0, 1, 0, 1] {
        c.send(markers[i].as_bytes())?;
        thread::sleep(Duration::from_millis(220));
        let pixel = screen.pixel();
        writeln!(out, "calibrate,{i},{pixel:?}")?;
        if colors[i].is_some() && colors[i] != pixel {
            colors = [None; 2];
            break;
        }
        colors[i] = pixel;
    }
    let visible = colors[0].is_some() && colors[1].is_some() && colors[0] != colors[1];
    if visible {
        for i in 0..24 {
            thread::sleep(Duration::from_millis(24 + (i % 7) as u64));
            let start = Instant::now();
            c.send(markers[i % 2].as_bytes())?;
            let seen = screen.await_color(colors[i % 2].unwrap(), start);
            if let Some(t) = seen {
                writeln!(out, "paint,{i},{t}")?;
            } else {
                writeln!(out, "occluded")?;
                break;
            }
        }
    }
    let quick = run.starts_with("test");
    for ansi in [false, true] {
        let block = batch(ansi);
        let blocks = if quick { 4 } else { 64 };
        let label = if ansi { "ansi" } else { "ascii" };
        for i in 0..if quick { 1 } else { 4 } {
            c.send(markers[1].as_bytes())?;
            thread::sleep(Duration::from_millis(260));
            let valid = visible && screen.pixel() == colors[1];
            let start = Instant::now();
            for _ in 0..blocks {
                c.send(&block)?;
            }
            let written = start.elapsed().as_micros();
            c.send(markers[0].as_bytes())?;
            let paint = if valid {
                screen.await_color(colors[0].unwrap(), start)
            } else {
                None
            };
            writeln!(
                out,
                "{label},{i},{written},{},{},{}",
                paint.unwrap_or(0),
                blocks * block.len(),
                c.size()? == (width, height)
            )?;
            thread::sleep(Duration::from_millis(200));
        }
    }
    writeln!(out, "done")
}
fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args[1] == "dispatch" {
        return dispatch(&args);
    }
    assert_eq!(args[1], "run");
    let mut gui = 0;
    unsafe {
        GetWindowThreadProcessId(args[2].parse().unwrap(), &mut gui);
    }
    assert_eq!(gui, args[4].parse().unwrap());
    assert!(
        args[3]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    );
    let file = env::current_exe()?.with_file_name(format!("{}.csv", args[3]));
    let mut out = File::create_new(file)?;
    if let Err(e) = run(args[2].parse().unwrap(), &args[3], &mut out) {
        writeln!(out, "failed,{e}")?;
        return Err(e);
    }
    Ok(())
}
