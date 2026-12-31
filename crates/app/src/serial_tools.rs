//! Session-scoped serial controls. UI callbacks carry a weak identity, never
//! a COM name or tab index, so a recycled tab cannot receive an old click.
use super::*;
use crate::view::{R_LG, R_MD, R_SM, R_XL};
use forge_terminal::{FlowControl, LineEnding, SerialConfig, SerialControl, SerialState};
use std::rc::Weak;

mod hex;
pub(super) use hex::History;
pub(super) const HEIGHT: f32 = 28.;
/// Workspace top bar height (DESIGN.md: 顶栏 40); popovers stay below it.
const TOP_BAR: f32 = 40.;
const BAUD_POPOVER_W: f32 = 236.;
/// Popover header, separators, custom row, padding and borders around the list.
const BAUD_POPOVER_CHROME: f32 = 84.;
const GUTTER: u16 = 15; // "[HH:MM:SS.mmm] "

/// Canonical serial baud presets (kept in sync with `crates/terminal/src/serial.rs`).
const BAUD_PRESETS: &[(u32, Option<&str>)] = &[
    (9600, None),
    (115200, None),
    (460800, None),
    (921600, Some("MTK")),
    (1000000, None),
    (1500000, Some("RK")),
    (2000000, None),
    (3000000, None),
];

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
    baud_menu: bool,
    actions: std::cell::RefCell<Vec<Tool>>,
    selected: Option<Tool>,
}

