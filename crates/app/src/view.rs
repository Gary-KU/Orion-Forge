#![cfg_attr(not(test), deny(clippy::unwrap_used))]
use super::*;
use crate::input::columns;
use appearance::Face;
use forge_terminal::Run;
impl Workspace {
    pub(crate) fn face(&self, index: usize) -> Face {
        let editor = matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Code(_))
        );
        if self.split.is_some()
            && !self.layout.maximized
            && let Some(fitted) = self.layout.split_faces[usize::from(editor)]
        {
            return fitted;
        }
        fonts::pane(&self.prefs.ty, editor)
    }
}
pub const H: f32 = fonts::FIELD_LINE;
use crate::theme::Palette;
mod chrome;
mod dialogs;
mod explorer;
mod glass;
pub(crate) use explorer::Tip as FindHint;
mod file_icons;
pub(crate) mod gallery;
mod graph;
pub(crate) mod labels;
pub(crate) mod lanes;
mod lsp_overlay;
#[allow(dead_code)]
mod lsp_widgets;
pub(crate) mod minimap;
mod overlays;
pub(crate) use overlays::TermSearch;
mod pane_titles;
mod panes;
mod rail;
mod scrollbars;
pub(crate) use scrollbars::Scrollbars;

pub(crate) fn tab_menu_caption(tab: &Tab) -> (String, String, String) {
    if let Content::Shell(sh) = &tab.content
        && let Some(cfg) = sh.term.serial_config()
    {
        let title = format!("{} {}", cfg.port, cfg.baud);
        return (labels::safe(&title), String::new(), cfg.protocol());
    }
    let (title, host, path) = labels::identity(tab);
    (labels::safe(title), labels::safe(host), labels::safe(path))
}
mod weather_preview;
pub(crate) use panes::INSET_X;
use panes::{INSET_Y, Panes, pane_at, text_origin};
pub(crate) use rail::Rail;
#[derive(Default)]
pub(super) struct Captions {
    keys: Vec<(String, String, String)>,
    qualified: Vec<String>,
    width: usize,
    names: Vec<SharedString>,
    side: Vec<SharedString>,
    pane_titles: pane_titles::Titles,
    marks: tab_marks::Marks,
    pub(crate) groups: tab_groups::Groups,
    numbers: Vec<SharedString>,
    host_colors: std::collections::HashMap<String, u32>,
}
impl Captions {
    fn refresh_host_colors(&mut self, tabs: &[Tab]) {
        const COUNT: u32 = theme::Palette::HOST_SWATCH_COUNT;
        let hosts = tabs.iter().filter_map(labels::remote_host);
        self.host_colors
            .retain(|host, _| hosts.clone().any(|seen| seen == host));
        let mut used = [false; COUNT as usize];
        for &slot in self.host_colors.values() {
            used[slot as usize] = true;
        }
        for host in hosts {
            if self.host_colors.contains_key(host) {
                continue;
            }
            let preferred = host.bytes().fold(2166136261u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(16777619)
            }) % COUNT;
            let slot = (0..COUNT)
                .map(|shift| (preferred + shift) % COUNT)
                .find(|&slot| !used[slot as usize])
                .unwrap_or(preferred);
            used[slot as usize] = true;
            self.host_colors.insert(host.to_owned(), slot);
        }
    }

    fn refresh(&mut self, tabs: &[Tab], width: usize) {
        const SIDE_WIDTH: usize = 16;
        let same =
            self.keys.len() == tabs.len()
                && self.keys.iter().zip(tabs).all(|((a, b, c), t)| {
                    labels::identity(t) == (a.as_str(), b.as_str(), c.as_str())
                });
        if same && self.width == width {
            return;
        }
        // GPUI turns owned Strings into SharedString during element construction.
        // Convert once on invalidation so both text elements share their data
        // across frames. Only strip labels depend on the window width.
        let captions = |names: &[String], columns| {
            labels::fit_all(names, columns)
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>()
        };
        if !same {
            self.keys = tabs
                .iter()
                .map(|t| {
                    let (a, b, c) = labels::identity(t);
                    (a.to_owned(), b.to_owned(), c.to_owned())
                })
                .collect();
            self.pane_titles = Default::default();
            self.marks.refresh(tabs);
            self.refresh_host_colors(tabs);
            self.qualified = labels::qualified_names(tabs);
            self.side = captions(&self.qualified, SIDE_WIDTH);
            self.numbers.truncate(tabs.len());
            for i in self.numbers.len()..tabs.len() {
                self.numbers.push(format!("{:02}", i + 1).into());
            }
        }
        self.width = width;
        self.names = if width == SIDE_WIDTH {
            self.side.clone()
        } else {
            captions(&self.qualified, width)
        };
    }
}
#[cfg(test)]
mod tests {
    use super::{Captions, RemoteFile, Tab};

