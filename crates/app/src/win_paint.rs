//! GPUI on Windows invalidates each window from its VSync thread. A quiet
//! terminal can otherwise wait an entire refresh before the first WM_PAINT.
//! Issue at most one asynchronous invalidation per workspace render. GPUI
//! still decides whether to draw and owns presentation.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic, IsWindowVisible},
};

pub(crate) struct OutputPaint {
    hwnd: isize,
    pending: bool,
}

impl OutputPaint {
    pub(crate) fn new(window: &gpui::Window) -> Self {
        let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
            _ => 0,
        };
        Self {
            hwnd,
            pending: false,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.pending = false;
    }

    pub(crate) fn wake(&mut self) {
        self.request(|window| {
            let mut owner = 0;
            // SAFETY: request rejects the null HWND (all windows). User32
            // checks the borrowed workspace handle. Do not draw synchronously,
            // erase the background or wake an invisible/minimized window.
            unsafe {
                GetWindowThreadProcessId(window, &mut owner);
                owner == std::process::id()
                    && IsWindowVisible(window) != 0
                    && IsIconic(window) == 0
                    && InvalidateRect(window, std::ptr::null(), 0) != 0
            }
        });
    }

    fn request(&mut self, invalidate: impl FnOnce(HWND) -> bool) {
        if !self.pending && self.hwnd != 0 {
            // Hidden windows and failed requests must not consume the slot.
            self.pending = invalidate(self.hwnd as HWND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_panes_share_one_request_until_render() {
        let mut gate = OutputPaint {
            hwnd: 1,
            pending: false,
        };
        let mut calls = 0;
        for frame in 1..=1000 {
            for _pane in 0..4 {
                gate.request(|_| {
                    calls += 1;
                    true
                });
            }
            assert_eq!(calls, frame);
            gate.begin_frame();
            assert!(!gate.pending);
        }
    }

    #[test]
    fn output_after_snapshot_can_wake_again_without_a_quiet_period() {
        let mut gate = OutputPaint {
            hwnd: 1,
            pending: false,
        };
        gate.request(|_| true);
        gate.request(|_| panic!("duplicate before drawing"));
        gate.begin_frame();
        // A dirty edge raised after pull_frame is delivered on the next
        // foreground turn, even if packets were only microseconds apart.
        gate.request(|_| true);
        assert!(gate.pending);
        gate.request(|_| panic!("duplicate after drawing"));
        gate.begin_frame();
        gate.begin_frame();
        assert!(!gate.pending);
    }

    #[test]
    fn hidden_or_failed_request_can_retry_and_null_never_invalidates() {
        let mut gate = OutputPaint {
            hwnd: 0,
            pending: false,
        };
        gate.request(|_| panic!("null HWND would invalidate all windows"));
        gate.hwnd = 1;
        gate.request(|_| false);
        assert!(!gate.pending);
        gate.request(|_| true);
        assert!(gate.pending);
    }
}
