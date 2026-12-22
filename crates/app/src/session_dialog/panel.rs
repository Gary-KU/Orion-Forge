//! GPUI view of the four-protocol sheet. Network and device operations live
//! in actions.rs. Only the focused field attaches to the platform IME.
use super::*;
use crate::{
    icons::icon,
    theme::Palette,
    view::{R_LG, R_MD, R_SM, R_XL},
};
use form::Busy;

mod serial;

struct Sheet<'a> {
    ws: &'a Workspace,
    f: &'a Form,
    current: &'a str,
    p: Palette,
    small: bool,
}

fn strip() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .min_w_0()
}
fn stack() -> Div {
    div().flex().flex_col().flex_none().min_w_0().gap(px(10.))
}
fn caption(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(p.secondary))
        .child(text.into())
}
impl Sheet<'_> {
    fn action(
        &self,
        base: Div,
        id: impl Into<ElementId>,
        intent: Intent,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        let ticket = Rc::downgrade(&self.f.id);
        let kind = self.f.kind;
        let p = self.p;
        let disabled = self.f.busy != Busy::Idle
            && !(matches!(intent, Intent::Cancel) && self.f.busy == Busy::Opening);
        let button = base
            .id(id)
            .min_h(px(32.))
            .min_w(px(32.))
            .flex()
            .items_center();
        if disabled {
            return button.opacity(0.52);
        }
        button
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
                        s.session_action(intent, cx);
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
            .h(px(34.))
            .rounded_full()
            .px(px(if self.small { 8. } else { 11. }))
            .bg(rgb(if active { p.active } else { p.surface }))
            .text_color(rgb(if active { p.primary } else { p.secondary }))
            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(div().truncate().min_w_0().child(title.into()));
        self.action(d, id, intent, cx)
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
        self.action(
            div()
                .gap_2()
                .rounded(px(R_MD))
                .h(px(36.))
                .px(px(6.))
                .child(
                    div()
                        .w(px(32.))
                        .h(px(18.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .px(px(3.))
                        .when(on, |d| d.justify_end())
                        .bg(rgb(if on { p.accent } else { p.active }))
                        .child(div().size(px(12.)).rounded_full().bg(rgb(if on {
                            p.canvas
                        } else {
                            p.secondary
                        }))),
                )
                .child(title),
            id,
            intent,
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
        let active = self.f.active == key;
        let text = self.f.display(key, self.current);
        let mut d = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(38.))
            .px(px(11.))
            .rounded(px(R_MD))
            .bg(rgb(if active { p.canvas } else { p.surface }))
            .cursor_text()
            .overflow_hidden();
        if active {
            d = d.child(self.ws.hub_field(hint, cx));
        } else {
            let value = if text.is_empty() { hint } else { text };
            d = d
                .child(
                    div()
                        .truncate()
                        .min_w_0()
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
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(caption(label, p).when(active, |d| d.text_color(rgb(p.accent))))
            .child(d)
    }
    fn ssh(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        stack()
            .child(strip().child(self.field(
                Field::Address,
                "主机或 SSH 别名",
                "user@host:port  或  ~/.ssh/config 中的别名",
                cx,
            )))
            .child(
                strip()
                    .child(self.field(Field::User, "登录用户", "跟随 OpenSSH", cx))
                    .child(
                        self.field(Field::SshPort, "端口", "跟随 OpenSSH", cx)
                            .max_w(px(172.)),
                    ),
            )
            .child(caption(
                "可直接粘贴完整地址。密钥和登录凭据由 OpenSSH 管理。",
                p,
            ))
    }
    fn telnet(&self, cx: &Context<Workspace>) -> Div {
        stack()
            .child(
                strip()
                    .child(self.field(Field::Host, "主机 / IP", "192.168.1.10", cx))
                    .child(
                        self.field(Field::TelnetPort, "端口", "23", cx)
                            .max_w(px(120.)),
                    ),
            )
            .child(
                caption("Telnet 使用明文传输，请勿发送密码或敏感信息。", self.p)
                    .text_color(rgb(self.p.warn)),
            )
    }
    fn shell(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let mut list = strip().flex_wrap();
        for (id, name) in startup::available_shells()
            .into_iter()
            .filter(|(id, _)| *id > 0)
        {
            list = list.child(self.choice(
                ("session-shell", id as usize),
                name,
                self.f.shell == id,
                Intent::Shell(id),
                cx,
            ));
        }
        stack()
            .child(caption("本机可用的 Shell", p))
            .child(list)
            .child(
                stack()
                    .p_3()
                    .rounded(px(R_LG))
                    .bg(rgb(p.surface))
                    .gap_1()
                    .child(caption("启动目录 · 当前工作区", p))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(self.ws.cwd.display().to_string()),
                    ),
            )
    }
    fn heading(&self, cx: &Context<Workspace>) -> Div {
        let f = self.f;
        let p = self.p;
        let editing = f.editing.is_some();
        let title = if editing {
            "编辑会话"
        } else {
            "新建会话"
        };
        let mut tabs = strip()
            .p(px(4.))
            .rounded_full()
            .bg(rgb(p.surface))
            .gap(px(2.));
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            let on = f.kind == k;
            let pill = strip()
                .flex_1()
                .justify_center()
                .h(px(34.))
                .rounded_full()
                .when(on, |d| {
                    d.bg(rgb(p.active)).font_weight(FontWeight::SEMIBOLD)
                })
                .text_color(rgb(if on { p.primary } else { p.secondary }))
                .child(k.label());
            tabs = if editing {
                tabs.child(pill.when(!on, |d| d.opacity(0.48)))
            } else {
                tabs.child(self.action(pill, ("protocol", i), Intent::Page(k), cx))
            };
        }
        stack()
            .child(
                strip()
                    .gap_2()
                    .child(icon(
                        match f.kind {
                            Kind::Ssh => "server",
                            Kind::Shell => "terminal",
                            Kind::Serial => "plug",
                            Kind::Telnet => "globe",
                        },
                        18.,
                        p.accent,
                    ))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().flex_1())
                    .when(!self.small && !editing, |d| {
                        d.child(caption("Ctrl+Tab  切换类型", p))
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
        if f.editing.is_none() {
            switches = switches.child(self.toggle(
                "session-favorite",
                "保存为常用会话",
                f.save(),
                Intent::SaveToggle,
                cx,
            ));
        }
        if f.kind == Kind::Serial || f.editing.is_none() {
            body = body.child(switches)
        }
        if f.save() {
            body = body.child(
                strip()
                    .child(self.field(Field::Name, "会话名称", "如 RK3566-Y51", cx))
                    .child(self.field(Field::Group, "分组 · 可选", "如 实验室/开发板", cx)),
            );
        }
        if f.kind == Kind::Serial {
            body = body.child(self.advanced(cx));
        }
        body
    }
    fn footer(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let f = self.f;
        let mut buttons = strip().justify_end().child(self.choice(
            "cancel-session",
            if self.small { "取消" } else { "取消   Esc" },
            false,
            Intent::Cancel,
            cx,
        ));
        if f.save() {
            buttons = buttons.child(self.choice("save-session", "保存", false, Intent::Save, cx))
        }
        let label = match f.busy {
            Busy::Saving => "保存中…",
            Busy::Opening => "连接中…",
            Busy::Idle if self.small => "连接",
            Busy::Idle => "连接   Enter",
        };
        buttons = buttons.child(
            self.action(
                div()
                    .px_4()
                    .rounded(px(R_MD))
                    .h(px(36.))
                    .bg(rgb(p.primary))
                    .text_color(rgb(p.canvas))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
                "connect-session",
                Intent::Connect,
                cx,
            ),
        );
        stack()
            .gap(px(6.))
            .when_some(f.error.clone(), |d, error| {
                d.child(caption(error, p).text_color(rgb(p.error)))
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
        };
        let pad = if small || h < 480. { 12. } else { 20. };
        let avail = (h - 24.).max(120.);
        let content = div()
            .id(("session-scroll", f.kind as usize))
            .max_h(px((avail
                - 2. * pad
                - 146.
                - if f.error.is_some() { 40. } else { 0. })
            .max(68.)))
            .min_h_0()
            .overflow_y_scroll()
            .child(ui.contents(cx));
        let card = stack()
            .gap(px(14.))
            .occlude()
            .w(px((w - 24.).clamp(216., 580.)))
            .max_h(px(avail))
            .rounded(px(R_XL))
            .shadow_lg()
            .bg(rgb(p.elevated))
            .p(px(pad))
            .text_color(rgb(p.primary))
            .text_size(px(13.))
            .child(ui.heading(cx))
            .child(content)
            .child(ui.footer(cx));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .bg(rgba((p.canvas << 8) | 0x86))
                .child(card),
        )
    }
}
