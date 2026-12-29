//! First launch is a GPUI view, not a second window or an extra PTY.
use super::*;
use crate::{icons::icon, theme::Palette};
use std::ffi::OsStr;

mod columns;
pub(crate) mod kits;
pub(crate) use columns::save_right;

pub struct Launch {
    pub show: bool,
    pub powershell: bool,
}

impl Launch {
    pub fn from_args(arg: Option<&OsStr>, load: impl FnOnce() -> Option<bool>) -> Self {
        let explicit = arg == Some(OsStr::new("--welcome"));
        let automation = arg.and_then(OsStr::to_str).is_some_and(|s| {
            s.starts_with("--smoke-") || s == "--measure" || s == "--measure-serial"
        });
        // Benchmarks and smoke tests follow the original deterministic path.
        if automation {
            return Self {
                show: false,
                powershell: false,
            };
        }
        let saved = load();
        Self {
            show: explicit || (arg.is_none() && saved.is_none()),
            powershell: saved.unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Shell,
    Start,
}

#[derive(Clone, Copy)]
enum Intent {
    Select(usize),
    Kit(usize),
    Columns(bool),
    Next,
    Back,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Finish {
    Return,
    Start(usize),
}

struct Draft {
    page: Page,
    powershell: bool,
    right: bool,
    start: usize,
    reopened: bool,
}

impl Draft {
    fn selected(&self) -> usize {
        if self.page == Page::Shell {
            self.powershell as usize
        } else {
            self.start
        }
    }

    fn key(&self, key: &str, shift: bool) -> Option<Intent> {
        let count = if self.page == Page::Shell { 2 } else { 4 };
        let at = self.selected();
        Some(match key {
            "2" | "3" if self.page == Page::Shell => Intent::Columns(key == "3"),
            "c" if self.page == Page::Start => Intent::Kit(0),
            "j" if self.page == Page::Start => Intent::Kit(1),
            "t" if self.page == Page::Start => Intent::Kit(2),
            "enter" => Intent::Next,
            "backspace" if self.page == Page::Start => Intent::Back,
            "escape" => Intent::Cancel,
            "tab" if shift => Intent::Select((at + count - 1) % count),
            "tab" => Intent::Select((at + 1) % count),
            "left" | "right" => Intent::Select(at ^ 1),
            "up" | "down" => Intent::Select(at ^ (count / 2)),
            _ => return None,
        })
    }

    fn apply(&mut self, intent: Intent) -> Option<Finish> {
        match intent {
            Intent::Kit(_) => (),
            Intent::Columns(right) => self.right = right,
            Intent::Select(i) if self.page == Page::Shell => self.powershell = i == 1,
            Intent::Select(i) => self.start = i,
            Intent::Back => self.page = Page::Shell,
            Intent::Next if self.page == Page::Shell => self.page = Page::Start,
            Intent::Next => return Some(Finish::Start(self.start)),
            Intent::Cancel => return Some(Finish::Return),
        }
        None
    }
}

pub struct Guide {
    draft: Draft,
    kits: kits::Choices,
    error: Option<String>,
}

pub(crate) fn plate(width: f32, height: f32, forest: bool) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(view::R_SM))
        .overflow_hidden()
        .child(
            img(backdrop::cover(forest))
                .size_full()
                .object_fit(ObjectFit::Cover),
        )
}

impl Workspace {
    pub fn new_terminal(&self) -> Action {
        if self.prefs.shell != 0 {
            Action::PreferredShell
        } else if self.powershell {
            Action::PowerShell
        } else {
            Action::Cmd
        }
    }

    fn guide_action(&mut self, intent: Intent, cx: &mut Context<Self>) {
        let Some(guide) = &mut self.welcome else {
            return;
        };
        cx.notify();
        if let Intent::Kit(i) = intent {
            guide.error = guide.kits.toggle(i).err();
            return;
        }
        if matches!(
            intent,
            Intent::Back | Intent::Next | Intent::Select(_) | Intent::Columns(_)
        ) {
            guide.error = None;
        }
        let Some(finish) = guide.draft.apply(intent) else {
            return;
        };
        let reopened = guide.draft.reopened;
        let choice = guide.draft.powershell;
        let right = guide.draft.right;
        if let Finish::Start(_) = finish {
            if let Err(e) = guide.kits.save() {
                guide.error = Some(e);
                return;
            }
            if let Err(e) = columns::check() {
                guide.error = Some(format!("无法保存布局。{e}。按 Esc 退出引导"));
                return;
            }
            if let Err(e) = layout::save_shell(choice) {
                guide.error = Some(format!("无法保存启动设置。{e}。按 Esc 退出引导"));
                return;
            }
            self.powershell = choice;
            if let Err(e) = save_right(right) {
                guide.error = Some(format!("终端已保存，布局保存失败。{e}。按 Esc 退出引导"));
                return;
            }
            self.panels.right_tools = right;
            self.panels.shortcut_rail = !right;
            self.prefs.shell = 0;
            self.prefs.right_panel = if right { 2 } else { 1 };
            self.persist_options_toggle(cx);
        }
        self.welcome = None;
        self.interaction.marked.clear();
        let action = match finish {
            Finish::Return if reopened => return,
            Finish::Start(1) => Action::Ssh,
            Finish::Start(2) => Action::Folder,
            Finish::Start(3) => Action::Open,
            _ => self.new_terminal(),
        };
        self.act(action, cx);
    }

