use super::*;
use crate::commands::{self, Book, Shortcut};
use std::rc::Weak;
#[derive(Default)]
pub(super) struct Panel {
    book: Book,
    damaged: bool,
    owner: Weak<()>,
    generation: Option<u64>,
    pub(super) index: usize,
    pub(super) scroll: ScrollHandle,
    edit: Option<(Option<usize>, Shortcut, usize)>,
    pending: Option<(usize, bool)>,
}
impl Panel {
    pub(super) fn blocked(&self) -> bool {
        self.damaged || self.pending.is_some()
    }
    fn commit(&mut self, items: Vec<Shortcut>) -> Result<(), String> {
        if self.damaged {
            return Err("命令配置损坏，已停止写入".into());
        }
        self.book.save(&layout::config_directory()?, items)?;
        self.edit = None;
        self.pending = None;
        self.index = 0;
        self.scroll.scroll_to_item(0);
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum Do {
    New,
    Edit(usize),
    Delete(usize),
    Chosen(usize),
    Field(usize),
    Save,
    Fill,
    Confirm,
    Approve,
    Back,
    Samples,
    Recall,
}
fn field(c: &mut Shortcut, i: usize) -> &mut String {
    match i {
        0 => &mut c.name,
        1 => &mut c.group,
        _ => &mut c.text,
    }
}
impl Workspace {
    pub(crate) fn show_commands(&mut self, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() {
            return;
        }
        self.show_hub(Page::Commands, String::new(), cx);
        self.hub.shortcuts = Panel::default();
        if let Some(Content::Shell(s)) = self.tabs.get(self.active).map(|t| &t.content) {
            self.hub.shortcuts.owner = Rc::downgrade(&s.id);
            self.hub.shortcuts.generation = s.term.serial_generation();
        }
        match layout::config_directory().and_then(|dir| Book::read(&dir)) {
            Ok(b) => self.hub.shortcuts.book = b,
            Err(e) => {
                self.hub.error = e;
                self.hub.shortcuts.damaged = true;
            }
        }
    }
    fn command_choices(&self) -> Vec<usize> {
        let value = self.prompt.as_ref().map_or("", |p| p.value.as_str());
        self.hub
            .shortcuts
            .book
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.matches(value).then_some(i))
            .collect()
    }
    fn command_field(&mut self, idx: usize) {
        let Some((_, c, i)) = &mut self.hub.shortcuts.edit else {
            return;
        };
        let value = &mut self.prompt.as_mut().unwrap().value;
        *field(c, *i) = value.replace('↵', "\n");
        *i = idx;
        *value = field(c, idx).replace('\n', "↵");
        self.hub.caret = value.len();
        self.hub.selected = false;
    }
    fn command_run(&mut self, c: Shortcut) -> Result<(), String> {
        let payload = c.payload()?;
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            return Err("请先聚焦终端或串口标签".into());
        };
        if !self.hub.shortcuts.owner.ptr_eq(&Rc::downgrade(&sh.id)) || sh.term.exited() {
            return Err("目标终端已改变，未发送".into());
        }
        let serial = sh.term.serial_state();
        if serial.is_some_and(|state| state != forge_terminal::SerialState::Connected) {
            return Err("串口未连接，命令未发送。请在重连后重新确认".into());
        }
        let generation = self.hub.shortcuts.generation;
        if sh.term.serial_generation() != generation {
            return Err("串口连接已变化，未发送。请重新打开快捷命令确认".into());
        }
        if !sh.term.send_for(&payload, generation) {
            return Err("终端忙或已退出，未发送".into());
        }
        self.close_hub();
        self.status = if c.fill && serial.is_some() {
            "串口命令已入队 · 未追加换行"
        } else if serial.is_some() {
            "串口命令已入队"
        } else if c.fill {
            "已填入 · 未发送回车"
        } else {
            "已发送至当前会话"
        }
        .into();
        Ok(())
    }
    fn command_apply(&mut self, op: Do) -> Result<(), String> {
        if !self.hub_open() || !matches!(self.hub.page, Page::Commands) {
            return Ok(());
        }
        if matches!(op, Do::Back) {
            let q = &mut self.hub.shortcuts;
            if q.edit.take().is_none() && q.pending.take().is_none() {
                self.close_hub();
            } else {
                self.prompt.as_mut().unwrap().value.clear();
                self.hub.caret = 0;
                self.hub.selected = false;
            }
            return Ok(());
        }
        if self.hub.shortcuts.damaged {
            return Ok(());
        }
        if let Do::Field(i) = op {
            self.command_field(i);
            return Ok(());
        }
        if matches!(op, Do::Save) {
            self.command_field(0);
        }
        let q = &mut self.hub.shortcuts;
        match op {
            Do::New | Do::Edit(_) => {
                let id = if let Do::Edit(i) = op { Some(i) } else { None };
                let c = id.map(|i| q.book.entries[i].clone()).unwrap_or_default();
                let v = &mut self.prompt.as_mut().unwrap().value;
                *v = c.name.clone();
                self.hub.caret = v.len();
                self.hub.selected = false;
                q.edit = Some((id, c, 0));
            }
            Do::Fill | Do::Confirm => {
                if let Some((_, c, _)) = &mut q.edit {
                    if matches!(op, Do::Fill) {
                        c.fill = !c.fill;
                    } else {
                        c.confirm = !c.confirm;
                    }
                }
            }
            Do::Save => {
                let Some((id, c, _)) = &q.edit else {
                    return Ok(());
                };
                let mut items = q.book.entries.clone();
                if let Some(i) = id {
                    items[*i] = c.clone();
                } else {
                    items.push(c.clone());
                }
                q.commit(items)?;
                self.prompt.as_mut().unwrap().value.clear();
                self.hub.caret = 0;
                self.hub.selected = false;
            }
            Do::Samples => {
                let mut items = q.book.entries.clone();
                for c in commands::samples() {
                    if !items.iter().any(|s| s.name == c.name && s.group == c.group) {
                        items.push(c);
                    }
                }
                q.commit(items)?;
                self.prompt.as_mut().unwrap().value.clear();
                self.hub.caret = 0;
            }
            Do::Delete(i) => q.pending = Some((i, true)),
            Do::Chosen(i) => {
                let c = q.book.entries[i].clone();
                if c.risky() {
                    q.pending = Some((i, false));
                } else {
                    return self.command_run(c);
                }
            }
            Do::Approve => {
                let Some((i, delete)) = q.pending else {
                    return Ok(());
                };
                if delete {
                    let mut items = q.book.entries.clone();
                    items.remove(i);
                    q.commit(items)?;
                } else {
                    let command = q.book.entries[i].clone();
                    return self.command_run(command);
                }
            }
            Do::Recall => self.toggle_recall(),
            Do::Back | Do::Field(_) => {}
        }
        Ok(())
    }
    fn dispatch_command(&mut self, op: Do, cx: &mut Context<Self>) {
        self.hub.error = self.command_apply(op).err().unwrap_or_default();
        cx.notify();
    }
    pub(super) fn command_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if k == "escape" {
            self.dispatch_command(Do::Back, cx);
            return true;
        }
        if event.is_held && matches!(k, "enter" | "f2") {
            return true;
        }
        if m.alt
            && !m.control
            && !m.shift
            && !m.platform
            && !event.is_held
            && self.hub.shortcuts.pending.is_none()
            && !self.hub.shortcuts.damaged
        {
            let action = match (self.hub.shortcuts.edit.is_some(), k) {
                (true, "f") => Some(Do::Fill),
                (true, "c") => Some(Do::Confirm),
                (false, "i") => Some(Do::Samples),
                _ => None,
            };
            if let Some(action) = action {
                self.dispatch_command(action, cx);
                return true;
            }
        }
        if self.hub.shortcuts.pending.is_some() {
            if k == "enter" && !m.alt && !m.shift && !m.control {
                self.dispatch_command(Do::Approve, cx);
            }
            return true;
        }
        if self.hub.shortcuts.damaged {
            return true;
        }
        if let Some((_, _, field)) = self.hub.shortcuts.edit {
            match k {
                "tab" => self.command_field((field + if m.shift { 2 } else { 1 }) % 3),
                "enter" if m.shift && field == 2 => self.hub_insert("\n"),
                "enter" if field < 2 && !m.control => self.command_field(field + 1),
                "enter" => self.dispatch_command(Do::Save, cx),
                _ => return false,
            }
        } else {
            let ids = self.command_choices();
            let q = &mut self.hub.shortcuts;
            let n = ids.len().max(1);
            let i = q.index.min(n - 1);
            match k {
                "up" | "down" | "tab" if !m.control && !m.alt && !m.platform => {
                    q.index = (i + if k == "up" || (k == "tab" && m.shift) {
                        n - 1
                    } else {
                        1
                    }) % n;
                    q.scroll.scroll_to_item(q.index);
                }
                "f2" if !m.modified() => {
                    if let Some(id) = ids.get(i) {
                        self.dispatch_command(Do::Edit(*id), cx);
                    }
                }
                "delete" if m.control && !m.alt && !m.shift && !m.platform && !event.is_held => {
                    if let Some(id) = ids.get(i) {
                        self.dispatch_command(Do::Delete(*id), cx);
                    }
                }
                "enter" if !m.modified() => {
                    if let Some(id) = ids.get(i) {
                        self.dispatch_command(Do::Chosen(*id), cx);
                    }
                }
                "backspace" | "delete" | "x" if k != "x" || m.control || m.platform => {
                    q.index = 0;
                    q.scroll.scroll_to_item(0);
                    return false; // Let the common field handler edit the query.
                }
                "n" if m.control => self.dispatch_command(Do::New, cx),
                _ => return false,
            }
        }
        true
    }
}

