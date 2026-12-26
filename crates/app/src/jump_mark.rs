//! Transient definition feedback. Never create an editable selection.
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    stamp: (u64, usize, usize),
    pub start: usize,
    pub end: usize,
}

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

impl Editor {
    pub(crate) fn mark_definition(&mut self, name: Option<&str>) {
        let (row, col) = self.doc.cursor();
        let (start, end) = if let Some(name) = name {
            // Remote indexes give a one-based line and a name but no column.
            // Only scan the destination row, once, and reject partial identifiers.
            let line = self.doc.line(row);
            let found = (!name.is_empty())
                .then(|| {
                    line.match_indices(name).find(|(i, _)| {
                        !line[..*i].chars().next_back().is_some_and(identifier)
                            && !line[*i + name.len()..]
                                .chars()
                                .next()
                                .is_some_and(identifier)
                    })
                })
                .flatten();
            if let Some((i, _)) = found {
                let start = line[..i].chars().count();
                self.doc.set_cursor(row, start);
                (start, start + name.chars().count())
            } else {
                (col, col)
            }
        } else {
            let mut start = 0;
            let mut end = col;
            let mut chars = self.doc.line_chars_from(row, col).peekable();
            let css = chars.peek() == Some(&'-');
            let word = |c: char| identifier(c) || (css && c == '-');
            if chars.peek().is_some_and(|c| word(*c)) {
                for (i, c) in self.doc.line_chars(row).take(col).enumerate() {
                    if !word(c) {
                        start = i + 1;
                    }
                }
                end += chars.take_while(|c| word(*c)).count();
            } else {
                start = col;
            }
            (start, end)
        };
        self.jump_mark = Some(Mark {
            stamp: self.doc.stamp(),
            start,
            end,
        });
    }

    pub(crate) fn visible_mark(&self) -> Option<Mark> {
        self.jump_mark.filter(|m| m.stamp == self.doc.stamp())
    }
}

impl Workspace {
    pub(crate) fn clear_jump_mark(&mut self) -> bool {
        if let Some(Content::Code(ed)) = self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            ed.jump_mark.take().is_some()
        } else {
            false
        }
    }
    pub(crate) fn bind_jump_mark(&mut self, root: Div, cx: &mut Context<Self>) -> Div {
        let Some(Content::Code(ed)) = self.tabs.get_mut(self.active).map(|t| &mut t.content) else {
            return root;
        };
        ed.jump_mark = ed.visible_mark();
        if ed.jump_mark.is_none() {
            return root;
        }
        // Capture before a child consumes the event, even at a scroll boundary.
        let clear = cx.listener(|s, _: &(), _, cx| {
            if s.clear_jump_mark() {
                cx.notify();
            }
        });
        root.child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let clear = Rc::new(clear);
                    let click = clear.clone();
                    window.on_mouse_event::<MouseDownEvent>(move |e, phase, w, cx| {
                        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                            click(&(), w, cx);
                        }
                    });
                    window.on_mouse_event::<ScrollWheelEvent>(move |_, phase, w, cx| {
                        if phase == DispatchPhase::Capture {
                            clear(&(), w, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
