//! Shared workbench controls. All actions use the same path as keyboard commands.
use super::*;
use crate::icons::icon;
use crate::motion::{SESSION_HEADER, SESSION_ROW};

mod search;

const CONTROL: f32 = 32.;

const ACTIVITY_WIDTH: f32 = ICONS;
const ACTIVITY_TOP: f32 = 48.;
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
            .position(|s| *s == self.panels.section)
            .unwrap_or(0);
        ACTIVITY_TOP + slot as f32 * (ACTIVITY_HEIGHT + ACTIVITY_GAP)
    }
}

fn tab_swatch(tab: &Tab, captions: &Captions, p: theme::Palette) -> u32 {
    if let Some(slot) = labels::remote_host(tab).and_then(|host| captions.host_colors.get(host)) {
        return p.host_swatch(*slot);
    }
    match &tab.content {
        Content::Shell(sh) if sh.term.serial_log().is_some() => p.warn,
        Content::Shell(_) => p.info,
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
        if self.panels.section != Section::Git {
            self.panels.last_non_git_section = Some(self.panels.section);
        }
        if section != Section::Git {
            self.panels.last_non_git_section = Some(section);
        }
        self.panels.section = section;
        self.reveal_left();
        self.panels.sidebar_hidden = false;
    }

    pub(crate) fn restore_section_after_git(&mut self) {
        if self.panels.sidebar_hidden || self.panels.section != Section::Git {
            return;
        }
        let has_remote = self.desk().is_some();
        let target = self
            .panels
            .last_non_git_section
            .filter(|s| s.visible(has_remote))
            .unwrap_or(if has_remote {
                Section::Remote
            } else if self.project.has_tree {
                Section::Project
            } else {
                Section::Sessions
            });
        self.reveal_section(target);
    }
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        self.panels.zen_restore = None;
        self.panels.sidebar_hidden = !self.panels.sidebar_hidden && !self.panels.rail.folded_left;
        if !self.panels.sidebar_hidden {
            self.reveal_left();
        }
        self.prefs.hide_sidebar = self.panels.sidebar_hidden;
        self.persist_options_toggle(cx);
        self.layout.reveal_layout = true;
        cx.notify();
    }
    pub(crate) fn toggle_zen(&mut self, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        if let Some((left, right_tools, shortcut_rail)) = self.panels.zen_restore.take() {
            self.panels.sidebar_hidden = left;
            self.panels.right_tools = right_tools;
            self.panels.shortcut_rail = shortcut_rail;
            if !left {
                self.reveal_left();
            }
            self.request_right(right_tools || shortcut_rail);
            self.status = "已恢复侧栏".into();
        } else {
            let left = self.panels.sidebar_hidden;
            let right_tools = self.panels.right_tools;
            let shortcut_rail = self.panels.shortcut_rail;
            if left && !right_tools && !shortcut_rail {
                self.panels.sidebar_hidden = false;
                self.reveal_left();
                self.status = "已显示左侧栏".into();
            } else {
                self.panels.zen_restore = Some((left, right_tools, shortcut_rail));
                self.panels.sidebar_hidden = true;
                self.panels.right_tools = false;
                self.panels.shortcut_rail = false;
                self.request_right(false);
                self.status = "已进入专注模式 · Alt+Z 恢复侧栏".into();
            }
        }
        self.layout.reveal_layout = true;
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
        if self.jobs.saving_theme {
            return;
        }
        self.jobs.saving_theme = true;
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
                    s.jobs.saving_theme = false;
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
            .px(px(16.))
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
            Action::Switch => "copy",
            Action::RemoteSearch => "search",
            Action::OpenRemote => "folder",
            Action::DevTools => "sliders",
            Action::Cmd | Action::PreferredShell | Action::ShellDialog => "terminal",
            Action::PowerShell => "powershell",
            Action::Welcome => "sliders",
            Action::Ssh | Action::Host(..) => "server",
            Action::Sftp => "cloud",
            Action::Browse | Action::Folder => "folder",
            Action::RemoteParent => "transfer",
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
            Action::NewSession => "session-new",
            Action::Disconnect => "session-disconnect",
            Action::Reconnect => "session-reconnect",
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
            .px(px(8.))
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
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    w.focus(&s.focus);
                    if let Some(id) = command {
                        s.execute_command(id, cx);
                    } else {
                        s.act(action.clone(), cx);
                    }
                })
            })
    }
}
mod rows;
mod sidebar;
mod tabs;