    #[test]
    fn server_colors_are_shared_and_keep_their_slot_when_another_host_closes() {
        let remote = |host: &str, path: &str| {
            Tab::from_remote(
                RemoteFile {
                    host: host.into(),
                    path: path.into(),
                },
                "int value;".into(),
            )
            .unwrap()
        };
        let mut tabs = vec![
            remote("guhuanfa-112", "./drivers/a.c"),
            remote("guhuanfa-112", "./drivers/b.c"),
            remote("guhuanfa-118", "./drivers/a.c"),
        ];
        let mut captions = Captions::default();
        captions.refresh(&tabs, 12);
        assert_eq!(captions.host_colors.len(), 2);
        let other = captions.host_colors["guhuanfa-118"];
        assert_ne!(captions.host_colors["guhuanfa-112"], other);
        tabs.drain(..2);
        captions.refresh(&tabs, 12);
        assert_eq!(captions.host_colors["guhuanfa-118"], other);
    }
}

mod home;
mod hotkeys;
mod review_panel;
pub(crate) mod switcher;
pub(crate) const BAR: f32 = 300.;
const TOP: f32 = 40.;
const BOTTOM: f32 = 28.;
/// Always-visible activity rail. The drawer opens to its right.
pub(crate) const ICONS: f32 = 52.;
/// Shape scale for controls, navigation, floating panels and dialogs.
#[allow(dead_code)]
pub(crate) const R_XS: f32 = forge_ui::R_XS; // micro badges, keycaps
pub(crate) const R_SM: f32 = forge_ui::R_SM; // small chips, inputs
pub(crate) const R_MD: f32 = forge_ui::R_MD; // buttons, list rows, tabs
pub(crate) const R_LG: f32 = forge_ui::R_LG; // cards, drawers
pub(crate) const R_XL: f32 = forge_ui::R_XL; // dialogs and sheets
/// The entire title row belongs to native caption buttons at the right edge.
pub(crate) const CAPTION: f32 = TOP;

pub(crate) mod caption;
pub(crate) use caption::native_caption;

/// Native minimize / maximize / close hit areas drawn in the client area.
/// Windows performs the actions itself (HTMINBUTTON etc.), so the elements
/// only need visuals and hover feedback.
pub(crate) fn caption_buttons(p: Palette, maxed: bool) -> Div {
    let key = |id: &'static str, glyph: &'static str, area: WindowControlArea, close: bool| {
        let button = native_caption(id, area)
            .flex_none()
            .w(px(46.))
            .h(px(CAPTION))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |d| {
                if close {
                    d.bg(rgb(Palette::CLOSE_HOVER))
                } else {
                    d.bg(rgb(p.hover))
                }
            })
            .active(move |d| {
                if close {
                    d.bg(rgb(Palette::CLOSE_PRESSED))
                } else {
                    d.bg(rgb(p.active))
                }
            });
        if close {
            button.group("caption-close").child(
                icons::icon(glyph, crate::icons::IconSize::Control, p.secondary)
                    .id("caption-close-icon")
                    .group_hover("caption-close", |s| {
                        s.text_color(rgb(forge_ui::CLOSE_ICON_ON_DANGER))
                    })
                    .group_active("caption-close", |s| {
                        s.text_color(rgb(forge_ui::CLOSE_ICON_ON_DANGER))
                    }),
            )
        } else {
            button.child(icons::icon(
                glyph,
                crate::icons::IconSize::Control,
                p.secondary,
            ))
        }
    };
    div()
        .flex()
        .flex_none()
        .h(px(CAPTION))
        .child(key("caption-min", "win-min", WindowControlArea::Min, false))
        .child(key(
            "caption-max",
            if maxed { "win-restore" } else { "win-max" },
            WindowControlArea::Max,
            false,
        ))
        .child(key(
            "caption-close",
            "close",
            WindowControlArea::Close,
            true,
        ))
}

