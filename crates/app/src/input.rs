use super::*;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

pub(crate) fn cell_width(c: char) -> usize {
    if c == '\t' { 4 } else { c.width().unwrap_or(0) }
}
pub(crate) fn columns(line: &str, n: usize) -> usize {
    line.chars().take(n).map(cell_width).sum()
}
impl Editor {
    pub fn reveal(&mut self, grid: (u16, u16)) {
        let (r, c) = self.doc.cursor();
        let x: usize = self.doc.line_chars(r).take(c).map(cell_width).sum();
        self.top = self.top.min(r).max((r + 1).saturating_sub(grid.1 as usize));
        self.left = self
            .left
            .min(x)
            .max((x + 8).saturating_sub(grid.0 as usize));
    }
}
fn special(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "enter" => b"\r",
        "tab" => b"\t",
        "escape" => b"\x1b",
        "backspace" => b"\x7f",
        "delete" => b"\x1b[3~",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "insert" => b"\x1b[2~",
        "f1" => b"\x1bOP",
        "f2" => b"\x1bOQ",
        "f3" => b"\x1bOR",
        "f4" => b"\x1bOS",
        "f5" => b"\x1b[15~",
        "f6" => b"\x1b[17~",
        "f7" => b"\x1b[18~",
        "f8" => b"\x1b[19~",
        "f9" => b"\x1b[20~",
        "f10" => b"\x1b[21~",
        "f11" => b"\x1b[23~",
        "f12" => b"\x1b[24~",
        _ => return None,
    })
}
fn selected_text(frame: &Frame, from: (usize, usize), to: (usize, usize)) -> String {
    let (a, b) = (from.min(to), from.max(to));
    let mut rows = Vec::new();
    for (i, row) in frame.lines.iter().enumerate().take(b.0 + 1).skip(a.0) {
        let mut x = 0;
        let mut text = String::new();
        for run in row {
            for ch in run.text.chars() {
                if (i, x) >= a && (i, x) < b {
                    text.push(ch);
                }
                x += cell_width(ch);
            }
        }
        rows.push(text.trim_end().to_owned());
    }
    rows.join("\r\n")
}
impl Workspace {
    pub fn insert(&mut self, text: &str) {
        if self.picker.is_some() {
            return;
        }
        if let Some(p) = &mut self.prompt {
            if matches!(
                p.mode,
                Mode::AddSsh
                    | Mode::AddSftp
                    | Mode::Browse
                    | Mode::AgentSearch(_)
                    | Mode::Mkdir(_)
                    | Mode::Ssh
                    | Mode::Sftp
                    | Mode::Find
                    | Mode::Search
                    | Mode::Serial
                    | Mode::Telnet
                    | Mode::Hex
            ) && !text.contains(char::is_control)
                && p.value.len() + text.len() <= 1024
            {
                p.value.push_str(text);
            }
            return;
        }
        self.selection = None;
        match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Shell(s)) => {
                if !s.term.send(text.as_bytes()) {
                    self.status = "终端忙或已退出，输入未发送".into()
                }
            }
            Some(Content::Code(e)) => {
                e.doc.insert(text);
                e.reveal(self.grid);
            }
            _ => {}
        }
    }
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(Tab {
            content: Content::Shell(s),
            ..
        }) = self.tabs.get(self.active)
        {
            let text = if let Some((a, b)) = self.selection.filter(|(a, b)| a != b) {
                selected_text(&s.frame, a, b)
            } else {
                selected_text(&s.frame, (0, 0), (s.frame.lines.len(), 0))
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text.trim_end().into()));
            self.status = "已复制终端文本".into();
        }
    }
    pub fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let editor = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        );
        if m.alt && k == "f4" {
            return;
        }
        if k == "f5" && m.shift && self.debugger.active() {
            self.end_debug();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.picker.is_some() {
            self.picker_key(k, cx);
            cx.stop_propagation();
            return;
        }
        if self.operation.is_some() && k == "escape" {
            self.dismiss();
            self.status.clear();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if m.control && k == "v" && (m.shift || editor || self.prompt.is_some()) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                if text.len() > 1024 * 1024 {
                    self.status = "粘贴上限为 1 MiB".into();
                } else if !editor && self.prompt.is_none() && text.contains(char::is_control) {
                    self.prompt = Some(Prompt {
                        mode: Mode::Paste,
                        value: text,
                    });
                } else {
                    self.insert(&text);
                }
            }
        } else if self.prompt.is_some() {
            match k {
                "escape" => {
                    if let Some(Prompt {
                        mode:
                            Mode::Upload(_, _, picker) | Mode::Mkdir(picker) | Mode::AgentSearch(picker),
                        ..
                    }) = self.prompt.take()
                    {
                        self.picker = Some(*picker);
                    }
                }
                "enter" => self.submit(cx),
                "backspace" => {
                    if let Some(p) = &mut self.prompt
                        && !matches!(
                            p.mode,
                            Mode::Discard
                                | Mode::Paste
                                | Mode::DeleteProfile
                                | Mode::Restore(_)
                                | Mode::Publish
                                | Mode::Upload(..)
                        )
                    {
                        p.value.pop();
                    }
                }
                _ => return,
            }
        } else if editor && k == "f5" {
            self.act(
                if m.shift {
                    Action::EndDebug
                } else {
                    Action::Debug
                },
                cx,
            );
        } else if editor && k == "f9" {
            self.act(
                if m.shift {
                    Action::ClearBreakpoints
                } else {
                    Action::Breakpoint
                },
                cx,
            );
        } else if editor && k == "f10" {
            self.act(Action::Step, cx);
        } else if editor && m.alt && k == "left" {
            self.act(Action::Back, cx);
        } else if editor && k == "f12" {
            self.act(
                if m.shift {
                    Action::References
                } else {
                    Action::Definition
                },
                cx,
            );
        } else if m.control && (m.shift || editor || matches!(k, "o" | "tab")) {
            match k {
                "pageup" | "pagedown" | "home" | "end" if editor => self.move_page(k, cx),
                "t" => self.act(self.new_terminal(), cx),
                "w" => self.act(Action::Close, cx),
                "o" => self.act(Action::Open, cx),
                "space" if editor => self.act(Action::Complete, cx),
                "s" if editor && m.shift => self.act(Action::SaveCopy, cx),
                "s" if editor => self.act(Action::Save, cx),
                "f" if m.shift => self.act(Action::Search, cx),
                "f" if editor => self.act(Action::Find, cx),
                "c" if !editor => self.act(Action::Copy, cx),
                "tab" if !self.tabs.is_empty() => self.select((self.active + 1) % self.tabs.len()),
                "z" | "y" if editor => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        if k == "y" || m.shift {
                            e.doc.redo()
                        } else {
                            e.doc.undo()
                        }
                        e.reveal(self.grid);
                    }
                }
                _ => return,
            }
        } else if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Shell(s) => {
                    let ctrl;
                    let data = if m.control && k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic()
                    {
                        ctrl = [k.as_bytes()[0] & 31];
                        &ctrl[..]
                    } else if let Some(bytes) = special(k) {
                        bytes
                    } else {
                        return;
                    };
                    self.selection = None;
                    if !s.term.send(data) {
                        self.status = "终端忙或已退出".into();
                    }
                }
                Content::Code(e) => {
                    let (row, _) = e.doc.cursor();
                    match k {
                        "left" => e.doc.move_by(-1, 0),
                        "right" => e.doc.move_by(1, 0),
                        "up" => e.doc.move_by(0, -1),
                        "down" => e.doc.move_by(0, 1),
                        "pageup" => e.doc.move_by(0, -(self.grid.1 as i32)),
                        "pagedown" => e.doc.move_by(0, self.grid.1.into()),
                        "home" => e.doc.set_cursor(row, 0),
                        "end" => e.doc.set_cursor(row, usize::MAX),
                        "backspace" => e.doc.backspace(),
                        "delete" => e.doc.delete(),
                        "enter" => e.doc.insert("\n"),
                        "tab" => e.doc.insert("    "),
                        _ => return,
                    }
                    e.reveal(self.grid);
                }
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn coordinates(&self, pos: Point<Pixels>) -> (usize, usize) {
        let row = (f32::from(pos.y - self.origin.y) / view::H) as usize;
        let col = (f32::from(pos.x - self.origin.x) / view::W).round() as usize;
        (
            row.min(self.grid.1.saturating_sub(1) as usize),
            col.min(self.grid.0 as usize),
        )
    }
    pub fn click_grid(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        if self.prompt.is_some() || self.picker.is_some() {
            return;
        }
        let (y, x) = self.coordinates(e.position);
        if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Code(ed) => {
                    let r = (y + ed.top).min(ed.doc.line_count() - 1);
                    let col = x.saturating_sub(7) + ed.left;
                    let mut width = 0;
                    let offset = ed
                        .doc
                        .line(r)
                        .chars()
                        .take_while(|&c| {
                            width += cell_width(c);
                            width <= col
                        })
                        .count();
                    ed.doc.set_cursor(r, offset);
                }
                Content::Shell(_) => self.selection = Some(((y, x), (y, x))),
            }
            cx.notify();
        }
    }
    pub fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.dragging()
            && let Some((a, b)) = self.selection
        {
            let end = self.coordinates(e.position);
            if end != b {
                self.selection = Some((a, end));
                cx.notify();
            }
        }
    }
    pub fn wheel(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.picker {
            let y = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
            if y > 0. {
                p.selected = p.selected.saturating_sub(1)
            } else {
                p.selected = (p.selected + 1).min(p.len().saturating_sub(1));
            }
            cx.notify();
            return;
        }
        let d = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
        if d == 0. {
            return;
        }
        let lines = (d / H_SCROLL).abs().ceil() as i32 * d.signum() as i32;
        if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Shell(s) => {
                    s.term.scroll(lines);
                    self.selection = None;
                }
                Content::Code(ed) => {
                    ed.top = ed
                        .top
                        .saturating_add_signed(-(lines as isize))
                        .min(ed.doc.line_count().saturating_sub(self.grid.1 as usize))
                }
            }
            cx.notify();
        }
    }
}
const H_SCROLL: f32 = 20.;
// GPUI on Windows routes committed WM_CHAR and IME results here. Preedit
// text must never be sent to a shell until the input method commits it.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text: Vec<u16> = self.marked.encode_utf16().collect();
        let slice = text.get(r.clone())?;
        *actual = Some(r);
        String::from_utf16(slice).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        if self.welcome.is_none() && !text.is_empty() && !text.contains(char::is_control) {
            self.insert(text);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.welcome.is_some() {
            return;
        }
        self.marked = text.into();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.ime)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, selected_text, special};
    #[test]
    fn copy_backwards_across_wide_text() {
        let frame = Frame {
            lines: vec![vec![forge_terminal::Run {
                text: "A中B".into(),
                fg: 0,
                bg: 0,
            }]],
            cursor: None,
            exited: false,
        };
        assert_eq!(selected_text(&frame, (0, 3), (0, 1)), "中");
    }
    #[test]
    fn special_keys() {
        assert_eq!(special("up"), Some(&b"\x1b[A"[..]));
        assert_eq!(special("a"), None);
    }
}
