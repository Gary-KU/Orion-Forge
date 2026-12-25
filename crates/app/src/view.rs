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
            && !self.maximized
            && let Some(fitted) = self.split_faces[usize::from(editor)]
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
pub(crate) mod gallery;
mod graph;
pub(crate) mod labels;
pub(crate) mod lanes;
pub(crate) mod minimap;
mod pane_titles;
mod panes;
mod rail;
mod scrollbars;
pub(crate) use scrollbars::Scrollbars;
mod weather_preview;
use panes::{INSET_X, INSET_Y, Panes, pane_at, text_origin};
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
}
impl Captions {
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
mod home;
mod hotkeys;
mod review_panel;
pub(crate) mod switcher;
const BAR: f32 = 300.;
const TOP: f32 = 40.;
const BOTTOM: f32 = 28.;
/// Always-visible activity rail. The drawer opens to its right.
pub(crate) const ICONS: f32 = 52.;
/// Shape scale. Five radii only; nested corners use outer − padding.
pub(crate) const R_SM: f32 = 6.; // small chips, inputs
pub(crate) const R_MD: f32 = 10.; // buttons, list rows, tabs
pub(crate) const R_LG: f32 = 14.; // cards, drawers
pub(crate) const R_XL: f32 = 20.; // dialogs and sheets
/// The entire title row belongs to native caption buttons at the right edge.
pub(crate) const CAPTION: f32 = TOP;

pub(crate) mod caption;
pub(crate) use caption::native_caption;

/// Native minimize / maximize / close hit areas drawn in the client area.
/// Windows performs the actions itself (HTMINBUTTON etc.), so the elements
/// only need visuals and hover feedback.
pub(crate) fn caption_buttons(p: Palette, maxed: bool) -> Div {
    let key = |id: &'static str, glyph: &'static str, area: WindowControlArea, close: bool| {
        native_caption(id, area)
            .flex_none()
            .w(px(46.))
            .h(px(CAPTION))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |d| {
                if close {
                    d.bg(rgb(0xc42b1c))
                } else {
                    d.bg(rgb(p.hover))
                }
            })
            .active(move |d| {
                if close {
                    d.bg(rgb(0xb22a1c))
                } else {
                    d.bg(rgb(p.active))
                }
            })
            .child(icons::icon(glyph, 16., p.secondary))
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
impl Workspace {
    fn project_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let root = self
            .cwd
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .px_4()
                    .h(px(34.))
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(root),
                    )
                    .child(
                        div()
                            .id("tree-refresh")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .cursor_pointer()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(skin.secondary))
                            .hover(|s| s.text_color(rgb(skin.primary)))
                            .child(if self.project.tree_busy() {
                                "读取中"
                            } else {
                                "刷新"
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                if !s.project.tree_busy() {
                                    s.open_project(s.cwd.clone(), cx);
                                }
                            })),
                    ),
            )
            .child(self.button(31, "全文搜索".into(), "Ctrl ⇧ F", Action::Search, cx));

        if self.project.rows.is_empty() {
            panel = panel.child(div().flex_1().child(self.header("没有可见文件")));
        } else {
            panel = panel.child(
                uniform_list(
                    "project-rows",
                    self.project.rows.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(|tab| match &tab.content {
                            Content::Code(ed) => match &ed.origin {
                                Origin::Local(path) => path.strip_prefix(&s.cwd).ok(),
                                _ => None,
                            },
                            _ => None,
                        });
                        let mut items = Vec::new();
                        for i in range {
                            let Some(row) = s.project.rows.get(i) else {
                                break;
                            };
                            let relative = row.entry.relative.clone();
                            let title = relative
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let current = active == Some(relative.as_path());
                            let tint = if current { skin.accent } else { skin.secondary };
                            let glyph = if s.project.loading(&relative) {
                                crate::icons::icon("clock", 16., tint)
                            } else if row.entry.is_dir {
                                s.motion.chevron(row.expanded, 16., tint, |b|
                                    matches!(b, crate::motion::Branch::Folder(path) if path == &relative))
                            } else {
                                crate::icons::icon("file", 16., tint)
                            };
                            items.push(
                                div()
                                    .id(("project-row", i))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .pl(px(14. + 12. * row.depth.min(7) as f32))
                                    .pr_2()
                                    .h(px(32.))
                                    .cursor_pointer()
                                    .when(current, |d| {
                                        d.bg(rgba(skin.soft)).text_color(rgb(skin.accent))
                                    })
                                    .hover(|d| d.bg(rgb(skin.hover)))
                                    .child(glyph)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if s.project
                                            .rows
                                            .get(i)
                                            .is_some_and(|r| r.entry.relative == relative)
                                        {
                                            w.focus(&s.focus);
                                            s.activate_tree(i, cx);
                                        }
                                    })),
                            );
                        }
                        items
                    }),
                )
                .w_full()
                .flex_1()
                .min_h_0(),
            );
        }
        if matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        ) {
            panel = panel
                .child(self.button(32, "转到定义".into(), "F12", Action::Definition, cx))
                .child(self.button(33, "查找引用".into(), "⇧ F12", Action::References, cx))
                .child(self.button(34, "断点".into(), "F9", Action::Breakpoint, cx))
                .child(self.button(35, "调试".into(), "F5", Action::Debug, cx));
        }
        panel
    }

    fn debug_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let paused = self.debugger.paused();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(self.header(if paused.is_some() {
                "调试   ·   已暂停"
            } else {
                "调试   ·   运行中"
            }));
        if let Some(location) = self.debugger.description() {
            panel = panel.child(
                div()
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(skin.canvas))
                    .text_color(rgb(skin.error))
                    .text_size(px(12.))
                    .child(location),
            );
        }
        if paused.is_some() {
            panel = panel
                .child(self.button(41, "继续".into(), "F5", Action::Debug, cx))
                .child(self.button(42, "单步跳过".into(), "F10", Action::Step, cx));
        }
        panel = panel.child(self.button(43, "停止调试".into(), "⇧ F5", Action::EndDebug, cx));
        if let Some(pause) = paused {
            for (name, items) in [("局部变量", &pause.variables), ("调用栈", &pause.frames)]
            {
                panel = panel.child(self.header(name));
                if items.is_empty() {
                    panel = panel.child(
                        div()
                            .px_4()
                            .text_color(rgb(skin.secondary))
                            .child("暂不可用"),
                    );
                }
                for item in items {
                    panel = panel.child(
                        div()
                            .mx_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(skin.elevated))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .whitespace_normal()
                            .child(item.clone()),
                    );
                }
            }
        }
        panel
    }
}
impl Workspace {
    #[allow(clippy::too_many_arguments)]
    fn surface(
        &self,
        frame: Rc<Frame>,
        index: usize,
        shift: f32,
        stamp_width: f32,
        prefix_width: f32,
        symbol: Option<input::SymbolMark>,
        minimap: Option<Rc<minimap::DrawnMinimap>>,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let skin = self.theme.palette();
        let active = index == self.active;
        let face = self.face(index);
        let cell = face.cell();
        let height = f32::from(face.height);
        let cursor = if matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Code(_))
        ) {
            0
        } else {
            self.prefs.cursor
        };
        let pane = !self.tabs.is_empty();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let link = if active && self.prompt.is_none() {
            self.link_hover.clone()
        } else {
            None
        };
        let selection = self
            .selection
            .filter(|_| active)
            .map(|(a, b)| (a.min(b), a.max(b)));
        let shapes = self.shapes.clone();
        let glide = self.glide_offset(index);
        let terminal = matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Shell(_))
        );
        let pane_grid = terminal.then(|| {
            let slot = self
                .visible()
                .iter()
                .position(|x| *x == Some(index))
                .unwrap_or(0);
            grid::Pane {
                slot,
                frame: &frame,
                selection,
                selection_style: self.prefs.selection,
                theme: self.theme,
                face,
                active,
                stamp: stamp_width,
                prefix: prefix_width,
                shift,
                glide,
            }
        });
        let minimap_rect = self.minimap_rect.clone();
        let minimap_layout = self.minimap_layout.clone();
        let minimap_cache = self.minimap_cache.clone();
        let minimap_hover = active && self.minimap_hover;
        let minimap_drag = active && self.minimap_drag;
        let has_minimap = minimap.is_some();
        let layer = div().size_full().relative();
        #[cfg(not(windows))]
        let layer = layer.children(pane_grid.map_or_else(Vec::new, |p| {
            self.grid_batches.borrow_mut().bands(p, &shapes, cx)
        }));
        #[cfg(windows)]
        let draw = pane_grid.map(|p| self.grid_batches.borrow_mut().draw(p));
        #[cfg(windows)]
        let timing = frame.timing;
        // The paint callback needs only these two terminal fields. Release
        // the snapshot now so the next render can update it in place.
        let (cursor_at, exited) = (frame.cursor, frame.exited);
        let number_rows = frame.lines.len();
        let number_range = if terminal && self.prefs.terminal_numbers && prefix_width > 0. {
            match self.tabs.get(index).map(|tab| &tab.content) {
                Some(Content::Shell(sh)) => Some(sh.term.line_number_range()),
                _ => None,
            }
        } else {
            None
        };
        let code = (!terminal).then_some(frame);
        let marked = self.marked.clone();
        let prompt = self.prompt.is_some() || self.picker.is_some() || self.drawer_focused();
        layer.child(
            canvas(
                move |bounds, w, _| {
                    has_minimap.then(|| {
                        let right = f32::from(bounds.right()) - INSET_X;
                        let m_left = right - minimap_width;
                        let m_top = f32::from(bounds.top()) + INSET_Y;
                        let m_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(1.);
                        w.insert_hitbox(
                            box_at(m_left, m_top, minimap_width, m_h),
                            HitboxBehavior::Normal,
                        )
                    })
                },
                move |bounds, minimap_hit, w, cx| {
                    if active && !prompt {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    }
                    let left = f32::from(bounds.left()) + INSET_X + shift + stamp_width;
                    let top = f32::from(bounds.top()) + INSET_Y + glide;
                    if active && pane {
                        w.paint_quad(fill(
                            box_at(f32::from(bounds.left()), top, 1.5, 22.),
                            rgb(skin.accent),
                        ));
                    }
                    if terminal
                        && active
                        && !exited
                        && let Some((_, cur_row)) = cursor_at
                    {
                        let y = top + height * cur_row as f32;
                        let band = if skin.canvas > 0x808080 {
                            rgba(0x0000000a)
                        } else {
                            rgba(0xffffff0f)
                        };
                        w.paint_quad(fill(
                            box_at(
                                f32::from(bounds.left()),
                                y,
                                f32::from(bounds.size.width),
                                height,
                            ),
                            band,
                        ));
                        w.paint_quad(fill(
                            box_at(f32::from(bounds.left()), y, 2., height),
                            rgba((skin.accent << 8) | 0xb0),
                        ));
                    }
                    let mut cache = shapes.borrow_mut();
                    cache.begin(w.scale_factor());
                    #[cfg(windows)]
                    if let Some(draw) = draw {
                        crate::timing::paint(timing);
                        draw.paint(bounds, &mut cache, w, cx);
                    }
                    if let Some((first, _)) = number_range {
                        let cols = (prefix_width / cell).round() as usize;
                        let digits = cols.saturating_sub(1);
                        for i in 0..number_rows {
                            let text = format!("{:>digits$}", first + i);
                            cache.paint_text(
                                &text,
                                skin.secondary,
                                point(px(left - stamp_width), px(top + height * i as f32)),
                                face,
                                w,
                                cx,
                            );
                        }
                    }
                    if let Some(frame) = code {
                        for (i, line) in frame.lines.iter().enumerate() {
                            let y = top + height * i as f32;
                            if stamp_width > 0.
                                && let Some(Some(ms)) = frame.serial_timestamps.get(i)
                            {
                                cache.paint_text(
                                    &forge_terminal::serial_timestamp(*ms),
                                    skin.secondary,
                                    point(px(left - stamp_width), px(y)),
                                    face,
                                    w,
                                    cx,
                                );
                            }
                            let mut x = left;
                            for run in line {
                                let width = columns(&run.text, usize::MAX) as f32 * cell;
                                if run.bg != skin.canvas {
                                    w.paint_quad(fill(box_at(x, y, width, height), rgb(run.bg)));
                                }
                                if let Some((a, b)) = selection
                                    && i >= a.0
                                    && i <= b.0
                                {
                                    let start = if i == a.0 {
                                        (left + a.1 as f32 * cell).max(x)
                                    } else {
                                        x
                                    };
                                    let end = if i == b.0 {
                                        (left + b.1 as f32 * cell).min(x + width)
                                    } else {
                                        x + width
                                    };
                                    if end > start {
                                        let alpha =
                                            if skin.canvas > 0x808080 { 0x48 } else { 0x6b };
                                        w.paint_quad(fill(
                                            box_at(start, y, end - start, height),
                                            rgba((skin.accent << 8) | alpha),
                                        ));
                                    }
                                }
                                cache.paint_text(
                                    run.text.trim_end(),
                                    if run.bg == skin.canvas {
                                        skin.contrast(run.fg, active)
                                    } else {
                                        run.fg
                                    },
                                    point(px(x), px(y)),
                                    face,
                                    w,
                                    cx,
                                );
                                x += width;
                            }
                        }
                    }
                    for old in minimap_cache.take_dropped() {
                        let _ = w.drop_image(old);
                    }
                    if active && !has_minimap {
                        minimap_rect.set(None);
                        minimap_layout.set(None);
                    }
                    if let Some(mini) = minimap {
                        let right = f32::from(bounds.right()) - INSET_X;
                        let m_left = right - minimap_width;
                        let m_top = f32::from(bounds.top()) + INSET_Y;
                        let m_h = mini.layout.pane_height;
                        if active {
                            minimap_rect.set(Some([m_left, m_top, minimap_width, m_h]));
                            minimap_layout.set(Some(mini.layout));
                        }
                        minimap::paint(
                            &mini,
                            right,
                            m_top,
                            minimap_width,
                            skin,
                            minimap_hover,
                            minimap_drag,
                            active,
                            w,
                        );
                        if let Some(hit) = minimap_hit {
                            w.set_cursor_style(CursorStyle::Arrow, &hit);
                        }
                    }
                    if let Some(mark) = symbol {
                        let x = left + mark.start as f32 * cell;
                        let y = top + (mark.row + 1) as f32 * height - 2.;
                        w.paint_quad(fill(
                            box_at(x, y, (mark.end - mark.start) as f32 * cell, 1.),
                            rgba((skin.accent << 8) | 0xb0),
                        ));
                    }
                    if let Some(link) = &link {
                        let x = left + link.start as f32 * cell;
                        let y = top + (link.row + 1) as f32 * height - 2.;
                        w.paint_quad(fill(
                            box_at(x, y, (link.end - link.start) as f32 * cell, 1.),
                            rgb(skin.secondary),
                        ));
                    }
                    if let Some((x, y)) = cursor_at
                        && active
                        && !prompt
                        && !exited
                    {
                        let x = left + x as f32 * cell;
                        let y = top + y as f32 * height;
                        match cursor {
                            1 => w.paint_quad(fill(
                                box_at(x, y + 1., cell, height - 2.),
                                rgba((skin.accent << 8) | 0x99),
                            )),
                            2 => w.paint_quad(fill(
                                box_at(x, y + height - 3., cell, 2.),
                                rgb(skin.accent),
                            )),
                            _ => w.paint_quad(fill(
                                box_at(x, y + 2., 2., height - 3.),
                                rgb(skin.accent),
                            )),
                        }
                        if !prompt && !marked.is_empty() {
                            cache.paint_text(
                                &marked,
                                skin.accent,
                                point(px(x + 2.), px(y)),
                                face,
                                w,
                                cx,
                            );
                        }
                    }
                },
            )
            .size_full(),
        )
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        self.output_paint.begin_frame();
        self.grid_batches.borrow_mut().begin(
            window.scale_factor(),
            self.visible().iter().flatten().count(),
        );
        self.sync_git(cx);
        self.sync_bars(window, cx);
        self.sync_drafts(window, cx);
        self.sync_profile_query();
        let viewport = window.viewport_size();
        let skin = self.theme.palette();
        if let Some(sky) = self.weather.preview_sky() {
            if self.appearance_open() {
                return self.weather_preview(sky, skin, window, cx);
            }
            self.weather.cancel_preview();
        }
        let (rail, room, right) = self.rail.layout(
            f32::from(viewport.width),
            self.sidebar_hidden,
            self.right_tools || self.shortcut_rail,
        );
        let resizable = self.left_resizable()
            && self.prompt.is_none()
            && self.picker.is_none()
            && !self.hub_open()
            && self.divider_drag.is_none()
            && self.welcome.is_none();
        if !resizable {
            self.rail.release();
        }
        self.schedule_follow(cx);
        self.tab_names.groups.sync(self.tabs.len());
        let (slide, animating) = self.slide_frame(room + right, window);
        #[cfg(windows)]
        let pending_hint = self
            .tabs
            .get(self.active)
            .is_some_and(|tab| matches!(&tab.content, Content::Shell(sh) if sh.term.is_dirty()));
        let hint = self.history_hint();
        let serial_active = self.serial_session().is_some();
        let footer_visible = serial_active
            || hint.is_some()
            || self.offer_ft()
            || self.log_recording()
            || !self.prefs.hide_status
            || !self.status.is_empty()
            || self.transfers.pending() > 0;
        let bottom = if serial_active {
            serial_tools::HEIGHT
        } else {
            BOTTOM
        };
        let height = f32::from(viewport.height) - TOP - if footer_visible { bottom } else { 0. };
        if let Some(guide) = &self.welcome {
            let maxed = window.is_maximized();
            return guide
                .render(&self.focus, viewport, skin, cx)
                .relative()
                .when(self.client_caption, |d| {
                    d.child(caption_overlay(skin, maxed))
                })
                .map(|d| caption::frame(d, window, self.client_caption))
                .when(self.hub_open(), |d| {
                    d.child(self.hub_overlay(
                        f32::from(viewport.width),
                        f32::from(viewport.height),
                        cx,
                    ))
                });
        }
        let root = self
            .split
            .as_ref()
            .filter(|t| !self.maximized && t.valid(self.active, self.tabs.len()));
        let mut mosaic = panes::Mosaic::new(root, self.active, room, height);
        let grouped = self.tab_names.groups.group(self.active).is_some();
        let titles = mosaic.reserve_titles(grouped || (self.maximized && self.split.is_some()));
        let slide = if root.is_some() && !self.motion.sliding_split {
            0.
        } else {
            slide
        };
        if root.is_none() {
            self.split_faces = [None, None];
            self.split_zoom_manual = [false, false];
        } else {
            let mut next = [None; 2];
            let mut narrowest = [f32::INFINITY; 2];
            for &(i, b) in &mosaic.panes {
                let w = f32::from(b.size.width);
                if w >= room * 0.85 {
                    continue;
                }
                let editor = matches!(self.tabs.get(i).map(|t| &t.content), Some(Content::Code(_)));
                let role = usize::from(editor);
                if !self.split_zoom_manual[role] && w < narrowest[role] {
                    narrowest[role] = w;
                    next[role] = Some(fonts::fit_split(
                        fonts::pane(&self.prefs.ty, editor),
                        w,
                        editor,
                    ));
                }
            }
            self.split_faces = next;
        }
        let face = self.face(self.active);
        let active_bounds = mosaic
            .panes
            .iter()
            .find(|(i, _)| *i == self.active)
            .unwrap()
            .1;
        let (mut grid, stamp_width, prefix_width) =
            self.serial_grid(self.active, Panes::extent(active_bounds.size, face));
        let code_active = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        );
        let minimap_cols = ((minimap::WIDTH / face.cell()).ceil() as u16).max(1);
        let minimap_width =
            if code_active && !self.minimap_hidden && grid.0 > minimap_cols.saturating_add(44) {
                grid.0 -= minimap_cols;
                minimap::WIDTH
            } else {
                0.
            };
        let minimap_pane_h = (f32::from(active_bounds.size.height) - INSET_Y * 2.).max(1.);
        if self.grid != grid {
            self.selection = None;
            self.grid = grid;
            self.reveal_layout = true;
        }
        let grids: Vec<_> = mosaic
            .panes
            .iter()
            .map(|&(i, b)| {
                (
                    i,
                    self.serial_grid(i, Panes::extent(b.size, self.face(i))).0,
                )
            })
            .collect();
        if std::mem::take(&mut self.reveal_layout) {
            for &(index, dims) in &grids {
                if let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = self.tabs.get_mut(index)
                {
                    e.reveal(dims, &self.prefs);
                }
            }
        }
        // A single request per workspace frame, also when scroll and chrome overlap.
        if self.tick_grid(&grids) || animating {
            window.request_animation_frame();
        }
        self.schedule_syntax(cx);
        let mut label = "就绪".to_string();
        let code_grid = self.grid;
        let code_ty = self.prefs.ty;
        let mut minimap = None;
        let frame = match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Shell(s)) => {
                s.term.resize(self.grid.0, self.grid.1);
                if let Some(error) = s.term.take_io_error() {
                    self.status = error;
                }
                #[cfg(windows)]
                if s.pull_frame() {
                    self.link_hover = None;
                }
                #[cfg(not(windows))]
                if s.term.changed() {
                    s.term.update_frame(Rc::make_mut(&mut s.frame));
                }
                label = if s.frame.exited {
                    "进程已退出".into()
                } else if s.term.serial_reconnecting() {
                    "串口重连中".into()
                } else {
                    format!("{} × {}     UTF-8", self.grid.0, self.grid.1)
                };
                s.frame.clone()
            }
            Some(Content::Code(ed)) => {
                ed.doc.set_default_crlf(self.prefs.crlf);
                let (r, c) = ed.doc.cursor();
                label = format!(
                    "UTF-8    {}     行 {}   列 {}    /    {} 行",
                    if ed.doc.uses_crlf() { "CRLF" } else { "LF" },
                    r + 1,
                    c + 1,
                    ed.doc.line_count()
                );
                if let Some(tree) = ed.colors.at(ed.doc.stamp().0) {
                    label.push_str(if tree.is_incremental() {
                        "    Tree-sitter · 增量"
                    } else {
                        "    Tree-sitter"
                    });
                }
                if let Some((page, n)) = ed.doc.page() {
                    label = format!(
                        "{} {}/{}  ·  Ctrl PgUp / PgDn    F4 追踪    Ctrl F 查找    F8 错误",
                        if ed.log.following() {
                            "追踪中"
                        } else {
                            "只读块"
                        },
                        page + 1,
                        n
                    );
                }
                if minimap_width > 0. {
                    let frac_override = if self.prefs.wrap {
                        let wrap = wrapped::Wrap::new(code_grid, ed.typography(code_ty));
                        let end = wrap.last_page(&ed.doc, code_grid.1 as usize);
                        Some(if end <= 0. {
                            0.
                        } else {
                            (wrapped::Wrap::position(&ed.doc, ed.top, ed.wrap_start) / end) as f32
                        })
                    } else {
                        None
                    };
                    minimap = Some(Rc::new(ed.minimap_image(
                        &self.minimap_cache,
                        code_grid,
                        minimap_pane_h,
                        self.theme,
                        code_ty,
                        frac_override,
                    )));
                } else {
                    self.minimap_cache.clear();
                }
                Rc::new(ed.frame_with_selection(
                    self.grid,
                    self.debugger.lines(ed),
                    skin,
                    self.prefs.ty,
                    self.prefs.wrap,
                    self.prefs.selection,
                ))
            }
            Some(Content::Graph(repo)) => {
                label = format!("Git Graph    ·    {}    ·    只读", repo.caption());
                Rc::new(Frame::default())
            }
            None => Rc::new(Frame::default()),
        };
        let (col, row) = frame.cursor.unwrap_or_default();
        self.origin = text_origin(active_bounds, rail, slide + stamp_width);
        self.origin.y += px(self.glide_offset(self.active));
        if self.prompt.is_none() {
            self.ime = box_at(
                f32::from(self.origin.x) + col as f32 * face.cell(),
                f32::from(self.origin.y) + row as f32 * f32::from(face.height),
                face.cell(),
                f32::from(face.height),
            );
        }
        let mut symbols = input::Symbols::new(window);
        let mark = symbols.track(self, self.active, self.origin, self.grid);
        let screen = self.surface(
            frame,
            self.active,
            slide,
            stamp_width,
            prefix_width,
            mark,
            minimap,
            minimap_width,
            cx,
        );
        let active = self.active;
        let second: Vec<_> = mosaic
            .panes
            .iter()
            .copied()
            .filter(|(i, _)| *i != active)
            .map(|(index, bounds)| {
                if let Content::Graph(repo) = &self.tabs[index].content {
                    return pane_at(bounds)
                        .child(self.git_preview(repo, index, cx))
                        .into_any_element();
                }
                let (peer_grid, stamp_width, prefix_width) =
                    self.serial_grid(index, Panes::extent(bounds.size, self.face(index)));
                let frame = match &mut self.tabs[index].content {
                    Content::Graph(_) => unreachable!(),
                    Content::Shell(s) => {
                        s.term.resize(peer_grid.0, peer_grid.1);
                        #[cfg(windows)]
                        {
                            if let Some(error) = s.term.take_io_error() {
                                self.status = error;
                            }
                            s.pull_frame();
                        }
                        #[cfg(not(windows))]
                        if s.term.changed() {
                            s.term.update_frame(Rc::make_mut(&mut s.frame));
                        }
                        s.frame.clone()
                    }
                    Content::Code(ed) => Rc::new(ed.frame_with_selection(
                        peer_grid,
                        self.debugger.lines(ed),
                        skin,
                        self.prefs.ty,
                        self.prefs.wrap,
                        self.prefs.selection,
                    )),
                };
                let mut origin = text_origin(bounds, rail, stamp_width);
                origin.y += px(self.glide_offset(index));
                let mark = symbols.track(self, index, origin, peer_grid);
                pane_at(bounds)
                    .on_drop(self.upload_drop(index, cx))
                    .when_else(mark.is_some(), |d| d.cursor_pointer(), |d| d.cursor_text())
                    .child(self.surface(
                        frame,
                        index,
                        0.,
                        stamp_width,
                        prefix_width,
                        mark,
                        None,
                        0.,
                        cx,
                    ))
                    .children(self.grid_bars(index, peer_grid, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e, w, cx| {
                            if s.visible().contains(&Some(index))
                                && s.prompt.is_none()
                                && s.picker.is_none()
                            {
                                s.select(index);
                                // The next render has not yet installed the new active origin.
                                s.origin = origin;
                                s.grid = peer_grid;
                                s.click_grid(e, w, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e, w, cx| {
                            if s.visible().contains(&Some(index))
                                && s.prompt.is_none()
                                && s.picker.is_none()
                            {
                                s.select(index);
                                s.origin = origin;
                                s.grid = peer_grid;
                                s.context_grid(e, w, cx)
                            }
                        }),
                    )
                    .on_scroll_wheel(cx.listener(move |s, e, _, cx| {
                        if s.visible().contains(&Some(index))
                            && s.prompt.is_none()
                            && s.picker.is_none()
                        {
                            s.wheel_grid(index, peer_grid, e, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let body = pane_at(active_bounds)
            .on_drop(self.upload_drop(active, cx))
            .when(!self.tabs.is_empty(), |d| {
                d.when_else(mark.is_some(), |d| d.cursor_pointer(), |d| d.cursor_text())
            })
            .child(screen)
            .children(self.grid_bars(active, self.grid, cx))
            .when(
                self.tabs.is_empty()
                    && (self.prompt.is_none() || self.appearance_open())
                    && self.picker.is_none(),
                |d| d.child(self.home(room, height, cx)),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_grid))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_grid))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_edit_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_edit_drag))
            .when(self.picker.is_none() && self.prompt.is_none(), |d| {
                d.on_scroll_wheel(cx.listener(Self::wheel))
            });
        let body = if let Some(Content::Graph(repo)) = self.tabs.get(active).map(|t| &t.content) {
            pane_at(active_bounds)
                .child(self.git_panel(repo, active_bounds.size, cx))
                .into_any_element()
        } else {
            body.into_any_element()
        };
        // Draw above both panes and consume clicks before they can move focus.
        let appearance = self.appearance_open();
        let overlay = if appearance || self.hub_open() || self.session_open() {
            None
        } else if let Some(picker) = &self.picker {
            let trust = matches!(
                picker.items,
                picker::Choices::Trust(_) | picker::Choices::Launch(_)
            );
            Some(
                self.overlay(room, 12., self.picker_view(picker, height < 368., cx))
                    // Scrolling a long path must never move the selection from Cancel to Allow.
                    .when(!trust, |d| d.on_scroll_wheel(cx.listener(Self::wheel))),
            )
        } else {
            self.prompt.as_ref().map(|prompt| {
                if let Mode::Switch(index) = prompt.mode {
                    return self.switcher_panel(prompt, index, room, height, cx);
                }
                if let Mode::SerialLog(panel) = &prompt.mode {
                    return self.serial_log_panel(prompt, panel, room, height, cx);
                }
                if let Mode::DevTools = &prompt.mode {
                    return self.dev_tools_panel(room, height, cx);
                }
                if let Mode::SerialTools(owner) = &prompt.mode {
                    return self.serial_tool_panel(owner, room, height, cx);
                }
                if let Mode::Quick(files) = &prompt.mode {
                    return self.quick_panel(prompt, files, room, height, cx);
                }
                if let Mode::Publish(review) = &prompt.mode {
                    return self.review_panel(review, room, height, cx);
                }
                let top = if height < 410. { 18. } else { 62. };
                self.overlay(room, top, self.prompt_view(prompt, cx))
            })
        };
        #[cfg(windows)]
        let hint = if pending_hint {
            let current = self.history_hint();
            if !footer_visible && (current.is_some() || self.offer_ft()) {
                // Only a newly visible footer can change the terminal's height.
                window.request_animation_frame();
            }
            current
        } else {
            hint
        };
        let offer_ft = self.offer_ft() && hint.is_none();
        let index_chip = self.index_chip(cx);
        if let Some(state) = self.indicators(index_chip.is_some()) {
            label = state;
        }
        let pending = self.transfers.pending();
        if pending > 0 {
            label = format!("⇅ {pending}    {label}");
        }
        let footer = if serial_active {
            self.serial_footer(room, cx)
        } else {
            div()
                .h(px(BOTTOM))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .bg(rgb(skin.surface))
                .text_size(px(12.))
                .px_4()
                .when(offer_ft, |d| d.child(self.ft_tip(cx)))
                .when_some(hint.clone(), |d, txt| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(rgb(skin.accent))
                            .child(txt),
                    )
                })
                .when(!offer_ft && hint.is_none(), |d| {
                    d.child(
                        div()
                            .flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(crate::icons::icon(
                                if self.status.is_empty() {
                                    "folder"
                                } else {
                                    "panel"
                                },
                                14.,
                                skin.secondary,
                            ))
                            .child(
                                div()
                                    .text_color(rgb(skin.secondary))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(if self.status.is_empty() {
                                        self.tabs
                                            .get(self.active)
                                            .and_then(Tab::remote_file)
                                            .map(|f| format!("{}   {}", f.host, f.path))
                                            .unwrap_or_else(|| {
                                                if self.project.has_tree || !self.tabs.is_empty() {
                                                    let raw = self.cwd.display().to_string();
                                                    let max = if room < 700. { 36 } else { 58 };
                                                    middle_ellipsis(&raw, max)
                                                } else {
                                                    "本地工作区".into()
                                                }
                                            })
                                    } else {
                                        self.status.clone()
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(rgb(skin.secondary))
                        .when_some(index_chip, |d, chip| d.child(chip))
                        .when_some(self.completion_chip(cx), |d, chip| {
                            d.child(chip)
                                .child(div().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(!self.right_expanded() && room > 680., |d| {
                            d.child(
                                div()
                                    .id("open-quick-commands")
                                    .cursor_pointer()
                                    .rounded(px(4.))
                                    .px_1()
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child("快捷命令")
                                    .on_click(cx.listener(|s, _, _, cx| s.show_commands(cx))),
                            )
                            .child(div().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(self.can_session_log(), |d| d.child(self.log_indicator(cx)))
                        .when(self.tabs.is_empty() && self.operation.is_none(), |d| {
                            d.child(div().size(px(5.)).rounded_full().bg(rgb(skin.ok)))
                        })
                        .child(label),
                )
        };
        let tab_bar = self.tab_bar(room + right, window.is_maximized(), cx);
        let reduced = self.prefs.motion_level() == appearance::MotionLevel::Reduced;
        // Animate only the sheet, with no persistent frame timer.
        let sheet_offset = if appearance
            && !reduced
            && let Some(start) = self.appearance.opened_at
        {
            let remaining = 1. - start.elapsed().as_secs_f32() / 0.16;
            if remaining > 0. {
                window.request_animation_frame();
                18. * remaining.powi(3)
            } else {
                0.
            }
        } else {
            0.
        };
        let sky = self.weather.layer(skin, reduced, cx);
        if sky.is_some() {
            window.request_animation_frame();
        }
        div()
            .size_full()
            .relative()
            .flex()
            .bg(rgb(skin.canvas))
            .text_color(rgb(skin.primary))
            .font_family(fonts::ui())
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .map(|d| symbols.bind(d, cx))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(Self::mouse_history),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(Self::mouse_history),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(tab_bar)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .when_some(
                                                self.appearance.backdrop.image(),
                                                |d, image| {
                                                    d.child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .overflow_hidden()
                                                            .opacity(
                                                                f32::from(
                                                                    if self.tabs.is_empty() {
                                                                        self.appearance
                                                                            .backdrop
                                                                            .opacity()
                                                                    } else {
                                                                        self.appearance
                                                                            .backdrop
                                                                            .work_opacity(
                                                                                self.theme,
                                                                            )
                                                                    },
                                                                ) / 100.,
                                                            )
                                                            .child(
                                                                img(image)
                                                                    .size_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when_some(sky, |d, layer| d.child(layer))
                                            .child(body)
                                            .children(second)
                                            .when(titles, |d| {
                                                d.children(mosaic.panes.iter().enumerate().map(
                                                    |(slot, &(i, b))| {
                                                        self.pane_title(slot, i, b, cx)
                                                    },
                                                ))
                                            })
                                            .children(mosaic.lines.into_iter().map(
                                                |(drag, line)| {
                                                    let mut hit = line;
                                                    let mut strip = line;
                                                    strip.origin = point(px(0.), px(0.));
                                                    if drag.down {
                                                        hit.origin.y -= px(3.);
                                                        hit.size.height += px(6.);
                                                        strip.origin.y = px(3.);
                                                    } else {
                                                        hit.origin.x -= px(3.);
                                                        hit.size.width += px(6.);
                                                        strip.origin.x = px(3.);
                                                    }
                                                    pane_at(hit)
                                                        .occlude()
                                                        .cursor(if drag.down {
                                                            CursorStyle::ResizeUpDown
                                                        } else {
                                                            CursorStyle::ResizeLeftRight
                                                        })
                                                        .child(
                                                            pane_at(strip).bg(rgba(skin.hairline)),
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |s, _, _, cx| {
                                                                if s.prompt.is_none()
                                                                    && s.picker.is_none()
                                                                {
                                                                    s.divider_drag = Some(drag);
                                                                    cx.notify();
                                                                }
                                                                cx.stop_propagation();
                                                            }),
                                                        )
                                                },
                                            ))
                                            .when_some(
                                                self.jump_hint_banner(
                                                    active_bounds,
                                                    room,
                                                    minimap_width,
                                                    cx,
                                                ),
                                                |d, el| d.child(el),
                                            )
                                            .when(code_active && self.minimap_hidden, |d| {
                                                let top = f32::from(active_bounds.origin.y) + 10.;
                                                let right = (room
                                                    - f32::from(active_bounds.right()))
                                                .max(0.)
                                                    + 6.;
                                                d.child(
                                                    div()
                                                        .id("minimap-restore")
                                                        .absolute()
                                                        .top(px(top))
                                                        .right(px(right))
                                                        .w(px(22.))
                                                        .h(px(28.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(px(R_SM))
                                                        .bg(rgba((skin.elevated << 8) | 0xcc))
                                                        .border_1()
                                                        .border_color(rgba(skin.hairline))
                                                        .cursor_pointer()
                                                        .hover(move |h| {
                                                            h.bg(rgb(skin.hover))
                                                                .border_color(rgba(skin.edge))
                                                        })
                                                        .child(crate::icons::icon(
                                                            "panel",
                                                            13.,
                                                            skin.secondary,
                                                        ))
                                                        .on_click(cx.listener(|s, _, w, cx| {
                                                            w.focus(&s.focus);
                                                            s.toggle_minimap(cx);
                                                        })),
                                                )
                                            })
                                            .when_some(self.divider_drag, |d, drag| {
                                                d.child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .occlude()
                                                        .cursor(if drag.down {
                                                            CursorStyle::ResizeUpDown
                                                        } else {
                                                            CursorStyle::ResizeLeftRight
                                                        })
                                                        .on_mouse_move(cx.listener(
                                                            move |s, e: &MouseMoveEvent, _, cx| {
                                                                if e.dragging() {
                                                                    let coord = if drag.down {
                                                                        f32::from(e.position.y)
                                                                            - TOP
                                                                    } else {
                                                                        f32::from(e.position.x)
                                                                            - rail
                                                                    };
                                                                    if let Some(t) = &mut s.split {
                                                                        t.set_ratio(
                                                                            drag.id,
                                                                            ((coord - drag.start)
                                                                                * 100.
                                                                                / drag.span.max(1.))
                                                                            .round()
                                                                                as i16,
                                                                        );
                                                                        s.reveal_layout = true;
                                                                    }
                                                                } else {
                                                                    s.divider_drag = None;
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .on_mouse_up(
                                                            MouseButton::Left,
                                                            cx.listener(|s, _, _, cx| {
                                                                s.divider_drag = None;
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .on_mouse_up_out(
                                                            MouseButton::Left,
                                                            cx.listener(|s, _, _, cx| {
                                                                s.divider_drag = None;
                                                                cx.notify();
                                                            }),
                                                        ),
                                                )
                                            })
                                            .children(overlay),
                                    )
                                    .when(footer_visible, |d| d.child(footer)),
                            )
                            .child(self.right_column(right, cx)),
                    ),
            )
            .when(resizable, |d| d.child(self.rail_grip(cx)))
            .children(self.session_overlay(viewport, cx))
            .when(appearance, |d| {
                let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
                let inset = if w < 680. || h < 510. { 0. } else { 12. };
                let sheet = self.gallery((w - 2. * inset).max(0.), (h - 2. * inset).max(0.), cx);
                // Sibling hitboxes prevent sheet clicks reaching the dismiss target.
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("settings-dismiss")
                                .absolute()
                                .inset_0()
                                .bg(rgba(0x00000042))
                                .on_click(cx.listener(|s, _, _, cx| s.close_settings(cx))),
                        )
                        .child(
                            sheet
                                .absolute()
                                .top(px(inset))
                                .right(px(inset - sheet_offset)),
                        ),
                )
            })
            .when(self.hub_open(), |d| {
                d.child(self.hub_overlay(f32::from(viewport.width), f32::from(viewport.height), cx))
            })
            .map(|d| caption::frame(d, window, self.client_caption))
    }
}
#[cfg(test)]
mod layout_tests {
    #[test]
    fn dialog_fits_both_panes_and_stays_compact() {
        assert_eq!(super::overlay_width(660. - super::BAR), 312.);
        assert_eq!(super::overlay_width(660.), 540.);
        assert_eq!(super::overlay_width(1920. - super::BAR), 540.);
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
