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
        fonts::pane(&self.prefs.ty, editor)
    }
}
pub const H: f32 = fonts::FIELD_LINE;
use crate::theme::Palette;
mod chrome;
mod explorer;
pub(crate) mod gallery;
mod graph;
pub(crate) mod labels;
pub(crate) mod lanes;
mod panes;
mod rail;
use panes::{INSET_X, INSET_Y, Panes, pane_at, text_origin};
pub(crate) use rail::Rail;
#[derive(Default)]
pub(super) struct Captions {
    keys: Vec<(String, String, String)>,
    width: usize,
    names: Vec<SharedString>,
    side: Vec<SharedString>,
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
        let captions = |columns| {
            labels::captions(tabs, columns)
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
            self.side = captions(SIDE_WIDTH);
            self.numbers.truncate(tabs.len());
            for i in self.numbers.len()..tabs.len() {
                self.numbers.push(format!("{:02}", i + 1).into());
            }
        }
        self.width = width;
        self.names = if width == SIDE_WIDTH {
            self.side.clone()
        } else {
            captions(width)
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

mod caption;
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
fn middle_ellipsis(text: &str, max_chars: usize) -> String {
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
mod shapes;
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
    fn picker_view(&self, p: &picker::Picker, compact: bool, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let total = p.len();
        let base = p.selected / 6 * 6;
        let trust = matches!(
            &p.items,
            picker::Choices::Trust(_) | picker::Choices::Launch(_)
        );
        let mut menu = div()
            .bg(rgb(skin.elevated))
            .p_2()
            .shadow_md()
            .rounded(px(9.))
            .border_1()
            .border_color(rgba(skin.edge));
        let details = match &p.items {
            picker::Choices::Trust(prompt) => {
                Some((["服务", "目录"].as_slice(), prompt.paths().to_vec()))
            }
            picker::Choices::Launch(request) => Some((
                ["调试器", "程序", "断点"].as_slice(),
                request.paths().to_vec(),
            )),
            _ => None,
        };
        if let Some((labels, paths)) = details {
            menu = menu.child(
                div()
                    .px_2()
                    .py_1()
                    .whitespace_normal()
                    .line_height(px(18.))
                    .text_color(rgb(skin.warn))
                    .child(p.title()),
            );
            for (i, path) in paths.into_iter().enumerate() {
                menu = menu.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .rounded_md()
                        .bg(rgb(skin.canvas))
                        .px_2()
                        .py_1()
                        .mb_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .child(labels[i]),
                        )
                        .child(
                            div()
                                .id(("trust-path", i))
                                .flex_1()
                                .min_w_0()
                                .max_h(px(if compact { 34. } else { 51. }))
                                .overflow_y_scroll()
                                .child(div().w_full().whitespace_normal().child(path)),
                        ),
                );
            }
        } else {
            menu = menu.child(
                div()
                    .flex()
                    .px_2()
                    .items_center()
                    .h(px(32.))
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(rgb(skin.accent))
                            .child(p.title()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.secondary))
                            .child(format!("{} / {}    Esc", p.selected + 1, total)),
                    ),
            );
        }
        let files = matches!(&p.items, picker::Choices::Files { .. });
        if files {
            let mut tools = div()
                .flex()
                .flex_wrap()
                .px_2()
                .items_center()
                .gap_2()
                .min_h(px(28.));
            for (id, key, title) in [
                (0, "u", "上传 U"),
                (1, "r", "刷新 R"),
                (2, "n", "新建 N"),
                (3, "s", self.file_worker.sort_label()),
                (5, "f", "远程搜索 F"),
                (4, "d", "断开 D"),
            ] {
                tools = tools.child(
                    div()
                        .id(("file-tool", id as usize))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(|s| s.text_color(rgb(skin.primary)))
                        .child(title)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.picker_key(key, cx);
                        })),
                );
            }
            menu = menu.child(tools);
        }
        for i in base..(base + 6).min(total) {
            let editable = matches!(&p.items,picker::Choices::Files{entries,..} if i>0 && !entries[i-1].is_dir);
            let (name, detail) = p.label(i);
            menu = menu.child(
                div()
                    .id(("choice", i))
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(if p.selected == i {
                        rgba(skin.soft)
                    } else {
                        rgb(skin.elevated)
                    })
                    .hover(|s| s.bg(rgb(skin.hover)))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(trust, |d| {
                                d.whitespace_normal()
                                    .text_size(px(12.))
                                    .line_height(px(15.))
                            })
                            .child(name),
                    )
                    .when(editable, |d| {
                        d.child(
                            div()
                                .id(("edit-file", i))
                                .rounded_md()
                                .px_2()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .hover(|s| s.bg(rgb(skin.active)))
                                .child("编辑")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    s.edit_remote(i, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.accent))
                            .text_size(px(11.))
                            .child(detail),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.pick(i, cx);
                    })),
            );
        }
        menu.child(
            div()
                .pt_1()
                .px_2()
                .text_color(rgb(skin.secondary))
                .text_size(px(11.))
                .child(if trust {
                    "滚轮查看路径    ↑ ↓ 选择    Enter 确认    Esc 取消"
                } else if files {
                    "↑ ↓ 选择    Enter 下载或进入目录    E 编辑    L 日志"
                } else {
                    "↑ ↓ 选择    PgUp / PgDn 翻页    Enter 确认"
                }),
        )
    }
    pub(crate) fn overlay(&self, room: f32, top: f32, panel: Div) -> Div {
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((top - self.motion.overlay_y().round()).max(0.)))
            .occlude()
            .bg(rgba((self.theme.palette().canvas << 8) | 0x62))
            .child(panel.w(px(overlay_width(room))))
    }

    pub(crate) fn prompt_input(
        &self,
        p: &Prompt,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let empty = p.value.is_empty() && self.marked.is_empty();
        let text = if empty {
            hint.to_owned()
        } else {
            format!("{}{}", p.value, self.marked)
        };
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty { skin.secondary } else { skin.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.into(),
                    px(fonts::FIELD_SIZE),
                    &[run],
                    None,
                );
                // Input is append-only. Keep the tail visible and anchor the OS
                // candidate window to the actual glyph advance, even in split view.
                let advance = if empty { px(0.) } else { line.width };
                let inset = (advance + px(2.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let caret = Bounds::new(
                    point(x + advance, bounds.top() + px(1.)),
                    size(px(1.5), px(H - 2.)),
                );
                let origin = point(if empty { x + px(3.) } else { x }, bounds.top());
                let _ = line.paint(origin, px(H), window, cx);
                window.paint_quad(fill(caret, rgb(skin.accent)));
                entity.update(cx, |s, _| s.ime = caret);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .w_full()
        .h(px(H));

        div()
            .flex()
            .items_center()
            .bg(rgb(skin.canvas))
            .border_1()
            .border_color(rgb(if p.field_error().is_some() {
                skin.error
            } else {
                skin.accent
            }))
            .rounded(px(6.))
            .h(px(40.))
            .px(px(12.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, _| w.focus(&s.focus)),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
    }

    fn prompt_view(&self, p: &Prompt, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let (glyph, label, hint, submit) = match &p.mode {
            Mode::Restore(_) => ("layout", "合并已保存的本地布局？保留当前标签", "", "合并"),
            Mode::Keys
            | Mode::Appearance
            | Mode::Hub
            | Mode::Switch(_)
            | Mode::Quick(_)
            | Mode::SerialLog(_)
            | Mode::SerialTools(_)
            | Mode::Publish(_) => {
                unreachable!("custom review panel")
            }
            Mode::Replace(_) => (
                "upload",
                "原位保存并保留备份",
                "输入大写 SAVE 后确认",
                "保存原文件",
            ),
            Mode::Intel(_) => ("code", "发送当前文档给远程语言服务？", "", "本次允许"),
            Mode::Index(req) => req.labels(),
            Mode::Upload(..) => ("upload", "上传到私有目录？若目标存在将停止", "", "上传"),
            Mode::DropUpload(offer) if offer.authorizing() => {
                ("upload", "允许写入挂载项目？", "", "仅本次上传")
            }
            Mode::DropUpload(_)
                if p.value.starts_with('/')
                    && self.desk().is_some_and(|d| {
                        d.scope.as_ref().is_some_and(|scope| {
                            scope.root().starts_with('/') && scope.resolve_ft(&p.value).is_some()
                        })
                    }) =>
            {
                (
                    "upload",
                    "挂载项目 · 核对后需单独授权",
                    "远程路径，含文件名",
                    "核对路径",
                )
            }
            Mode::DropUpload(_) => ("upload", "确认 SFTP 上传", "远程路径，含文件名", "确认上传"),
            Mode::Mkdir(_) => ("folder", "新建远程目录", "仅输入一级目录名", "新建"),
            Mode::AgentSearch(_) => ("search", "远程搜索", "输入搜索内容", "搜索"),
            Mode::AddSsh => (
                "star",
                "收藏 SSH",
                "名称 | user@host:port | 可选分组",
                "收藏",
            ),
            Mode::AddSftp => (
                "star",
                "收藏 SFTP",
                "名称 | user@host:port | 可选分组",
                "收藏",
            ),
            Mode::FilterProfiles => (
                "search",
                "筛选收藏会话",
                "名称、分组、主机或协议",
                "保留筛选",
            ),
            Mode::DeleteProfile => ("trash", "移除本地收藏？", "", "移除"),
            Mode::ConfirmFollow => ("link", "跟随 SSH 目录变化？", "", "启用跟随"),
            Mode::RemoteDirectory { .. } => (
                "folder",
                "核对远程项目",
                "~ 或 ~/projects/demo",
                "核对并打开",
            ),
            Mode::Browse => ("folder", "浏览 SFTP", "user@host:port", "浏览"),
            Mode::Connect(_) => unreachable!("handled by session_dialog"),
            Mode::Sftp => ("transfer", "连接 SFTP", "user@host:port", "连接"),
            Mode::GitFilter(true) => (
                "folder",
                "提交路径",
                "相对路径，如 drivers/gpu/drm，留空清除",
                "筛选",
            ),
            Mode::GitFilter(false) => ("search", "搜索提交", "标题、作者或 SHA，留空清除", "搜索"),
            Mode::Search => ("search", "全文搜索", "输入关键词，留空列出文件", "搜索"),
            Mode::Hex { .. } => ("code", "发送原始字节", "41 42 0D", "发送"),
            Mode::EnableFt(_) => ("terminal", "仅在可信 Bash 的空提示符下启用", "", "发送命令"),
            Mode::ConfirmFtProject(_) => ("folder", "信任并记住这个远程项目？", "", "授权并打开"),
            Mode::Paste(_) if p.raw_paste() => {
                ("terminal", "换行可能立即执行命令", "", "按原文发送")
            }
            Mode::Paste(_) => ("terminal", "确认粘贴到当前终端？", "", "括号粘贴"),
            Mode::Discard => ("file", "是否放弃未保存的修改？", "", "放弃修改"),
            Mode::ReloadLocal(_) => ("file", "从磁盘重新加载？", "", "放弃修改并重载"),
        };
        let note = match &p.mode {
            Mode::ReloadLocal(_) => Some(
                "重新加载将丢弃未保存的修改和撤销记录。按 Esc 取消并保留当前内容，可先另存副本。",
            ),
            Mode::DropUpload(offer) => Some(offer.note()),
            Mode::ConfirmFtProject(_) => Some(
                "仅记住此 SSH 主机和实际项目目录的读取权限。更换主机或目录需重新授权。Esc 取消。",
            ),
            Mode::EnableFt(_) => {
                Some("先完成 SSH 登录，确认没有正在运行的程序。仅本次会话生效，不修改启动文件。")
            }
            Mode::Paste(_) if p.raw_paste() => Some(
                "未检测到括号粘贴。按原文发送会保留所有换行，可能逐行执行。仅在确认执行时按 Ctrl+Enter。",
            ),
            Mode::Paste(_) => {
                Some("终端已启用括号粘贴。换行统一为 LF，不追加回车。目标程序仍可能执行命令。")
            }
            Mode::Replace(_) => Some(
                "Linux 上的 forge-remote-agent 将再次比对原文，原子交换并保留隐藏备份。仅用于可信私有项目。",
            ),
            Mode::Intel(req) => Some(req.consent()),
            Mode::Index(req) => Some(req.note()),
            Mode::AgentSearch(_) => Some("将通过 SSH 启动 ~/.local/bin/forge-remote-agent"),
            Mode::ConfirmFollow => Some(
                "仅在当前终端和远程侧栏可见时，使用现有 SFTP 连接读取下方目录及子目录列表。离开范围后停止。",
            ),
            Mode::RemoteDirectory { reported: true, .. } => {
                Some("确认后记住此主机和项目的读取权限。登录根目录仅供浏览。Ctrl+U 清空")
            }
            Mode::RemoteDirectory { .. } => {
                Some("可输入绝对路径或 ~/项目。软链接将先核对真实目录。Ctrl+U 清空")
            }
            Mode::Browse => Some("需要已知主机与公钥"),
            Mode::AddSsh | Mode::AddSftp => {
                Some("可选择已有分组，或在地址后加 | RK3566/开发板。最多三级。")
            }
            Mode::FilterProfiles => Some("空格分隔多个条件。Ctrl+U 清空，Esc 取消。"),
            Mode::Hex { .. } => Some("按 Enter 或点击发送将直接发送原始字节，不转换换行。"),
            _ => None,
        };
        let target = match &p.mode {
            Mode::Hex { .. } => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::DropUpload(offer) => Some(offer.summary(&p.value)),
            Mode::ConfirmFtProject(req) => Some(format!("SFTP    {}", req.host())),
            Mode::Paste(_) | Mode::EnableFt(_) => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::Replace(review) => Some(review.file.label()),
            Mode::Index(req) => Some(req.target()),
            Mode::RemoteDirectory { host, .. } => Some(format!("SFTP    {host}")),
            Mode::Mkdir(panel) | Mode::AgentSearch(panel) => match &panel.items {
                picker::Choices::Files { host, dir, .. } => {
                    Some(format!("目标   {host}   ·   {dir}"))
                }
                _ => None,
            },
            _ => None,
        };
        let input = if p.editable() {
            self.prompt_input(p, hint, cx)
        } else {
            let value = match &p.mode {
                Mode::Paste(_) => board::preview(&p.value),
                Mode::Discard => "确认后将关闭文件".to_owned(),
                _ => p.value.clone(),
            };
            div().bg(rgb(skin.canvas)).rounded(px(6.)).p_3().child(
                div()
                    .id("prompt-summary")
                    .max_h(px(88.))
                    .overflow_y_scroll()
                    .child(div().w_full().whitespace_normal().child(value)),
            )
        };
        let mount_consent = p.mount_consent();
        let tool_confirmation = p.tool_confirmation();
        let reload = matches!(p.mode, Mode::ReloadLocal(_));
        let paste = matches!(p.mode, Mode::Paste(_));
        let raw_paste = p.raw_paste();
        let shortcut = if tool_confirmation {
            "点击"
        } else if mount_consent {
            "Ctrl+Shift+Enter"
        } else if raw_paste
            || matches!(
                p.mode,
                Mode::DropUpload(_) | Mode::ConfirmFtProject(_) | Mode::ReloadLocal(_)
            )
        {
            "Ctrl+Enter"
        } else {
            "Enter"
        };
        let mut actions = div().flex().justify_end().gap_2();
        for (key, title, shortcut, primary) in [
            ("escape", "取消", "Esc", false),
            ("enter", submit, shortcut, true),
        ] {
            actions = actions.child(
                div()
                    .id(key)
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .cursor_pointer()
                    .rounded(px(5.))
                    .text_color(rgb(if primary { skin.canvas } else { skin.secondary }))
                    .when(primary, |d| {
                        d.bg(rgb(skin.primary))
                            .hover(|s| s.opacity(0.9))
                            .active(|s| s.opacity(0.78))
                    })
                    .when(!primary, |d| {
                        d.hover(move |s| s.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                            .active(move |s| s.bg(rgb(skin.active)))
                    })
                    .child(title)
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child(shortcut),
                    )
                    .on_click(cx.listener(move |s, click: &gpui::ClickEvent, w, cx| {
                        // A stale callback or the second half of a double-click
                        // on the path check must not accept the new write grant.
                        if primary
                            && (mount_consent
                                != s.prompt.as_ref().is_some_and(Prompt::mount_consent)
                                || tool_confirmation
                                    != s.prompt.as_ref().is_some_and(Prompt::tool_confirmation)
                                || reload
                                    != matches!(
                                        s.prompt.as_ref().map(|p| &p.mode),
                                        Some(Mode::ReloadLocal(_))
                                    )
                                || paste
                                    != matches!(
                                        s.prompt.as_ref().map(|p| &p.mode),
                                        Some(Mode::Paste(_))
                                    )
                                || raw_paste != s.prompt.as_ref().is_some_and(Prompt::raw_paste)
                                || ((mount_consent || tool_confirmation || reload || paste)
                                    && click.click_count() != 1))
                        {
                            return;
                        }
                        w.focus(&s.focus);
                        s.prompt_key(key, cx);
                    })),
            );
        }
        let hex = matches!(p.mode, Mode::Hex { .. });
        div()
            .flex()
            .flex_col()
            .gap(px(if hex { 8. } else { 14. }))
            .bg(rgb(skin.elevated))
            .p(px(18.))
            .rounded(px(if hex { R_XL } else { 9. }))
            .when(!hex, |d| {
                d.shadow_md().border_1().border_color(rgba(skin.edge))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(15.))
                    .line_height(px(21.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::icons::icon(glyph, 18., skin.accent))
                    .child(div().flex_1().min_w_0().child(label)),
            )
            .when_some(note, |d, text| {
                d.child(
                    div()
                        .text_color(rgb(if matches!(p.mode, Mode::Hex { .. }) {
                            skin.warn
                        } else {
                            skin.secondary
                        }))
                        .line_height(px(18.))
                        .child(text.to_owned()),
                )
            })
            .when_some(target, |d, path| {
                d.child(
                    div()
                        .id("prompt-target")
                        .max_h(px(36.))
                        .overflow_y_scroll()
                        .text_color(rgb(skin.secondary))
                        .line_height(px(18.))
                        .child(div().w_full().whitespace_normal().child(path)),
                )
            })
            .child(input)
            .when_some(self.hex_history(p, cx), |d, choices| d.child(choices))
            .when_some(p.field_error(), |d, error| {
                d.child(
                    div()
                        .text_color(rgb(skin.error))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(error.to_owned()),
                )
            })
            .when(matches!(p.mode, Mode::AddSsh | Mode::AddSftp), |d| {
                d.child(self.profile_group_choices(p, cx))
            })
            .when(matches!(p.mode, Mode::FilterProfiles), |d| {
                d.child(self.profile_matches())
            })
            .child(actions)
    }
}
impl Workspace {
    fn surface(
        &self,
        frame: Rc<Frame>,
        index: usize,
        shift: f32,
        stamp_width: f32,
        symbol: Option<input::SymbolMark>,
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
        let marked = self.marked.clone();
        let prompt = self.prompt.is_some() || self.picker.is_some() || self.drawer_focused();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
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
                let mut cache = shapes.borrow_mut();
                cache.begin(w.scale_factor());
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
                                w.paint_quad(fill(
                                    box_at(start, y, end - start, height),
                                    rgba(skin.soft),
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
                if let Some((x, y)) = frame.cursor
                    && active
                    && !prompt
                    && !frame.exited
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
                        _ => {
                            w.paint_quad(fill(box_at(x, y + 2., 2., height - 3.), rgb(skin.accent)))
                        }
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
        .size_full()
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_git(cx);
        self.sync_drafts(window, cx);
        self.sync_profile_query();
        let viewport = window.viewport_size();
        let skin = self.theme.palette();
        let resizable = !self.sidebar_hidden
            && self.prompt.is_none()
            && self.picker.is_none()
            && !self.hub_open()
            && self.divider_drag.is_none()
            && self.welcome.is_none();
        if !resizable {
            self.rail.release();
        }
        let (rail, room, right) = self.rail.layout(
            f32::from(viewport.width),
            self.sidebar_hidden,
            self.right_tools || self.shortcut_rail,
        );
        self.schedule_follow(cx);
        let (slide, animating) = self.slide_frame(room + right, window);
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
                .child(caption_overlay(skin, maxed))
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
        let mosaic = panes::Mosaic::new(root, self.active, room, height);
        let slide = if root.is_some() && !self.motion.sliding_split {
            0.
        } else {
            slide
        };
        let face = self.face(self.active);
        let active_bounds = mosaic
            .panes
            .iter()
            .find(|(i, _)| *i == self.active)
            .unwrap()
            .1;
        let (grid, stamp_width) =
            self.serial_grid(self.active, Panes::extent(active_bounds.size, face));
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
        let frame = match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Shell(s)) => {
                s.term.resize(self.grid.0, self.grid.1);
                if let Some(error) = s.term.take_io_error() {
                    self.status = error;
                }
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
                Rc::new(ed.frame(
                    self.grid,
                    self.debugger.lines(ed),
                    skin,
                    self.prefs.ty,
                    self.prefs.wrap,
                ))
            }
            Some(Content::Graph(repo)) => {
                label = format!("Git Graph    ·    {}    ·    只读", repo.title);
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
        let screen = self.surface(frame, self.active, slide, stamp_width, mark, cx);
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
                let (peer_grid, stamp_width) =
                    self.serial_grid(index, Panes::extent(bounds.size, self.face(index)));
                let frame = match &mut self.tabs[index].content {
                    Content::Graph(_) => unreachable!(),
                    Content::Shell(s) => {
                        s.term.resize(peer_grid.0, peer_grid.1);
                        if s.term.changed() {
                            s.term.update_frame(Rc::make_mut(&mut s.frame));
                        }
                        s.frame.clone()
                    }
                    Content::Code(ed) => Rc::new(ed.frame(
                        peer_grid,
                        self.debugger.lines(ed),
                        skin,
                        self.prefs.ty,
                        self.prefs.wrap,
                    )),
                };
                let mut origin = text_origin(bounds, rail, stamp_width);
                origin.y += px(self.glide_offset(index));
                let mark = symbols.track(self, index, origin, peer_grid);
                pane_at(bounds)
                    .on_drop(self.upload_drop(index, cx))
                    .when_else(mark.is_some(), |d| d.cursor_pointer(), |d| d.cursor_text())
                    .child(self.surface(frame, index, 0., stamp_width, mark, cx))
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
                            s.wheel_grid(index, e, cx);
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
                        .when(right == 0. && !self.shortcut_rail && room > 820., |d| {
                            d.child(self.shortcut_button(cx))
                        })
                        .when(
                            !self.right_tools && !self.shortcut_rail && room > 680.,
                            |d| {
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
                            },
                        )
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
            .font_family(fonts::UI)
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
                            .when(right > 0., |d| d.child(self.right_column(right, cx))),
                    ),
            )
            .when(resizable, |d| d.child(self.rail_grip(cx)))
            .when(
                self.shortcut_rail
                    && right == 0.
                    && self.prompt.is_none()
                    && self.picker.is_none()
                    && !self.hub_open(),
                |d| {
                    // Narrow windows keep their original terminal grid dimensions.
                    let width = (f32::from(viewport.width) - 16.).clamp(0., 272.);
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.))
                            .top(px(TOP + 6.))
                            .bottom(px(8.))
                            .occlude()
                            .rounded(px(R_LG))
                            .overflow_hidden()
                            .child(self.shortcut_reference(width, cx)),
                    )
                },
            )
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