impl Tools {
    pub(super) fn new(owner: Weak<()>) -> Self {
        Self {
            owner,
            baud_menu: false,
            actions: Default::default(),
            selected: None,
        }
    }
    fn baud_menu(owner: Weak<()>, current: Option<u32>) -> Self {
        Self {
            owner,
            baud_menu: true,
            actions: Default::default(),
            selected: current.map(Tool::Baud),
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
    Baud(u32),
    BaudMenu,
    CustomBaud,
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
    exited: bool,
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
            exited: sh.term.exited(),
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
        // In the `更多` sheet, `baud_section` populates the leading baud actions
        // before `actions` runs, so only clear here when rendering the footer.
        let mut group = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.5))
            .when(panel, |d| d.flex_wrap())
            .when(!panel, |d| d.flex_none());
        let connected = self.state == SerialState::Connected;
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
                let radius = forge_ui::R_XS;
                let id = (if panel { "uart-menu" } else { "uart-foot" }, index);
                index += 1;
                div()
                    .id(id)
                    .h(px(22.))
                    .min_w(px(24.))
                    .flex_none()
                    .px(px(6.))
                    .gap(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .when(is_port, |d| {
                        d.max_w(px((room - 76.).clamp(52., 240.)))
                            .border_1()
                            .border_color(rgba(p.hairline))
                    })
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
                        d.child(div().flex_none().size(px(6.)).rounded_full().bg(rgb(color)))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title.to_owned()),
                    )
                    .when(is_port && connected && !panel, |d| {
                        d.child(crate::icons::icon(
                            "down",
                            crate::icons::IconSize::Marker,
                            p.secondary,
                        ))
                    })
                    .when(focused, |d| {
                        d.relative().child(forge_ui::focus_ring(
                            div().absolute().inset_0(),
                            radius,
                            p.accent,
                        ))
                    })
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |d| {
                                d.bg(rgb(p.hover))
                                    .text_color(rgb(if active { p.accent } else { p.primary }))
                            })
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
        let (dot, action, suffix) = match self.state {
            SerialState::Connected => (
                p.ok,
                if panel {
                    Tool::Wire(SerialControl::Disconnect)
                } else {
                    Tool::BaudMenu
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
        if !panel {
            group = group.child(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h(px(14.))
                    .mx(px(2.))
                    .bg(rgba(p.hairline)),
            );
        }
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
            let can_record = !self.busy && !self.exited && self.state != SerialState::Disconnected;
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
                    self.recording || can_record,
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
                        .h(px(14.))
                        .mx(px(4.))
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

    fn baud_section(
        &self,
        nav: &Tools,
        p: theme::Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let enabled = !self.exited;
        let current = self.cfg.baud;
        let is_preset = BAUD_PRESETS.iter().any(|&(b, _)| b == current);
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.));
        for (i, &(baud, tag)) in BAUD_PRESETS.iter().enumerate() {
            let active = baud == current;
            let action = Tool::Baud(baud);
            let focused = enabled && {
                nav.actions.borrow_mut().push(action);
                nav.selected == Some(action)
            };
            let owner = self.owner.clone();
            let radius = forge_ui::R_XS;
            let chip = div()
                .id(("uart-baud-chip", i))
                .h(px(22.))
                .px(px(6.))
                .gap(px(4.))
                .flex()
                .items_center()
                .rounded(px(radius))
                .border_1()
                .border_color(rgba(if active {
                    (p.accent << 8) | 0x66
                } else {
                    p.hairline
                }))
                .bg(rgb(if active { p.active } else { p.canvas }))
                .text_size(px(11.5))
                .text_color(rgb(if !enabled {
                    p.muted
                } else if active {
                    p.accent
                } else {
                    p.secondary
                }))
                .when(active, |d| {
                    d.child(crate::icons::icon(
                        "check",
                        crate::icons::IconSize::Marker,
                        p.accent,
                    ))
                })
                .child(div().font_family(fonts::mono()).child(baud.to_string()))
                .when_some(tag, |d, label| {
                    d.child(
                        div()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(format!("· {label}")),
                    )
                })
                .when(focused, |d| {
                    d.relative().child(forge_ui::focus_ring(
                        div().absolute().inset_0(),
                        radius,
                        p.accent,
                    ))
                })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |d| {
                            d.bg(rgb(p.hover))
                                .text_color(rgb(if active { p.accent } else { p.primary }))
                        })
                        .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            if click.click_count() != 1 {
                                return;
                            }
                            w.focus(&s.focus);
                            s.serial_action(&owner, true, action, cx);
                        }))
                });
            row = row.child(chip);
        }
        let custom_action = Tool::CustomBaud;
        let custom_focused = enabled && {
            nav.actions.borrow_mut().push(custom_action);
            nav.selected == Some(custom_action)
        };
        let owner = self.owner.clone();
        let radius = forge_ui::R_XS;
        row = row.child(
            div()
                .id("uart-baud-custom")
                .h(px(22.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(radius))
                .border_1()
                .border_color(rgba(if !is_preset {
                    (p.accent << 8) | 0x66
                } else {
                    p.hairline
                }))
                .bg(rgb(if !is_preset { p.active } else { p.canvas }))
                .text_size(px(11.5))
                .text_color(rgb(if !enabled {
                    p.muted
                } else if !is_preset {
                    p.accent
                } else {
                    p.secondary
                }))
                .when(custom_focused, |d| {
                    d.relative().child(forge_ui::focus_ring(
                        div().absolute().inset_0(),
                        radius,
                        p.accent,
                    ))
                })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |d| {
                            d.bg(rgb(p.hover))
                                .text_color(rgb(if is_preset { p.primary } else { p.accent }))
                        })
                        .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            if click.click_count() != 1 {
                                return;
                            }
                            w.focus(&s.focus);
                            s.serial_action(&owner, true, custom_action, cx);
                        }))
                })
                .child("自定义…"),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.primary))
                                    .child("波特率"),
                            )
                            .child(
                                div()
                                    .font_family(fonts::mono())
                                    .text_color(rgb(if is_preset { p.secondary } else { p.accent }))
                                    .child(format!("{current} bps")),
                            ),
                    )
                    .child(div().text_color(rgb(p.muted)).child("即时切换")),
            )
            .child(row)
    }

    fn baud_popover(
        &self,
        nav: &Tools,
        max_h: f32,
        width: f32,
        p: theme::Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let current = self.cfg.baud;
        let enabled = !self.exited;
        let is_preset = BAUD_PRESETS.iter().any(|&(b, _)| b == current);
        let mut list = div()
            .id("uart-baud-list")
            .max_h(px(max_h))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.));
        for (i, &(baud, tag)) in BAUD_PRESETS.iter().enumerate() {
            let active = baud == current;
            let action = Tool::Baud(baud);
            let focused = enabled && {
                nav.actions.borrow_mut().push(action);
                nav.selected == Some(action)
            };
            let owner = self.owner.clone();
            let radius = forge_ui::R_XS;
            list = list.child(
                div()
                    .id(("uart-baud-item", i))
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(radius))
                    .bg(rgb(if active { p.active } else { p.elevated }))
                    .text_color(rgb(if !enabled {
                        p.muted
                    } else if active {
                        p.accent
                    } else {
                        p.primary
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(fonts::mono())
                                    .text_size(px(12.))
                                    .child(baud.to_string()),
                            )
                            .when_some(tag, |d, label| {
                                d.child(
                                    div()
                                        .px(px(4.))
                                        .py(px(1.))
                                        .rounded(px(forge_ui::R_XS))
                                        .bg(rgb(if active { p.canvas } else { p.surface }))
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .text_color(rgb(if active { p.accent } else { p.secondary }))
                                        .child(label),
                                )
                            }),
                    )
                    .when(active, |d| {
                        d.child(crate::icons::icon(
                            "check",
                            crate::icons::IconSize::Marker,
                            p.accent,
                        ))
                    })
                    .when(focused, |d| {
                        d.relative().child(forge_ui::focus_ring(
                            div().absolute().inset_0(),
                            radius,
                            p.accent,
                        ))
                    })
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |d| {
                                d.bg(rgb(p.hover))
                                    .text_color(rgb(if active { p.accent } else { p.primary }))
                            })
                            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if click.click_count() != 1 {
                                    return;
                                }
                                w.focus(&s.focus);
                                s.serial_action(&owner, true, action, cx);
                            }))
                    }),
            );
        }
        let custom_action = Tool::CustomBaud;
        let custom_focused = enabled && {
            nav.actions.borrow_mut().push(custom_action);
            nav.selected == Some(custom_action)
        };
        let owner = self.owner.clone();
        let radius = forge_ui::R_XS;
        div()
            .w(px(width))
            .occlude()
            .rounded(px(R_LG))
            .shadow_md()
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.hairline))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(12.))
            .child(
                div()
                    .px(px(8.))
                    .py(px(3.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.primary))
                            .child(format!("{} · 波特率", self.cfg.port)),
                    )
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_color(rgb(if is_preset { p.muted } else { p.accent }))
                            .child(if is_preset {
                                self.cfg.protocol()
                            } else {
                                format!("当前 {current}")
                            }),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(p.hairline)))
            .child(list)
            .child(div().h(px(1.)).my(px(2.)).bg(rgba(p.hairline)))
            .child(
                div()
                    .id("uart-baud-pop-custom")
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(radius))
                    .text_size(px(12.))
                    .text_color(rgb(if !enabled { p.muted } else { p.secondary }))
                    .child("自定义波特率…")
                    .child(crate::icons::icon(
                        "chevron",
                        crate::icons::IconSize::Marker,
                        p.muted,
                    ))
                    .when(custom_focused, |d| {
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
                                s.serial_action(&owner, true, custom_action, cx);
                            }))
                    }),
            )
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
        if self
            .config_file
            .manages(appearance::Choice::TerminalTimestamps)
        {
            self.status = crate::config_file::MANAGED.into();
            cx.notify();
            return;
        }
        self.prefs.terminal_timestamps = !self.prefs.terminal_timestamps;
        self.apply_terminal_timestamps(self.prefs.terminal_timestamps);
        self.persist_options_toggle(cx);
        self.status = if self.prefs.terminal_timestamps {
            "已开启终端时间戳 · 已记住"
        } else {
            "已关闭终端时间戳 · 已记住"
        }
        .into();
        cx.notify();
    }

    pub(super) fn serial_grid(&self, index: usize, full: (u16, u16)) -> ((u16, u16), f32, f32) {
        let (timestamps, line_numbers, digits) = match self.tabs.get(index).map(|t| &t.content) {
            Some(Content::Shell(sh)) if !sh.term.alternate_screen() => (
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

    pub(crate) fn serial_baud_active(&self) -> Option<(Weak<()>, SerialConfig)> {
        let sh = self.serial_session()?;
        let cfg = sh.term.serial_config()?;
        Some((Rc::downgrade(&sh.id), cfg))
    }

    pub(crate) fn set_serial_baud(&mut self, owner: &Weak<()>, baud: u32, cx: &mut Context<Self>) {
        let Some(sh) = self.serial_session() else {
            return;
        };
        if !owner.ptr_eq(&Rc::downgrade(&sh.id)) {
            return;
        }
        let port = sh
            .term
            .serial_config()
            .map(|c| c.port)
            .unwrap_or_default();
        match sh.term.serial_control(SerialControl::Baud(baud)) {
            Ok(()) => {
                self.status = if port.is_empty() {
                    format!("已切换波特率：{baud}")
                } else {
                    format!("已切换波特率：{port} · {baud}")
                };
                if matches!(
                    &self.prompt,
                    Some(Prompt {
                        mode: Mode::SerialTools(_),
                        ..
                    })
                ) {
                    self.prompt = None;
                }
            }
            Err(err) => {
                self.status = err;
            }
        }
        cx.notify();
    }

    pub(crate) fn prompt_serial_baud(&mut self, cx: &mut Context<Self>) {
        let Some((owner, cfg)) = self.serial_baud_active() else {
            return;
        };
        // Hook `Mode::SerialBaud` directly so custom baud changes keep Weak<()>.
        self.ask(Mode::SerialBaud {
            owner,
            port: cfg.port,
            current: cfg.baud,
        });
        cx.notify();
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
            Tool::Baud(baud) => {
                self.set_serial_baud(owner, baud, cx);
                return;
            }
            Tool::BaudMenu => {
                let already_open = matches!(
                    &self.prompt,
                    Some(Prompt {
                        mode: Mode::SerialTools(id),
                        ..
                    }) if id.baud_menu && owner.ptr_eq(&id.owner)
                );
                if already_open {
                    self.prompt = None;
                } else {
                    let current = sh.term.serial_config().map(|c| c.baud);
                    self.ask(Mode::SerialTools(Box::new(Tools::baud_menu(
                        owner.clone(),
                        current,
                    ))));
                }
            }
            Tool::CustomBaud => {
                self.prompt_serial_baud(cx);
                return;
            }
            Tool::Time(_) => self.toggle_timestamps(cx),
            Tool::Record => {
                let timestamps = self.logging.prefs.timestamps;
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
            .gap(px(4.))
            .overflow_hidden()
            .text_size(px(11.5))
            .bg(rgb(p.surface))
            .border_t_1()
            .border_color(rgba(p.hairline))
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
        nav.actions.borrow_mut().clear();
        if nav.baud_menu {
            // Keep the popover inside the window: never wider than the room,
            // never past the right edge and never above the top bar.
            let pop_w = BAUD_POPOVER_W.min(room - 12.).max(160.);
            let left = (self.rail_width() + 6.).clamp(6., (room - pop_w - 6.).max(6.));
            let max_h = (height - (HEIGHT + 6.) - TOP_BAR - 8. - BAUD_POPOVER_CHROME).max(26.);
            return div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("uart-baud-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|s, _, _, cx| {
                            if matches!(
                                &s.prompt,
                                Some(Prompt {
                                    mode: Mode::SerialTools(id),
                                    ..
                                }) if id.baud_menu
                            ) {
                                s.prompt = None;
                                cx.notify();
                            }
                        })),
                )
                .when_some(controls, |d, c| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(HEIGHT + 6.))
                            .left(px(left))
                            .child(c.baud_popover(nav, max_h, pop_w, p, cx)),
                    )
                });
        }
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
                    .child(
                        div()
                            .bg(rgb(p.surface))
                            .rounded(px(R_MD))
                            .p_2()
                            .child(c.baud_section(nav, p, cx)),
                    )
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
    use super::{BAUD_PRESETS, HEIGHT, Tool, Tools, Weak, split_width};

    #[test]
    fn serial_bar_is_compact_and_includes_mtk_and_rk_bauds() {
        assert_eq!(HEIGHT, 28.);
        assert!(BAUD_PRESETS.contains(&(921600, Some("MTK"))));
        assert!(BAUD_PRESETS.contains(&(1500000, Some("RK"))));
        for pair in BAUD_PRESETS.windows(2) {
            assert!(pair[0].0 < pair[1].0);
        }
    }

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
