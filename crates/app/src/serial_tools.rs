//! Session-scoped serial controls. UI callbacks carry a weak identity, never
//! a COM name or tab index, so a recycled tab cannot receive an old click.
use super::*;
use crate::view::{R_LG, R_MD, R_SM, R_XL};
use forge_terminal::{FlowControl, LineEnding, SerialConfig, SerialControl, SerialState};
use std::rc::Weak;

mod hex;
pub(super) use hex::History;
pub(super) const HEIGHT: f32 = 36.;
const GUTTER: u16 = 15; // "[HH:MM:SS.mmm] "

fn split_width(cols: u16, enabled: bool) -> (u16, u16) {
    if enabled && cols >= GUTTER + 2 {
        (cols - GUTTER, GUTTER)
    } else {
        (cols, 0)
    }
}

#[derive(Clone)]
pub(super) struct Tools {
    owner: Weak<()>,
    actions: std::cell::RefCell<Vec<Tool>>,
    selected: Option<Tool>,
}

impl Tools {
    pub(super) fn new(owner: Weak<()>) -> Self {
        Self {
            owner,
            actions: Default::default(),
            selected: None,
        }
    }
    fn step(&mut self, back: bool) {
        let actions = self.actions.borrow();
        let len = actions.len();
        if len == 0 {
            self.selected = None;
            return;
        }
        let current = actions.iter().position(|&a| Some(a) == self.selected);
        let i = match current {
            None if back => len - 1,
            None => 0,
            Some(i) if back => (i + len - 1) % len,
            Some(i) => (i + 1) % len,
        };
        self.selected = Some(actions[i]);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Wire(SerialControl),
    Hex,
    Time(bool),
    Record,
    Stop,
    Clear,
    Commands,
    Log,
    More,
    Close,
}

struct Controls {
    owner: Weak<()>,
    cfg: SerialConfig,
    state: SerialState,
    timestamps: bool,
    recording: bool,
    busy: bool,
}

impl Controls {
    fn from_session(sh: &Session) -> Option<Self> {
        let log = sh.term.serial_log()?;
        Some(Self {
            owner: Rc::downgrade(&sh.id),
            cfg: sh.term.serial_config()?,
            state: sh.term.serial_state()?,
            timestamps: sh.term.serial_timestamps(),
            recording: log.recording(),
            busy: sh.log_pending || log.writing(),
        })
    }