/// Drag strip with window controls for full-window pages (welcome guide).
pub(crate) fn caption_overlay(p: Palette, maxed: bool) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(CAPTION))
        .flex()
        .child(
            native_caption("caption-drag", WindowControlArea::Drag)
                .flex_1()
                .h_full(),
        )
        .child(caption_buttons(p, maxed))
}

fn overlay_width(room: f32) -> f32 {
    (room - 48.).clamp(0., 540.)
}

fn box_at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

/// Keep the drive/root and the current leaf visible when a status path overflows.
pub(crate) fn middle_ellipsis(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 10 {
        return text.to_owned();
    }
    let tail = (max_chars * 2 / 5).clamp(4, max_chars - 5);
    let head = max_chars - tail - 1;
    let mut out = String::with_capacity(text.len());
    out.extend(&chars[..head]);
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}
mod code;
// Keep printable ASCII in one shaping call. Anchor fallback graphemes to
// terminal columns so font metrics never shift the subsequent ASCII run.
fn grid_runs(text: &str, mut emit: impl FnMut(usize, &str)) {
    use unicode_segmentation::UnicodeSegmentation;
    if text.is_ascii() {
        emit(0, text);
        return;
    }
    let (mut col, mut start, mut pending) = (0, 0, None);
    for (i, g) in text.grapheme_indices(true) {
        if g.is_ascii() {
            if pending.is_none() {
                pending = Some(i);
                start = col;
            }
        } else {
            if let Some(p) = pending.take() {
                emit(start, &text[p..i]);
            }
            emit(col, g);
        }
        col += columns(g, usize::MAX);
    }
    if let Some(p) = pending {
        emit(start, &text[p..]);
    }
}
mod grid;
mod shapes;
mod tab_groups;
mod tab_marks;
pub(crate) use grid::Grids;
pub(crate) use shapes::Shapes;
mod composition;
mod project_panel;
mod surface;
#[cfg(test)]
mod layout_tests {
    #[test]
    fn dialog_fits_both_panes_and_stays_compact() {
        assert_eq!(super::overlay_width(660. - super::BAR), 312.);
        assert_eq!(super::overlay_width(660.), 540.);
        assert_eq!(super::overlay_width(1920. - super::BAR), 540.);
    }
    #[test]
    fn radii_and_close_danger_contrast_match_design_tokens() {
        assert_eq!(super::R_XS, forge_ui::R_XS);
        assert_eq!(super::R_SM, forge_ui::R_SM);
        assert_eq!(super::R_MD, forge_ui::R_MD);
        assert_eq!(super::R_LG, forge_ui::R_LG);
        assert_eq!(super::R_XL, forge_ui::R_XL);
        assert!(
            forge_ui::contrast_ratio(forge_ui::CLOSE_ICON_ON_DANGER, super::Palette::CLOSE_HOVER)
                >= 4.5
        );
        assert!(
            forge_ui::contrast_ratio(
                forge_ui::CLOSE_ICON_ON_DANGER,
                super::Palette::CLOSE_PRESSED
            ) >= 4.5
        );
    }
    #[test]
    fn grid_anchors_after_combining_cjk_emoji() {
        let mut starts = vec![];
        super::grid_runs("e\u{301}中🙂X", |i, _| starts.push(i));
        assert_eq!(starts, [0, 1, 3, 5]);
        let mut mixed = Vec::new();
        super::grid_runs("ok 中e\u{301}🙂 end", |col, s| {
            mixed.push((col, s.to_string()))
        });
        assert_eq!(
            mixed.iter().map(|(col, _)| *col).collect::<Vec<_>>(),
            [0, 3, 5, 6, 8]
        );
        assert_eq!(
            mixed.iter().map(|(_, s)| s.as_str()).collect::<String>(),
            "ok 中e\u{301}🙂 end"
        );
    }
    #[test]
    fn ascii_shapes_together() {
        let mut starts = vec![];
        let mut calls = 0;
        super::grid_runs("build 97% done", |col, run| {
            assert_eq!((col, run), (0, "build 97% done"));
            calls += 1;
        });
        assert_eq!(calls, 1);
        super::grid_runs("build 97% 中 done", |i, t| starts.push((i, t.to_owned())));
        assert_eq!(
            starts,
            [
                (0, "build 97% ".to_owned()),
                (10, "中".to_owned()),
                (12, " done".to_owned())
            ]
        );
    }
}
