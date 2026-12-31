//! GPUI view of the four-protocol sheet. Network and device operations live
//! in actions.rs. Only the focused field attaches to the platform IME.
use super::*;
use crate::{
    icons::icon,
    theme::Palette,
    view::{R_SM, R_XL},
};
use form::Busy;
use navigation::List;

mod connection;
mod serial;

const PICKER_ROW: f32 = 26.;

struct Sheet<'a> {
    ws: &'a Workspace,
    f: &'a Form,
    current: &'a str,
    p: Palette,
    small: bool,
    row: Option<(List, usize)>,
}

fn strip() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .min_w_0()
}
fn stack() -> Div {
    div().flex().flex_col().flex_none().min_w_0().gap(px(6.))
}
fn caption(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_size(px(11.5))
        .text_color(rgb(p.secondary))
        .child(text.into())
}
impl Sheet<'_> {
    // Keep the focused control inside the sheet. Only measure on a key step,
    // and leave normal wheel scrolling alone once the target is revealed.
    fn reveal(&self) -> impl IntoElement + use<> {
        let scroll = self.f.nav.scroll.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let viewport = scroll.bounds();
                let delta = if bounds.top() < viewport.top() {
                    viewport.top() - bounds.top()
                } else if bounds.bottom() > viewport.bottom() {
                    viewport.bottom() - bounds.bottom()
                } else {
                    return;
                };
                let mut offset = scroll.offset();
                offset.y += delta;
                scroll.set_offset(offset);
                window.refresh();
            },
        )
        .absolute()
        .inset_0()
    }

    fn action(
        &self,
        base: Div,
        id: impl Into<ElementId>,
        intent: Intent,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        self.action_with_radius(base, id, intent, Some(R_SM), cx)
    }

    fn is_selected_option(&self, intent: &Intent) -> bool {
        match intent {
            Intent::Page(k) => self.f.kind == *k,
            Intent::Shell(id) => self.f.shell == *id,
            Intent::Terminal(name) => self.f.terminal() == *name,
            Intent::Timeout(s) => match self.f.kind {
                Kind::Ssh => self.f.ssh.timeout == *s,
                Kind::Telnet => self.f.telnet_timeout == *s,
                _ => false,
            },
            Intent::Keepalive(s) => self.f.ssh.keepalive == *s,
            Intent::Baud(n) => {
                self.f
                    .display(Field::Baud, self.current)
                    .trim()
                    .parse::<u32>()
                    .ok()
                    == Some(*n)
            }
            Intent::Data(bits) => self.f.config.data_bits == *bits,
            Intent::Parity(v) => self.f.config.parity == *v,
            Intent::Stop(v) => self.f.config.stop_bits == *v,
            Intent::Flow(v) => self.f.config.flow_control == *v,
            Intent::Ending(v) => self.f.config.line_ending == *v,
            _ => false,
        }
    }

    fn action_with_radius(
        &self,
        base: Div,
        id: impl Into<ElementId>,
        intent: Intent,
        radius: Option<f32>,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        let ticket = Rc::downgrade(&self.f.id);
        let kind = self.f.kind;
        let p = self.p;
        let disabled = self.f.busy != Busy::Idle
            && !(matches!(intent, Intent::Cancel) && self.f.busy == Busy::Opening);
        let button = base
            .id(id)
            .min_h(px(26.))
            .min_w(px(26.))
            .flex()
            .items_center();
        if disabled {
            return button.opacity(0.52);
        }
        let nav = &self.f.nav;
        let focused = if let Some((id, row)) = self.row {
            let selected = nav.focus == Some(Intent::List(id)) && row == nav.row;
            if selected {
                nav.rendered.replace(Some(intent.clone()));
            }
            selected
        } else {
            nav.register(&intent, self.is_selected_option(&intent));
            nav.focus.as_ref() == Some(&intent)
        };
        button
            .when(focused, |d| {
                let ring = match radius {
                    Some(r) => forge_ui::focus_ring(div().absolute().inset_0(), r, p.accent),
                    None => div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border_2()
                        .border_color(rgb(p.accent)),
                };
                d.relative().child(ring).when(
                    self.row.is_none()
                        && nav.reveal.get()
                        && !matches!(
                            intent,
                            Intent::Cancel | Intent::Page(_) | Intent::Save | Intent::Connect
                        ),
                    |d| d.child(self.reveal()),
                )
            })
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .on_click(
                cx.listener(move |s: &mut Workspace, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    if e.click_count() > 1 && matches!(intent, Intent::Save | Intent::Connect) {
                        return;
                    }
                    let Some(Prompt {
                        mode: Mode::Connect(form),
                        ..
                    }) = &s.prompt
                    else {
                        return;
                    };
                    if form.kind == kind && s.same_form(&ticket) {
                        w.focus(&s.focus);
                        if let Some(Prompt {
                            mode: Mode::Connect(f),
                            ..
                        }) = &mut s.prompt
                        {
                            f.nav.focus = None;
                        }
                        s.session_action(intent.clone(), cx);
                    }
                }),
            )
    }
    fn choice(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        active: bool,
        intent: Intent,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        let p = self.p;
        let d = div()
            .justify_center()
            .h(px(26.))
            .rounded(px(forge_ui::R_XS))
            .px(px(if self.small { 6. } else { 8. }))
            .text_size(px(11.5))
            .border_1()
            .border_color(rgba(if active {
                (p.accent << 8) | 0x66
            } else {
                p.hairline
            }))
            .bg(rgba(if active {
                p.soft
            } else {
                (p.surface << 8) | 0xff
            }))
            .text_color(rgb(if active { p.primary } else { p.secondary }))
            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(div().truncate().min_w_0().child(title.into()));
        self.action_with_radius(d, id, intent, Some(forge_ui::R_XS), cx)
    }
    fn toggle(
        &self,
        id: &'static str,
        title: &'static str,
        on: bool,
        intent: Intent,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        let p = self.p;
        self.action_with_radius(
            div()
                .gap(px(6.))
                .rounded(px(R_SM))
                .h(px(26.))
                .px(px(4.))
                .text_size(px(12.))
                .child(
                    div()
                        .w(px(26.))
                        .h(px(15.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .px(px(2.))
                        .when(on, |d| d.justify_end())
                        .bg(rgb(if on { p.accent } else { p.active }))
                        .child(div().size(px(11.)).rounded_full().bg(rgb(if on {
                            p.canvas
                        } else {
                            p.secondary
                        }))),
                )
                .child(title),
            id,
            intent,
            Some(R_SM),
            cx,
        )
    }
    fn field(
        &self,
        key: Field,
        label: &'static str,
        hint: &'static str,
        cx: &Context<Workspace>,
    ) -> Div {
        let p = self.p;
        let nav = &self.f.nav;
        nav.register(&Intent::Focus(key), false);
        let active = self.f.active == key && nav.focus.is_none();
        let invalid = self.f.error.is_some() && nav.error_field == Some((self.f.kind, key));
        let text = self.f.display(key, self.current);
        let mut d = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .rounded(px(R_SM))
            .bg(rgb(if active { p.canvas } else { p.surface }))
            .when(!active, |d| {
                d.border_1().border_color(rgba(if invalid {
                    (p.error << 8) | 0xff
                } else {
                    p.hairline
                }))
            })
            .cursor_text()
            .overflow_hidden();
        if active {
            d = d
                .relative()
                .child(forge_ui::focus_ring(
                    div().absolute().inset_0(),
                    R_SM,
                    if invalid { p.error } else { p.accent },
                ))
                .child(self.ws.hub_field(hint, cx))
                .when(nav.reveal.get(), |d| d.child(self.reveal()));
        } else {
            let value = if text.is_empty() { hint } else { text };
            d = d
                .child(
                    div()
                        .truncate()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(if text.is_empty() {
                            p.secondary
                        } else {
                            p.primary
                        }))
                        .child(value.to_string()),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s: &mut Workspace, _, w, cx| {
                        cx.stop_propagation();
                        w.focus(&s.focus);
                        s.session_action(Intent::Focus(key), cx)
                    }),
                );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .min_w_0()
            .flex_1()
            .child(caption(label, p).when(invalid || active, |d| {
                d.text_color(rgb(if invalid { p.error } else { p.accent }))
            }))
            .child(d)
    }
    fn options(
        &self,
        title: &'static str,
        prefix: &'static str,
        items: &[(&'static str, bool, Intent)],
        cx: &Context<Workspace>,
    ) -> Div {
        let p = self.p;
        let mut choices = strip()
            .gap(px(2.))
            .p(px(1.))
            .flex_1()
            .rounded(px(R_SM))
            .border_1()
            .border_color(rgba(p.hairline))
            .bg(rgb(p.surface));
        for (i, (label, selected, intent)) in items.iter().enumerate() {
            let option = div()
                .flex_1()
                .justify_center()
                .rounded(px(forge_ui::R_XS))
                .h(px(26.))
                .text_size(px(11.5))
                .text_color(rgb(if *selected { p.primary } else { p.secondary }))
                .when(*selected, |d| {
                    d.bg(rgb(p.active)).font_weight(FontWeight::SEMIBOLD)
                })
                .child(div().min_w_0().truncate().child(*label));
            choices = choices.child(self.action_with_radius(
                option,
                (prefix, i),
                intent.clone(),
                Some(forge_ui::R_XS),
                cx,
            ));
        }
        strip()
            .flex_1()
            .child(caption(title, p).w(px(40.)).flex_none())
            .child(choices)
    }

    fn pair(&self, a: Div, b: Div) -> Div {
        if self.small {
            stack()
                .gap(px(5.))
                .child(a.flex_none())
                .child(b.flex_none())
        } else {
            strip().gap(px(10.)).child(a).child(b)
        }
    }

    // Only build visible entries and pin the current dialog. Re-enumeration
    // can move a row, so actions capture a destination rather than an index.
    fn picker_rows(
        &self,
        id: &'static str,
        list_id: List,
        count: usize,
        cx: &Context<Workspace>,
        row: impl Fn(&Sheet<'_>, usize, &Context<Workspace>) -> Option<Stateful<Div>> + 'static,
    ) -> Div {
        let p = self.p;
        let small = self.small;
        let ticket = Rc::downgrade(&self.f.id);
        let kind = self.f.kind;
        let nav = &self.f.nav;
        nav.order.borrow_mut().push(Intent::List(list_id));
        nav.lengths[list_id as usize].set(count);
        let list = uniform_list(
            (id, count),
            count,
            cx.processor(move |ws, range: std::ops::Range<usize>, _, cx| {
                let Some(Prompt {
                    mode: Mode::Connect(f),
                    value,
                }) = &ws.prompt
                else {
                    return Vec::new();
                };
                if f.kind != kind || !ws.same_form(&ticket) {
                    return Vec::new();
                }
                range
                    .filter_map(|i| {
                        let ui = Sheet {
                            ws,
                            f,
                            current: value,
                            p,
                            small,
                            row: Some((list_id, i)),
                        };
                        row(&ui, i, cx)
                    })
                    .collect()
            }),
        );
        div()
            .flex_none()
            .min_w_0()
            .h(px(PICKER_ROW * count.min(3) as f32))
            .rounded(px(R_SM))
            .border_1()
            .border_color(rgba(p.hairline))
            .bg(rgb(p.surface))
            .overflow_hidden()
            .child(
                list.track_scroll(nav.lists[list_id as usize].clone())
                    .size_full(),
            )
            .when(
                nav.focus == Some(Intent::List(list_id)) && nav.reveal.get(),
                |d| d.relative().child(self.reveal()),
            )
    }

    fn telnet(&self, cx: &Context<Workspace>) -> Div {
        stack()
            .child(
                strip()
                    .child(self.field(Field::Host, "主机 / IP", "192.168.1.10", cx))
                    .child(
                        self.field(Field::TelnetPort, "端口", "23", cx)
                            .max_w(px(104.)),
                    ),
            )
            .child(self.timeout_selector(self.f.telnet_timeout, cx))
            .child(self.term_selector(cx))
            .child(caption("明文传输，勿发送密码等敏感信息", self.p).text_color(rgb(self.p.warn)))
    }
    fn heading(&self, cx: &Context<Workspace>) -> Div {
        let f = self.f;
        let p = self.p;
        let editing = f.editing.is_some();
        if f.save_on_enter() {
            return strip()
                .gap_2()
                .child(icon("star", crate::icons::IconSize::Control, p.accent))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if editing {
                            "编辑 SSH 收藏"
                        } else {
                            "收藏 SSH"
                        }),
                )
                .child(div().flex_1())
                .when(!self.small, |d| d.child(caption("Enter  仅保存", p)));
        }
        let title = if editing {
            "编辑会话"
        } else {
            "新建会话"
        };
        let mut tabs = strip()
            .h(px(30.))
            .p(px(1.))
            .rounded(px(R_SM))
            .border_1()
            .border_color(rgba(p.hairline))
            .bg(rgb(p.surface))
            .gap(px(2.));
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            let on = f.kind == k;
            let pill = strip()
                .flex_1()
                .justify_center()
                .h(px(26.))
                .text_size(px(12.))
                .rounded(px(forge_ui::R_XS))
                .when(on, |d| {
                    d.bg(rgb(p.active)).font_weight(FontWeight::SEMIBOLD)
                })
                .text_color(rgb(if on { p.primary } else { p.secondary }))
                .child(k.label());
            tabs = if editing {
                tabs.child(pill.when(!on, |d| d.opacity(0.48)))
            } else {
                tabs.child(self.action_with_radius(
                    pill,
                    ("protocol", i),
                    Intent::Page(k),
                    Some(forge_ui::R_XS),
                    cx,
                ))
            };
        }
        stack()
            .child(
                strip()
                    .gap(px(6.))
                    .child(icon(
                        match f.kind {
                            Kind::Ssh => "server",
                            Kind::Shell => "terminal",
                            Kind::Serial => "plug",
                            Kind::Telnet => "globe",
                        },
                        crate::icons::IconSize::Control,
                        p.secondary,
                    ))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().flex_1())
                    .when(!self.small && !editing, |d| {
                        d.child(caption("Ctrl+Tab 切换", p))
                    }),
            )
            .child(tabs)
    }
    fn contents(&self, cx: &Context<Workspace>) -> Div {
        let f = self.f;
        let mut body = match f.kind {
            Kind::Ssh => self.ssh(cx),
            Kind::Shell => self.shell(cx),
            Kind::Serial => self.serial(cx),
            Kind::Telnet => self.telnet(cx),
        };
        body = body.child(self.data_mode());
        let mut switches = strip().flex_wrap();
        if f.kind == Kind::Serial {
            switches = switches.child(self.toggle(
                "session-reconnect",
                "断线自动重连",
                f.config.auto_reconnect,
                Intent::Reconnect,
                cx,
            ));
        }
        if f.can_switch_protocol() {
            switches = switches.child(self.toggle(
                "session-favorite",
                "保存为常用会话",
                f.save(),
                Intent::SaveToggle,
                cx,
            ));
        }
        if f.kind == Kind::Serial || f.can_switch_protocol() {
            body = body.child(switches)
        }
        if f.save() {
            body = body
                .child(
                    strip()
                        .child(self.field(Field::Name, "会话名称", "如 RK3566-Y51", cx))
                        .child(self.field(Field::Group, "分组 · 可选", "如 实验室/开发板", cx)),
                )
                .when(
                    f.kind == Kind::Ssh
                        && f.active == Field::Group
                        && !self.ws.saved.groups().is_empty(),
                    |d| d.child(self.group_picker(cx)),
                )
                .child(strip().child(self.field(
                    Field::Description,
                    "描述 · 可选",
                    "勿填密码或密钥",
                    cx,
                )));
        }
        if f.kind == Kind::Serial {
            body = body.child(self.advanced(cx));
        }
        body
    }
    fn footer(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let f = self.f;
        let secondary_button = |id, label: &'static str, intent| {
            self.action_with_radius(
                div()
                    .justify_center()
                    .px(px(10.))
                    .h(px(28.))
                    .rounded(px(R_SM))
                    .border_1()
                    .border_color(rgba(p.hairline))
                    .bg(rgb(p.surface))
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(label),
                id,
                intent,
                Some(R_SM),
                cx,
            )
        };
        let mut buttons = strip().justify_end().gap(px(6.)).child(secondary_button(
            "cancel-session",
            if self.small { "取消" } else { "取消   Esc" },
            Intent::Cancel,
        ));
        let save_first = f.save_on_enter();
        if save_first {
            buttons = buttons.child(secondary_button(
                "connect-session",
                "保存并连接",
                Intent::Connect,
            ));
        } else if f.save() {
            buttons = buttons.child(secondary_button("save-session", "保存", Intent::Save))
        }
        let label = match f.busy {
            Busy::Saving => "保存中…",
            Busy::Opening => "连接中…",
            Busy::Idle if save_first && self.small => "保存",
            Busy::Idle if save_first => "保存   Enter",
            Busy::Idle if self.small => "连接",
            Busy::Idle => "连接   Enter",
        };
        buttons = buttons.child(
            self.action_with_radius(
                div()
                    .justify_center()
                    .px(px(12.))
                    .rounded(px(R_SM))
                    .h(px(28.))
                    .bg(rgb(p.primary))
                    .text_color(rgb(p.canvas))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
                if save_first {
                    "save-session"
                } else {
                    "connect-session"
                },
                if save_first {
                    Intent::Save
                } else {
                    Intent::Connect
                },
                Some(R_SM),
                cx,
            )
            // Keep the filled primary CTA filled on hover (was overwritten by
            // the ghost-button hover colour).
            .when(f.busy == Busy::Idle, |d| {
                d.hover(move |d| d.bg(rgb(p.primary)).text_color(rgb(p.canvas)).opacity(0.86))
            }),
        );
        stack()
            .gap(px(5.))
            .when_some(f.error.clone(), |d, error| {
                d.child(
                    div()
                        .id("connection-error")
                        .max_h(px(32.))
                        .overflow_y_scroll()
                        .child(
                            caption(error, p)
                                .line_height(px(16.))
                                .text_color(rgb(p.error)),
                        ),
                )
            })
            .child(buttons)
    }
}

