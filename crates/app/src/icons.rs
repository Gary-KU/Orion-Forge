//! Original, monochrome workspace icons. GPUI caches the alpha mask by name
//! and pixel size, so focus and hover colors use the same rasterized asset.
use gpui::{AssetSource, SharedString, Styled, Svg, px, rgb, svg};
use std::borrow::Cow;

pub struct Assets;

// Keep the source strings in the executable. The loader borrows SVG bytes
// directly and never uses the workspace directory for asset resolution.
macro_rules! glyph_svg {
    ($shape:literal) => {
        glyph_svg!($shape, "1.9")
    };
    ($shape:literal, $stroke_width:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width=""#,
            $stroke_width,
            r#"" stroke-linecap="round" stroke-linejoin="round">"#,
            $shape,
            "</svg>"
        )
    };
}

macro_rules! glyphs {
    ($($name:literal => $shape:literal $(@ $stroke_width:literal)?),+ $(,)?) => {
        const GLYPHS: &[(&str, &str)] = &[$((
            $name,
            glyph_svg!($shape $(, $stroke_width)?)
        )),+];
    };
}

glyphs! {
    "lang-c" => r#"<path d="M18 6.5a8 8 0 1 0 0 11"/>"#,
    "lang-h" => r#"<path d="M6 4v16M18 4v16M6 12h12"/>"#,
    "lang-css" => r#"<path d="M5 4h15l-3 14-6 2-7-2 .7-3M6 10h12"/>"#,
    "lang-rs" => r#"<path d="M3 18V6h4a3 3 0 0 1 0 6H3m3 0 4 6M21 6h-4a3 3 0 0 0 0 6h1a3 3 0 0 1 0 6h-4"/>"#,
    "brackets" => r#"<path d="m8 6-6 6 6 6M16 6l6 6-6 6"/>"#,
    "gear" => r#"<path d="M19.47 9.43 20.22 10.25 21.88 10.44 21.88 13.56 20.22 13.75 19.10 15.46 19.04 16.57 20.09 17.88 17.88 20.09 16.57 19.04 14.57 19.47 13.75 20.22 13.56 21.88 10.44 21.88 10.25 20.22 8.54 19.10 7.43 19.04 6.12 20.09 3.91 17.88 4.96 16.57 4.53 14.57 3.78 13.75 2.12 13.56 2.12 10.44 3.78 10.25 4.90 8.54 4.96 7.43 3.91 6.12 6.12 3.91 7.43 4.96 9.43 4.53 10.25 3.78 10.44 2.12 13.56 2.12 13.75 3.78 15.46 4.90 16.57 4.96 17.88 3.91 20.09 6.12 19.04 7.43Z"/><circle cx="12" cy="12" r="3.4"/>"#,
    "grip" => r#"<g fill="black" stroke="none"><circle cx="9" cy="5" r="1.5"/><circle cx="9" cy="12" r="1.5"/><circle cx="9" cy="19" r="1.5"/><circle cx="15" cy="5" r="1.5"/><circle cx="15" cy="12" r="1.5"/><circle cx="15" cy="19" r="1.5"/></g>"#,
    "pencil" => r#"<path d="M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1zM14 6l4 4"/>"#,
    "stack" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 12h18"/>"#,
    "up" => r#"<path d="m6 15 6-6 6 6"/>"#,
    "refresh" => r#"<path d="M20 12a8 8 0 1 1-2.34-5.66L20 8.7M20 4v4.7h-4.7"/>"#,
    "logo" => r#"<path d="m3.5 5.5 6.5 6.5-6.5 6.5M12 19h8.5M14 7l2.5 2.5 4-4"/>"#,
    "terminal" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="m6.5 9 3.3 3-3.3 3M13 15h4"/>"#,
    "powershell" => r#"<path d="M6.6 4.5h13.1q2.7 0 2 2.6l-3 10.4q-.6 2-2.8 2H3.7q-2.6 0-1.9-2.6L4.7 6.4q.5-1.9 1.9-1.9Z"/><path d="m9.5 8.5 3 3.4-5 3.4M12.5 15.4h3"/>"#,
    "server" => r#"<rect x="3" y="3" width="18" height="7" rx="2"/><rect x="3" y="14" width="18" height="7" rx="2"/><path d="M7 6.5h.1M7 17.5h.1M14 6.5h3m-3 11h3"/>"#,
    "folder" => r#"<path d="M3.75 7.25a2 2 0 0 1 2-2H9.5l2.25 3h6.5a2 2 0 0 1 2 2v6.5a2 2 0 0 1-2 2H5.75a2 2 0 0 1-2-2Z"/>"# @ "1.6",
    "folder-plus" => r#"<path d="M3.75 7.25a2 2 0 0 1 2-2H9.5l2.25 3h6.5a2 2 0 0 1 2 2v6.5a2 2 0 0 1-2 2H5.75a2 2 0 0 1-2-2ZM12 10.75v5.5M9.25 13.5h5.5"/>"# @ "1.6",
    "file" => r#"<path d="M5.25 5.75a2 2 0 0 1 2-2h7l4.5 4.5v10a2 2 0 0 1-2 2h-9.5a2 2 0 0 1-2-2ZM14.25 3.75v4.5h4.5M8.25 12.75h7.5M8.25 15.75h4.5"/>"# @ "1.6",
    "file-plus" => r#"<path d="M5.25 5.75a2 2 0 0 1 2-2h7l4.5 4.5v10a2 2 0 0 1-2 2h-9.5a2 2 0 0 1-2-2ZM14.25 3.75v4.5h4.5M12 11.25v6M9 14.25h6"/>"# @ "1.6",
    "session-new" => r#"<path d="M10.75 6.75H5.75a2 2 0 0 0-2 2v9.5a2 2 0 0 0 2 2h9.5a2 2 0 0 0 2-2v-5M17.25 3.75v6M14.25 6.75h6"/>"# @ "1.6",
    "session-disconnect" => r#"<path d="M10.75 6.75H5.75a2 2 0 0 0-2 2v9.5a2 2 0 0 0 2 2h9.5a2 2 0 0 0 2-2v-5M14.75 4.25l5 5M19.75 4.25l-5 5"/>"# @ "1.6",
    "session-reconnect" => r#"<path d="M10.75 6.75H5.75a2 2 0 0 0-2 2v9.5a2 2 0 0 0 2 2h9.5a2 2 0 0 0 2-2v-5"/><circle cx="17.25" cy="6.75" r="3"/>"# @ "1.6",
    "search" => r#"<circle cx="10.5" cy="10.5" r="7"/><path d="m15.5 15.5 5 5"/>"#,
    "plus" => r#"<path d="M5 12h14M12 5v14"/>"#,
    "split" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M12 4v16"/>"#,
    "merge" => r#"<path d="M3 8V5.5A2.5 2.5 0 0 1 5.5 3h13A2.5 2.5 0 0 1 21 5.5V8M3 16v2.5A2.5 2.5 0 0 0 5.5 21h13a2.5 2.5 0 0 0 2.5-2.5V16M2 12h7m-3-3 3 3-3 3m16-3h-7m3-3-3 3 3 3"/>"#,
    "close" => r#"<path d="m6 6 12 12M18 6 6 18"/>"#,
    "down" => r#"<path d="m6 9 6 6 6-6"/>"#,
    "collapse-all" => r#"<path d="M7 5l5 5 5-5M7 19l5-5 5 5"/>"#,
    "right" => r#"<path d="m9 6 6 6-6 6"/>"#,
    "chevron" => r#"<path d="m9 6 6 6-6 6"/>"#,
    "more" => r#"<g stroke="none" fill="black"><circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/></g>"#,
    "star" => r#"<path d="m12 2.6 2.9 6 6.5.9-4.7 4.6 1.1 6.5-5.8-3-5.8 3 1.1-6.5-4.7-4.6 6.5-.9Z"/>"#,
    "sliders" => r#"<path d="M3 7h3.5m5 0H21M3 17h9.5m5 0H21"/><circle cx="9" cy="7" r="2.5"/><circle cx="15" cy="17" r="2.5"/>"#,
    "sidebar" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M9 4v16"/>"#,
    "sidebar-right" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M15 4v16"/>"#,
    "transfer" => r#"<path d="M4 8h16l-4.5-4.5M20 16H4l4.5 4.5"/>"#,
    "cloud" => r#"<path d="M7.2 18.5h10a4.6 4.6 0 1 0 .3-9.2A6.7 6.7 0 0 0 4.6 10a4.5 4.5 0 0 0 2.6 8.5Z"/>"#,
    "git" => r#"<circle cx="6" cy="5" r="2.3"/><circle cx="6" cy="19" r="2.3"/><circle cx="18" cy="6" r="2.3"/><path d="M6 7.5v9M18 8.5V9c0 6-12 1-12 7.5"/>"#,
    "debug" => r#"<rect x="6.5" y="7.5" width="11" height="13" rx="5.5"/><path d="M9 8V6a3 3 0 0 1 6 0v2m-8 3L3.5 8m13.5 3 3.5-3M3 14h3.5M21 14h-3.5M7 17l-3.5 3M17 17l3.5 3M12 13v7"/>"#,
    "plug" => r#"<path d="m12 7 4-4m1 9 4-4M9 7l8 8-2.5 2.5a5.66 5.66 0 0 1-8-8ZM8 6l10 10M6.5 17.5 3 21"/>"#,
    "layout" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 9h18M9 9v11"/>"#,
    "window" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 9h18"/>"#,
    "cut" => r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="m8.2 8.2 12 12M8.2 15.8l12-12"/>"#,
    "select" => r#"<rect x="4" y="4" width="16" height="16" rx="2" stroke-dasharray="3 3"/><path d="M8 9h8m-8 5h8"/>"#,
    "clipboard" => r#"<rect x="8" y="2" width="8" height="5" rx="1.5"/><path d="M8 4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-2M8 12h8m-8 4h6"/>"#,
    "copy" => r#"<rect x="8" y="8" width="13" height="13" rx="2.6"/><path d="M15.5 5v-.2c0-1.1-.9-1.8-2.2-1.8H5.5A2.5 2.5 0 0 0 3 5.5v7.8c0 1.3.7 2.2 1.8 2.2H5"/>"#,
    "code" => r#"<path d="m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16"/>"#,
    "arrow" => r#"<path d="M4 12h16m-6-6 6 6-6 6"/>"#,
    "arrow-left" => r#"<path d="M20 12H4m6-6-6 6 6 6"/>"#,
    "check" => r#"<path d="m4 12 5 5L20 6"/>"#,
    "clock" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>"#,
    "info" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 16v-4M12 8h.1"/>"#,
    "globe" => r#"<circle cx="12" cy="12" r="9.4"/><ellipse cx="12" cy="12" rx="4" ry="9.4"/><path d="M3 12h18"/>"#,
    "panel" => r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M3 14h18"/>"#,
    "link" => r#"<path d="m10 7 2.5-2.5a5 5 0 0 1 7 7L17 14M7 10l-2.5 2.5a5 5 0 0 0 7 7L14 17M8.5 15.5l7-7"/>"#,
    "bolt" => r#"<path d="M14 2.5 4 13h7l-1 8.5L20 11h-7z"/>"#,
    "upload" => r#"<path d="M12 15V3M6.5 8.5 12 3l5.5 5.5M3.5 15.5V18A2.5 2.5 0 0 0 6 20.5h12a2.5 2.5 0 0 0 2.5-2.5v-2.5"/>"#,
    "stop" => r#"<rect x="5" y="5" width="14" height="14" rx="2.5"/>"#,
    "play" => r#"<path d="M7 5.5q0-2.2 2-1.1l11 6.4q2 1.2 0 2.4L9 19.6q-2 1.1-2-1.1Z"/>"#,
    "step" => r#"<path d="M3 13a8 8 0 0 1 15.7-2.1L20 14m-5.5-2.4L20 14l1.4-5.8"/><circle cx="11" cy="17.5" r="2.3"/>"#,
    "trash" => r#"<path d="M3.5 6.5h17m-12 0V4A1.5 1.5 0 0 1 10 2.5h4A1.5 1.5 0 0 1 15.5 4v2.5m-10 0 .9 12.4a2.3 2.3 0 0 0 2.3 2.2h6.6a2.3 2.3 0 0 0 2.3-2.2l.9-12.4M10 11v5.5M14 11v5.5"/>"#,
    "win-min" => r#"<path d="M5 12h14"/>"#,
    "win-max" => r#"<rect x="5" y="5" width="14" height="14" rx="1.5"/>"#,
    "win-restore" => r#"<path d="M8.5 8.5V6.5A1.5 1.5 0 0 1 10 5h7.5A1.5 1.5 0 0 1 19 6.5V14a1.5 1.5 0 0 1-1.5 1.5h-2"/><rect x="5" y="8.5" width="10.5" height="10.5" rx="1.5"/>"#,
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

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum IconSize {
    Marker = 12,
    Small = 14,
    Control = 16,
    Feature = 18,
    Navigation = 22,
    Brand = 24,
}
pub fn icon(name: &'static str, size: IconSize, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size as u8 as f32))
        .flex_none()
        .text_color(rgb(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_use_shared_outline_and_unique_keys() {
        let mut keys = std::collections::HashSet::new();
        for &(name, xml) in GLYPHS {
            assert!(keys.insert(name), "{name}");
            assert!(xml.contains(r#"viewBox="0 0 24 24""#));
            for attr in ["stroke-width=", "stroke-linecap=", "stroke-linejoin="] {
                assert_eq!(xml.matches(attr).count(), 1, "{name} {attr}");
            }
        }
    }

    #[test]
    fn core_builtin_icons_exist_and_have_non_empty_paths() {
        const REQUIRED: &[&str] = &[
            "info",
            "play",
            "globe",
            "up",
            "down",
            "collapse-all",
            "close",
            "transfer",
            "search",
            "chevron",
            "right",
            "refresh",
            "win-min",
            "win-max",
            "win-restore",
            "terminal",
            "powershell",
            "server",
            "folder",
            "folder-plus",
            "file",
            "file-plus",
            "plus",
            "sliders",
            "panel",
            "layout",
            "link",
            "code",
            "copy",
            "cloud",
            "plug",
            "star",
            "window",
            "git",
            "bolt",
            "clock",
            "merge",
            "split",
            "step",
            "stop",
            "trash",
            "debug",
            "arrow",
            "upload",
            "check",
            "more",
            "grip",
        ];
        for &key in REQUIRED {
            let loaded = Assets
                .load(key)
                .expect("asset lookup should succeed")
                .unwrap_or_else(|| panic!("missing builtin icon key: {key}"));
            let xml = std::str::from_utf8(&loaded).expect("icon svg must be valid utf-8");
            assert!(
                xml.contains("<path ")
                    || xml.contains("<circle ")
                    || xml.contains("<rect ")
                    || xml.contains("<ellipse "),
                "icon {key} must define at least one vector shape"
            );
        }

        let play_bytes = Assets
            .load("play")
            .expect("play lookup should succeed")
            .expect("play icon must exist");
        let play_xml = std::str::from_utf8(&play_bytes).expect("play svg must be valid utf-8");
        assert!(
            play_xml.contains(r#"d="M7 5.5"#),
            "play glyph should carry +1px optical right alignment"
        );
    }

    #[test]
    fn collapse_all_icon_uses_converging_arrows() {
        let bytes = Assets
            .load("collapse-all")
            .expect("collapse-all lookup should succeed")
            .expect("collapse-all icon must exist");
        let xml = std::str::from_utf8(&bytes).expect("collapse-all svg must be valid utf-8");
        assert!(xml.contains(r#"viewBox="0 0 24 24""#));
        assert!(xml.contains(r#"stroke-width="1.9""#));
        assert!(xml.contains(r#"M7 5l5 5 5-5M7 19l5-5 5 5"#));
    }
}
