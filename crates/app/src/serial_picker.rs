//! Enumeration is read-only. Only an explicit submit may open the port.
use super::*;

#[derive(Default)]
pub(super) struct Picker {
    ticket: Rc<()>,
    pub(super) ports: Option<std::io::Result<Vec<String>>>,
    pub(super) opening: bool,
    pub(super) error: Option<String>,
}

fn parameters(value: &str) -> Option<(&str, u32)> {
    let mut parts = value.split_ascii_whitespace();
    let name = parts.next()?;
    let baud = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((name, baud))
}

impl Picker {
    pub(super) fn select(&mut self, index: usize, value: &mut String) {
        if self.opening {
            return;
        }
        if let Some(Ok(ports)) = &self.ports
            && let Some(port) = ports.get(index)
        {
            let baud = parameters(value).map_or(115_200, |(_, baud)| baud);
            *value = format!("{port} {baud}");
            self.error = None;
        }
    }
}

impl Workspace {
    pub(super) fn show_serial_picker(&mut self, cx: &mut Context<Self>) {
        let picker = Picker::default();
        let ticket = Rc::downgrade(&picker.ticket);
        self.ask(Mode::Serial(picker));
        cx.spawn(async move |this, cx| {
            let ports = cx
                .background_executor()
                .spawn(async { Terminal::serial_ports() })
                .await;
            let _ = this.update(cx, |s, cx| {
                if let Some(Prompt {
                    mode: Mode::Serial(picker),
                    ..
                }) = s.prompt.as_mut()
                    && ticket.ptr_eq(&Rc::downgrade(&picker.ticket))
                {
                    picker.ports = Some(ports);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn connect_serial(
        &mut self,
        mut picker: Picker,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if !picker.opening {
            if let Some((port, baud)) = parameters(&value) {
                picker.opening = true;
                picker.error = None;
                let ticket = Rc::downgrade(&picker.ticket);
                let port = port.to_ascii_uppercase();
                let (cols, rows) = self.grid;
                cx.spawn(async move |this, cx| {
                    if ticket.upgrade().is_none() {
                        return;
                    }
                    let title = format!("{port} {baud}");
                    let result = cx
                        .background_executor()
                        .spawn(async move { Terminal::serial(&port, baud, cols, rows) })
                        .await;
                    let _ = this.update(cx, |s, cx| {
                        if let Some(Prompt {
                            mode: Mode::Serial(current),
                            ..
                        }) = s.prompt.as_mut()
                            && ticket.ptr_eq(&Rc::downgrade(&current.ticket))
                        {
                            match result {
                                Ok(terminal) => {
                                    s.prompt = None;
                                    s.attach(title, Ok(terminal), cx);
                                }
                                Err(err) => {
                                    current.opening = false;
                                    current.error = Some(err);
                                }
                            }
                            cx.notify();
                        }
                        // A cancelled prompt drops its own terminal here.
                    });
                })
                .detach();
            } else {
                picker.error = Some("请输入端口和波特率，例如 COM3 115200".into());
            }
        }
        self.prompt = Some(Prompt {
            mode: Mode::Serial(picker),
            value,
        });
    }

    pub(super) fn serial_choices(&self, prompt: &Prompt, cx: &mut Context<Self>) -> Option<Div> {
        let Mode::Serial(picker) = &prompt.mode else {
            return None;
        };
        if picker.opening {
            return None;
        }
        let p = self.theme.palette();
        let panel = div().text_size(px(12.)).text_color(rgb(p.secondary));
        let count = match &picker.ports {
            None => return Some(panel.child("正在检测本机串口…")),
            Some(Err(_)) => return Some(panel.child("无法枚举串口，可手动输入端口和波特率。")),
            Some(Ok(ports)) if ports.is_empty() => {
                return Some(panel.child("未检测到串口，可手动填写 COM1 至 COM4096 和波特率。"));
            }
            Some(Ok(ports)) => ports.len(),
        };
        let list = uniform_list(
            "serial-ports",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let mut rows = Vec::new();
                let Some(Prompt {
                    mode: Mode::Serial(current),
                    value,
                }) = &s.prompt
                else {
                    return rows;
                };
                let Some(Ok(ports)) = &current.ports else {
                    return rows;
                };
                let selected = value.split_ascii_whitespace().next();
                for i in range {
                    let Some(port) = ports.get(i) else { break };
                    let ticket = Rc::downgrade(&current.ticket);
                    let active = selected.is_some_and(|name| name.eq_ignore_ascii_case(port));
                    rows.push(
                        div()
                            .id(("serial-port", i))
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(rgba(p.soft)).text_color(rgb(p.primary)))
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .child(icons::icon(
                                if active { "check" } else { "plug" },
                                14.,
                                if active { p.accent } else { p.secondary },
                            ))
                            .child(port.clone())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(Prompt {
                                    mode: Mode::Serial(picker),
                                    value,
                                }) = &mut s.prompt
                                    && ticket.ptr_eq(&Rc::downgrade(&picker.ticket))
                                {
                                    picker.select(i, value);
                                    w.focus(&s.focus);
                                    cx.notify();
                                }
                            })),
                    );
                }
                rows
            }),
        )
        .h(px(count.min(3) as f32 * 26.))
        .w_full();
        Some(panel.child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::{Picker, parameters};

    #[test]
    fn choosing_port_populates_field_preserves_baud_and_requires_submit() {
        let mut picker = Picker {
            ports: Some(Ok(vec!["COM2".into(), "COM10".into()])),
            ..Default::default()
        };
        let mut value = String::new();
        picker.select(1, &mut value);
        assert_eq!(value, "COM10 115200");
        value = " COM10   1500000 ".into();
        picker.select(0, &mut value);
        assert_eq!(value, "COM2 1500000");
        assert!(!picker.opening);
        picker.opening = true;
        picker.select(1, &mut value);
        assert_eq!(value, "COM2 1500000");
    }

    #[test]
    fn manual_parameters_do_not_require_enumeration() {
        assert_eq!(parameters("com4096 1500000"), Some(("com4096", 1_500_000)));
        for value in ["", "COM1", "COM1 9600 extra", "COM3 9.6k"] {
            assert!(parameters(value).is_none());
        }
    }
}
