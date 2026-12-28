//! Opt-in local window screenshot capture for diagnostics.
use serde_json::Value;

#[cfg(windows)]
mod win {
    use super::Value;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetWindowDC, HBITMAP, HDC, HGDIOBJ,
        ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        PW_RENDERFULLCONTENT,
    };

    const SCREENSHOT_DIR: &str = "diag-screenshots";
    const MAX_SCREENSHOTS: usize = 10;

    // `windows_sys::Win32::Storage::Xps` is not enabled in crates/app/Cargo.toml.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn PrintWindow(hwnd: HWND, hdcblt: HDC, nflags: u32) -> i32;
    }

    struct WindowCandidate {
        pid: u32,
        best_hwnd: HWND,
        best_area: i64,
        width: i32,
        height: i32,
    }

    struct WindowDcGuard {
        hwnd: HWND,
        hdc: HDC,
    }

    impl Drop for WindowDcGuard {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(self.hwnd, self.hdc);
            }
        }
    }

    struct MemDcGuard(HDC);

    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }

    struct BitmapGuard(HBITMAP);

    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.0 as HGDIOBJ);
            }
        }
    }

    struct SelectedObjectGuard {
        hdc: HDC,
        prev: HGDIOBJ,
    }

    impl Drop for SelectedObjectGuard {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.hdc, self.prev);
            }
        }
    }

    unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        if lparam == 0 {
            return 0;
        }
        let state = unsafe { &mut *(lparam as *mut WindowCandidate) };
        let mut owner = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
        }
        if owner != state.pid {
            return 1;
        }
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return 1;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return 1;
        }
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        if width <= 0 || height <= 0 {
            return 1;
        }
        let area = i64::from(width) * i64::from(height);
        if area > state.best_area {
            state.best_hwnd = hwnd;
            state.best_area = area;
            state.width = width;
            state.height = height;
        }
        1
    }

    fn find_main_window() -> Option<(HWND, i32, i32)> {
        let mut state = WindowCandidate {
            pid: std::process::id(),
            best_hwnd: std::ptr::null_mut(),
            best_area: 0,
            width: 0,
            height: 0,
        };
        let ptr = (&mut state as *mut WindowCandidate) as LPARAM;
        unsafe {
            EnumWindows(Some(enum_window_proc), ptr);
        }
        if state.best_hwnd.is_null() {
            None
        } else {
            Some((state.best_hwnd, state.width, state.height))
        }
    }

    fn capture_bgra(hwnd: HWND, width: i32, height: i32) -> Result<Vec<u8>, String> {
        let byte_len = usize::try_from(width)
            .ok()
            .zip(usize::try_from(height).ok())
            .and_then(|(w, h)| w.checked_mul(h))
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "窗口尺寸无效或溢出".to_string())?;

        let raw_win_dc = unsafe { GetWindowDC(hwnd) };
        if raw_win_dc.is_null() {
            return Err("无法获取窗口绘图上下文 (GetWindowDC)".into());
        }
        let win_dc = WindowDcGuard {
            hwnd,
            hdc: raw_win_dc,
        };

        let raw_mem_dc = unsafe { CreateCompatibleDC(win_dc.hdc) };
        if raw_mem_dc.is_null() {
            return Err("无法创建内存绘图上下文 (CreateCompatibleDC)".into());
        }
        let mem_dc = MemDcGuard(raw_mem_dc);

        let raw_bitmap = unsafe { CreateCompatibleBitmap(win_dc.hdc, width, height) };
        if raw_bitmap.is_null() {
            return Err("无法创建截图位图 (CreateCompatibleBitmap)".into());
        }
        let bitmap = BitmapGuard(raw_bitmap);

        let prev_obj = unsafe { SelectObject(mem_dc.0, bitmap.0 as HGDIOBJ) };
        if prev_obj.is_null() {
            return Err("无法选入截图位图 (SelectObject)".into());
        }
        let _selected = SelectedObjectGuard {
            hdc: mem_dc.0,
            prev: prev_obj,
        };

        let printed = unsafe { PrintWindow(hwnd, mem_dc.0, PW_RENDERFULLCONTENT) } != 0;
        if !printed {
            let blitted =
                unsafe { BitBlt(mem_dc.0, 0, 0, width, height, win_dc.hdc, 0, 0, SRCCOPY) } != 0;
            if !blitted {
                return Err("PrintWindow 与 BitBlt 均无法截取窗口画面".into());
            }
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height requests top-down scanlines.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; byte_len];
        let lines = unsafe {
            GetDIBits(
                mem_dc.0,
                bitmap.0,
                0,
                height as u32,
                pixels.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if lines <= 0 {
            return Err("无法读取窗口位图像素 (GetDIBits)".into());
        }

        Ok(pixels)
    }

    pub(super) fn bgra_to_opaque_rgba(pixels: &mut [u8]) {
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
    }

    fn encode_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
        let img = image::RgbaImage::from_raw(width, height, rgba)
            .ok_or_else(|| "构造 RGBA 图像缓冲失败".to_string())?;
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("PNG 编码失败：{e}"))?;
        Ok(png)
    }

    fn unix_timestamp_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn parse_shot_timestamp(name: &str) -> Option<u64> {
        name.strip_prefix("shot-")
            .and_then(|s| s.strip_suffix(".png"))
            .and_then(|s| s.parse::<u64>().ok())
    }

    pub(super) fn prune_old_screenshots(dir: &Path, keep: usize) {
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<(Option<u64>, String, PathBuf)> = read_dir
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_file() {
                    return None;
                }
                let name = entry.file_name().into_string().ok()?;
                if !(name.starts_with("shot-") && name.ends_with(".png")) {
                    return None;
                }
                let ts = parse_shot_timestamp(&name);
                Some((ts, name, path))
            })
            .collect();

        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if entries.len() <= keep {
            return;
        }
        let remove_count = entries.len() - keep;
        for (_, _, path) in entries.into_iter().take(remove_count) {
            let _ = std::fs::remove_file(path);
        }
    }

    pub(super) fn capture_window() -> Result<Value, String> {
        let (hwnd, width, height) = find_main_window()
            .ok_or_else(|| "未找到可见的 ForgeTerm 窗口（窗口可能已最小化）".to_string())?;
        let mut pixels = capture_bgra(hwnd, width, height)?;
        bgra_to_opaque_rgba(&mut pixels);
        let png = encode_png(width as u32, height as u32, pixels)?;

        let dir = crate::layout::config_directory()?.join(SCREENSHOT_DIR);
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建截图目录：{e}"))?;
        let path = dir.join(format!("shot-{}.png", unix_timestamp_ms()));
        std::fs::write(&path, &png).map_err(|e| format!("保存截图失败：{e}"))?;
        prune_old_screenshots(&dir, MAX_SCREENSHOTS);

        Ok(serde_json::json!({
            "path": path.display().to_string(),
            "width": width,
            "height": height,
            "bytes": png.len(),
        }))
    }
}

#[cfg(windows)]
pub(crate) fn capture_window() -> Result<Value, String> {
    win::capture_window()
}

#[cfg(not(windows))]
pub(crate) fn capture_window() -> Result<Value, String> {
    Err("当前平台暂不支持自动窗口截图".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::win::{bgra_to_opaque_rgba, prune_old_screenshots};

    #[test]
    fn bgra_conversion_swaps_channels_and_sets_opaque_alpha() {
        let mut px = [10u8, 20, 30, 0, 1, 2, 3, 128];
        bgra_to_opaque_rgba(&mut px);
        assert_eq!(px, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn prune_keeps_newest_screenshots() {
        let tmp = tempfile::tempdir().unwrap();
        for ts in [900u64, 950, 1000, 1001, 1002] {
            std::fs::write(tmp.path().join(format!("shot-{ts}.png")), b"png").unwrap();
        }
        std::fs::write(tmp.path().join("keep.txt"), b"x").unwrap();

        prune_old_screenshots(tmp.path(), 3);

        let mut names: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "keep.txt",
                "shot-1000.png",
                "shot-1001.png",
                "shot-1002.png"
            ]
        );
    }
}
