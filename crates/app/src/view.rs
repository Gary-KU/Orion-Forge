use super::*;
use crate::input::{cell_width, columns};
use forge_terminal::Run;
pub const W: f32 = 9.;
pub const H: f32 = 21.;
const BG: u32 = 0x10151d;
const EDGE: u32 = 0x263344;
const SIDE: u32 = 0x151d29;
const FG: u32 = 0xd7dfeb;
const DIM: u32 = 0x91a2ba;
const MINT: u32 = 0x60dfc4;
const BLUE: u32 = 0x80baff;
const BAR: f32 = 202.;
const TOP: f32 = 46.;
const BOTTOM: f32 = 28.;

fn box_at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}
fn header(label: &'static str) -> Div {
    div()
        .px_4()
        .pt_4()
        .pb_2()
        .text_size(px(11.))
        .text_color(rgb(DIM))
        .child(label)
}
fn button(
    id: usize,
    label: String,
    shortcut: &'static str,
    action: Action,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(("command", id))
        .flex()
        .flex_none()
        .mx_2()
        .px_2()
        .h(px(32.))
        .items_center()
        .justify_between()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x233348)))
        .child(div().overflow_hidden().whitespace_nowrap().child(label))
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(DIM))
                .child(shortcut),
        )
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus);
            s.act(action.clone(), cx);
        }))
}
impl Editor {
    fn frame(&self, grid: (u16, u16), breakpoints: &[u32]) -> Frame {
        let (row, col) = self.doc.cursor();
        let mut lines = Vec::new();
        for n in self.top..(self.top + grid.1 as usize).min(self.doc.line_count()) {
            let marked = breakpoints.binary_search(&((n + 1) as u32)).is_ok();
            let mut line = vec![Run {
                text: format!("{:>5}{} ", n + 1, if marked { '●' } else { ' ' }),
                fg: if marked {
                    0xff826d
                } else if n == row {
                    MINT
                } else {
                    0x637693
                },
                bg: BG,
            }];
            let mut x = 0usize;
            let mut start = 0;
            let mut end = 0;
            for (i, ch) in self.doc.line_chars(n).enumerate() {
                x += cell_width(ch);
                if x > self.left + grid.0 as usize {
                    break;
                }
                if x <= self.left {
                    start = i + 1;
                }
                end = i + 1;
            }
            if let Some(tree) = self.colors.at(self.doc.stamp().0) {
                for (text, fg) in tree.line_slice(n, start..end) {
                    line.push(Run {
                        text: text.replace('\t', "    "),
                        fg,
                        bg: BG,
                    });
                }
            } else {
                let fragment: String = self
                    .doc
                    .line_chars(n)
                    .skip(start)
                    .take(end - start)
                    .collect();
                for (text, fg) in forge_editor::highlight(&fragment.replace('\t', "    ")) {
                    line.push(Run { text, fg, bg: BG });
                }
            }
            lines.push(line);
        }
        let cursor = (row >= self.top && row < self.top + grid.1 as usize).then(|| {
            (
                7 + self
                    .doc
                    .line_chars(row)
                    .take(col)
                    .map(cell_width)
                    .sum::<usize>()
                    .saturating_sub(self.left),
                row - self.top,
            )
        });
        Frame {
            lines,
            cursor,
            exited: false,
        }
    }
}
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
fn paint_text(text: String, fg: u32, at: Point<Pixels>, w: &mut Window, cx: &mut App) {
    if text.is_ascii() {
        paint_span(text, fg, at, w, cx);
        return;
    }
    grid_runs(&text, |col, segment| {
        paint_span(
            segment.into(),
            fg,
            point(at.x + px(col as f32 * W), at.y),
            w,
            cx,
        );
    });
}
fn paint_span(text: String, fg: u32, at: Point<Pixels>, w: &mut Window, cx: &mut App) {
    if text.trim().is_empty() {
        return;
    }
    let run = TextRun {
        len: text.len(),
        font: font("Consolas"),
        color: rgb(fg).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let width = text.is_ascii().then(|| px(W));
    let line = w
        .text_system()
        .shape_line(text.into(), px(16.36), &[run], width);
    let _ = line.paint(at, px(H), w, cx);
}
impl Workspace {
    fn project_panel(&self, cx: &mut Context<Self>) -> Div {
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
                            .cursor_pointer()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(BLUE))
                            .hover(|s| s.text_color(rgb(FG)))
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
            .child(button(
                31,
                "全文搜索".into(),
                "Ctrl ⇧ F",
                Action::Search,
                cx,
            ));

        if self.project.rows.is_empty() {
            panel = panel.child(div().flex_1().child(header("没有可见文件")));
        } else {
            panel = panel.child(
                uniform_list(
                    "project-rows",
                    self.project.rows.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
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
                            let icon = if s.project.loading(&relative) {
                                "…"
                            } else if row.expanded {
                                "▾"
                            } else if row.entry.is_dir {
                                "▸"
                            } else {
                                "·"
                            };
                            let current = active == Some(relative.as_path());
                            items.push(
                                div()
                                    .id(("project-row", i))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .pl(px(14. + 12. * row.depth.min(7) as f32))
                                    .pr_2()
                                    .h(px(28.))
                                    .cursor_pointer()
                                    .when(current, |d| d.bg(rgb(0x233e4e)).text_color(rgb(MINT)))
                                    .hover(|d| d.bg(rgb(0x26394d)))
                                    .child(
                                        div()
                                            .w(px(12.))
                                            .flex_none()
                                            .text_color(rgb(if row.entry.is_dir {
                                                BLUE
                                            } else {
                                                DIM
                                            }))
                                            .child(icon),
                                    )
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
                .child(button(32, "转到定义".into(), "F12", Action::Definition, cx))
                .child(button(
                    33,
                    "查找引用".into(),
                    "⇧ F12",
                    Action::References,
                    cx,
                ))
                .child(button(34, "断点".into(), "F9", Action::Breakpoint, cx))
                .child(button(35, "调试".into(), "F5", Action::Debug, cx));
        }
        panel
    }

    fn debug_panel(&self, cx: &mut Context<Self>) -> Div {
        let paused = self.debugger.paused();
        let mut panel =
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_1()
                .child(header(if paused.is_some() {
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
                    .bg(rgb(BG))
                    .text_color(rgb(0xff967d))
                    .text_size(px(12.))
                    .child(location),
            );
        }
        if paused.is_some() {
            panel = panel
                .child(button(41, "继续".into(), "F5", Action::Debug, cx))
                .child(button(42, "单步跳过".into(), "F10", Action::Step, cx));
        }
        panel = panel.child(button(43, "停止调试".into(), "⇧ F5", Action::EndDebug, cx));
        if let Some(pause) = paused {
            for (name, items) in [("局部变量", &pause.variables), ("调用栈", &pause.frames)]
            {
                panel = panel.child(header(name));
                if items.is_empty() {
                    panel = panel.child(div().px_4().text_color(rgb(DIM)).child("暂不可用"));
                }
                for item in items {
                    panel = panel.child(
                        div()
                            .mx_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x1b2837))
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
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sidebar = div()
            .id("side")
            .flex()
            .flex_col()
            .w(px(BAR))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(EDGE))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(TOP))
                    .items_center()
                    .gap_2()
                    .px_4()
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(20.))
                            .text_color(rgb(MINT))
                            .child(">_"),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child("ForgeTerm"),
                    ),
            );
        if self.project.has_tree {
            let mut switch = div().flex().flex_none().mx_2().mt_2().gap_1();
            for (tree, text) in [(true, "项目文件"), (false, "工作区")] {
                switch = switch.child(
                    div()
                        .id(("sidebar-page", usize::from(tree)))
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .h(px(30.))
                        .cursor_pointer()
                        .text_color(rgb(DIM))
                        .when(tree == self.project.show_tree, |d| {
                            d.bg(rgb(0x233e4e)).text_color(rgb(MINT))
                        })
                        .hover(|d| d.bg(rgb(0x26394d)))
                        .child(text)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.project.show_tree = tree;
                            cx.notify();
                        })),
                );
            }
            sidebar = sidebar.child(switch);
            if self.project.show_tree {
                return sidebar.child(self.project_panel(cx));
            }
        }
        let mut side = div()
            .id("workspace-actions")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if self.debugger.active() {
            side = side.child(self.debug_panel(cx));
        } else if let Some(tab) = self.tabs.get(self.active)
            && let Content::Code(ed) = &tab.content
        {
            if tab.remote_file().is_some() {
                side = side.child(header("远程文件")).child(button(
                    44,
                    "打开所在目录".into(),
                    "SFTP",
                    Action::RemoteParent,
                    cx,
                ));
            } else {
                let lines = self.debugger.lines(ed);
                let mark = if lines
                    .binary_search(&((ed.doc.cursor().0 + 1) as u32))
                    .is_ok()
                {
                    "移除当前断点"
                } else {
                    "设置断点"
                };
                side = side
                    .child(header("本地调试"))
                    .child(button(39, mark.into(), "F9", Action::Breakpoint, cx))
                    .when(!lines.is_empty(), |d| {
                        d.child(button(
                            45,
                            format!("清除全部 · {}", lines.len()),
                            "⇧ F9",
                            Action::ClearBreakpoints,
                            cx,
                        ))
                    })
                    .child(button(40, "选择程序并调试".into(), "F5", Action::Debug, cx));
            }
        }
        if !self.project.hits.is_empty() {
            side = side.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(32.))
                    .text_size(px(12.))
                    .text_color(rgb(DIM))
                    .child(format!("项目结果 · {}", self.project.hits.len()))
                    .child(
                        div()
                            .id("clear-search-results")
                            .cursor_pointer()
                            .hover(|d| d.text_color(rgb(FG)))
                            .child("清除")
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.project.hits.clear();
                                cx.notify();
                            })),
                    ),
            );
            for (i, hit) in self.project.hits.iter().enumerate() {
                let path = hit.path.strip_prefix(&self.cwd).unwrap_or(&hit.path);
                let title = format!("{}  {}", path.display(), hit.row + 1);
                side = side.child(button(2000 + i, title, "", Action::Hit(i), cx));
            }
        }
        side = side.child(header("工作区"));
        for (i, (label, key, act)) in [
            (
                "命令提示符",
                if self.powershell { "" } else { "Ctrl ⇧ T" },
                Action::Cmd,
            ),
            (
                "PowerShell",
                if self.powershell { "Ctrl ⇧ T" } else { "" },
                Action::PowerShell,
            ),
            ("新窗口", "", Action::NewWindow),
            ("打开文件", "Ctrl O", Action::Open),
            ("打开项目目录", "", Action::Folder),
            ("全文搜索", "Ctrl ⇧ F", Action::Search),
            (
                if self.split.is_some() {
                    "合并视图"
                } else {
                    "左右分屏"
                },
                "",
                Action::Split,
            ),
            ("保存布局", "", Action::SaveLayout),
            ("恢复布局", "", Action::RestoreLayout),
            ("Git 状态", "", Action::Git),
            ("ADB Shell", "", Action::Adb),
            ("欢迎与启动设置", "", Action::Welcome),
        ]
        .into_iter()
        .enumerate()
        {
            side = side.child(button(i + 1000, label.into(), key, act, cx));
        }
        side = side
            .child(header("会话管理"))
            .child(button(16, "我的收藏".into(), "›", Action::Favorites, cx))
            .child(button(17, "收藏 SSH".into(), "+", Action::AddSsh, cx))
            .child(button(18, "收藏 SFTP".into(), "+", Action::AddSftp, cx))
            .child(header("远程连接"))
            .child(button(19, "远程文件".into(), "SFTP", Action::Browse, cx))
            .child(button(21, "传输队列".into(), "⇅", Action::Transfers, cx))
            .child(button(6, "新建 SSH".into(), "+", Action::Ssh, cx))
            .child(button(7, "新建 SFTP".into(), "+", Action::Sftp, cx))
            .child(button(14, "Telnet".into(), "明文", Action::Telnet, cx))
            .child(button(13, "串口".into(), "COM", Action::Serial, cx));
        for (i, host) in self.aliases.iter().enumerate() {
            side = side.child(button(
                i + 4000,
                host.clone(),
                "SSH",
                Action::Host(host.clone()),
                cx,
            ));
        }
        side = side.child(header("当前标签"));
        if let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content) {
            side = side
                .child(button(
                    20,
                    "代码补全".into(),
                    "Ctrl Space",
                    Action::Complete,
                    cx,
                ))
                .child(button(22, "转到定义".into(), "F12", Action::Definition, cx))
                .child(button(
                    26,
                    "查找引用".into(),
                    "⇧ F12",
                    Action::References,
                    cx,
                ))
                .child(button(25, "返回上一位置".into(), "Alt ←", Action::Back, cx))
                .child(button(
                    8,
                    if ed.origin.remote().is_some() {
                        "发布新修订"
                    } else {
                        "保存"
                    }
                    .into(),
                    "Ctrl S",
                    Action::Save,
                    cx,
                ))
                .child(button(
                    23,
                    "另存副本".into(),
                    "Ctrl ⇧ S",
                    Action::SaveCopy,
                    cx,
                ))
                .child(button(9, "查找".into(), "Ctrl F", Action::Find, cx));
        } else {
            if matches!(self.tabs.get(self.active).map(|t|&t.content), Some(Content::Shell(s)) if s.frame.exited && s.reconnect.is_some())
            {
                side = side.child(button(
                    24,
                    "重新连接".into(),
                    "新标签",
                    Action::Reconnect,
                    cx,
                ));
            }
            side = side
                .child(button(15, "十六进制发送".into(), "HEX", Action::Hex, cx))
                .child(button(
                    10,
                    "复制选区或屏幕".into(),
                    "Ctrl ⇧ C",
                    Action::Copy,
                    cx,
                ));
        }
        side = side.child(button(11, "关闭标签".into(), "Ctrl ⇧ W", Action::Close, cx));
        sidebar.child(side)
    }
    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .id("tabs")
            .flex()
            .flex_none()
            .w_full()
            .h(px(TOP))
            .overflow_x_scroll()
            .items_center()
            .bg(rgb(0x121a25))
            .border_b_1()
            .border_color(rgb(EDGE));
        for (i, t) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let title = format!("{}{}", if t.dirty() { "● " } else { "" }, t.name);
            bar = bar.child(
                div()
                    .id(("tab", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .px_4()
                    .gap_2()
                    .cursor_pointer()
                    .bg(rgb(if active { BG } else { 0x121a25 }))
                    .border_t_2()
                    .border_color(rgb(if active { MINT } else { 0x121a25 }))
                    .hover(|s| s.bg(rgb(0x1d2939)))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_color(rgb(if active { MINT } else { DIM }))
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(
                        div()
                            .max_w(px(188.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(rgb(if active { FG } else { DIM }))
                            .child(title),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.act(Action::Select(i), cx);
                    })),
            );
        }
        bar.child(button(12, "＋".into(), "", self.new_terminal(), cx))
    }
    fn picker_view(&self, p: &picker::Picker, cx: &mut Context<Self>) -> Div {
        let total = p.len();
        let base = p.selected / 6 * 6;
        let trust = matches!(
            &p.items,
            picker::Choices::Trust(_) | picker::Choices::Launch(_)
        );
        let mut menu = div()
            .absolute()
            .left(px(12.))
            .right(px(12.))
            .top(px(12.))
            .bg(rgb(0x182434))
            .p_2()
            .shadow_lg()
            .rounded_lg()
            .border_1()
            .border_color(rgb(0x384f69));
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
                    .text_color(rgb(0xffce85))
                    .child(p.title()),
            );
            for (i, path) in paths.into_iter().enumerate() {
                menu = menu.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .rounded_md()
                        .bg(rgb(BG))
                        .px_2()
                        .py_1()
                        .mb_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .child(div().flex_none().text_color(rgb(BLUE)).child(labels[i]))
                        .child(
                            div()
                                .id(("trust-path", i))
                                .flex_1()
                                .min_w_0()
                                .max_h(px(51.))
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
                            .text_color(rgb(MINT))
                            .child(p.title()),
                    )
                    .child(div().flex_none().text_color(rgb(DIM)).child(format!(
                        "{} / {}    Esc",
                        p.selected + 1,
                        total
                    ))),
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
                        .text_color(rgb(BLUE))
                        .hover(|s| s.text_color(rgb(FG)))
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
                    .bg(rgb(if p.selected == i { 0x2d475e } else { 0x182434 }))
                    .hover(|s| s.bg(rgb(0x293e54)))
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
                                .text_color(rgb(BLUE))
                                .hover(|s| s.bg(rgb(0x36516b)))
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
                            .text_color(rgb(MINT))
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
                .text_color(rgb(DIM))
                .text_size(px(11.))
                .child(if trust {
                    "滚轮查看路径    ↑ ↓ 选择    Enter 确认    Esc 取消"
                } else if files {
                    "↑ ↓ 选择    Enter 下载或进入目录    E 编辑"
                } else {
                    "↑ ↓ 选择    PgUp / PgDn 翻页    Enter 确认"
                }),
        )
    }
    fn prompt_view(&self, p: &Prompt) -> Div {
        let (label, value) = match &p.mode {
            Mode::Restore(_) => ("合并已保存的本地布局？保留当前标签", p.value.clone()),
            Mode::Publish => ("在私有目录发布新修订？保留原件", p.value.clone()),
            Mode::Upload(..) => ("上传到私有目录？若目标存在将停止", p.value.clone()),
            Mode::Mkdir(_) => ("新建远程目录 · 仅输入一级目录名", p.value.clone()),
            Mode::AgentSearch(_) => (
                "远程搜索 · Enter 通过 SSH 启动 ~/.local/bin/forge-remote-agent",
                p.value.clone(),
            ),
            Mode::AddSsh => ("收藏 SSH   名称 | user@host:port", p.value.clone()),
            Mode::AddSftp => ("收藏 SFTP   名称 | user@host:port", p.value.clone()),
            Mode::DeleteProfile => ("移除本地收藏？", p.value.clone()),
            Mode::Browse => (
                "浏览 SFTP    已知主机与公钥    user@host:port",
                p.value.clone(),
            ),
            Mode::Ssh => ("SSH    user@host:port", p.value.clone()),
            Mode::Sftp => ("SFTP    user@host:port", p.value.clone()),
            Mode::Search => ("全文搜索    留空列出文件", p.value.clone()),
            Mode::Telnet => (
                "Telnet 明文传输    host:23    请勿发送敏感信息",
                p.value.clone(),
            ),
            Mode::Hex => (
                "发送原始字节    例 41 42 0D    Enter 立即发送",
                p.value.clone(),
            ),
            Mode::Serial => ("串口    COM3 115200    ·    8N1", p.value.clone()),
            Mode::Find => ("查找下一个匹配项", p.value.clone()),
            Mode::Paste => (
                "包含控制字符，粘贴可能执行命令。确认发送？",
                format!(
                    "{} 字节   {}",
                    p.value.len(),
                    p.value.chars().take(64).collect::<String>().escape_debug()
                ),
            ),
            Mode::Discard => ("是否放弃未保存的修改？", "确认后将关闭文件".to_owned()),
        };
        div()
            .absolute()
            .top(px(62.))
            .left(px(24.))
            .right(px(24.))
            .bg(rgb(0x1b2636))
            .p_4()
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(0x385066))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_color(rgb(MINT))
                    .child(label)
                    .child(
                        div()
                            .text_color(rgb(DIM))
                            .child("Enter 确认   ·   Esc 取消"),
                    ),
            )
            .children(match &p.mode {
                Mode::Mkdir(panel) | Mode::AgentSearch(panel) => match &panel.items {
                    picker::Choices::Files { host, dir, .. } => Some(
                        div()
                            .mt_2()
                            .text_color(rgb(DIM))
                            .child(format!("目标   {host}   ·   {dir}")),
                    ),
                    _ => None,
                },
                _ => None,
            })
            .child(
                div()
                    .mt_2()
                    .p_2()
                    .bg(rgb(BG))
                    .rounded_md()
                    .font_family("Consolas")
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!("{value}{}▏", self.marked)),
            )
    }
}
impl Workspace {
    fn surface(
        &self,
        frame: Rc<Frame>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let focus = self.focus.clone();
        let entity = cx.entity();
        let selection = self
            .selection
            .filter(|_| active)
            .map(|(a, b)| (a.min(b), a.max(b)));
        let marked = self.marked.clone();
        let prompt = self.prompt.is_some() || self.picker.is_some();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                if active {
                    w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                }
                let left = f32::from(bounds.left()) + 14.;
                let top = f32::from(bounds.top()) + 12.;
                for (i, line) in frame.lines.iter().enumerate() {
                    let y = top + H * i as f32;
                    let mut x = left;
                    for run in line {
                        let width = columns(&run.text, usize::MAX) as f32 * W;
                        if run.bg != BG {
                            w.paint_quad(fill(box_at(x, y, width, H), rgb(run.bg)));
                        }
                        if let Some((a, b)) = selection
                            && i >= a.0
                            && i <= b.0
                        {
                            let start = if i == a.0 {
                                (left + a.1 as f32 * W).max(x)
                            } else {
                                x
                            };
                            let end = if i == b.0 {
                                (left + b.1 as f32 * W).min(x + width)
                            } else {
                                x + width
                            };
                            if end > start {
                                w.paint_quad(fill(box_at(start, y, end - start, H), rgb(0x314e6b)));
                            }
                        }
                        paint_text(
                            run.text.trim_end().into(),
                            run.fg,
                            point(px(x), px(y)),
                            w,
                            cx,
                        );
                        x += width;
                    }
                }
                if let Some((x, y)) = frame.cursor
                    && active
                    && !prompt
                    && !frame.exited
                {
                    let x = left + x as f32 * W;
                    let y = top + y as f32 * H;
                    w.paint_quad(fill(box_at(x, y + 2., 2., H - 3.), rgb(MINT)));
                    if !marked.is_empty() {
                        paint_text(marked, MINT, point(px(x + 2.), px(y)), w, cx);
                    }
                }
            },
        )
        .size_full()
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        if let Some(guide) = &self.welcome {
            return guide.render(&self.focus, viewport, cx);
        }
        self.grid = (
            ((((f32::from(viewport.width) - BAR) / if self.split.is_some() { 2. } else { 1. }
                - 28.)
                / W) as u16)
                .clamp(2, 512),
            (((f32::from(viewport.height) - TOP - BOTTOM - 24.) / H) as u16).clamp(1, 256),
        );
        if std::mem::take(&mut self.reveal_layout) {
            for index in [Some(self.active), self.split].into_iter().flatten() {
                if let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = self.tabs.get_mut(index)
                {
                    e.reveal(self.grid);
                }
            }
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
                } else {
                    format!(
                        "终端     {} × {}     Ctrl ⇧ V 粘贴",
                        self.grid.0, self.grid.1
                    )
                };
                s.frame.clone()
            }
            Some(Content::Code(ed)) => {
                let (r, c) = ed.doc.cursor();
                label = format!(
                    "UTF-8     行 {}   列 {}    /    {} 行",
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
                        "只读块 {}/{}  ·  Ctrl PgUp / PgDn  ·  Ctrl Home / End",
                        page + 1,
                        n
                    );
                }
                Rc::new(ed.frame(self.grid, self.debugger.lines(ed)))
            }
            None => Rc::new(Frame {
                lines: vec![vec![Run {
                    text: "Ctrl+Shift+T   New terminal      Ctrl+O   Open file".into(),
                    fg: DIM,
                    bg: BG,
                }]],
                cursor: None,
                exited: true,
            }),
        };
        let (col, row) = frame.cursor.unwrap_or_default();
        self.origin = point(px(BAR + 14.), px(TOP + 12.));
        self.ime = if self.prompt.is_some() {
            box_at(BAR + 54., TOP + 120., W, H)
        } else {
            box_at(BAR + 14. + col as f32 * W, TOP + 12. + row as f32 * H, W, H)
        };
        let screen = self.surface(frame, true, cx);
        let second = self
            .split
            .and_then(|i| self.tabs.get_mut(i))
            .map(|t| match &mut t.content {
                Content::Shell(s) => {
                    s.term.resize(self.grid.0, self.grid.1);
                    if s.term.changed() {
                        s.term.update_frame(Rc::make_mut(&mut s.frame));
                    }
                    s.frame.clone()
                }
                Content::Code(ed) => Rc::new(ed.frame(self.grid, self.debugger.lines(ed))),
            });
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .cursor_text()
            .child(screen)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_grid))
            .on_mouse_move(cx.listener(Self::drag))
            // Scrolling a long path must never move the selection from Cancel to Allow.
            .when(
                !matches!(
                    self.picker.as_ref().map(|p| &p.items),
                    Some(picker::Choices::Trust(_) | picker::Choices::Launch(_))
                ),
                |d| d.on_scroll_wheel(cx.listener(Self::wheel)),
            )
            .when_some(self.picker.as_ref(), |d, p| {
                d.child(self.picker_view(p, cx))
            })
            .when_some(self.prompt.as_ref(), |d, p| d.child(self.prompt_view(p)));
        let pending = self.transfers.pending();
        if pending > 0 {
            label = format!("⇅ {pending}    {label}");
        }
        let footer = div()
            .h(px(BOTTOM))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .border_t_1()
            .border_color(rgb(EDGE))
            .bg(rgb(SIDE))
            .text_size(px(12.))
            .px_3()
            .child(
                div()
                    .text_color(rgb(if self.status.is_empty() { DIM } else { BLUE }))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(if self.status.is_empty() {
                        self.tabs
                            .get(self.active)
                            .and_then(Tab::remote_file)
                            .map(|f| format!("SFTP    {}    {}", f.host, f.path))
                            .unwrap_or_else(|| self.cwd.display().to_string())
                    } else {
                        self.status.clone()
                    }),
            )
            .child(div().flex_none().text_color(rgb(MINT)).child(label));
        div()
            .size_full()
            .flex()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .font_family("Microsoft YaHei UI")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.tab_bar(cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(body.min_w_0())
                            .when_some(second, |d, frame| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .border_l_1()
                                        .border_color(rgb(EDGE))
                                        .overflow_hidden()
                                        .cursor_pointer()
                                        .child(self.surface(frame, false, cx))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|s, _, _, cx| {
                                                if let Some(i) = s.split {
                                                    s.select(i);
                                                    cx.notify();
                                                }
                                            }),
                                        ),
                                )
                            }),
                    )
                    .child(footer),
            )
    }
}
#[cfg(test)]
mod layout_tests {
    #[test]
    fn grid_anchors_after_combining_cjk_emoji() {
        let mut starts = vec![];
        super::grid_runs("e\u{301}中🙂X", |i, _| starts.push(i));
        assert_eq!(starts, [0, 1, 3, 5]);
    }
    #[test]
    fn ascii_shapes_together() {
        let mut starts = vec![];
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
