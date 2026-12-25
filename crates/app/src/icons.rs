//! Original, monochrome workspace icons. GPUI caches the alpha mask by name
//! and pixel size, so focus and hover colors use the same rasterized asset.
use gpui::{AssetSource, SharedString, Styled, Svg, px, rgb, svg};
use std::borrow::Cow;

pub struct Assets;

// Keep the source strings in the executable. The loader borrows SVG bytes
// directly and never uses the workspace directory for asset resolution.
macro_rules! glyphs {
    ($($name:literal => $shape:literal),+ $(,)?) => {
        const GLYPHS: &[(&str, &str)] = &[$((
            $name,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                $shape,
                "</svg>"
            )
        )),+];
    };
}

glyphs! {
    "lang-c" => r#"<path stroke-width="3.6" d="M18.5 6.2a8 8 0 1 0 0 11.6"/>"#,
    "lang-h" => r#"<path stroke-width="3" d="M6 4v16M18 4v16M6 12h12"/>"#,
    "lang-css" => r#"<path stroke-width="3" stroke-linecap="square" d="M6 4h14l-3 14-7 2-6-2 .7-3M6 10h12"/>"#,
    "lang-rs" => r#"<circle cx="12" cy="12" r="8.8"/><path d="M8 16V8h5a2.6 2.6 0 0 1 0 5H8m5 0 3.3 3.2M12 2.8V1.6M12 22.4v-1.2M2.8 12H1.6M22.4 12h-1.2M5.5 5.5l-1-1m15 15-1-1M5.5 18.5l-1 1m15-15-1 1"/>"#,
    "brackets" => r#"<path d="m8 6-6 6 6 6M16 6l6 6-6 6"/>"#,
    "gear" => r#"<path stroke="none" fill-rule="evenodd" fill="black" d="M10 2h4l.7 2.9 1.6.7 2.6-1.5 2.9 2.9-1.5 2.6.6 1.5L24 12v3.4l-3 .6-.6 1.5 1.3 2.2-2.8 2.7-2.7-1.5-1.5.6-.7 2.5h-4l-.7-2.5-1.6-.6-2.6 1.5-2.8-2.8 1.5-2.5-.6-1.6L0 15v-3.5l3-.7.7-1.6-1.5-2.5L5 4l2.7 1.6 1.6-.7zM16 13a4 4 0 1 0-8 0 4 4 0 0 0 8 0Z" transform="translate(1 .25) scale(.91)"/>"#,
    "grip" => r#"<path stroke-width="3" d="M9 5h.1m6 0h.1M9 12h.1m6 0h.1M9 19h.1m6 0h.1"/>"#,
    "pencil" => r#"<path d="M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1zM14 6l4 4"/>"#,
    "stack" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 12h18"/>"#,
    "up" => r#"<path d="m6 14 6-6 6 6"/>"#,
    "refresh" => r#"<path d="M20 12a8 8 0 1 1-2.34-5.66L20 8.7M20 4v4.7h-4.7"/>"#,
    "logo" => r#"<path fill="black" stroke="none" d="M3.3 4.2a1.7 1.7 0 0 1 2.4 0L12 10.5a2.1 2.1 0 0 1 0 3l-6.3 6.3a1.7 1.7 0 0 1-2.4-2.4L8.7 12 3.3 6.6a1.7 1.7 0 0 1 0-2.4ZM11.8 20.3l3.4-3.4h5a1.7 1.7 0 0 1 0 3.4Z"/><path d="m15.3 5.7 2.3 2.4 3.5-3.5"/>"#,
    "terminal" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3.5"/><path d="m6.5 9 3.3 3-3.3 3M13 15h4"/>"#,
    "powershell" => r#"<path d="M6.6 4.5h13.1q2.7 0 2 2.6l-3 10.4q-.6 2-2.8 2H3.7q-2.6 0-1.9-2.6L4.7 6.4q.5-1.9 1.9-1.9Z"/><path d="m9.5 8.5 3 3.4-5 3.4M12.5 15.4h3"/>"#,
    "server" => r#"<rect x="3" y="3.5" width="18" height="7" rx="2.1"/><rect x="3" y="13.5" width="18" height="7" rx="2.1"/><path d="M6.8 7H7m-.2 10H7m7.4-10h3m-3 10h3"/>"#,
    "folder" => r#"<path d="M2.5 7a2.5 2.5 0 0 1 2.5-2.5h4l2.6 2.7H19a2.5 2.5 0 0 1 2.5 2.5V17a2.5 2.5 0 0 1-2.5 2.5H5A2.5 2.5 0 0 1 2.5 17ZM3 10h18"/>"#,
    "file" => r#"<path d="M5 4.8A2.3 2.3 0 0 1 7.3 2.5H14l5 5v11.7a2.3 2.3 0 0 1-2.3 2.3H7.3A2.3 2.3 0 0 1 5 19.2ZM13.5 3v5H19m-10 5h6m-6 3.5h4"/>"#,
    "search" => r#"<circle cx="10.4" cy="10.4" r="6.9"/><path d="m15.5 15.5 5 5"/>"#,
    "plus" => r#"<path d="M5 12h14M12 5v14"/>"#,
    "split" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M12 4v16"/>"#,
    "merge" => r#"<path d="M3 8V5.5A2.5 2.5 0 0 1 5.5 3h13A2.5 2.5 0 0 1 21 5.5V8M3 16v2.5A2.5 2.5 0 0 0 5.5 21h13a2.5 2.5 0 0 0 2.5-2.5V16M2 12h7m-3-3 3 3-3 3m16-3h-7m3-3-3 3 3 3"/>"#,
    "close" => r#"<path d="m6 6 12 12M18 6 6 18"/>"#,
    "down" => r#"<path d="m6 9 6 6 6-6"/>"#,
    "right" => r#"<path d="m9 6 6 6-6 6"/>"#,
    "chevron" => r#"<path d="m9 6 6 6-6 6"/>"#,
    "more" => r#"<g stroke="none" fill="black"><circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/></g>"#,
    "star" => r#"<path d="m12 2.6 2.9 6 6.5.9-4.7 4.6 1.1 6.5-5.8-3-5.8 3 1.1-6.5-4.7-4.6 6.5-.9Z"/>"#,
    "sliders" => r#"<path d="M3 7h3.5m5 0H21M3 17h9.5m5 0H21"/><circle cx="9" cy="7" r="2.5"/><circle cx="15" cy="17" r="2.5"/>"#,
    "sidebar" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M9 4v16M5.5 8H6m-.5 4H6"/>"#,
    "transfer" => r#"<path d="M4 8h16l-4.5-4.5M20 16H4l4.5 4.5"/>"#,
    "cloud" => r#"<path d="M7.2 18.5h10a4.6 4.6 0 1 0 .3-9.2A6.7 6.7 0 0 0 4.6 10a4.5 4.5 0 0 0 2.6 8.5Z"/>"#,
    "git" => r#"<circle cx="6" cy="5" r="2.3"/><circle cx="6" cy="19" r="2.3"/><circle cx="18" cy="7" r="2.3"/><path d="M6 7.3v9.4M18 9.3c0 5.7-10.4 1.6-11.8 7.4"/>"#,
    "debug" => r#"<rect x="6.5" y="7.5" width="11" height="13" rx="5.5"/><path d="M9 8V6a3 3 0 0 1 6 0v2m-8 3L3.5 8m13.5 3 3.5-3M3 14h3.5M21 14h-3.5M7 17l-3.5 3M17 17l3.5 3M12 13v7"/>"#,
    "plug" => r#"<path d="m12 7 4-4m1 9 4-4M9 7l8 8-2.5 2.5a5.66 5.66 0 0 1-8-8ZM8 6l10 10M6.5 17.5 3 21"/>"#,
    "layout" => r#"<rect x="3" y="3.5" width="18" height="17" rx="3"/><path d="M3 9h18M10 9v11"/>"#,
    "window" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 9h18"/>"#,
    "cut" => r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="m8.2 8.2 12 12M8.2 15.8l12-12"/>"#,
    "select" => r#"<rect x="4" y="4" width="16" height="16" rx="2" stroke-dasharray="3 3"/><path d="M8 9h8m-8 5h8"/>"#,
    "clipboard" => r#"<rect x="8" y="2" width="8" height="5" rx="1.5"/><path d="M8 4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-2M8 12h8m-8 4h6"/>"#,
    "copy" => r#"<rect x="8" y="8" width="13" height="13" rx="2.6"/><path d="M15.5 5v-.2c0-1.1-.9-1.8-2.2-1.8H5.5A2.5 2.5 0 0 0 3 5.5v7.8c0 1.3.7 2.2 1.8 2.2H5"/>"#,
    "code" => r#"<path d="m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16"/>"#,
    "arrow" => r#"<path d="M4 12h16m-6-6 6 6-6 6"/>"#,
    "check" => r#"<path d="m4 12 5 5L20 6"/>"#,
    "clock" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>"#,
    "globe" => r#"<circle cx="12" cy="12" r="9.4"/><ellipse cx="12" cy="12" rx="4" ry="9.4"/><path d="M3 12h18"/>"#,
    "panel" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 14h18"/>"#,
    "link" => r#"<path d="m10 7 2.5-2.5a5 5 0 0 1 7 7L17 14M7 10l-2.5 2.5a5 5 0 0 0 7 7L14 17M8.5 15.5l7-7"/>"#,
    "bolt" => r#"<path d="M13.7 2 4 13h6.8L9.9 22 20 10.6h-7.2Z"/>"#,
    "upload" => r#"<path d="M12 15V3M6.5 8.5 12 3l5.5 5.5M3.5 15.5V18A2.5 2.5 0 0 0 6 20.5h12a2.5 2.5 0 0 0 2.5-2.5v-2.5"/>"#,
    "stop" => r#"<rect x="5" y="5" width="14" height="14" rx="2.5"/>"#,
    "play" => r#"<path d="M6 4.5q0-2 2-1l12 7.4q1.8 1.1 0 2.2L8 20.5q-2 1-2-1Z"/>"#,
    "step" => r#"<path d="M3 13a8 8 0 0 1 15.7-2.1L20 14m-5.5-2.4L20 14l1.4-5.8"/><circle cx="11" cy="17.5" r="2.3"/>"#,
    "trash" => r#"<path d="M3.5 6.5h17m-12 0V4A1.5 1.5 0 0 1 10 2.5h4A1.5 1.5 0 0 1 15.5 4v2.5m-10 0 .9 12.4a2.3 2.3 0 0 0 2.3 2.2h6.6a2.3 2.3 0 0 0 2.3-2.2l.9-12.4M10 11v5.5M14 11v5.5"/>"#,
    "win-min" => r#"<path stroke-width="1.4" d="M5 12h14"/>"#,
    "win-max" => r#"<rect stroke-width="1.4" x="5" y="5" width="14" height="14" rx="1.5"/>"#,
    "win-restore" => r#"<path stroke-width="1.4" d="M8.5 8.5V6.5A1.5 1.5 0 0 1 10 5h7.5A1.5 1.5 0 0 1 19 6.5V14a1.5 1.5 0 0 1-1.5 1.5h-2"/><rect stroke-width="1.4" x="5" y="8.5" width="10.5" height="10.5" rx="1.5"/>"#,
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(GLYPHS
            .iter()
            .find_map(|&(key, xml)| (key == path).then_some(Cow::Borrowed(xml.as_bytes()))))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        if !path.is_empty() {
            return Ok(Vec::new());
        }
        Ok(GLYPHS.iter().map(|&(key, _)| key.into()).collect())
    }
}

pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}
