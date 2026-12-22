use gpui::{Div, Stateful, WindowControlArea, div, prelude::*};

/// GPUI 0.2.2 focuses hovered ancestors on mouse-down, which prevents
/// DefWindowProc from receiving the native caption action. End hit testing
/// at the control itself, leaving adjacent menu and tab targets untouched.
pub(crate) fn native_caption(id: &'static str, area: WindowControlArea) -> Stateful<Div> {
    let region = div().id(id).occlude().window_control_area(area);
    #[cfg(not(target_os = "linux"))]
    {
        region
    }
    #[cfg(target_os = "linux")]
    match area {
        WindowControlArea::Drag => region.on_mouse_down(gpui::MouseButton::Left, |e, w, cx| {
            cx.stop_propagation();
            if e.click_count == 2 {
                w.zoom_window()
            } else {
                w.start_window_move()
            }
        }),
        WindowControlArea::Min => region.on_click(|_, w, _| w.minimize_window()),
        WindowControlArea::Max => region.on_click(|_, w, _| w.zoom_window()),
        WindowControlArea::Close => region.on_click(|_, w, cx| {
            if let Some(root) = w.root::<crate::Workspace>().flatten()
                && root.update(cx, |s, cx| s.allow_window_close(false, cx))
            {
                w.remove_window();
            }
        }),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn configure(window: &mut gpui::Window, compositor: &str) -> bool {
    if matches!(
        window.window_decorations(),
        gpui::Decorations::Client { .. }
    ) {
        return true;
    }
    // XWayland on WSLg can honor Motif hints but lacks GTK_FRAME_EXTENTS.
    // GPUI declines CSD on that combination. No shadow extents are needed for
    // our opaque frame. In other desktop environments respect the WM policy.
    if compositor != "X11" || !std::path::Path::new("/mnt/wslg").is_dir() {
        return false;
    }
    // GPUI 0.2.2 does not expose its XID on X11. Tag only our window
    // during discovery, then restore a stable desktop application class.
    let marker = format!(
        "ForgeTerm-{}-{:?}",
        std::process::id(),
        window.window_handle().window_id()
    );
    window.set_app_id(&marker);
    let framed = wsl_frame(&marker).is_ok();
    window.set_app_id("ForgeTerm");
    framed
}

#[cfg(target_os = "linux")]
fn wsl_frame(marker: &str) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::{
        connection::Connection as _,
        protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
        wrapper::ConnectionExt as _,
    };
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let pid = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let clients = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let mut ids = conn.query_tree(root)?.reply()?.children;
    if let Some(extra) = conn
        .get_property(false, root, clients, AtomEnum::WINDOW, 0, 4096)?
        .reply()?
        .value32()
    {
        ids.extend(extra);
    }
    ids.sort_unstable();
    ids.dedup();
    let mut mine = None;
    for xid in ids {
        let Ok(owner) = conn
            .get_property(false, xid, pid, AtomEnum::CARDINAL, 0, 1)?
            .reply()
        else {
            continue;
        };
        if owner.value32().and_then(|mut it| it.next()) != Some(std::process::id()) {
            continue;
        }
        let class = conn
            .get_property(false, xid, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 128)?
            .reply()?;
        if class.value.split(|&b| b == 0).next() != Some(marker.as_bytes()) {
            continue;
        }
        if mine.replace(xid).is_some() {
            return Err("ambiguous X11 window".into());
        }
    }
    let id = mine.ok_or("missing X11 window")?;
    let atom = conn.intern_atom(false, b"_MOTIF_WM_HINTS")?.reply()?.atom;
    let undecorated = [1u32 << 1, 0, 0, 0, 0];
    conn.change_property32(PropMode::REPLACE, id, atom, atom, &undecorated)?
        .check()?;
    let read = conn.get_property(false, id, atom, atom, 0, 5)?.reply()?;
    if !read.value32().is_some_and(|v| v.eq(undecorated)) {
        return Err("decorations unchanged".into());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn frame(root: Div, _: &gpui::Window, _: bool) -> Div {
    root
}

#[cfg(target_os = "linux")]
pub(super) fn frame(mut root: Div, window: &gpui::Window, client: bool) -> Div {
    use gpui::{CursorStyle as Cursor, MouseButton, ResizeEdge::*, px};
    if !client || window.is_maximized() || window.is_fullscreen() {
        return root;
    }
    let size = window.viewport_size();
    let (w, h) = (f32::from(size.width), f32::from(size.height));
    // Transparent grips stay outside the text inset. Use the compositor's
    // interactive resize so pointer capture and tiling remain native.
    let c = 6.;
    let g = 3.;
    for (edge, x, y, width, height, cursor) in [
        (Left, 0., c, g, h - c * 2., Cursor::ResizeLeftRight),
        (Right, w - g, c, g, h - c * 2., Cursor::ResizeLeftRight),
        (Top, c, 0., w - c * 2., g, Cursor::ResizeUpDown),
        (Bottom, c, h - g, w - c * 2., g, Cursor::ResizeUpDown),
        (TopLeft, 0., 0., c, c, Cursor::ResizeUpLeftDownRight),
        (TopRight, w - c, 0., c, c, Cursor::ResizeUpRightDownLeft),
        (BottomLeft, 0., h - c, c, c, Cursor::ResizeUpRightDownLeft),
        (
            BottomRight,
            w - c,
            h - c,
            c,
            c,
            Cursor::ResizeUpLeftDownRight,
        ),
    ] {
        root = root.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .occlude()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    cx.stop_propagation();
                    w.start_window_resize(edge)
                }),
        );
    }
    root
}
