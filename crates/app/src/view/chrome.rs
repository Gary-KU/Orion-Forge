//! Shared workbench controls. All actions use the same path as keyboard commands.
use super::*;
use crate::icons::icon;
use crate::motion::{SESSION_HEADER, SESSION_ROW};

mod search;

// Keep the ordinal and glyph in one column. The row still owns its hit
// target, hover, title truncation and dirty/split indicators. Right-align
// ordinals so moving across 99/100 cannot shift the icon or title.
fn session_prefix(
    number: SharedString,
    digits: usize,
    number_color: u32,
    glyph: &'static str,
    glyph_color: u32,
) -> impl IntoElement {
    const ICON: f32 = 14.;
    const GAP: f32 = 8.;
    let slot = fonts::ordinal_width(digits).round();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let run = TextRun {
                len: number.len(),
                font: font(fonts::mono()),
                color: rgb(number_color).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line =
                window
                    .text_system()
                    .shape_line(number, px(fonts::ORDINAL_SIZE), &[run], None);
            let right = bounds.left() + px(slot);
            let _ = line.paint(
                point(right - line.width, bounds.top()),
                bounds.size.height,
                window,
                cx,
            );
            let origin = point(
                right + px(GAP),
                bounds.top() + (bounds.size.height - px(ICON)) * 0.5,
            );
            let _ = window.paint_svg(
                Bounds::new(origin, size(px(ICON), px(ICON))),
                glyph.into(),
                Default::default(),
                rgb(glyph_color).into(),
                cx,
            );
        },
    )
    .flex_none()
    .w(px(slot + GAP + ICON))
    .h(px(SESSION_ROW))
}

fn divider(p: Palette) -> Div {
    div()
        .flex_none()
        .mx_4()
        .my_2()
        .h(px(1.))
        .bg(rgba(p.hairline))
}
fn marker(p: Palette) -> Div {
    div()
        .absolute()
        .bottom_0()
        .w(px(24.))
        .h(px(1.5))
        .bg(rgb(p.accent))
}

