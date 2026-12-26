//! Shared workbench controls. All actions use the same path as keyboard commands.
use super::*;
use crate::icons::icon;
use crate::motion::{SESSION_HEADER, SESSION_ROW};

mod search;

const CONTROL: f32 = 32.;

const ACTIVITY_WIDTH: f32 = ICONS;
const ACTIVITY_TOP: f32 = 50.;
const ACTIVITY_HEIGHT: f32 = 46.;
const ACTIVITY_GAP: f32 = 2.;
// GPUI owns the hover timer and cancellation. Anchor hints to the row, so
// moving inside an icon never shifts its label over the next control.
struct RailHint {
    label: String,
    y: f32,
    palette: Palette,
}
impl Render for RailHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        anchored()
            .position(point(px(ICONS + 6.), px(self.y - 13.)))
            .child(
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .bg(rgb(p.elevated))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .rounded(px(R_SM))
                    .shadow_md()
                    .whitespace_nowrap()
                    .text_color(rgb(p.primary))
                    .text_size(px(12.))
                    .child(self.label.clone()),
            )
    }
}

impl Workspace {
    pub(crate) fn activity_target(&self) -> f32 {
        let remote = self.desk().is_some();
        let slot = Section::ORDER
            .iter()
            .filter(|s| s.visible(remote))
            .position(|s| *s == self.section)
            .unwrap_or(0);
        ACTIVITY_TOP + slot as f32 * (ACTIVITY_HEIGHT + ACTIVITY_GAP)
    }
}

fn tab_swatch(tab: &Tab, label: &str, p: theme::Palette) -> u32 {
    match &tab.content {
        Content::Shell(sh) if sh.term.serial_log().is_some() => 0xe5a54a,
        Content::Shell(sh) if sh.desk.is_some() => {
            const HOST_COLORS: [u32; 6] =
                [0x3ec6e0, 0xe06c9f, 0x62b6ff, 0x8bd450, 0xb38cff, 0xf29f58];
            let key = label
                .split([':', '-', ' ', '/'])
                .find(|part| !part.is_empty())
                .unwrap_or(label);
            let hash = key.bytes().fold(2166136261u32, |h, b| {
                (h ^ u32::from(b)).wrapping_mul(16777619)
            });
            HOST_COLORS[(hash as usize) % HOST_COLORS.len()]
        }
        Content::Shell(_) => 0x5ea8c9,
        Content::Code(_) => p.accent,
        Content::Graph(_) => p.secondary,
    }
}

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
    const ICON: f32 = 16.;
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

