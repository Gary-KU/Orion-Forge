//! Opt-in native regression. Only message windows owned by the freshly
//! spawned fixture. Physical mouse capture is covered by caption_probe.
//! No global mouse input, live profile or SSH session.
#![cfg(windows)]
use std::{
    cell::Cell,
    mem::size_of,
    os::windows::process::CommandExt,
    process::{Child, Command},
    sync::Mutex,
    thread::sleep,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::*,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn SetThreadDpiAwarenessContext(context: isize) -> isize;
}

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        // The test owns this isolated instance, including after an assertion.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct OwnedWindow {
    pid: u32,
    hwnd: HWND,
    stage: Cell<&'static str>,
}
unsafe extern "system" fn find(hwnd: HWND, arg: LPARAM) -> i32 {
    // SAFETY: EnumWindows calls this synchronously and passes the address below.
    unsafe {
        let target = &mut *(arg as *mut OwnedWindow);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == target.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            target.hwnd = hwnd;
            return 0;
        }
    }
    1
}
fn packed(x: i32, y: i32) -> LPARAM {
    (((y as u16 as u32) << 16) | x as u16 as u32) as LPARAM
}
impl OwnedWindow {
    fn thread(&self) -> u32 {
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(self.hwnd, &mut pid) };
        assert_eq!(pid, self.pid);
        tid
    }
    fn send(&self, msg: u32, wp: usize, lp: LPARAM) -> usize {
        self.thread();
        let mut result = 0;
        assert_ne!(
            unsafe {
                SendMessageTimeoutW(self.hwnd, msg, wp, lp, SMTO_ABORTIFHUNG, 1800, &mut result)
            },
            0
        );
        result
    }
    // Feed GPUI a mouse move first. Its Windows hit-test callback reads
    // the hitbox under the last pointer position.
    #[track_caller]
    fn hit(&self, x: i32, y: i32, expected: u32) -> LPARAM {
        self.thread();
        let mut info = WINDOWINFO {
            cbSize: size_of::<WINDOWINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(unsafe { GetWindowInfo(self.hwnd, &mut info) }, 0);
        let r = info.rcClient;
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.;
        let dx = (x as f32 * scale).round() as i32;
        let local = if x < 0 { r.right - r.left + dx } else { dx };
        let dy = (y as f32 * scale).round() as i32;
        let at = packed(r.left + local, r.top + dy);
        self.send(WM_MOUSEMOVE, 0, packed(local, dy));
        let hit = self.send(WM_NCHITTEST, 0, at);
        assert_eq!(
            hit,
            expected as usize,
            "stage={} pid={} point=({x},{y}) client_px=({local},{dy}) size_px={}x{} scale={scale}",
            self.stage.get(),
            self.pid,
            r.right - r.left,
            r.bottom - r.top
        );
        at
    }
    fn resize_navigation(&self) {
        self.thread();
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.;
        let at = |x: f32| packed((x * scale).round() as i32, (230. * scale).round() as i32);
        self.send(WM_MOUSEMOVE, 0, at(300.));
        self.send(WM_LBUTTONDOWN, 1, at(300.));
        sleep(Duration::from_millis(130));
        self.send(WM_MOUSEMOVE, 1, at(410.));
        sleep(Duration::from_millis(130));
        self.send(WM_LBUTTONUP, 0, at(410.));
        sleep(Duration::from_millis(130));
        self.stage.set("drag 300 -> 410");
        self.hit(350, 20, HTCAPTION);
        self.hit(390, 20, HTCLIENT);
        self.hit(520, 20, HTCLIENT);
        let click = |x: f32, y: f32| {
            let pos = packed((x * scale).round() as i32, (y * scale).round() as i32);
            self.send(WM_MOUSEMOVE, 0, pos);
            self.send(WM_LBUTTONDOWN, 1, pos);
            self.send(WM_LBUTTONUP, 0, pos);
            sleep(Duration::from_millis(180));
        };
        click(390., 20.); // collapse the drawer, leaving the activity rail
        self.stage.set("collapse resized drawer");
        self.hit(100, 20, HTCLIENT);
        self.hit(350, 20, HTCAPTION);
        click(26., 80.); // sessions icon opens the drawer at its remembered width
        self.stage.set("reopen resized drawer");
        self.hit(100, 20, HTCAPTION);
        self.hit(520, 20, HTCLIENT);
        eprintln!("sidebar_drag=300->410 drawer_and_tab_relocated=true collapse_reopen=true");
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop and temporarily creates two isolated windows"]
fn caption_regions_double_click_and_navigation_resize() {
    let mut all_ok = true;
    with_windows(&[true, false], |w, welcome| {
        w.hit(-22, 16, HTCLOSE);
        w.hit(-68, 16, HTMAXBUTTON);
        w.hit(-114, 16, HTMINBUTTON);
        if !welcome {
            w.hit(26, 20, HTCLIENT); // application menu
            w.hit(100, 20, HTCAPTION); // drawer title
            w.hit(278, 20, HTCLIENT); // collapse button
            w.hit(350, 20, HTCLIENT); // active tab
            w.hit(520, 20, HTCAPTION); // free tail, before resizing
            w.hit(690, 55, HTCLIENT); // terminal below the single row
        }
        let point = w.hit(690, 16, HTCAPTION);
        w.send(WM_NCLBUTTONDBLCLK, HTCAPTION as usize, point);
        sleep(Duration::from_millis(320));
        let maxed = unsafe { IsZoomed(w.hwnd) != 0 };
        let mut restored = false;
        if maxed {
            w.stage.set("maximized");
            let point = w.hit(690, 16, HTCAPTION);
            w.send(WM_NCLBUTTONDBLCLK, HTCAPTION as usize, point);
            sleep(Duration::from_millis(320));
            restored = unsafe { IsZoomed(w.hwnd) == 0 };
        }
        eprintln!("welcome={welcome} double_click_max={maxed} restored={restored}");
        all_ok &= maxed && restored;
        if !welcome && restored {
            w.resize_navigation();
        }
    });
    assert!(all_ok, "native caption actions were intercepted");
}

#[test]
#[ignore = "requires an interactive Windows desktop and one isolated local window"]
fn immediate_sidebar_release_outside_grip_keeps_caption_and_tabs_interactive() {
    with_windows(&[false], |w, _| {
        w.hit(350, 20, HTCLIENT);
        w.hit(520, 20, HTCAPTION);
        let scale = unsafe { GetDpiForWindow(w.hwnd) } as f32 / 96.;
        let at = |x: f32, y: f32| packed((x * scale).round() as i32, (y * scale).round() as i32);
        let release = |from: f32, to: f32, y: f32| {
            w.send(WM_MOUSEMOVE, 0, at(from, 230.));
            // No drag move or sleep between down and up. The release itself
            // must commit the width, even outside the original grip.
            w.send(WM_LBUTTONDOWN, 1, at(from, 230.));
            w.send(WM_LBUTTONUP, 0, at(to, y));
            sleep(Duration::from_millis(130));
        };
        w.stage.set("immediate release over title 300 -> 410");
        release(300., 410., 20.);
        w.hit(350, 20, HTCAPTION);
        w.hit(390, 20, HTCLIENT);
        w.hit(520, 20, HTCLIENT);
        w.stage.set("immediate release over drawer 410 -> 300");
        release(410., 300., 230.);
        w.hit(100, 20, HTCAPTION);
        w.hit(278, 20, HTCLIENT);
        w.hit(350, 20, HTCLIENT);
        w.hit(520, 20, HTCAPTION);
    });
}

fn with_windows(cases: &[bool], mut check: impl FnMut(&OwnedWindow, bool)) {
    // Windows capture is shared by the interactive desktop. Avoid running
    // the two fixtures' pointer sequences concurrently under libtest.
    static DESKTOP: Mutex<()> = Mutex::new(());
    let _guard = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: only this dedicated test thread changes DPI context.
    let previous = unsafe { SetThreadDpiAwarenessContext(-4) };
    let binary = std::env::var_os("FORGETERM_TEST_CAPTION_EXE")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_forgeterm").into());
    for &welcome in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut child = Fixture(
            Command::new(&binary)
                .current_dir(temp.path())
                .env("FORGETERM_CONFIG_DIR", temp.path().join("profile"))
                .arg(if welcome {
                    "--welcome"
                } else {
                    "--caption-test-local"
                })
                .creation_flags(0x08000000)
                .spawn()
                .unwrap(),
        );
        let mut w = OwnedWindow {
            pid: child.0.id(),
            hwnd: std::ptr::null_mut(),
            stage: Cell::new(if welcome { "welcome" } else { "local" }),
        };
        for _ in 0..150 {
            unsafe {
                EnumWindows(Some(find), &mut w as *mut _ as LPARAM);
            }
            if !w.hwnd.is_null() {
                break;
            }
            sleep(Duration::from_millis(40));
        }
        assert!(!w.hwnd.is_null());
        sleep(Duration::from_millis(650));
        check(&w, welcome);
        w.send(WM_CLOSE, 0, 0);
        // Give the app a chance to close the PTY before dropping its working
        // directory. On Windows an exiting shell can still hold the directory.
        for _ in 0..50 {
            if child.0.try_wait().unwrap().is_some() {
                break;
            }
            sleep(Duration::from_millis(20));
        }
        drop(child);
        let cwd = temp.path().to_owned();
        if let Err(error) = temp.close() {
            // Only retry removal of the empty test directory, never a tree.
            for _ in 0..50 {
                if !cwd.exists() || std::fs::remove_dir(&cwd).is_ok() {
                    break;
                }
                sleep(Duration::from_millis(20));
            }
            assert!(!cwd.exists(), "test directory still in use: {error}");
        }
    }
    if previous != 0 {
        unsafe {
            SetThreadDpiAwarenessContext(previous);
        }
    }
}
