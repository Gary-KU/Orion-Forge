//! HEX packets bypass all line-ending conversion. Remember only successful
//! user-initiated serial submissions, in memory for the lifetime of this tab.
use super::*;
use std::{collections::VecDeque, fmt::Write};

const RECENT: usize = 4;
#[derive(Default)]
pub(crate) struct History(VecDeque<Rc<[u8]>>);

fn enqueue(
    owner: &Weak<()>,
    target: &Rc<()>,
    bytes: &[u8],
    history: Option<&mut History>,
    send: impl FnOnce(&[u8]) -> bool,
) -> Result<(), String> {
    if !owner.ptr_eq(&Rc::downgrade(target)) {
        return Err("目标会话已变化，未发送".into());
    }
    if bytes.is_empty() || bytes.len() > 512 {
        return Err("每次发送 1 至 512 个字节".into());
    }
    if !send(bytes) {
        return Err("会话忙或已断开，未发送".into());
    }
    if let Some(history) = history {
        history.0.retain(|s| s.as_ref() != bytes);
        history.0.truncate(RECENT - 1);
        history.0.push_front(bytes.into());
    }
    Ok(())
}

fn label(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(3 * bytes.len());
    for b in bytes {
        if !text.is_empty() {
            text.push(' ');
        }
        let _ = write!(text, "{b:02X}");
    }
    text
}

impl Workspace {
    pub(crate) fn open_hex(&mut self) {
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            self.status = "请先选择终端或串口".into();
            return;
        };
        self.ask(Mode::Hex {
            owner: Rc::downgrade(&sh.id),
            generation: sh.term.serial_generation(),
            error: None,
        });
    }

    pub(crate) fn queue_hex(
        &mut self,
        owner: &Weak<()>,
        generation: Option<u64>,
        bytes: &[u8],
    ) -> Result<(), String> {
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            return Err("目标会话已变化，未发送".into());
        };
        if sh.term.serial_generation() != generation {
            return Err("串口连接已变化，未发送。请重新打开 HEX 确认".into());
        }
        let serial = sh.term.serial_state();
        if serial.is_some_and(|s| s != SerialState::Connected) {
            return Err("串口未连接。请在连接后重新发送".into());
        }
        enqueue(
            owner,
            &sh.id,
            bytes,
            serial.is_some().then_some(&mut sh.hex),
            |data| sh.term.send_raw_for(data, generation),
        )?;
        self.status = format!("HEX 已入队 {} 字节", bytes.len());
        Ok(())
    }

    pub(crate) fn hex_history(&self, prompt: &Prompt, cx: &mut Context<Self>) -> Option<Div> {
        let Mode::Hex {
            owner, generation, ..
        } = &prompt.mode
        else {
            return None;
        };
        let generation = *generation;
        let sh = self.serial_session()?;
        if !owner.ptr_eq(&Rc::downgrade(&sh.id)) || sh.hex.0.is_empty() {
            return None;
        }
        let p = self.theme.palette();
        let entries = sh.hex.0.iter().enumerate().map(|(index, bytes)| {
            let text = label(bytes);
            let fill_owner = owner.clone();
            let fill_bytes = bytes.clone();
            let fill_text = text.clone();
            let owner = owner.clone();
            let bytes = bytes.clone();
            div().flex().items_center().gap_2()
                .child(div().id(("hex-scroll", index)).flex_1().min_w_0().h(px(32.)).px_2()
                    .flex().items_center().rounded(px(R_SM)).cursor_pointer()
                    .overflow_x_scroll().whitespace_nowrap().font_family(fonts::mono())
                    .text_color(rgb(p.primary)).hover(move |d| d.bg(rgb(p.hover)))
                    .child(text)
                    .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if click.click_count() != 1
                            || !s.serial_session().is_some_and(|sh| sh.hex.0.iter().any(|x| Rc::ptr_eq(x, &fill_bytes))) {
                            return;
                        }
                        w.focus(&s.focus);
                        if let Some(Prompt {
                            mode: Mode::Hex { owner: id, generation: current, error },
                            value,
                        }) = &mut s.prompt
                            && id.ptr_eq(&fill_owner)
                            && *current == generation
                        {
                            *value = fill_text.clone();
                            *error = None;
                            s.interaction.marked.clear();
                        }
                        cx.notify();
                    })))
                .child(div().id(("hex-repeat", index)).h(px(32.)).px_3().flex_none()
                    .rounded(px(R_SM)).flex().items_center().cursor_pointer()
                    .bg(rgb(p.surface)).text_color(rgb(p.accent)).hover(move |d| d.bg(rgb(p.hover)))
                    .child("重发")
                    .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if click.click_count() != 1
                            || !matches!(&s.prompt, Some(Prompt {mode:Mode::Hex {owner:id, generation:current,..},..}) if id.ptr_eq(&owner) && *current == generation)
                            || !s.serial_session().is_some_and(|sh| sh.hex.0.iter().any(|x| Rc::ptr_eq(x, &bytes))) {
                            return;
                        }
                        w.focus(&s.focus);
                        match s.queue_hex(&owner, generation, &bytes) {
                            Ok(()) => {
                                s.prompt = None;
                                s.interaction.marked.clear();
                            }
                            Err(msg) => {
                                if let Some(Prompt {mode:Mode::Hex {error,..},..}) = &mut s.prompt {
                                    *error = Some(msg);
                                }
                            }
                        }
                        cx.notify();
                    })))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child("本次串口会话 · 最近发送（点击回填编辑）")
                .child(
                    div()
                        .id("hex-recent")
                        .max_h(px(if prompt.field_error().is_some() {
                            64.
                        } else {
                            112.
                        }))
                        .overflow_y_scroll()
                        .children(entries),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{History, RECENT, Rc, enqueue, label};

    #[test]
    fn raw_replay_keeps_control_bytes_and_rejects_a_recycled_tab() {
        let target = Rc::new(());
        let owner = Rc::downgrade(&target);
        let mut history = History::default();
        let mut received = vec![];
        let mut writer = |b: &[u8]| {
            received.extend_from_slice(b);
            true
        };
        let packet = b"\x00\xFF\r\n\r\n\n";
        enqueue(&owner, &target, packet, Some(&mut history), &mut writer).unwrap();
        assert_eq!(label(&history.0[0]), "00 FF 0D 0A 0D 0A 0A");
        enqueue(&owner, &target, &history.0[0], None, &mut writer).unwrap();
        assert!(enqueue(&owner, &Rc::new(()), packet, Some(&mut history), writer).is_err());
        assert_eq!(received, packet.repeat(2));
    }

    #[test]
    fn rejected_bytes_never_enter_the_bounded_session_history() {
        let target = Rc::new(());
        let owner = Rc::downgrade(&target);
        let mut history = History::default();
        assert!(enqueue(&owner, &target, b"x", Some(&mut history), |_| false).is_err());
        assert!(enqueue(&owner, &target, &[0; 513], Some(&mut history), |_| panic!()).is_err());
        assert!(history.0.is_empty());
        for byte in [1, 2, 3, 4, 5, 3] {
            enqueue(&owner, &target, &[byte], Some(&mut history), |_| true).unwrap();
        }
        assert_eq!(history.0.len(), RECENT);
        assert_eq!(
            history.0.iter().map(|p| p[0]).collect::<Vec<_>>(),
            [3, 5, 4, 2]
        );
        let other = History::default();
        enqueue(&owner, &target, b"untracked", None, |_| true).unwrap();
        assert!(other.0.is_empty());
    }
}