impl Workspace {
    pub(crate) fn reveal_section(&mut self, section: Section) {
        self.section = section;
        self.sidebar_hidden = false;
    }
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_hidden = !self.sidebar_hidden;
        self.reveal_layout = true;
        cx.notify();
    }
    pub(crate) fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.paint_theme(self.theme.next());
        self.persist_theme(cx);
    }
    pub(crate) fn paint_theme(&mut self, theme: theme::Theme) {
        self.theme = theme;
        let colors = self.theme.palette().terminal();
        for tab in &self.tabs {
            if let Content::Shell(s) = &tab.content {
                s.term.set_palette(colors);
            }
        }
    }
    pub(crate) fn persist_theme(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        // Coalesce rapid changes behind a single outstanding atomic write.
        if self.saving_theme {
            return;
        }
        self.saving_theme = true;
        let mut selected = self.theme;
        cx.spawn(async move |this, cx| {
            loop {
                let result = cx
                    .background_executor()
                    .spawn(async move { selected.save() })
                    .await;
                let next = this.update(cx, |s, cx| {
                    if s.theme != selected {
                        return Some(s.theme);
                    }
                    s.saving_theme = false;
                    if let Err(reason) = result {
                        s.status = format!("主题已应用，偏好未保存。{reason}");
                        cx.notify();
                    }
                    None
                });
                let Ok(Some(theme)) = next else {
                    break;
                };
                selected = theme;
            }
        })
        .detach();
    }
    pub(super) fn header(&self, label: &'static str) -> Div {
        div()
            .flex_none()
            .px(px(20.))
            .pt(px(19.))
            .pb(px(7.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.theme.palette().secondary))
            .child(label)
    }
    pub(super) fn button(
        &self,
        id: usize,
        label: String,
        shortcut: &'static str,
        action: Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let glyph = match &action {
            Action::Support => "info",
            Action::SerialLog => "panel",
            Action::RememberBoard | Action::RestoreBoard => "layout",
            Action::Follow => "link",
            Action::SwitchPeer => {
                if self.desk_index() == Some(self.active) {
                    "code"
                } else {
                    "terminal"
                }
            }
            Action::PairPeer => {
                if self.peer_index() == self.other() {
                    "merge"
                } else {
                    "split"
                }
            }
            Action::Switch => "copy",
            Action::RemoteSearch => "search",
            Action::OpenRemote => "folder",
            Action::Cmd | Action::PreferredShell => "terminal",
            Action::PowerShell => "powershell",
            Action::Welcome => "sliders",
            Action::Ssh | Action::Host(..) => "server",
            Action::Sftp => "cloud",
            Action::Browse | Action::Folder | Action::RemoteParent => "folder",
            Action::Open | Action::Hit(_) => "file",
            Action::SaveCopy | Action::Copy => "copy",
            Action::Telnet => "globe",
            Action::Serial => "plug",
            Action::Transfers => "transfer",
            Action::Search | Action::Find | Action::References => "search",
            Action::Favorites => "star",
            Action::AddSsh | Action::AddSftp => "plus",
            Action::NewWindow => "window",
            Action::Git => "git",
            Action::Adb => "bolt",
            Action::Reconnect => "link",
            Action::RestoreLayout => "clock",
            Action::SaveLayout => "layout",
            Action::Split if self.split.is_some() => "merge",
            Action::Split => "split",
            Action::Close => "close",
            Action::Debug => "play",
            Action::Step => "step",
            Action::EndDebug => "stop",
            Action::ClearBreakpoints => "trash",
            Action::Breakpoint => "debug",
            Action::Definition | Action::Back => "arrow",
            Action::Save => "upload",
            Action::RemoteIntel(_) | Action::Hex | Action::Complete | Action::Select(_) => "code",
        };
        div()
            .id(("command", id))
            .flex()
            .flex_none()
            .h(px(self.command_height()))
            .mx(px(11.))
            .px(px(10.))
            .gap(px(11.))
            .items_center()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, 16., p.secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(label),
            )
            .when(!shortcut.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(p.secondary))
                        .child(
                            self.keys
                                .hint(shortcut)
                                .replace("Shift+", "⇧ ")
                                .replace('+', " "),
                        ),
                )
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.act(action.clone(), cx);
            }))
    }
    fn navigation(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let (w, _) = self.segment_metrics();
        let mut track = div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .w(px(self.navigation_width()))
            .h(px(34.))
            .rounded(px(9.))
            .bg(rgb(p.canvas))
            .px(px(3.))
            .child(
                div()
                    .absolute()
                    .left(px(3. + self.motion.highlight()))
                    .top(px(3.))
                    .w(px(w))
                    .h(px(28.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgba(p.hairline))
                    .bg(rgb(p.active)),
            );
        for (i, (section, title)) in [
            (Section::Sessions, "会话"),
            (Section::Project, "项目"),
            (Section::Remote, "远程"),
            (Section::Tools, "工具"),
        ]
        .into_iter()
        .enumerate()
        {
            if section == Section::Remote && self.desk().is_none() {
                continue;
            }
            let active = self.section == section;
            track = track.child(
                div()
                    .id(("section", i))
                    .w(px(w))
                    .flex_none()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(rgb(if active { p.primary } else { p.secondary }))
                    .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!active, |d| d.hover(move |s| s.text_color(rgb(p.primary))))
                    .active(|s| s.opacity(0.68))
                    .child(title)
                    .on_click(cx.listener(move |s, _, window, cx| {
                        window.focus(&s.focus);
                        s.reveal_section(section);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex_none()
            .flex()
            .justify_center()
            .h(px(42.))
            .child(track)
    }
    fn open_rows(&self, mut side: Div, cx: &mut Context<Self>) -> Div {
        if self.tabs.is_empty() {
            return side;
        }
        let p = self.theme.palette();
        side = side.child(
            div()
                .flex_none()
                .h(px(SESSION_HEADER))
                .flex()
                .items_center()
                .justify_between()
                .px(px(20.))
                .pt(px(17.))
                .pb(px(7.))
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child("已打开")
                .child(
                    div()
                        .font_family(fonts::mono())
                        .child(self.tab_names.numbers[self.tabs.len() - 1].clone()),
                ),
        );
        let rows = self.motion.session_rows(self.tabs.len());
        let spacer = |n: usize| div().flex_none().h(px(n as f32 * SESSION_ROW));
        if rows.start > 0 {
            side = side.child(spacer(rows.start));
        }
        let remaining = self.tabs.len() - rows.end;
        let digits = self.tab_names.numbers[self.tabs.len() - 1].len();
        for i in rows {
            let t = &self.tabs[i];
            let active = i == self.active;
            let (kind, exited) = match &t.content {
                Content::Code(_) => ("file", false),
                Content::Shell(s) => (
                    if s.reconnect.is_some() {
                        "server"
                    } else {
                        "terminal"
                    },
                    s.frame.exited,
                ),
            };
            let ink = if active { p.primary } else { p.secondary };
            let title = self.tab_names.side[i].clone();
            side = side.child(
                div()
                    .id(("open-tab", i))
                    .on_drop(self.upload_drop(i, cx))
                    .flex_none()
                    .flex()
                    .relative()
                    .h(px(SESSION_ROW))
                    .mx(px(9.))
                    .px(px(11.))
                    .gap(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .rounded(px(3.))
                    .when(!active, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                    .when(active, |d| {
                        d.bg(rgba(p.soft)).child(
                            div()
                                .absolute()
                                .left_0()
                                .w(px(1.5))
                                .h(px(15.))
                                .bg(rgb(p.accent)),
                        )
                    })
                    .child(session_prefix(
                        self.tab_names.numbers[i].clone(),
                        digits,
                        if active { p.accent } else { p.secondary },
                        kind,
                        ink,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(fonts::mono())
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(rgb(if exited { p.secondary } else { p.primary }))
                            .child(title),
                    )
                    .when(i != self.active && self.visible().contains(&Some(i)), |d| {
                        d.child(icon("split", 14., p.secondary))
                    })
                    .when(exited || t.dirty(), |d| {
                        d.child(div().size(px(5.)).rounded_full().bg(rgb(if exited {
                            p.muted
                        } else {
                            p.warn
                        })))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.act(Action::Select(i), cx);
                    })),
            );
        }
        side.when(remaining > 0, |d| d.child(spacer(remaining)))
    }
    fn command_height(&self) -> f32 {
        if self.prefs.dense { 30. } else { 35. }
    }

    fn session_rows(&self, side: Div, cx: &mut Context<Self>) -> Div {
        let quick = "Ctrl+Shift+T";
        let remote = self.desk().is_some();
        let mut side = self.open_rows(side, cx);
        let mut top = if self.tabs.is_empty() {
            0.
        } else {
            SESSION_HEADER + SESSION_ROW * self.tabs.len() as f32
        };
        if remote {
            side = side.child(self.button(
                92,
                "打开远程项目".into(),
                "Ctrl+Shift+E",
                Action::OpenRemote,
                cx,
            ));
            top += self.command_height();
        }

        side = self.host_rows(side, &mut top, self.command_height(), cx);
        side = self.profile_rows(side, &mut top, self.command_height(), cx);
        // Groups below the visible tabs should add height without allocating
        // action labels, hover states, icons and callbacks every frame.
        let visible = self.motion.session_viewport();
        let mut group =
            |mut list: Div, title: &'static str, items: &[(usize, &str, &'static str, Action)]| {
                const HEADING: f32 = 45.;
                let height = HEADING + self.command_height() * items.len() as f32;
                let y = top;
                top += height;
                if top <= visible.start || y >= visible.end {
                    return list.child(div().h(px(height)).flex_none());
                }
                list = list.child(self.header(title).h(px(HEADING)));
                for (id, label, hint, action) in items {
                    list = list.child(self.button(*id, (*label).into(), hint, action.clone(), cx));
                }
                list
            };
        side = group(
            side,
            "本机",
            &[
                (
                    1,
                    "命令提示符",
                    if self.powershell { "" } else { quick },
                    Action::Cmd,
                ),
                (
                    2,
                    "PowerShell",
                    if self.powershell { quick } else { "" },
                    Action::PowerShell,
                ),
            ],
        );
        side = group(
            side,
            "远程",
            &[
                (6, "SSH 连接", "", Action::Ssh),
                (
                    19,
                    "远程文件",
                    if remote { "SFTP" } else { "Ctrl+Shift+E" },
                    Action::Browse,
                ),
                (21, "传输队列", "", Action::Transfers),
            ],
        );
        side = group(
            side,
            "会话管理",
            &[
                (16, "我的收藏", "", Action::Favorites),
                (17, "收藏 SSH", "", Action::AddSsh),
                (18, "收藏 SFTP", "", Action::AddSftp),
            ],
        );
        if matches!(self.tabs.get(self.active).map(|t|&t.content), Some(Content::Shell(s)) if s.frame.exited && s.reconnect.is_some())
        {
            side = side.child(self.button(24, "重新连接".into(), "新标签", Action::Reconnect, cx));
        }
        side
    }
    fn project_rows(&self, mut side: Div, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        side = side
            .child(self.header("文件与目录"))
            .child(self.button(54, "打开项目".into(), "", Action::Folder, cx))
            .child(self.button(55, "打开文件".into(), "Ctrl+O", Action::Open, cx))
            .child(self.button(56, "全文搜索".into(), "Ctrl+Shift+F", Action::Search, cx))
            .child(self.button(57, "Git 状态".into(), "", Action::Git, cx));
        if self.project.has_tree {
            side = side.child(self.tree_switch("返回文件树", cx));
        }
        if !self.project.hits.is_empty() {
            side = side.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(34.))
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(format!("搜索结果  ·  {}", self.project.hits.len()))
                    .child(
                        div()
                            .id("clear-hits")
                            .cursor_pointer()
                            .hover(move |d| d.text_color(rgb(p.primary)))
                            .child("清除")
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.project.hits.clear();
                                cx.notify();
                            })),
                    ),
            );
            for (i, hit) in self.project.hits.iter().enumerate() {
                side = side.child(self.search_hit(i, hit, cx));
            }
        }
        side
    }
    fn tree_switch(&self, title: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        div()
            .id("tree-switch")
            .flex()
            .flex_none()
            .mx_3()
            .px_2()
            .h(px(36.))
            .gap_2()
            .items_center()
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(icon("panel", 15., p.secondary))
            .child(title)
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus);
                s.project.show_tree = !s.project.show_tree;
                cx.notify();
            }))
    }
    fn tool_rows(&self, mut side: Div, cx: &mut Context<Self>) -> Div {
        if self.debugger.active() {
            side = side.child(self.debug_panel(cx));
        } else if let Some(tab) = self.tabs.get(self.active)
            && let Content::Code(ed) = &tab.content
        {
            if tab.remote_file().is_some() {
                side = side.child(self.header("远程文件")).child(self.button(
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
                    .child(self.header("本地调试"))
                    .child(self.button(39, mark.into(), "F9", Action::Breakpoint, cx))
                    .when(!lines.is_empty(), |d| {
                        d.child(self.button(
                            45,
                            format!("清除全部 · {}", lines.len()),
                            "⇧ F9",
                            Action::ClearBreakpoints,
                            cx,
                        ))
                    })
                    .child(self.button(40, "选择程序并调试".into(), "F5", Action::Debug, cx));
            }
        }
        if !self.tabs.is_empty() {
            side = side.child(self.header("当前标签"));
            if let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content) {
                side = side
                    .child(self.button(20, "代码补全".into(), "Ctrl Space", Action::Complete, cx))
                    .child(self.button(22, "转到定义".into(), "F12", Action::Definition, cx))
                    .child(self.button(26, "查找引用".into(), "⇧ F12", Action::References, cx))
                    .child(self.button(25, "返回上一位置".into(), "Alt ←", Action::Back, cx))
                    .child(
                        self.button(
                            8,
                            if ed.origin.remote().is_some() {
                                "检查远程更改"
                            } else {
                                "保存"
                            }
                            .into(),
                            "Ctrl+S",
                            Action::Save,
                            cx,
                        ),
                    )
                    .child(self.button(23, "另存副本".into(), "Ctrl+Shift+S", Action::SaveCopy, cx))
                    .child(self.button(9, "查找".into(), "Ctrl+F", Action::Find, cx));
            } else {
                side = side
                    .child(self.button(15, "十六进制发送".into(), "HEX", Action::Hex, cx))
                    .child(self.button(10, "复制选区或屏幕".into(), "Ctrl ⇧ C", Action::Copy, cx));
            }
            side =
                side.child(self.button(11, "关闭标签".into(), "Ctrl+Shift+W", Action::Close, cx));
        }

        side = side
            .child(self.header("连接与设备"))
            .child(self.button(7, "SFTP 终端".into(), "", Action::Sftp, cx))
            .child(self.button(13, "串口".into(), "COM", Action::Serial, cx))
            .child(self.button(14, "Telnet".into(), "明文", Action::Telnet, cx))
            .child(self.button(58, "ADB Shell".into(), "", Action::Adb, cx))
            .child(self.header("窗口与布局"))
            .child(self.button(59, "新窗口".into(), "", Action::NewWindow, cx));
        if !self.tabs.is_empty() {
            side = side.child(
                self.button(
                    60,
                    if self.split.is_some() {
                        "合并视图"
                    } else {
                        "左右分屏"
                    }
                    .into(),
                    "",
                    Action::Split,
                    cx,
                ),
            );
        }
        side.child(self.button(61, "保存布局".into(), "", Action::SaveLayout, cx))
            .child(self.button(62, "恢复布局".into(), "", Action::RestoreLayout, cx))
    }
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut side = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.rail_width()))
            .overflow_hidden()
            .h_full()
            .bg(rgb(p.surface))
            .border_r_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(19.))
                    .gap(px(10.))
                    .h(px(TOP))
                    .child(
                        native_caption("brand-drag", WindowControlArea::Drag)
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon("logo", 25., p.accent))
                            .child(
                                div()
                                    .font_family(fonts::UI)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(18.))
                                    .child("ForgeTerm"),
                            ),
                    )
                    .child(
                        div()
                            .id("settings")
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .rounded(px(7.))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("sliders", 16., p.secondary))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.open_appearance(cx);
                            })),
                    ),
            )
            .child(self.navigation(cx));
        if self.section == Section::Remote && self.desk().is_some() {
            return side.child(self.explorer(cx).relative().left(px(self.motion.side())));
        } else if self.section == Section::Project
            && self.project.has_tree
            && self.project.show_tree
        {
            side = side
                .child(self.tree_switch("项目操作与搜索结果", cx))
                .child(
                    self.project_panel(cx)
                        .relative()
                        .left(px(self.motion.side())),
                );
        } else {
            let list = div().flex().flex_col().pb_3();
            let rows = match self.section {
                Section::Sessions | Section::Remote => self.session_rows(list, cx),
                Section::Project => self.project_rows(list, cx),
                Section::Tools => self.tool_rows(list, cx),
            };
            side = side.child(
                div()
                    .id(("sidebar-list", self.section as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.motion.scroll)
                    .on_drag_move::<crate::hub::HostDrag>(cx.listener(
                        |s, e: &DragMoveEvent<crate::hub::HostDrag>, _, cx| {
                            s.host_edge_scroll(e.event.position, cx)
                        },
                    ))
                    .child(
                        rows.id("list-content")
                            .relative()
                            .left(px(self.motion.side()))
                            .on_scroll_wheel(cx.listener(|s, event: &ScrollWheelEvent, _, cx| {
                                s.motion.scroll_list(event);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    ),
            );
        }
        side.child(divider(p))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .mx(px(10.))
                    .my(px(6.))
                    .gap(px(4.))
                    .h(px(34.))
                    .child(
                        div()
                            .id("theme-cycle")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .px(px(9.))
                            .gap(px(9.))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(14.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(p.canvas))
                                    .border_1()
                                    .border_color(rgb(p.secondary))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_family(fonts::UI)
                                    .text_size(px(12.))
                                    .child(self.theme.title()),
                            )
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.open_appearance(cx);
                            })),
                    )
                    .child(
                        div()
                            .id("welcome-settings")
                            .flex_none()
                            .h_full()
                            .px(px(9.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .child(icon("sliders", 14., p.secondary))
                            .child("引导")
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.act(Action::Welcome, cx);
                            })),
                    ),
            )
            .child(div().h(px(6.)).flex_none())
    }
    fn tool(
        &self,
        glyph: &'static str,
        title: &'static str,
        action: Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        div()
            .id(glyph)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(34.))
            .min_w(px(32.))
            .px(px(8.))
            .cursor_pointer()
            .rounded(px(4.))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, 16., p.secondary))
            .when(!title.is_empty(), |d| d.child(title))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.act(action.clone(), cx);
                cx.stop_propagation();
            }))
    }
    pub(super) fn tab_bar(&mut self, room: f32, maxed: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let g = crate::motion::Strip::new(room, self.tabs.len());
        let compact = g.compact;
        let numbers = self.tabs.len() > 1 && !self.prefs.hide_numbers;
        let gap = if g.tab < 115. { 4. } else { 7. };
        let digits = if numbers {
            (self.tabs.len().ilog10() + 1).max(2) as usize
        } else {
            0
        };
        let active_close = g.tab >= 136.;
        // Keep every name stable across selection changes, including 100+ tabs.
        let label_width = g.tab
            - 19.
            - if numbers {
                fonts::ordinal_width(digits) + gap
            } else {
                0.
            }
            - if compact { 0. } else { 15. + gap }
            - if active_close { 21. + gap } else { 0. };
        self.tab_names.refresh(
            &self.tabs,
            (label_width / if compact { 6.8 } else { 7.4 })
                .floor()
                .max(5.) as usize,
        );
        let offset = self.motion.offset().min(g.limit);
        let start = (offset / g.tab) as usize;
        let end = (((offset + g.width) / g.tab).ceil() as usize).min(self.tabs.len());
        let mut strip = div()
            .relative()
            .flex()
            .h_full()
            .flex_none()
            .items_center()
            .left(px(start as f32 * g.tab - offset));
        if self.tabs.is_empty() {
            strip = strip.child(div().flex().h_full().items_center().pl_2().child("工作台"));
        }
        for i in start..end {
            let t = &self.tabs[i];
            let active = i == self.active;
            let title = self.tab_names.names[i].clone();
            let ink = if active { p.primary } else { p.secondary };
            let glyph = match t.content {
                Content::Code(_) => "file",
                Content::Shell(_) => "terminal",
            };
            let tab = div()
                .id(("tab", i))
                .on_drop(self.upload_drop(i, cx))
                .relative()
                .flex()
                .flex_none()
                .overflow_hidden()
                .h(px(37.))
                .w(px(g.tab - 4.))
                .mx(px(2.))
                .rounded(px(8.))
                .items_center()
                .gap(px(gap))
                .pl(px(9.))
                .pr(px(5.))
                .cursor_pointer()
                .text_color(rgb(ink))
                .text_size(px(if compact { 12. } else { 13. }))
                .when(active, |d| {
                    d.when(!self.appearance.backdrop.minimal_tabs, |d| {
                        if self.motion.rich() {
                            let fade = self.motion.tab_entry();
                            let alpha = (255. - 57. * fade) as u32;
                            d.rounded(px(13.)).bg(rgba((p.active << 8) | alpha))
                        } else {
                            d.rounded(px(13.)).bg(rgb(p.active))
                        }
                    })
                    .font_weight(FontWeight::MEDIUM)
                })
                .when(
                    i > 0
                        && (!active || self.appearance.backdrop.minimal_tabs)
                        && (i != self.active + 1 || self.appearance.backdrop.minimal_tabs),
                    |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(11.))
                                .h(px(15.))
                                .w(px(1.))
                                .bg(rgba(p.edge)),
                        )
                    },
                )
                .when(!active && !self.motion.rich(), |d| {
                    d.hover(move |d| d.bg(rgb(p.hover)))
                })
                .when(!active && self.motion.rich(), |d| {
                    let alpha = (255. * self.motion.hover_level(i)) as u32;
                    d.when(alpha > 0, |d| d.bg(rgba((p.hover << 8) | alpha)))
                        .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                            if s.motion.hover_tab(i, *on) {
                                cx.notify();
                            }
                        }))
                })
                .when(self.tabs.len() > 1 && !self.prefs.hide_numbers, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family(fonts::mono())
                            .text_size(px(fonts::ORDINAL_SIZE))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(self.tab_names.numbers[i].clone()),
                    )
                })
                .when(!compact, |d| d.child(icon(glyph, 15., ink)))
                .when(t.dirty(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .right(px(6.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .font_family(fonts::mono())
                        .child(title),
                )
                .when(active && active_close, |d| {
                    d.child(
                        div()
                            .id("close")
                            .size(px(21.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .hover(move |d| d.bg(rgb(p.active)))
                            .child(icon("close", 13., p.secondary))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                cx.stop_propagation();
                                s.act(Action::Close, cx);
                            })),
                    )
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.act(Action::Select(i), cx);
                }));
            strip = strip.child(tab);
        }
        let tabs = div()
            .id("tabs")
            .relative()
            .flex()
            .w(px(g.width))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .when(g.tab * (self.tabs.len() as f32) < g.width, |d| {
                // Only the unoccupied tail can drag. Tabs keep click, drop
                // and scroll handling even when there are hundreds of them.
                d.child(
                    native_caption("tab-tail-drag", WindowControlArea::Drag)
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .left(px(g.tab * self.tabs.len() as f32)),
                )
            })
            .child(strip)
            .when(!self.tabs.is_empty(), |d| {
                let full = (g.tab - 24.).max(20.);
                let inset = (full * 0.25 * self.motion.tab_entry()).round();
                d.child(
                    marker(p)
                        .left(px(self.motion.indicator() - offset + 12. + inset))
                        .w(px((full - 2. * inset).max(12.))),
                )
            })
            .on_scroll_wheel(cx.listener(move |s, event: &ScrollWheelEvent, _, cx| {
                if g.limit > 0. {
                    s.motion.wheel(event, g.limit);
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        let split = self.split.is_some();
        let rail = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP - 32.))
            .gap(px(4.))
            .px(px(9.))
            .bg(rgb(p.surface))
            .border_b_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .id("rail")
                    .flex()
                    .flex_none()
                    .size(px(32.))
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon("sidebar", 17., p.secondary))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus);
                        s.toggle_sidebar(cx);
                    })),
            )
            .child(tabs)
            .when(self.tabs.len() > 1, |d| {
                d.child(self.tool("down", "", Action::Switch, cx))
            })
            .child(
                native_caption("rail-gap-drag", WindowControlArea::Drag)
                    .flex_1()
                    .min_w_0()
                    .h_full(),
            )
            .child(self.tool(
                "plus",
                if compact { "" } else { "新建终端" },
                self.new_terminal(),
                cx,
            ))
            .when(!self.tabs.is_empty(), |d| {
                d.child(self.tool(
                    if split { "merge" } else { "split" },
                    if compact {
                        ""
                    } else if split {
                        "合并"
                    } else {
                        "分屏"
                    },
                    Action::Split,
                    cx,
                ))
            })
            .child(
                div()
                    .flex_none()
                    .mx(px(4.))
                    .w(px(1.))
                    .h(px(15.))
                    .bg(rgba(p.edge)),
            )
            .child(self.tool(
                "search",
                if compact { "" } else { "搜索" },
                if self.section == Section::Remote {
                    Action::RemoteSearch
                } else {
                    Action::Search
                },
                cx,
            ));
        div()
            .flex()
            .flex_none()
            .flex_col()
            .h(px(TOP))
            .child(self.menubar(room, maxed, cx))
            .child(rail)
    }
}