    fn actions(
        &self,
        navigation: Option<&Tools>,
        room: f32,
        p: theme::Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let panel = navigation.is_some();
        if let Some(nav) = navigation {
            nav.actions.borrow_mut().clear();
        }
        let mut group = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .when(panel, |d| d.flex_wrap())
            .when(!panel, |d| d.flex_none());
        let mut index = 0usize;
        let mut button =
            |title: &str, action: Tool, active: bool, enabled: bool, dot: Option<u32>| {
                let focused = enabled
                    && navigation.is_some_and(|nav| {
                        nav.actions.borrow_mut().push(action);
                        nav.selected == Some(action)
                    });
                let owner = self.owner.clone();
                let is_port = index == 0;
                let radius = if is_port { R_LG } else { R_SM };
                let id = (if panel { "uart-menu" } else { "uart-foot" }, index);
                index += 1;
                div()
                    .id(id)
                    .h(px(32.))
                    .min_w(px(32.))
                    .flex_none()
                    .px(px(8.))
                    .gap(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_port, |d| d.max_w(px((room - 76.).clamp(52., 240.))))
                    .rounded(px(radius))
                    .bg(rgb(if active {
                        p.active
                    } else if is_port {
                        p.canvas
                    } else {
                        p.surface
                    }))
                    .when(panel && !active, |d| d.bg(rgb(p.canvas)))
                    .text_color(rgb(if !enabled {
                        p.muted
                    } else if active {
                        p.accent
                    } else if is_port {
                        p.primary
                    } else {
                        p.secondary
                    }))
                    .when_some(dot, |d, color| {
                        d.child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(color)))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title.to_owned()),
                    )
                    .when(focused, |d| {
                        d.relative().child(forge_ui::focus_ring(
                            div().absolute().inset_0(),
                            radius,
                            p.accent,
                        ))
                    })
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if click.click_count() != 1 {
                                    return;
                                }
                                w.focus(&s.focus);
                                s.serial_action(&owner, panel, action, cx);
                            }))
                    })
            };
        let cfg = &self.cfg;
        let connected = self.state == SerialState::Connected;
        let (dot, action, suffix) = match self.state {
            SerialState::Connected => (
                p.ok,
                if panel {
                    Tool::Wire(SerialControl::Disconnect)
                } else {
                    Tool::More
                },
                if panel { " · 断开" } else { "" },
            ),
            SerialState::Waiting => (
                p.warn,
                Tool::Wire(SerialControl::Reconnect),
                if panel {
                    " · 立即重连"
                } else {
                    " · 等待"
                },
            ),
            SerialState::Disconnected => (p.muted, Tool::Wire(SerialControl::Reconnect), " · 重连"),
        };
        let port = format!("{} · {} · {}{suffix}", cfg.port, cfg.baud, cfg.protocol());
        group = group.child(button(&port, action, false, true, Some(dot)));
        if panel && self.state == SerialState::Waiting {
            group = group.child(button(
                "停止重试",
                Tool::Wire(SerialControl::StopRetry),
                false,
                true,
                None,
            ));
        }
        if panel || room >= 334. {
            group = group.child(button("HEX", Tool::Hex, false, true, None));
        }
        if panel || room >= 486. {
            let rec = if self.recording {
                "停止录制"
            } else if self.busy {
                "处理中"
            } else {
                "录制"
            };
            group = group
                .child(button(
                    "时间戳",
                    Tool::Time(!self.timestamps),
                    self.timestamps,
                    true,
                    None,
                ))
                .child(button(
                    rec,
                    if self.recording {
                        Tool::Stop
                    } else {
                        Tool::Record
                    },
                    false,
                    self.recording || !self.busy,
                    Some(if self.recording { p.error } else { p.muted }),
                ));
        }
        if panel || room >= 624. {
            group = group
                .child(button(
                    "回显",
                    Tool::Wire(SerialControl::LocalEcho(!cfg.local_echo)),
                    cfg.local_echo,
                    true,
                    None,
                ))
                .child(button("清屏", Tool::Clear, false, true, None));
        }
        if panel || room >= 780. {
            group = group
                .child(button("快捷命令", Tool::Commands, false, true, None))
                .child(button("日志", Tool::Log, false, true, None));
        }
        // Keep DTR/RTS hardware reset lines out of the compact footer so they
        // cannot sit 4px beside view actions like Echo/Clear.
        if panel {
            let hardware = cfg.flow_control == FlowControl::RtsCts;
            group = group
                .child(
                    div()
                        .flex_none()
                        .w(px(1.))
                        .h(px(18.))
                        .mx(px(8.))
                        .bg(rgba(p.hairline)),
                )
                .child(button(
                    if cfg.dtr { "DTR 1" } else { "DTR 0" },
                    Tool::Wire(SerialControl::Dtr(!cfg.dtr)),
                    cfg.dtr,
                    connected,
                    None,
                ))
                .child(button(
                    if hardware {
                        "RTS 自动"
                    } else if cfg.rts {
                        "RTS 1"
                    } else {
                        "RTS 0"
                    },
                    Tool::Wire(SerialControl::Rts(!cfg.rts)),
                    cfg.rts,
                    connected && !hardware,
                    None,
                ));
        }
        if panel {
            group.child(button("关闭", Tool::Close, false, true, None))
        } else {
            group.child(button(
                "更多",
                Tool::More,
                false,
                true,
                (room < 486. && self.recording).then_some(p.error),
            ))
        }
    }
}