    pub(crate) fn guide_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hub_open() {
            self.hub_key(event, cx);
            return;
        }
        let key = &event.keystroke;
        let m = key.modifiers;
        if key.key == "f1" && !m.alt && !m.platform && !m.shift {
            self.key(event, window, cx);
            cx.stop_propagation();
            return;
        }
        if m.alt || m.control || m.platform {
            return;
        }
        if let Some(intent) = self
            .welcome
            .as_ref()
            .and_then(|g| g.draft.key(&key.key, m.shift))
            && !(event.is_held
                && matches!(
                    intent,
                    Intent::Next | Intent::Back | Intent::Cancel | Intent::Kit(_)
                ))
        {
            self.guide_action(intent, cx);
        }
        cx.stop_propagation();
    }
}

fn key_hint(label: &'static str, p: Palette, on_primary: bool) -> Div {
    div()
        .flex_none()
        .font_family(fonts::mono())
        .text_size(px(11.))
        .px(px(5.))
        .py(px(1.))
        .rounded(px(forge_ui::R_XS))
        .when(!on_primary, |d| {
            d.bg(rgb(p.canvas))
                .border_1()
                .border_color(rgba(p.edge))
                .text_color(rgb(p.secondary))
        })
        .when(on_primary, |d| d.opacity(0.8))
        .child(label)
}

impl Guide {
    /// Exercise the real first-page transition without saving or starting a shell.
    pub(crate) fn preview_start(&mut self) {
        assert_eq!(self.draft.page, Page::Shell);
        assert_eq!(self.draft.apply(Intent::Next), None);
        assert_eq!(self.draft.page, Page::Start);
    }

    pub fn new(powershell: bool, reopened: bool) -> Self {
        Self {
            kits: kits::Choices::load(),
            draft: Draft {
                page: Page::Shell,
                powershell,
                right: false,
                start: 0,
                reopened,
            },
            error: None,
        }
    }

    pub(crate) fn with_right(mut self, right: bool) -> Self {
        self.draft.right = right;
        self
    }