impl Workspace {
    pub(crate) fn reveal_section(&mut self, section: Section) {
        self.blur_drawer_filter();
        self.section = section;
        self.reveal_left();
        self.sidebar_hidden = false;
    }
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        self.zen_restore = None;
        self.sidebar_hidden = !self.sidebar_hidden && !self.rail.folded_left;
        if !self.sidebar_hidden {
            self.reveal_left();
        }
        self.reveal_layout = true;
        cx.notify();
    }
    pub(crate) fn toggle_zen(&mut self, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        if let Some((left, right_tools, shortcut_rail)) = self.zen_restore.take() {
            self.sidebar_hidden = left;
            self.right_tools = right_tools;
            self.shortcut_rail = shortcut_rail;
            if !left {
                self.reveal_left();
            }
            self.request_right(right_tools || shortcut_rail);
            self.status = "已恢复侧栏".into();
        } else {
            let left = self.sidebar_hidden;
            let right_tools = self.right_tools;
            let shortcut_rail = self.shortcut_rail;
            if left && !right_tools && !shortcut_rail {
                self.sidebar_hidden = false;
                self.reveal_left();
                self.status = "已显示左侧栏".into();
            } else {
                self.zen_restore = Some((left, right_tools, shortcut_rail));
                self.sidebar_hidden = true;
                self.right_tools = false;
                self.shortcut_rail = false;
                self.request_right(false);
                self.status = "已进入专注模式 · Alt+Z 恢复侧栏".into();
            }
        }
        self.reveal_layout = true;
        cx.notify();
    }
    pub(crate) fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        if self.config_file.controls_theme() {
            self.status = crate::config_file::MANAGED.into();
            cx.notify();
            return;
        }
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
        let command = crate::bindings::CommandId::from_action(&action);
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
            Action::DevTools => "sliders",
            Action::Cmd | Action::PreferredShell | Action::ShellDialog => "terminal",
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
            Action::Git | Action::GitGraph | Action::GitHistory => "git",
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
            Action::ReviewRemote => "search",
            Action::RemoteIntel(_) | Action::Hex | Action::Complete | Action::Select(_) => "code",
        };
        div()
            .id(("command", id))
            .flex()
            .flex_none()
            .h(px(self.command_height()))
            .mx(px(8.))
            .px(px(10.))
            .gap(px(11.))
            .items_center()
            .rounded(px(R_MD))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .when(
                !shortcut.is_empty() && self.rail_width() >= ICONS + 200.,
                |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
                            .child(
                                self.keys
                                    .visible_hint(shortcut, self.key_context())
                                    .unwrap_or_default()
                                    .replace("Shift+", "⇧ ")
                                    .replace('+', " "),
                            ),
                    )
                },
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                if let Some(id) = command {
                    s.execute_command(id, cx);
                } else {
                    s.act(action.clone(), cx);
                }
            }))
    }
    fn open_rows(&self, mut side: Div, filtered: Option<&[usize]>, cx: &mut Context<Self>) -> Div {
        let count = filtered.map_or(self.tabs.len(), <[usize]>::len);
        if count == 0 {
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
                        .child(self.tab_names.numbers[count - 1].clone()),
                ),
        );
        let rows = self.motion.session_rows(count);
        let spacer = |n: usize| div().flex_none().h(px(n as f32 * SESSION_ROW));
        if rows.start > 0 {
            side = side.child(spacer(rows.start));
        }
        let remaining = count - rows.end;
        let digits = self.tab_names.numbers[self.tabs.len() - 1].len();
        for pos in rows {
            let i = filtered.map_or(pos, |indices| indices[pos]);
            let t = &self.tabs[i];
            let active = i == self.active;
            let mark = &self.tab_names.marks.rows[i];
            let exited = matches!(&t.content, Content::Shell(s) if s.term.exited());
            let name = &self.tab_names.side[i];
            let title = match &mark.serial {
                Some(port) if *name == port.name => port.side.clone(),
                _ => name.clone(),
            };
            side = side.child(
                div()
                    .id(("open-tab", i))
                    .when(self.tab_names.groups.group(i).is_some(), |d| {
                        d.on_drag(self.tab_drag(i, true), tab_groups::Preview::start)
                    })
                    .on_drop(self.upload_drop(i, cx))
                    .flex_none()
                    .flex()
                    .relative()
                    .h(px(SESSION_ROW))
                    .mx(px(8.))
                    .px(px(11.))
                    .gap(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .rounded(px(R_SM))
                    .when(!active, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                    .when(active, |d| d.bg(rgba(p.soft)))
                    .when(self.prefs.hide_numbers, |d| {
                        if let Content::Code(_) = &t.content
                            && let Some(badge) = file_icons::badge_for_name(&t.name)
                        {
                            d.child(file_icons::render_badge(badge, 18.))
                        } else {
                            d.child(icon(
                                mark.glyph,
                                crate::icons::IconSize::Control,
                                mark.color(p),
                            ))
                        }
                    })
                    .when(!self.prefs.hide_numbers, |d| {
                        if let Content::Code(_) = &t.content
                            && let Some(badge) = file_icons::badge_for_name(&t.name)
                        {
                            d.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .w(px(fonts::ordinal_width(digits).round()))
                                            .flex()
                                            .justify_end()
                                            .font_family(fonts::mono())
                                            .text_size(px(fonts::ORDINAL_SIZE))
                                            .text_color(rgb(if active {
                                                p.accent
                                            } else {
                                                p.secondary
                                            }))
                                            .child(self.tab_names.numbers[i].clone()),
                                    )
                                    .child(file_icons::render_badge(badge, 16.)),
                            )
                        } else {
                            d.child(session_prefix(
                                self.tab_names.numbers[i].clone(),
                                digits,
                                if active { p.accent } else { p.secondary },
                                mark.glyph,
                                mark.color(p),
                            ))
                        }
                    })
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
                    .when_some(mark.serial.as_ref(), |d, port| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(rgb(p.secondary))
                                .text_size(px(11.))
                                .child(port.protocol.clone()),
                        )
                    })
                    .when(i != self.active && self.visible().contains(&Some(i)), |d| {
                        d.child(icon("split", crate::icons::IconSize::Control, p.secondary))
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
        if self.prefs.dense { 32. } else { 35. }
    }

    fn session_rows(&self, side: Div, cx: &mut Context<Self>) -> Div {
        let quick = "Ctrl+Shift+T";
        let remote = self.desk().is_some();
        // Keep original tab indices for selection, drag/drop, and keyboard ordinals.
        let filtered = self.drawer_query().map(|_| {
            self.tabs
                .iter()
                .enumerate()
                .filter_map(|(i, tab)| {
                    let (kind, host) = match &tab.content {
                        Content::Shell(s) => match &s.reconnect {
                            Some(c) => (
                                if s.desk.is_some() { "SSH" } else { "远程" },
                                c.destination.as_str(),
                            ),
                            None => ("本机", ""),
                        },
                        Content::Code(_) => ("编辑器", ""),
                        Content::Graph(_) => ("Git Graph", ""),
                    };
                    self.drawer_matches(&[&tab.name, kind, host]).then_some(i)
                })
                .collect::<Vec<_>>()
        });
        let count = filtered.as_ref().map_or(self.tabs.len(), Vec::len);
        let mut side = self.open_rows(side, filtered.as_deref(), cx);
        let mut top = if count == 0 {
            0.
        } else {
            SESSION_HEADER + SESSION_ROW * count as f32
        };
        if remote && self.drawer_matches(&["打开远程项目"]) {
            side = side.child(self.button(
                92,
                "打开远程项目".into(),
                "Ctrl+Shift+E",
                Action::OpenRemote,
                cx,
            ));
            top += self.command_height();
        }

        if remote && self.drawer_matches(&["远端开发工具", "clangd", "Java", "Ctags", "代理"])
        {
            side = side.child(self.button(
                97,
                "远端开发工具".into(),
                "Ctrl+Shift+I",
                Action::DevTools,
                cx,
            ));
            top += self.command_height();
        }
        side = self.host_rows(side, &mut top, self.command_height(), cx);
        side = self.device_rows(side, &mut top, self.command_height(), cx);
        side = self.profile_rows(side, &mut top, self.command_height(), cx);
        // Groups below the visible tabs should add height without allocating
        // action labels, hover states, icons and callbacks every frame.
        let visible = self.motion.session_viewport();
        let mut group =
            |mut list: Div, title: &'static str, items: &[(usize, &str, &'static str, Action)]| {
                const HEADING: f32 = 45.;
                let items = items.iter().filter(|(_, label, hint, action)| {
                    let alias = if matches!(action, Action::Cmd) {
                        "CMD"
                    } else {
                        ""
                    };
                    self.drawer_matches(&[title, label, hint, alias])
                });
                let count = items.clone().count();
                if count == 0 {
                    return list;
                }
                let height = HEADING + self.command_height() * count as f32;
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
                (135, "新建会话", "Shell", Action::ShellDialog),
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
        if self.drawer_matches(&["重新连接"])
            && matches!(self.tabs.get(self.active).map(|t|&t.content), Some(Content::Shell(s)) if s.frame.exited && s.reconnect.is_some())
        {
            side = side.child(self.button(24, "重新连接".into(), "新标签", Action::Reconnect, cx));
        } else if top == 0. {
            side = side.child(self.header("没有匹配的会话或主机"));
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
                            .min_w(px(CONTROL))
                            .h(px(CONTROL))
                            .flex()
                            .items_center()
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
            .child(icon("panel", crate::icons::IconSize::Control, p.secondary))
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
                    .child(self.button(8, "保存".into(), "Ctrl+S", Action::Save, cx))
                    .when(ed.origin.remote().is_some(), |d| {
                        d.child(self.button(
                            208,
                            "检查远程更改…".into(),
                            "",
                            Action::ReviewRemote,
                            cx,
                        ))
                    })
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
    /// Always-visible activity rail. Each item opens its drawer; clicking the
    /// open item again tucks the drawer away and returns the width to the panes.
    fn activity_rail(&self, cx: &mut Context<Self>) -> Div {
        // Neutral foreground for every palette, including tinted light themes.
        let primary = self.theme.palette().primary;
        let gray =
            ((primary >> 16) * 54 + ((primary >> 8) & 255) * 183 + (primary & 255) * 19) >> 8;
        let ink = gray * 0x010101;
        let settings_key = self.keys.hint("Ctrl+,");
        let git_count = self
            .active_git()
            .as_ref()
            .or(self.git_drawer.as_ref())
            .and_then(|repo| {
                let m = repo.model.try_borrow().ok()?;
                if m.revoked || m.status_error.is_some() {
                    return None;
                }
                Some(m.status.as_ref()?.files.len())
            })
            .unwrap_or(0);
        let p = self.theme.palette();
        let open = !self.sidebar_hidden && !self.rail.folded_left;
        let mut rail = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(ICONS))
            .h_full()
            .relative()
            .bg(rgb(p.surface))
            .when(
                open && (self.section != Section::Remote || self.desk().is_some()),
                |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(self.motion.activity_y()))
                            .left(px(0.))
                            .w(px(2.))
                            .h(px(ACTIVITY_HEIGHT))
                            .bg(rgb(ink)),
                    )
                },
            )
            .child(
                // The mark doubles as the application menu (会话/文件/编辑…).
                div()
                    .id("app-menu")
                    .flex_none()
                    .mt(px(4.))
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(R_MD))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .active(move |d| d.bg(rgb(p.active)))
                    .child(icon("terminal", crate::icons::IconSize::Navigation, ink))
                    .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| RailHint {
                                label: "主菜单".into(),
                                y: 22.,
                                palette: p,
                            })
                            .into()
                        })
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus);
                        s.open_menu(crate::hub::Menu::Bar(0), point(px(8.), px(TOP)), cx);
                    })),
            )
            .child(div().h(px(ACTIVITY_TOP - 40.)).flex_none());
        let remote = self.desk().is_some();
        for (slot, &section) in Section::ORDER
            .iter()
            .filter(|s| s.visible(remote))
            .enumerate()
        {
            let (glyph, _, hint) = section.info();
            let y = ACTIVITY_TOP
                + slot as f32 * (ACTIVITY_HEIGHT + ACTIVITY_GAP)
                + ACTIVITY_HEIGHT * 0.5;
            let count = if section == Section::Git {
                git_count
            } else {
                0
            };
            let on = open && self.section == section;
            rail = rail.child(
                div()
                    .id(("activity", section as usize))
                    .relative()
                    .flex_none()
                    .w(px(ACTIVITY_WIDTH))
                    .h(px(ACTIVITY_HEIGHT))
                    .mb(px(ACTIVITY_GAP))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!on, |d| d.opacity(0.68).hover(|d| d.opacity(1.)))
                    .active(|d| d.opacity(0.82))
                    .child(icon(glyph, crate::icons::IconSize::Navigation, ink))
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(3.))
                                .right(px(3.))
                                .min_w(px(16.))
                                .h(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .px(px(3.))
                                .rounded_full()
                                .bg(rgb(p.accent))
                                .text_size(px(10.))
                                .text_color(rgb(p.canvas))
                                .child(if count > 99 {
                                    "99+".into()
                                } else {
                                    count.to_string()
                                }),
                        )
                    })
                    .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| RailHint {
                                label: if count > 0 {
                                    format!("{hint} · {count} 个文件有变更")
                                } else {
                                    hint.into()
                                },
                                y,
                                palette: p,
                            })
                            .into()
                        })
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        if s.section == section && !s.sidebar_hidden && !s.rail.folded_left {
                            s.toggle_sidebar(cx);
                        } else {
                            s.reveal_section(section);
                            if section == Section::Git {
                                s.show_git_drawer(cx);
                            }
                            s.reveal_layout = true;
                            cx.notify();
                        }
                    })),
            );
        }
        rail.child(
            native_caption("rail-drag", WindowControlArea::Drag)
                .flex_1()
                .w_full(),
        )
        .child(
            div()
                .id("rail-settings")
                .flex_none()
                .mb(px(10.))
                .w(px(ACTIVITY_WIDTH))
                .h(px(ACTIVITY_HEIGHT))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.68)
                .hover(|d| d.opacity(1.))
                .child(icon("gear", crate::icons::IconSize::Navigation, ink))
                .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                    d.tooltip(move |w, cx| {
                        let y = f32::from(w.viewport_size().height) - 10. - ACTIVITY_HEIGHT * 0.5;
                        cx.new(|_| RailHint {
                            label: if settings_key == "未设置" {
                                "设置".into()
                            } else {
                                format!("设置 ({settings_key})")
                            },
                            y,
                            palette: p,
                        })
                        .into()
                    })
                })
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.open_appearance(cx);
                })),
        )
    }

    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let outer = self
            .glass_surface(p.surface, 0.)
            .flex()
            .flex_none()
            .w(px(self.rail_width()))
            .h_full()
            .overflow_hidden()
            .child(self.activity_rail(cx));
        if self.sidebar_hidden || self.rail.folded_left {
            return outer;
        }
        let title = self.section.info().1;
        let mut side = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(12.))
                    .pr(px(6.))
                    .h(px(TOP))
                    .child(
                        native_caption("drawer-drag", WindowControlArea::Drag)
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("drawer-close")
                            .size(px(CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon(
                                "sidebar",
                                crate::icons::IconSize::Control,
                                p.secondary,
                            ))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.toggle_sidebar(cx);
                            })),
                    ),
            );
        if self.section == Section::Sessions {
            side = side.child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .pr(px(8.))
                    .child(
                        self.drawer_filter(cx)
                            .id("session-filter")
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        div()
                            .id("new-session")
                            .size(px(CONTROL))
                            .mb(px(4.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("plus", crate::icons::IconSize::Control, p.secondary))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.act(Action::Ssh, cx);
                            })),
                    ),
            );
        }
        if self.section == Section::Remote && self.desk().is_some() {
            return outer
                .child(side.child(self.explorer(cx).relative().left(px(self.motion.side()))));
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
                Section::Git => self.git_side(list, cx),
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
                                if s.motion.scroll_list(event) {
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    ),
            );
        }
        outer.child(side)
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
            .h(px(CONTROL))
            .min_w(px(CONTROL))
            .px(px(8.))
            .cursor_pointer()
            .rounded(px(R_SM))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
            .when(!title.is_empty(), |d| d.child(title))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.act(action.clone(), cx);
                cx.stop_propagation();
            }))
    }
    pub(super) fn tab_bar(&mut self, room: f32, maxed: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let count = self.tab_names.groups.count(self.tabs.len());
        let g = crate::motion::Strip::new(room, count);
        let compact = g.compact;
        let numbers = self.tabs.len() > 1 && !self.prefs.hide_numbers;
        let gap = if g.tab < 115. { 4. } else { 7. };
        let digits = if numbers {
            (self.tabs.len().ilog10() + 1).max(2) as usize
        } else {
            0
        };
        let close_target = if compact { 22. } else { 26. };
        let show_glyph = !compact || !numbers;
        let glyph_size = if compact { 14. } else { 16. };
        // Keep every name stable across selection changes, including 100+ tabs.
        let label_width = g.tab
            - 19.
            - if numbers {
                fonts::ordinal_width(digits) + gap
            } else {
                0.
            }
            - if show_glyph { glyph_size + gap } else { 0. }
            - close_target
            - gap;
        self.tab_names.refresh(
            &self.tabs,
            (label_width / if compact { 6.1 } else { 6.7 })
                .floor()
                .max(5.) as usize,
        );
        let offset = self.motion.offset().min(g.limit);
        let start = (offset / g.tab) as usize;
        let end = (((offset + g.width) / g.tab).ceil() as usize).min(count);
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
        for slot in start..end {
            let i = self.tab_names.groups.at(slot);
            let group = self.tab_names.groups.group(i);
            let t = &self.tabs[i];
            let active = self.tab_names.groups.slot(self.active) == slot;
            let dirty = group.map_or_else(
                || t.dirty(),
                |tree| {
                    tree.leaves()
                        .into_iter()
                        .flatten()
                        .any(|j| self.tabs[j].dirty())
                },
            );
            let unseen = !active
                && !dirty
                && group.map_or_else(
                    || matches!(&t.content, Content::Shell(sh) if sh.term.is_dirty()),
                    |tree| {
                        tree.leaves().into_iter().flatten().any(|j| {
                            matches!(&self.tabs[j].content, Content::Shell(sh) if sh.term.is_dirty())
                        })
                    },
                );
            let title = self.tab_names.names[i].clone();
            let ink = if active { p.primary } else { p.secondary };
            let mark = &self.tab_names.marks.rows[i];
            let detail = mark
                .serial
                .as_ref()
                .filter(|_| group.is_none() && !numbers)
                .and_then(|port| {
                    use unicode_width::UnicodeWidthStr;
                    let budget = label_width;
                    port.detail(budget - title.as_ref().width() as f32 * 7. - gap)
                });
            let swatch = tab_swatch(t, title.as_ref(), p);
            let tab = div()
                .id(("tab", i))
                .group("top-tab")
                .on_drop(self.upload_drop(i, cx))
                .relative()
                .flex()
                .flex_none()
                .overflow_hidden()
                .h(px(36.))
                .w(px(g.tab - 4.))
                .mx(px(2.))
                .rounded(px(R_MD))
                .items_center()
                .gap(px(gap))
                .pl(px(11.))
                .pr(px(5.))
                .cursor_pointer()
                .text_color(rgb(ink))
                .text_size(px(if compact { 12. } else { 13. }))
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(3.))
                        .rounded_r(px(2.))
                        .bg(rgba((swatch << 8) | if active { 0xff } else { 0x99 })),
                )
                .when(active, |d| {
                    // Keep the close target centered. The top edge replaces
                    // the shadow without adding another element per tab.
                    d.when(!self.appearance.backdrop.minimal_tabs, |d| {
                        let d = d.border_t_2().border_color(rgb(p.accent)).pb(px(2.));
                        if self.motion.rich() {
                            let fade = self.motion.tab_entry();
                            let alpha = (255. - 57. * fade) as u32;
                            d.bg(rgba((p.active << 8) | alpha))
                        } else {
                            d.bg(rgb(p.active))
                        }
                    })
                    .font_weight(FontWeight::MEDIUM)
                })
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
                .when(group.is_none() && numbers, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family(fonts::mono())
                            .text_size(px(fonts::ORDINAL_SIZE))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(self.tab_names.numbers[i].clone()),
                    )
                })
                .when_some(group, |d, tree| {
                    let count = match tree.leaves() {
                        [_, _, _, Some(_)] => "4",
                        [_, _, Some(_), _] => "3",
                        _ => "2",
                    };
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(icon(
                                "split",
                                crate::icons::IconSize::Control,
                                if active { p.accent } else { ink },
                            ))
                            .child(count),
                    )
                })
                .when(show_glyph && group.is_none(), |d| {
                    if let Content::Code(_) = &t.content
                        && let Some(badge) = file_icons::badge_for_name(&t.name)
                    {
                        d.child(file_icons::render_badge(badge, glyph_size + 2.))
                    } else {
                        d.child(icon(
                            mark.glyph,
                            if compact {
                                crate::icons::IconSize::Small
                            } else {
                                crate::icons::IconSize::Control
                            },
                            mark.color(p),
                        ))
                    }
                })
                .when(dirty || unseen, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .right(px(6.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(if dirty { p.accent } else { 0x3ec6e0 })),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(title),
                )
                .when_some(detail, |d, text| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
                            .child(text.clone()),
                    )
                })
                .when(group.is_none(), |d| {
                    d.child(
                        div()
                            .id(("close-tab", i))
                            .when(!active, |d| {
                                d.opacity(0.).group_hover("top-tab", |d| d.opacity(1.))
                            })
                            .size(px(close_target))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("close", crate::icons::IconSize::Small, p.secondary))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if s.prompt.is_some()
                                    || s.picker.is_some()
                                    || i >= s.tabs.len()
                                    || s.tab_names.groups.group(i).is_some()
                                {
                                    return;
                                }
                                w.focus(&s.focus);
                                // Use the normal save/log/publish checks for the target tab.
                                let previous = s.active;
                                let count = s.tabs.len();
                                if previous != i {
                                    s.select(i);
                                }
                                s.act(Action::Close, cx);
                                if previous != i && s.prompt.is_none() {
                                    let shifted = s.tabs.len() < count && i < previous;
                                    s.select(previous - usize::from(shifted));
                                }
                            })),
                    )
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus);
                    if s.tab_names.groups.group(i).is_some() {
                        s.maximized = false;
                    }
                    s.act(Action::Select(i), cx);
                }));
            let left = self.rail_width() + 8. + slot as f32 * g.tab - offset;
            strip = strip.child(self.draggable_tab(tab, i, left, g.tab - 4., cx));
        }
        let tabs = div()
            .id("tabs")
            .relative()
            .flex()
            .w(px(g.width))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .when(g.tab * (count as f32) < g.width, |d| {
                // Only the unoccupied tail can drag. Tabs keep click, drop
                // and scroll handling even when there are hundreds of them.
                d.child(
                    self.tab_tail(
                        native_caption("tab-tail-drag", WindowControlArea::Drag),
                        g.tab,
                        offset,
                        cx,
                    )
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(px(g.tab * count as f32)),
                )
            })
            .child(strip)
            .when(
                !self.tabs.is_empty() && self.appearance.backdrop.minimal_tabs,
                |d| {
                    let full = (g.tab - 24.).max(20.);
                    let inset = (full * 0.25 * self.motion.tab_entry()).round();
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(4.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(rgb(p.accent))
                            .left(px(self.motion.indicator() - offset + 12. + inset))
                            .w(px((full - 2. * inset).max(12.))),
                    )
                },
            )
            .on_scroll_wheel(cx.listener(move |s, event: &ScrollWheelEvent, _, cx| {
                if g.limit > 0. {
                    if s.motion.wheel(event, g.limit) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }));
        let split = self.split.is_some();
        // One 40px row: tabs, a drag gap, three icon tools and the native
        // window buttons. Menus live behind the rail mark (and Ctrl+K).
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP))
            .gap(px(2.))
            .pl(px(6.))
            .bg(rgb(p.surface))
            .child(self.tab_tail(tabs, g.tab, offset, cx))
            .when(self.tabs.len() > 1, |d| {
                d.child(self.tool("down", "", Action::Switch, cx))
            })
            .child(
                self.tab_tail(
                    native_caption("rail-gap-drag", WindowControlArea::Drag),
                    g.tab,
                    offset,
                    cx,
                )
                .flex_1()
                .min_w_0()
                .h_full(),
            )
            .child(self.tool("plus", "", self.new_terminal(), cx))
            .when(!self.tabs.is_empty(), |d| {
                d.child(self.tool(if split { "merge" } else { "split" }, "", Action::Split, cx))
            })
            .child(self.tool(
                "search",
                "",
                if self.section == Section::Remote {
                    Action::RemoteSearch
                } else {
                    Action::Search
                },
                cx,
            ))
            .child(div().w(px(6.)).flex_none())
            .when(self.client_caption, |d| {
                d.child(crate::view::caption_buttons(p, maxed))
            })
    }
}
