use super::*;

const PRESET_BAUDS: &[(u32, Option<&str>)] = &[
    (9600, None),
    (115200, None),
    (460800, None),
    (921600, Some("MTK")),
    (1_000_000, None),
    (1_500_000, Some("RK")),
    (2_000_000, None),
    (3_000_000, None),
];

impl Sheet<'_> {
    fn baud_chip(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        selected: bool,
        tagged: bool,
        intent: Intent,
        cx: &Context<Workspace>,
    ) -> Stateful<Div> {
        let p = self.p;
        let chip = div()
            .justify_center()
            .h(px(24.))
            .px(px(7.))
            .rounded(px(forge_ui::R_XS))
            .text_size(px(11.5))
            .border_1()
            .border_color(if selected {
                rgb(p.accent)
            } else {
                rgba(p.hairline)
            })
            .when(selected, |d| {
                d.bg(rgba(p.soft))
                    .text_color(rgb(p.accent))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |d| {
                d.bg(rgb(p.surface))
                    .text_color(rgb(if tagged { p.accent } else { p.secondary }))
            })
            .child(div().truncate().min_w_0().child(title.into()));
        self.action_with_radius(chip, id, intent, Some(forge_ui::R_XS), cx)
            .min_h(px(24.))
    }

    fn port_row(&self, item: &ports::Port, cx: &Context<Workspace>) -> Stateful<Div> {
        let p = self.p;
        let current = self.f.display(Field::Port, self.current).trim();
        let chosen = if cfg!(windows) {
            current.eq_ignore_ascii_case(&item.name)
        } else {
            current == item.name
        };
        let row = strip()
            .w_full()
            .h(px(PICKER_ROW))
            .gap(px(5.))
            .px_2()
            .text_size(px(12.))
            .rounded(px(forge_ui::R_XS))
            .when(chosen, |d| d.bg(rgba(p.soft)))
            .child(icon(
                if chosen { "check" } else { "plug" },
                crate::icons::IconSize::Small,
                if chosen { p.accent } else { p.secondary },
            ))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if chosen { p.accent } else { p.primary }))
                    .min_w_0()
                    .truncate()
                    .child(item.name.clone()),
            )
            .child(
                caption(item.description.clone().unwrap_or_default(), p)
                    .text_size(px(11.5))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                caption(
                    if item.present {
                        "在线"
                    } else if self.small {
                        "未连接"
                    } else {
                        "未连接 · 可预填"
                    },
                    p,
                )
                .text_size(px(11.5))
                .flex_none()
                .when(item.present, |d| d.text_color(rgb(p.ok))),
            );
        self.action_with_radius(
            row,
            SharedString::from(format!("com-{}", item.name)),
            Intent::Port(item.name.clone()),
            Some(forge_ui::R_XS),
            cx,
        )
        .min_h(px(PICKER_ROW))
    }

    pub(super) fn serial(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let f = self.f;
        let baud = f.display(Field::Baud, self.current);
        let baud_num = baud.trim().parse::<u32>().ok();
        let mut head = strip()
            .gap(px(5.))
            .child(caption("本机串口", p))
            .child(div().flex_1());
        if let Some(Ok(ports)) = &f.ports
            && !ports.is_empty()
        {
            // Discovery groups connected ports before historical devices.
            let online = ports.partition_point(|port| port.present);
            let count = if self.small {
                format!("{online}/{} 在线", ports.len())
            } else {
                format!("在线 {online} · 共 {} 个", ports.len())
            };
            head = head.child(caption(count, p).text_size(px(11.5)).min_w_0().truncate());
        }
        let refresh = self
            .action_with_radius(
                div()
                    .justify_center()
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(forge_ui::R_XS))
                    .border_1()
                    .border_color(rgba(p.hairline))
                    .bg(rgb(p.surface))
                    .text_size(px(11.5))
                    .text_color(rgb(p.secondary))
                    .child("刷新"),
                "refresh-ports",
                Intent::Discover,
                Some(forge_ui::R_XS),
                cx,
            )
            .min_h(px(22.));
        head = head.child(refresh);
        let mut body = stack().gap(px(5.)).child(head);
        body = match &f.ports {
            None => body.child(caption("正在检测串口…", p)),
            Some(Err(e)) => body.child(caption(e.clone(), p)),
            Some(Ok(ports)) => {
                if !ports.first().is_some_and(|port| port.present) {
                    body = body.child(caption("无在线串口，接入后自动刷新", p))
                }
                body.when(!ports.is_empty(), |d| {
                    d.child(self.picker_rows(
                        "detected-ports",
                        List::Ports,
                        ports.len(),
                        cx,
                        |ui, i, cx| {
                            let item = ui.f.ports.as_ref()?.as_ref().ok()?.get(i)?;
                            Some(ui.port_row(item, cx))
                        },
                    ))
                })
            }
        };
        body = body.child(
            strip()
                .child(self.field(
                    Field::Port,
                    "端口",
                    if cfg!(windows) && self.small {
                        "选择或输入"
                    } else if cfg!(windows) {
                        "点选或输入端口"
                    } else {
                        "/dev/ttyUSB0"
                    },
                    cx,
                ))
                .child(self.field(Field::Baud, "波特率", "50 – 12000000", cx)),
        );
        let mut rates = strip().gap(px(4.)).flex_wrap();
        for (i, &(n, tag)) in PRESET_BAUDS.iter().enumerate() {
            let selected = baud_num == Some(n);
            let title = match tag {
                Some(label) => format!("{n} · {label}"),
                None => n.to_string(),
            };
            rates = rates.child(self.baud_chip(
                ("baud", i),
                title,
                selected,
                tag.is_some(),
                Intent::Baud(n),
                cx,
            ));
        }
        let custom = !PRESET_BAUDS.iter().any(|&(n, _)| baud_num == Some(n));
        body.child(rates.child(self.baud_chip(
            "custom-baud",
            "自定义",
            custom,
            false,
            Intent::Focus(Field::Baud),
            cx,
        )))
        .child(self.protocol(cx))
    }

    fn protocol(&self, cx: &Context<Workspace>) -> Div {
        let c = &self.f.config;
        let data = self.options(
            "数据位",
            "data-bits",
            &[
                ("8", c.data_bits == 8, Intent::Data(8)),
                ("7", c.data_bits == 7, Intent::Data(7)),
                ("6", c.data_bits == 6, Intent::Data(6)),
                ("5", c.data_bits == 5, Intent::Data(5)),
            ],
            cx,
        );
        let parity = self.options(
            "校验位",
            "parity",
            &[
                ("无", c.parity == Parity::None, Intent::Parity(Parity::None)),
                ("奇", c.parity == Parity::Odd, Intent::Parity(Parity::Odd)),
                ("偶", c.parity == Parity::Even, Intent::Parity(Parity::Even)),
            ],
            cx,
        );
        let stop = self.options(
            "停止位",
            "stop",
            &[
                (
                    "1",
                    c.stop_bits == StopBits::One,
                    Intent::Stop(StopBits::One),
                ),
                (
                    "2",
                    c.stop_bits == StopBits::Two,
                    Intent::Stop(StopBits::Two),
                ),
            ],
            cx,
        );
        let flow = self.options(
            "流控",
            "flow",
            &[
                (
                    "无",
                    c.flow_control == FlowControl::None,
                    Intent::Flow(FlowControl::None),
                ),
                (
                    if self.small { "硬件" } else { "RTS/CTS" },
                    c.flow_control == FlowControl::RtsCts,
                    Intent::Flow(FlowControl::RtsCts),
                ),
                (
                    if self.small { "软件" } else { "XON/XOFF" },
                    c.flow_control == FlowControl::XonXoff,
                    Intent::Flow(FlowControl::XonXoff),
                ),
            ],
            cx,
        );
        stack()
            .gap(px(4.))
            .child(self.pair(data, parity))
            .child(self.pair(stop, flow))
    }

    pub(super) fn advanced(&self, cx: &Context<Workspace>) -> Div {
        let c = &self.f.config;
        let p = self.p;
        let end = match c.line_ending {
            LineEnding::Cr => "CR",
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
        };
        let head = strip()
            .gap(px(5.))
            .px_2()
            .rounded(px(forge_ui::R_XS))
            .w_full()
            .h(px(28.))
            .text_size(px(12.))
            .child("高级选项")
            .child(div().flex_1())
            .child(caption(format!("{}  ·  {end}", c.protocol()), p).text_size(px(11.5)))
            .child(icon(
                if self.f.advanced { "down" } else { "arrow" },
                crate::icons::IconSize::Small,
                p.secondary,
            ));
        let mut box_ = stack()
            .gap(px(4.))
            .rounded(px(R_SM))
            .bg(rgb(p.canvas))
            .border_1()
            .border_color(rgba(p.hairline))
            .p(px(3.))
            .child(
                self.action_with_radius(
                    head,
                    "serial-advanced",
                    Intent::Advanced,
                    Some(forge_ui::R_XS),
                    cx,
                )
                .min_h(px(28.)),
            );
        if !self.f.advanced {
            return box_;
        }
        let mut lines =
            strip()
                .gap(px(4.))
                .flex_wrap()
                .child(self.toggle("dtr", "DTR", c.dtr, Intent::Dtr, cx));
        if c.flow_control == FlowControl::RtsCts {
            lines = lines.child(caption("RTS · 自动", p));
        } else {
            lines = lines.child(self.toggle("rts", "RTS", c.rts, Intent::Rts, cx));
        }
        lines = lines.child(self.toggle("echo", "本地回显", c.local_echo, Intent::Echo, cx));
        box_ = box_.child(
            stack()
                .px_2()
                .pb(px(4.))
                .gap(px(4.))
                .child(
                    self.options(
                        "换行",
                        "ending",
                        &[
                            (
                                "CR",
                                c.line_ending == LineEnding::Cr,
                                Intent::Ending(LineEnding::Cr),
                            ),
                            (
                                "LF",
                                c.line_ending == LineEnding::Lf,
                                Intent::Ending(LineEnding::Lf),
                            ),
                            (
                                "CRLF",
                                c.line_ending == LineEnding::CrLf,
                                Intent::Ending(LineEnding::CrLf),
                            ),
                        ],
                        cx,
                    )
                    .flex_none(),
                )
                .child(lines)
                .child(caption("驱动或控制线电平变化可能复位开发板", p)),
        );
        box_
    }
}