    fn choices(&self, p: Palette, compact: bool, cx: &mut Context<Workspace>) -> Div {
        let system = if cfg!(windows) { "CMD" } else { "Shell" };
        let shell = if self.draft.powershell {
            "PowerShell"
        } else {
            system
        };
        let system_caption = if cfg!(windows) {
            "命令提示符"
        } else {
            "系统默认命令行"
        };
        let terminals = [
            ("terminal", system, system_caption),
            ("powershell", "PowerShell", "脚本与自动化"),
        ];
        let actions = [
            ("terminal", "本地终端", shell),
            ("server", "连接 SSH", "主机或别名"),
            ("folder", "打开项目", "选择本地目录"),
            ("file", "打开文件", "文本或代码"),
        ];
        let (columns, options) = match self.draft.page {
            Page::Shell => (1, terminals.as_slice()),
            Page::Start => (2, actions.as_slice()),
        };

        // The two rows stay fixed between steps. Reading order matches Draft::key.
        let mut group = div()
            .flex_none()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(view::R_MD))
            .overflow_hidden()
            .border_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.surface));
        for (row, cells) in options.chunks(columns).enumerate() {
            let mut line = div()
                .flex()
                .h(px(if compact { 62. } else { 79. }))
                .when(row > 0, |d| d.border_t_1().border_color(rgba(p.hairline)));
            for (column, &(glyph, name, description)) in cells.iter().enumerate() {
                let index = row * columns + column;
                let chosen = self.draft.selected() == index;
                let fg = if chosen { p.accent } else { p.secondary };
                line = line.child(
                    div()
                        .id(("welcome-option", index))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(if compact { 7. } else { 11. }))
                        .px(px(if compact { 11. } else { 16. }))
                        .when(column > 0, |d| {
                            d.border_l_1().border_color(rgba(p.hairline))
                        })
                        .when(chosen, |d| d.bg(rgba(p.soft)))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(if chosen { p.active } else { p.hover })))
                        .active(move |s| s.bg(rgb(p.active)))
                        .child(icon(glyph, crate::icons::IconSize::Feature, fg))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .whitespace_nowrap()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(if compact { 14. } else { 15. }))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .text_color(rgb(p.secondary))
                                        .child(description),
                                ),
                        )
                        .when(chosen, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(!compact, |d| d.child(key_hint("Enter", p, false)))
                                    .child(icon(
                                        "check",
                                        crate::icons::IconSize::Control,
                                        p.accent,
                                    )),
                            )
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.guide_action(Intent::Select(index), cx)
                        })),
                );
            }
            group = group.child(line);
        }
        group
    }

    pub fn render(
        &self,
        focus: &FocusHandle,
        viewport: Size<Pixels>,
        p: Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let w = f32::from(viewport.width);
        let h = f32::from(viewport.height);
        let caption = view::CAPTION;
        let body_h = (h - caption).max(0.);
        let compact = w < 900. || h < 590.;
        let width = (w - if compact { 40. } else { 96. }).clamp(0., 976.);
        let art = width >= 760. && h >= 480.;
        let gap = if art { (width * 0.052).min(48.) } else { 0. };
        let art_width = if art {
            (width * 0.33)
                .min(width - gap - 362.)
                .min((body_h - 32.).max(0.) * 0.85)
        } else {
            0.
        };
        let first = self.draft.page == Page::Shell;
        let (title, detail) = if first {
            (
                "终端与布局",
                "方向键 / Tab 选终端 · 按 2（标准）或 3（会话）切换布局",
            )
        } else {
            (
                "启动方式与远端工具",
                "方向键 / Tab 选启动方式 · C / J / T 勾选工具 · F1 查看指南",
            )
        };
        let (secondary, back, back_key) = match (first, self.draft.reopened) {
            (false, _) => ("上一步", Intent::Back, "Backspace"),
            (true, true) => ("返回工作区", Intent::Cancel, "Esc"),
            (true, false) => ("本次跳过", Intent::Cancel, "Esc"),
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon("logo", crate::icons::IconSize::Brand, p.accent))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("ForgeTerm"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("启动设置"),
            )
            .child(
                div()
                    .font_family(fonts::mono())
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(if first { "01 / 02" } else { "02 / 02" }),
            );

        let intro = div()
            .flex()
            .flex_col()
            .gap(px(if compact { 5. } else { 9. }))
            .child(
                div()
                    .text_size(px(if compact { 22. } else { 28. }))
                    .line_height(px(if compact { 30. } else { 38. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .line_height(px(20.))
                    .text_size(px(if compact { 12. } else { 14. }))
                    .child(detail),
            );

        let button_height = px(if compact { 34. } else { 40. });
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(!compact, |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child(if first {
                            "↑↓ / Tab 选终端 · 2 / 3 切布局 · Enter 继续"
                        } else {
                            "方向键 / Tab 选择 · C / J / T 工具 · Enter 开始"
                        }),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("welcome-back")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .h(button_height)
                    .px(px(12.))
                    .rounded(px(view::R_SM))
                    .text_color(rgb(p.secondary))
                    .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    .active(move |s| s.bg(rgb(p.active)))
                    .child(secondary)
                    .when(!compact, |d| d.child(key_hint(back_key, p, false)))
                    .on_click(cx.listener(move |s, _, _, cx| s.guide_action(back, cx))),
            )
            .child(
                div()
                    .id("welcome-continue")
                    .flex()
                    .flex_none()
                    .items_center()
                    .cursor_pointer()
                    .h(button_height)
                    .gap(px(8.))
                    .px(px(17.))
                    .rounded(px(view::R_SM))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(p.primary))
                    .text_color(rgb(p.canvas))
                    .hover(|s| s.opacity(0.9))
                    .active(|s| s.opacity(0.78))
                    .child(if first {
                        "下一步"
                    } else {
                        "保存并开始"
                    })
                    .when(!compact, |d| d.child(key_hint("Enter", p, true)))
                    .child(icon("arrow", crate::icons::IconSize::Control, p.canvas))
                    .on_click(cx.listener(|s, _, _, cx| s.guide_action(Intent::Next, cx))),
            );

        let choices = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(if compact { 13. } else { 20. }))
            .child(header)
            .child(div().flex().gap(px(4.)).children((0..2).map(|i| {
                let active = i == usize::from(!first);
                div().h(px(1.5)).flex_1().bg(if active {
                    rgba((p.accent << 8) | 0xff)
                } else {
                    rgba(p.edge)
                })
            })))
            .child(intro)
            .child(self.choices(p, compact, cx))
            .when(first, |d| d.child(self.columns(p, compact, cx)))
            .when(!first, |d| d.child(self.kits.panel(p, compact, cx)))
            .when_some(self.error.as_ref(), |d, e| {
                d.child(div().text_color(rgb(p.error)).child(e.clone()))
            })
            .child(footer);

        div()
            .size_full()
            .pt(px(caption))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(focus)
            .on_key_down(cx.listener(Workspace::guide_key))
            .font_family(fonts::ui())
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .bg(rgb(p.canvas))
            .child(
                div()
                    .id("welcome-page")
                    .flex()
                    .flex_none()
                    .flex_col()
                    .items_start()
                    .overflow_y_scroll()
                    .max_h(px((h - caption - 16.).max(0.)))
                    .w(px(width))
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(gap))
                            .when(art, |d| {
                                let art_height = (art_width * 1.22)
                                    .max(if compact { 300. } else { 438. })
                                    .min((h - caption - 38.).max(0.));
                                d.child(plate(art_width, art_height, !first))
                            })
                            .child(choices),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, Finish, Intent, Launch, Page};
    #[test]
    fn bypasses_settings_for_automation_but_reads_shell_for_paths() {
        for arg in [
            "--smoke-test",
            "--smoke-workspace",
            "--smoke-css",
            "--smoke-navigation",
            "--smoke-lsp",
            "--smoke-dap",
            "--smoke-clang",
            "--smoke-sftp",
            "--measure",
            "--measure-serial",
        ] {
            let launch =
                Launch::from_args(Some(arg.as_ref()), || panic!("unexpected profile read"));
            assert!(!launch.show && !launch.powershell);
        }
        for (saved, expected_ps) in [(None, false), (Some(false), false), (Some(true), true)] {
            let launch = Launch::from_args(Some("file.rs".as_ref()), || saved);
            assert!(!launch.show);
            assert_eq!(launch.powershell, expected_ps);
        }
    }

    #[test]
    fn first_repeat_and_explicit_welcome() {
        assert!(Launch::from_args(None, || None).show);
        for ps in [true, false] {
            let second = Launch::from_args(None, || Some(ps));
            assert!(!second.show);
            assert_eq!(second.powershell, ps);
            let explicit = Launch::from_args(Some("--welcome".as_ref()), || Some(ps));
            assert!(explicit.show);
            assert_eq!(explicit.powershell, ps);
        }
    }

    #[test]
    fn keyboard_draft_can_go_back_and_cancel() {
        let mut draft = Draft {
            page: Page::Shell,
            powershell: false,
            right: false,
            start: 0,
            reopened: true,
        };
        for key in ["right", "enter", "down", "right", "backspace"] {
            assert_eq!(draft.apply(draft.key(key, false).unwrap()), None);
        }
        assert!(draft.powershell);
        assert_eq!(draft.page, Page::Shell);
        assert_eq!(draft.start, 3);
        assert_eq!(draft.apply(Intent::Cancel), Some(Finish::Return));
        assert_eq!(draft.apply(Intent::Next), None);
        assert_eq!(draft.apply(Intent::Next), Some(Finish::Start(3)));
    }

    #[test]
    fn kit_keys_only_apply_on_start_and_keep_the_launch_selection() {
        let mut draft = Draft {
            page: Page::Shell,
            powershell: false,
            right: false,
            start: 1,
            reopened: false,
        };
        assert!(draft.key("t", false).is_none());
        draft.apply(Intent::Next);
        for (index, key) in ["c", "j", "t"].into_iter().enumerate() {
            let intent = draft.key(key, false).unwrap();
            assert!(matches!(intent, Intent::Kit(i) if i == index));
            assert_eq!(draft.apply(intent), None);
        }
        assert_eq!(draft.apply(Intent::Next), Some(Finish::Start(1)));
    }

    #[test]
    fn column_choice_is_independent_of_shell_and_survives_back() {
        let mut draft = super::Guide::new(true, false).draft;
        assert!(!draft.right);
        draft.apply(draft.key("3", false).unwrap());
        draft.apply(Intent::Next);
        assert!(draft.key("2", false).is_none());
        draft.apply(Intent::Back);
        assert!(draft.right && draft.powershell);
        draft.apply(draft.key("2", false).unwrap());
        assert!(!draft.right && draft.powershell);
        assert!(super::Guide::new(false, true).with_right(true).draft.right);
    }

    #[test]
    fn space_does_not_accidentally_advance_pages() {
        let mut draft = Draft {
            page: Page::Shell,
            powershell: false,
            right: false,
            start: 0,
            reopened: false,
        };
        assert!(draft.key("space", false).is_none());
        assert!(draft.key("backspace", false).is_none());
        assert_eq!(draft.apply(draft.key("enter", false).unwrap()), None);
        assert_eq!(draft.page, Page::Start);
        assert!(draft.key("space", false).is_none());
        assert_eq!(draft.apply(draft.key("backspace", false).unwrap()), None);
        assert_eq!(draft.page, Page::Shell);
    }
}
