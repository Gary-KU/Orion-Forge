//! GPUI on Windows invalidates each window from its VSync thread. A quiet
//! terminal can otherwise wait an entire refresh before the first WM_PAINT.
//! Invalidate asynchronously on the leading edge only. GPUI still decides
//! whether to draw, owns presentation and coalesces the whole window.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic, IsWindowVisible},
};

pub(crate) struct OutputPaint {
    hwnd: isize,
    last: Option<Instant>,
}

impl OutputPaint {
    pub(crate) fn new(window: &gpui::Window) -> Self {
        let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
            _ => 0,
        };
        Self { hwnd, last: None }
    }

    fn leading(&mut self, now: Instant) -> bool {
        // Restart the quiet period on *every* wake, including suppressed ones.
        self.last
            .replace(now)
            .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(20))
    }

    pub(crate) fn wake(&mut self) {
        if self.hwnd == 0 || !self.leading(Instant::now()) {
            return;
        }
        let window = self.hwnd as HWND;
        let mut owner = 0;
        // SAFETY: window is the borrowed top-level HWND of this workspace.
        // User32 validates it. Never pass a null HWND (all windows), draw
        // synchronously, erase the background, or wake a hidden window.
        unsafe {
            GetWindowThreadProcessId(window, &mut owner);
            if owner == std::process::id() && IsWindowVisible(window) != 0 && IsIconic(window) == 0
            {
                InvalidateRect(window, std::ptr::null(), 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_output_never_requests_extra_frames_after_the_first() {
        let mut gate = OutputPaint {
            hwnd: 0,
            last: None,
        };
        let mut now = Instant::now();
        assert!(gate.leading(now));
        for _ in 0..1000 {
            now += Duration::from_millis(16);
            assert!(!gate.leading(now));
        }
        assert!(gate.leading(now + Duration::from_millis(25)));
    }
}