impl Workspace {
    pub(super) fn command_panel(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let q = &self.hub.shortcuts;
        let serial = self.serial_session().is_some();
        let btn = |i: usize, name: &'static str, op: Do, on: bool| {
            div()
                .id(("quick-op", i))
                .flex_none()
                .px_2()
                .when_else(
                    serial,
                    |d| d.min_h(px(32.)).min_w(px(32.)).flex().items_center(),
                    |d| d.py_1(),
                )
                .rounded(px(crate::view::R_SM))
                .cursor_pointer()
                .bg(rgb(if on { p.active } else { p.surface }))
                .text_color(rgb(if on { p.accent } else { p.secondary }))
                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                .child(name)
                .on_click(cx.listener(move |s, _, win, cx| {
                    win.focus(&s.focus);
                    s.dispatch_command(op, cx);
                }))
        };
        let target = self
            .tabs
            .get(self.active)
            .filter(|t| matches!(t.content, Content::Shell(_)))
            .map_or("未聚焦终端", |t| t.name.as_str());
        let mut card = div()
            .w(px((w - 24.).clamp(0., 664.)))
            .max_h(px((h - 24.).max(0.)))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.elevated))
            .rounded(px(crate::view::R_XL))
            .when(!serial, |d| {
                d.border_1().border_color(rgba(p.edge)).shadow_md()
            })
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_none()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("快捷命令"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_color(rgb(p.secondary))
                            .child(target.to_owned()),
                    )
                    .child(btn(
                        0,
                        if q.edit.is_some() || q.pending.is_some() {
                            "返回  Esc"
                        } else {
                            "关闭  Esc"
                        },
                        Do::Back,
                        false,
                    )),
            );
        if let Some((i, delete)) = q.pending {
            let c = &q.book.entries[i];
            card = card
                .child(div().text_color(rgb(p.warn)).child(if delete {
                    "从快捷命令移除此项？"
                } else if c.fill && serial {
                    "立即发送到串口，不追加换行"
                } else if c.fill {
                    "核对目标与命令 · 仅填入，不回车"
                } else {
                    "将直接执行，核对目标及全部内容"
                }))
                .child(
                    div()
                        .id("quick-review")
                        .min_h_0()
                        .max_h(px(245.))
                        .overflow_y_scroll()
                        .p_3()
                        .bg(rgb(p.canvas))
                        .rounded(px(crate::view::R_SM))
                        .font_family(fonts::mono())
                        .children(c.text.split('\n').enumerate().map(|(i, line)| {
                            div()
                                .whitespace_normal()
                                .child(format!("{:02}    {line}", i + 1))
                        })),
                )
                .child(div().flex().justify_end().child(btn(
                    1,
                    if delete {
                        "确认删除"
                    } else if c.fill && !serial {
                        "确认填入"
                    } else {
                        "确认发送"
                    },
                    Do::Approve,
                    true,
                )));
        } else if let Some((_, c, active)) = &q.edit {
            for (i, (title, value)) in [("名称", &c.name), ("分组", &c.group), ("命令", &c.text)]
                .into_iter()
                .enumerate()
            {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(56.)).child(title));
                if *active == i {
                    row = row.child(div().flex_1().min_w_0().child(self.hub_field(title, cx)));
                } else {
                    row =
                        row.child(
                            div()
                                .id(("command-field", i))
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .p_2()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .bg(rgb(p.surface))
                                .rounded(px(crate::view::R_SM))
                                .child(if value.is_empty() {
                                    format!("输入{title}")
                                } else {
                                    value.replace('\n', " ↵ ")
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.dispatch_command(Do::Field(i), cx)
                                })),
                        );
                }
                card = card.child(row);
            }
            card = card
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child("勿填凭证，高风险命令须确认"),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(btn(
                            3,
                            if c.fill && serial {
                                "✓ 不追加换行"
                            } else if c.fill {
                                "✓ 仅填入"
                            } else {
                                "发送并回车"
                            },
                            Do::Fill,
                            c.fill,
                        ))
                        .child(btn(
                            4,
                            if c.confirm {
                                "✓ 发送前确认"
                            } else {
                                "发送前确认"
                            },
                            Do::Confirm,
                            c.confirm,
                        ))
                        .child(div().flex_1())
                        .child(btn(5, "保存命令", Do::Save, true)),
                );
        } else if !q.damaged {
            let ids = self.command_choices();
            let selected = q.index.min(ids.len().saturating_sub(1));
            let mut list = div()
                .id("commands-list")
                .track_scroll(&q.scroll)
                .min_h_0()
                .max_h(px((h - 230.).clamp(48., 282.)))
                .overflow_y_scroll();
            if ids.is_empty() {
                list = list.child(
                    div()
                        .py_3()
                        .text_color(rgb(p.secondary))
                        .child("暂无匹配。可新建或导入仅填入的示例。"),
                );
            }
            for (pos, i) in ids.into_iter().enumerate() {
                let c = &q.book.entries[i];
                let active = pos == selected;
                let tag = if c.risky() {
                    "需确认"
                } else if c.fill && serial {
                    "不换行"
                } else if c.fill {
                    "填入"
                } else {
                    "发送"
                };
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .rounded(px(crate::view::R_SM))
                        .px_2()
                        .gap_2()
                        .when(active, |d| d.bg(rgb(p.active)))
                        .child(
                            div()
                                .id(("command-use", i))
                                .py_2()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .cursor_pointer()
                                .hover(move |d| d.text_color(rgb(p.accent)))
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .overflow_hidden()
                                        .child(format!(
                                            "{}   /   {}",
                                            if c.group.is_empty() {
                                                "未分组"
                                            } else {
                                                &c.group
                                            },
                                            c.name
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(fonts::mono())
                                        .text_color(rgb(p.secondary))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(c.text.replace('\n', " ↵ ")),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.dispatch_command(Do::Chosen(i), cx)
                                })),
                        )
                        .child(
                            div()
                                .text_color(rgb(if c.risky() { p.warn } else { p.secondary }))
                                .child(tag),
                        )
                        .child(btn(100 + 2 * i, "编辑", Do::Edit(i), false))
                        .child(btn(101 + 2 * i, "删除", Do::Delete(i), false)),
                );
            }
            let recall = self.tabs.get(self.active).and_then(|t| {
                if let Content::Shell(s) = &t.content {
                    s.recall_supported().then_some(s.recall.enabled)
                } else {
                    None
                }
            });
            card = card
                .child(self.hub_field("筛选名称、分组或命令", cx))
                .child(list)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_none()
                        .when_some(recall, |d, on| {
                            d.child(btn(
                                6,
                                if on {
                                    "关闭并清空历史"
                                } else {
                                    "启用历史搜索  Ctrl+R"
                                },
                                Do::Recall,
                                on,
                            ))
                        })
                        .child(div().flex_1())
                        .child(btn(7, "导入嵌入式示例", Do::Samples, false))
                        .child(btn(8, "新增   Ctrl+N", Do::New, true)),
                );
        }
        if !self.hub.error.is_empty() {
            card = card.child(div().text_color(rgb(p.error)).child(self.hub.error.clone()));
        }
        card
    }
}
