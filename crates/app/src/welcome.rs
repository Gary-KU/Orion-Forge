//! First launch is a GPUI view, not a second window or an extra PTY.
use super::*;
use std::{ffi::OsStr, sync::Arc};

pub struct Launch {
    pub show: bool,
    pub powershell: bool,
}

impl Launch {
    pub fn from_args(arg: Option<&OsStr>, load: impl FnOnce() -> Option<bool>) -> Self {
        let explicit = arg == Some(OsStr::new("--welcome"));
        // A file, benchmark or smoke test follows the original deterministic path.
        if arg.is_some() && !explicit {
            return Self {
                show: false,
                powershell: false,
            };
        }
        let saved = load();
        Self {
            show: explicit || saved.is_none(),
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
            "enter" | "space" => Intent::Next,
            "backspace" => Intent::Back,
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
    icon: Arc<Image>,
    error: Option<String>,
}

impl Workspace {
    pub fn new_terminal(&self) -> Action {
        if self.powershell {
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
        let Some(finish) = guide.draft.apply(intent) else {
            return;
        };
        let reopened = guide.draft.reopened;
        let choice = guide.draft.powershell;
        if let Finish::Start(_) = finish {
            if let Err(e) = layout::save_shell(choice) {
                guide.error = Some(format!("无法保存启动设置。{e}。按 Esc 退出引导"));
                return;
            }
            self.powershell = choice;
        }
        self.welcome = None;
        self.marked.clear();
        let action = match finish {
            Finish::Return if reopened => return,
            Finish::Start(1) => Action::Ssh,
            Finish::Start(2) => Action::Folder,
            Finish::Start(3) => Action::Open,
            _ => self.new_terminal(),
        };
        self.act(action, cx);
    }

    fn guide_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.alt || m.control || m.platform {
            return;
        }
        if let Some(intent) = self
            .welcome
            .as_ref()
            .and_then(|g| g.draft.key(&key.key, m.shift))
        {
            self.guide_action(intent, cx);
        }
        cx.stop_propagation();
    }
}

const INK: u32 = 0x10223c;
const MUTED: u32 = 0x526682;
const BLUE: u32 = 0x0966df;

// The artwork scales with the window. It only paints while the guide is visible.
fn ribbon() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let segments = (width / 6.).ceil().clamp(96., 400.) as usize;
            for (layer, from, to) in [(0., 0x04c4b03a, 0x697afe36), (1., 0x149df733, 0x946be838)] {
                let mut wave = PathBuilder::stroke(px(1.1));
                for line in 0..24 {
                    let t = line as f32 / 23.;
                    for n in 0..=segments {
                        let x = n as f32 / segments as f32;
                        let phase = x * 8.4 + layer * 2.8 + t * 1.45;
                        let y =
                            0.5 + 0.27 * phase.sin() + (t - 0.5) * 0.27 * (x * 12. + layer).cos();
                        let p = bounds.origin + point(px(x * width), px(y * height));
                        if n == 0 {
                            wave.move_to(p);
                        } else {
                            wave.line_to(p);
                        }
                    }
                }
                if let Ok(path) = wave.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            90.,
                            linear_color_stop(rgba(from), 0.),
                            linear_color_stop(rgba(to), 1.),
                        ),
                    );
                }
            }
        },
    )
    .size_full()
}