impl Workspace {
    pub(crate) fn session_overlay(
        &self,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let Prompt {
            mode: Mode::Connect(f),
            value,
        } = self.prompt.as_ref()?
        else {
            return None;
        };
        let w = f32::from(viewport.width);
        let h = f32::from(viewport.height);
        let p = self.theme.palette();
        let small = w < 540.;
        let ui = Sheet {
            ws: self,
            f,
            current: value,
            p,
            small,
            row: None,
        };
        f.nav.begin_frame();
        let heading = ui.heading(cx);
        let pad = if small || h < 480. { 10. } else { 14. };
        let avail = (h - 24.).max(120.);
        let content = div()
            .id(("session-scroll", f.kind as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&f.nav.scroll)
            .child(ui.contents(cx));
        let reveal = self.paint.motion.session_progress;
        let card = stack()
            .relative()
            .top(px((1. - reveal) * 6.))
            .opacity(0.78 + 0.22 * reveal)
            .gap(px(8.))
            .occlude()
            .w(px((w - 24.).clamp(216., 520.)))
            .max_h(px(avail))
            .min_h_0()
            .overflow_hidden()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_lg()
            .bg(rgb(p.elevated))
            .p(px(pad))
            .text_color(rgb(p.primary))
            .text_size(px(12.))
            .child(heading)
            .child(content)
            .child(ui.footer(cx));
        f.nav.reveal.set(false);
        let scrim = p.modal_scrim();
        let scrim_alpha = (((scrim & 0xff) as f32) * reveal).min(255.) as u32;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .bg(rgba((scrim & 0xffff_ff00) | scrim_alpha))
                .child(card),
        )
    }
}
