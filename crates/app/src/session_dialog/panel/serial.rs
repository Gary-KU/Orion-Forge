use super::*;

impl Sheet<'_> {
    pub(super) fn serial(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let f = self.f;
        let port = f.display(Field::Port, self.current);
        let baud = f.display(Field::Baud, self.current);
        let mut head = strip().child(caption("可用串口", p)).child(div().flex_1());
        if let Some(Ok(ports)) = &f.ports {
            head = head.child(caption(format!("{} 个设备", ports.len()), p));
        }
        head = head.child(self.choice("refresh-ports", "刷新", false, Intent::Discover, cx));
        let mut body = stack().gap(px(7.)).child(head);
        body = match &f.ports {
            None => body.child(caption("正在检测本机串口…", p)),
            Some(Err(e)) => body.child(caption(e.clone(), p)),
            Some(Ok(ports)) if ports.is_empty() => {
                body.child(caption("没有检测到串口，可先手动填写并保存。", p))
            }
            Some(Ok(ports)) => {
                let mut options = strip().flex_wrap();
                for (i, item) in ports.iter().enumerate() {
                    let title = match &item.description {
                        Some(d) => format!("{}  ·  {d}", item.name),
                        None => item.name.clone(),
                    };
                    options = options.child(
                        self.choice(
                            ("com", i),
                            title,
                            port.eq_ignore_ascii_case(&item.name),
                            Intent::Port(i),
                            cx,
                        )
                        .max_w_full(),
                    );
                }
                body.child(
                    div()
                        .id("detected-ports")
                        .max_h(px(116.))
                        .overflow_y_scroll()
                        .child(options),
                )
            }
        };
        body = body.child(
            strip()
                .child(self.field(
                    Field::Port,
                    "端口",
                    if cfg!(windows) {
                        "COM1 – COM4096"
                    } else {
                        "/dev/ttyUSB0"
                    },
                    cx,
                ))
                .child(self.field(Field::Baud, "波特率", "50 – 12000000", cx)),
        );
        let mut rates = strip().flex_wrap();
        for (i, n) in [9600_u32, 115200, 921600, 1500000].into_iter().enumerate() {
            let selected = baud == n.to_string();
            let rk = n == 1_500_000;
            let title = if rk {
                "1500000  ·  RK".into()
            } else {
                n.to_string()
            };
            rates = rates.child(
                self.choice(("baud", i), title, selected, Intent::Baud(n), cx)
                    .when(rk && !selected, |d| d.text_color(rgb(p.accent))),
            );
        }
        body.child(rates.child(self.choice(
            "custom-baud",
            "自定义",
            !matches!(baud, "9600" | "115200" | "921600" | "1500000"),
            Intent::Focus(Field::Baud),
            cx,
        )))
    }

    fn options(
        &self,
        title: &'static str,
        prefix: &'static str,
        items: &[(&'static str, bool, Intent)],
        cx: &Context<Workspace>,
    ) -> Div {
        let mut d = strip().flex_wrap().child(caption(title, self.p).w(px(62.)));
        for (i, &(name, on, intent)) in items.iter().enumerate() {
            d = d.child(self.choice((prefix, i), name, on, intent, cx));
        }
        d
    }
    pub(super) fn advanced(&self, cx: &Context<Workspace>) -> Div {
        let c = &self.f.config;
        let p = self.p;
        let flow = match c.flow_control {
            FlowControl::None => "无流控",
            FlowControl::RtsCts => "RTS / CTS",
            FlowControl::XonXoff => "XON / XOFF",
        };
        let end = match c.line_ending {
            LineEnding::Cr => "CR",
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
        };
        let head = strip()
            .px_2()
            .rounded(px(R_SM))
            .w_full()
            .h(px(36.))
            .child("协议参数")
            .child(div().flex_1())
            .child(caption(format!("{}  ·  {flow}  ·  {end}", c.protocol()), p))
            .child(icon(
                if self.f.advanced { "down" } else { "arrow" },
                14.,
                p.secondary,
            ));
        let mut box_ = stack()
            .gap(px(6.))
            .rounded(px(R_LG))
            .bg(rgb(p.canvas))
            .p(px(6.))
            .child(self.action(head, "serial-advanced", Intent::Advanced, cx));
        if !self.f.advanced {
            return box_;
        }
        let mut lines =
            strip()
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
                .pb_2()
                .gap(px(5.))
                .child(self.options(
                    "数据位",
                    "data-bits",
                    &[
                        ("8", c.data_bits == 8, Intent::Data(8)),
                        ("7", c.data_bits == 7, Intent::Data(7)),
                        ("6", c.data_bits == 6, Intent::Data(6)),
                        ("5", c.data_bits == 5, Intent::Data(5)),
                    ],
                    cx,
                ))
                .child(self.options(
                    "校验位",
                    "parity",
                    &[
                        ("无", c.parity == Parity::None, Intent::Parity(Parity::None)),
                        ("奇", c.parity == Parity::Odd, Intent::Parity(Parity::Odd)),
                        ("偶", c.parity == Parity::Even, Intent::Parity(Parity::Even)),
                    ],
                    cx,
                ))
                .child(self.options(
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
                ))
                .child(self.options(
                    "流控",
                    "flow",
                    &[
                        (
                            "无",
                            c.flow_control == FlowControl::None,
                            Intent::Flow(FlowControl::None),
                        ),
                        (
                            "RTS / CTS",
                            c.flow_control == FlowControl::RtsCts,
                            Intent::Flow(FlowControl::RtsCts),
                        ),
                        (
                            "XON / XOFF",
                            c.flow_control == FlowControl::XonXoff,
                            Intent::Flow(FlowControl::XonXoff),
                        ),
                    ],
                    cx,
                ))
                .child(self.options(
                    "回车换行",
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
                ))
                .child(lines)
                .child(caption(
                    "DTR 与 RTS 默认关闭。切换电平可能复位开发板，打开时的瞬态取决于驱动。",
                    p,
                )),
        );
        box_
    }
}