impl Guide {
    pub fn new(powershell: bool, reopened: bool) -> Self {
        Self {
            draft: Draft {
                page: Page::Shell,
                powershell,
                start: 0,
                reopened,
            },
            icon: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../../../packaging/ForgeTerm.png").to_vec(),
            )),
            error: None,
        }
    }

    pub fn render(
        &self,
        focus: &FocusHandle,
        viewport: Size<Pixels>,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let compact = viewport.height < px(570.);
        let first = self.draft.page == Page::Shell;
        let system = if cfg!(windows) { "CMD" } else { "Shell" };
        let title = if first {
            "欢迎使用 ForgeTerm"
        } else {
            "从哪里开始？"
        };
        let subtitle = if first {
            "选择默认终端，稍后可在工作区侧栏更改。"
        } else {
            "选择本次操作。下次启动会直接打开默认终端。"
        };
        let options: &[(&str, &str)] = if first {
            &[(system, "系统命令行"), ("PowerShell", "脚本与自动化")]
        } else {
            &[
                (
                    "本地终端",
                    if self.draft.powershell {
                        "PowerShell"
                    } else {
                        system
                    },
                ),
                ("连接 SSH", "输入远程主机地址"),
                ("打开项目", "选择本地目录"),
                ("打开文件", "编辑文本或代码"),
            ]
        };
        let mut choices = div().w(px(492.)).flex().flex_col().gap_2();
        for (row, pair) in options.chunks(2).enumerate() {
            let mut line = div().flex().gap_3();
            for (col, &(name, caption)) in pair.iter().enumerate() {
                let index = row * 2 + col;
                let chosen = self.draft.selected() == index;
                let mut card = div()
                    .id(("welcome-option", index))
                    .flex_1()
                    .flex()
                    .h(px(if compact { 46. } else { 74. }))
                    .items_center()
                    .justify_between()
                    .px_4()
                    .rounded_xl()
                    .border_1()
                    .cursor_pointer()
                    .bg(rgb(if chosen { 0xe8f3ff } else { 0xffffff }))
                    .border_color(rgb(if chosen { BLUE } else { 0xdbe4f0 }))
                    .hover(|s| s.border_color(rgb(0x549fff)))
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.guide_action(Intent::Select(index), cx)),
                    );
                let text = div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if chosen { BLUE } else { INK }))
                            .child(name),
                    )
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(caption),
                        )
                    });
                card = card.child(text).child(
                    div()
                        .size(px(17.))
                        .rounded_full()
                        .border_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_color(rgb(if chosen { BLUE } else { 0xc0cde0 }))
                        .when(chosen, |d| {
                            d.child(div().size(px(9.)).rounded_full().bg(rgb(BLUE)))
                        }),
                );
                line = line.child(card);
            }
            choices = choices.child(line);
        }
        let mut dots = div().flex().gap_2().justify_center();
        for active in [first, !first] {
            dots = dots.child(
                div()
                    .rounded_full()
                    .h(px(6.))
                    .w(px(if active { 20. } else { 6. }))
                    .bg(rgb(if active { BLUE } else { 0xc6d2e1 })),
            );
        }
        let secondary = if !first {
            "上一步"
        } else if self.draft.reopened {
            "返回工作区"
        } else {
            "仅本次跳过"
        };
        let back = if first { Intent::Cancel } else { Intent::Back };
        let icon = px(if compact { 54. } else { 88. });
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .track_focus(focus)
            .on_key_down(cx.listener(Workspace::guide_key))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(INK))
            .bg(rgb(0xf5f8fc))
            .gap(px(if compact { 6. } else { 16. }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(if compact { 66. } else { 124. }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().absolute().inset_0().child(ribbon()))
                    .child(
                        div()
                            .size(icon)
                            .rounded(px(f32::from(icon) * 0.25))
                            .shadow_lg()
                            .child(img(self.icon.clone()).size_full()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(if compact { 24. } else { 34. }))
                            .child(title),
                    )
                    .child(div().text_color(rgb(MUTED)).child(subtitle)),
            )
            .child(choices)
            .child(dots)
            .child(
                div()
                    .id("welcome-continue")
                    .cursor_pointer()
                    .rounded_full()
                    .text_color(rgb(0xffffff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(208.))
                    .h(px(if compact { 36. } else { 46. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .bg(rgb(BLUE))
                    .hover(|s| s.bg(rgb(0x0057c8)))
                    .child(if first { "下一步" } else { "开始使用" })
                    .on_click(cx.listener(|s, _, _, cx| s.guide_action(Intent::Next, cx))),
            )
            .child(
                div()
                    .id("welcome-back")
                    .cursor_pointer()
                    .text_color(rgb(MUTED))
                    .hover(|s| s.text_color(rgb(BLUE)))
                    .child(secondary)
                    .on_click(cx.listener(move |s, _, _, cx| s.guide_action(back, cx))),
            )
            .when_some(self.error.as_ref(), |d, error| {
                d.child(div().text_color(rgb(0xb12b31)).child(error.clone()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, Finish, Intent, Launch, Page};
    #[test]
    fn bypasses_settings_for_paths_and_automation() {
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
            "file.rs",
        ] {
            let launch =
                Launch::from_args(Some(arg.as_ref()), || panic!("unexpected profile read"));
            assert!(!launch.show && !launch.powershell);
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
}