impl Workspace {
    pub(super) fn serial_session(&self) -> Option<&Session> {
        match &self.tabs.get(self.active)?.content {
            Content::Shell(sh) if sh.term.serial_state().is_some() => Some(sh),
            _ => None,
        }
    }

    pub(crate) fn toggle_timestamps(&mut self, cx: &mut Context<Self>) {
        if let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get(self.active)
        {
            let enabled = !sh.term.serial_timestamps();
            sh.term.set_serial_timestamps(enabled);
            self.interaction.selection = None;
            self.interaction.terminal_drag = false;
            self.status = if enabled {
                "行首显示本地接收时间"
            } else {
                "已隐藏时间戳"
            }
            .into();
        } else {
            self.status = "请先选择终端会话".into();
        }
        cx.notify();
    }

    pub(super) fn serial_grid(&self, index: usize, full: (u16, u16)) -> ((u16, u16), f32, f32) {
        let (timestamps, line_numbers, digits) = match self.tabs.get(index).map(|t| &t.content) {
            Some(Content::Shell(sh)) => (
                sh.term.serial_timestamps(),
                self.prefs.terminal_numbers,
                sh.term.line_number_digits(),
            ),
            _ => (false, false, 0),
        };
        let (mut cols, timestamps) = split_width(full.0, timestamps);
        let mut number_cols = 0u16;
        if line_numbers {
            let gutter = digits as u16 + 1;
            if cols >= gutter + 2 {
                cols -= gutter;
                number_cols = gutter;
            }
        }
        let cell = self.face(index).cell();
        let prefix = cell * f32::from(number_cols);
        let pixels = cell * f32::from(number_cols + timestamps);
        ((cols, full.1), pixels, prefix)
    }

    pub(crate) fn open_serial_tools(&mut self) {
        if let Some(sh) = self.serial_session() {
            self.ask(Mode::SerialTools(Box::new(Tools::new(Rc::downgrade(
                &sh.id,
            )))));
        }
    }

    pub(crate) fn serial_tools_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Prompt {
            mode: Mode::SerialTools(nav),
            ..
        }) = &mut self.prompt
        else {
            return false;
        };
        let m = event.keystroke.modifiers;
        let k = event.keystroke.key.as_str();
        if !m.control && !m.alt && !m.platform {
            match k {
                "escape" => self.prompt_key("escape", cx),
                "tab" | "left" | "right" | "up" | "down" => {
                    nav.step(m.shift || matches!(k, "left" | "up"))
                }
                "enter" | "space" if !event.is_held => {
                    if let Some(action) = nav.selected.filter(|a| nav.actions.borrow().contains(a))
                    {
                        let owner = nav.owner.clone();
                        self.serial_action(&owner, true, action, cx);
                    }
                }
                _ => {}
            }
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn serial_action(&mut self, owner: &Weak<()>, panel: bool, op: Tool, cx: &mut Context<Self>) {
        let valid = match &self.prompt {
            Some(Prompt {
                mode: Mode::SerialTools(id),
                ..
            }) => panel && owner.ptr_eq(&id.owner),
            None => !panel,
            _ => false,
        };
        let Some(sh) = self.serial_session() else {
            return;
        };
        if !valid || self.picker.is_some() || !owner.ptr_eq(&Rc::downgrade(&sh.id)) {
            return;
        }

        match op {
            Tool::Wire(control) => {
                // A waiting USB device may have returned between painting
                // the button and clicking it. Do not bounce a healthy link.
                if control == SerialControl::Reconnect
                    && sh.term.serial_state() == Some(SerialState::Connected)
                {
                    return;
                }
                self.status = sh.term.serial_control(control).err().unwrap_or_default();
            }
            Tool::Time(enabled) => {
                sh.term.set_serial_timestamps(enabled);
                self.interaction.selection = None;
                self.interaction.terminal_drag = false;
                self.status = if enabled {
                    "行首显示本地接收时间".into()
                } else {
                    String::new()
                };
            }
            Tool::Record => {
                let timestamps = self.logging.prefs.timestamps || sh.term.serial_timestamps();
                self.start_log(self.active, timestamps, String::new(), cx);
            }
            Tool::Stop => {
                if let Some(log) = sh.term.serial_log() {
                    log.stop();
                }
            }
            Tool::More => self.ask(Mode::SerialTools(Box::new(Tools::new(owner.clone())))),
            Tool::Close => self.prompt = None,
            Tool::Log => self.open_serial_log(),
            Tool::Hex => self.open_hex(),
            Tool::Commands => {
                self.prompt = None;
                self.show_commands(cx);
            }
            Tool::Clear => {
                self.prompt = None;
                self.hub_action(hub::Op::Clear, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn serial_footer(&self, room: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let controls = self.serial_session().and_then(Controls::from_session);
        div()
            .w_full()
            .h(px(HEIGHT))
            .px(px(6.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .overflow_hidden()
            .text_size(px(12.))
            .bg(rgb(p.surface))
            .when_some(controls, |d, c| d.child(c.actions(None, room, p, cx)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(rgb(p.secondary))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.status.clone()),
            )
    }

    pub(super) fn serial_tool_panel(
        &self,
        nav: &Tools,
        room: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let controls = self
            .serial_session()
            .and_then(Controls::from_session)
            .filter(|c| nav.owner.ptr_eq(&c.owner));
        let panel = div().rounded(px(R_XL)).bg(rgb(p.elevated)).p_3().child(
            div()
                .id("uart-scroll")
                .max_h(px((height - 60.).max(64.)))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_3()
                .text_size(px(13.))
                .child(
                    div()
                        .text_color(rgb(p.primary))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("串口控制   ·   Tab 切换   Enter 执行   Esc 返回"),
                )
                .when_some(controls, |d, c| {
                    let ending = match c.cfg.line_ending {
                        LineEnding::Cr => "CR",
                        LineEnding::Lf => "LF",
                        LineEnding::CrLf => "CRLF",
                    };
                    let state = match c.state {
                        SerialState::Connected => "已连接",
                        SerialState::Waiting => "等待重连",
                        SerialState::Disconnected => "已断开",
                    };
                    d.child(div().text_color(rgb(p.secondary)).child(format!(
                        "{state}    ·    回车 {ending}    ·    HEX 原样发送"
                    )))
                    .child(c.actions(Some(nav), room, p, cx))
                    .child(
                        div()
                            .bg(rgb(p.surface))
                            .rounded(px(R_MD))
                            .p_2()
                            .text_color(rgb(p.secondary))
                            .child("切换控制线可能复位开发板"),
                    )
                })
                .when(!self.status.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(self.status.clone()),
                    )
                }),
        );
        self.overlay(room, 12., panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Tool, Tools, Weak, split_width};

    #[test]
    fn serial_navigation_keeps_the_action_when_device_state_changes() {
        let mut nav = Tools::new(Weak::new());
        nav.step(false);
        assert!(nav.selected.is_none());
        nav.actions
            .replace(vec![Tool::Hex, Tool::Record, Tool::Close]);
        nav.step(true);
        assert!(nav.selected == Some(Tool::Close));
        nav.step(false);
        nav.step(false);
        assert!(nav.selected == Some(Tool::Record));
        nav.actions
            .replace(vec![Tool::Hex, Tool::Stop, Tool::Close]);
        assert!(!nav.actions.borrow().contains(&nav.selected.unwrap()));
        nav.step(true);
        assert!(nav.selected == Some(Tool::Close));
    }

    #[test]
    fn timestamp_gutter_preserves_a_real_grid_and_never_wraps_u16() {
        assert_eq!(split_width(82, false), (82, 0));
        assert_eq!(split_width(82, true), (67, 15));
        assert_eq!(split_width(17, true), (2, 15));
        assert_eq!(split_width(16, true), (16, 0));
        assert_eq!(split_width(2, true), (2, 0));
        assert_eq!(
            forge_terminal::serial_timestamp(3_723_004),
            "[01:02:03.004]"
        );
    }
}
