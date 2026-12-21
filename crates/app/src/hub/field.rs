//! A single-line editor for SSH names, destinations and list filters.
//! The prompt stores only committed text. Caret offsets are UTF-8 byte indices.
use super::*;
use std::cell::RefCell;
use unicode_segmentation::UnicodeSegmentation;

const LIMIT: usize = 1024;
const LINE: f32 = fonts::FIELD_LINE;

fn floor(value: &str, offset: usize) -> usize {
    if offset >= value.len() {
        return value.len();
    }
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i <= offset)
        .last()
        .unwrap_or(0)
}

fn next(value: &str, offset: usize) -> usize {
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|&i| i > offset)
        .unwrap_or(value.len())
}

fn edit(value: &mut String, caret: &mut usize, selected: &mut bool, key: &str) {
    let at = floor(value, *caret);
    let left = floor(value, at.saturating_sub(1));
    let right = next(value, at);
    *caret = match key {
        "home" => 0,
        "end" => value.len(),
        "left" => {
            if *selected {
                0
            } else {
                left
            }
        }
        "right" => {
            if *selected {
                value.len()
            } else {
                right
            }
        }
        "backspace" | "delete" if *selected => {
            value.clear();
            0
        }
        "backspace" => {
            value.replace_range(left..at, "");
            floor(value, left)
        }
        "delete" => {
            value.replace_range(at..right, "");
            floor(value, at)
        }
        _ => return,
    };
    *selected = false;
}

fn insert(
    value: &mut String,
    caret: &mut usize,
    selected: &mut bool,
    text: &str,
) -> Result<(), &'static str> {
    if text.is_empty() {
        return Ok(());
    }
    let kept = if *selected { 0 } else { value.len() };
    if text.len() > LIMIT.saturating_sub(kept) {
        return Err("输入过长，最多 1024 字节");
    }
    if text.chars().any(|c| {
        c.is_control()
            || matches!(c,
        '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return Err("请输入单行文本，不能含控制字符");
    }
    if *selected {
        value.clear();
    }
    let at = floor(value, *caret);
    value.insert_str(at, text);
    *selected = false;
    // The new text and the old suffix can form a single grapheme.
    *caret = next(value, at + text.len() - 1);
    Ok(())
}

fn menu_step(
    index: usize,
    count: usize,
    down: bool,
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    (1..=count)
        .map(|n| (index.min(count - 1) + if down { n } else { count - n }) % count)
        .find(|&i| enabled(i))
}

impl Workspace {
    pub(crate) fn hub_insert(&mut self, text: &str) {
        if matches!(self.hub.page, Page::History(_)) {
            self.hub.menu_index = 0;
        }
        let normalized;
        let text = if matches!(self.hub.page, Page::Commands) {
            if self.hub.shortcuts.blocked() {
                return;
            }
            self.hub.shortcuts.index = 0;
            normalized = text.replace("\r\n", "\n").replace(['\r', '\n'], "↵");
            &normalized
        } else {
            text
        };
        if self.hub.busy
            || matches!(
                self.hub.page,
                Page::Guide | Page::Menu { .. } | Page::Confirm(_)
            )
        {
            return;
        }
        let Some(Prompt {
            mode: Mode::Hub,
            value,
        }) = self.prompt.as_mut()
        else {
            return;
        };
        self.hub.error = insert(value, &mut self.hub.caret, &mut self.hub.selected, text)
            .err()
            .unwrap_or_default()
            .to_owned();
    }

    pub(crate) fn hub_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.marked.is_empty() {
            // Let the input method confirm or dismiss its candidate first.
            // No workspace or terminal actions may run during composition.
            return;
        }
        if matches!(self.hub.page, Page::History(_)) && self.history_key(event, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.hub.page, Page::Commands) && self.command_key(event, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.hub.page, Page::Guide) {
            if matches!(key, "escape" | "f1") && !event.is_held {
                self.close_hub();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            self.hub_action(Op::Cancel, cx);
        } else if key == "enter" {
            if m.shift && matches!(self.hub.page, Page::Query { .. }) {
                self.hub_action(Op::Search(SearchAction::Previous), cx);
            } else if !event.is_held && !m.control && !m.alt && !m.platform && !m.shift {
                self.accept_hub(cx);
            }
        } else if let Page::Menu { kind, .. } = &self.hub.page {
            if matches!(key, "up" | "down") {
                let items = self.menu_items(kind);
                if let Some(i) = menu_step(self.hub.menu_index, items.len(), key == "down", |i| {
                    items[i].enabled
                }) {
                    self.hub.menu_index = i;
                }
            }
        } else if self.hub.busy || matches!(self.hub.page, Page::Confirm(_)) {
            cx.stop_propagation();
            return;
        } else if key == "tab" {
            if let Page::Edit { address, .. }
            | Page::Query {
                address,
                replace: true,
                ..
            } = &self.hub.page
            {
                self.hub_action(Op::Field(!*address), cx);
                self.hub.error.clear();
            }
        } else if let Some(Prompt {
            mode: Mode::Hub,
            value,
        }) = self.prompt.as_mut()
        {
            let accel = (m.control || m.platform) && !m.alt;
            match key {
                "a" if accel => {
                    self.hub.selected = !value.is_empty();
                    self.hub.caret = value.len();
                }
                "c" | "x" if accel => {
                    if self.hub.selected {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        if key == "x" {
                            value.clear();
                            self.hub.selected = false;
                            self.hub.caret = 0;
                            self.hub.error.clear();
                        }
                    }
                }
                "v" if accel => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.hub_insert(&text);
                    }
                }
                "home" | "end" | "left" | "right" | "backspace" | "delete" => {
                    edit(value, &mut self.hub.caret, &mut self.hub.selected, key);
                    self.hub.error.clear();
                }
                // Printable text arrives only through the GPUI input handler.
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn hub_field(&self, hint: &'static str, cx: &Context<Self>) -> Div {
        let skin = self.theme.palette();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let value = self.prompt.as_ref().map_or("", |p| p.value.as_str());
        let empty = value.is_empty() && self.marked.is_empty();
        let selected = self.hub.selected && !value.is_empty();
        let caret = floor(value, self.hub.caret);
        let start = if selected && !self.marked.is_empty() {
            0
        } else {
            caret
        };
        let end = start + self.marked.len();
        let text = if empty {
            hint.to_owned()
        } else if selected && !self.marked.is_empty() {
            self.marked.clone()
        } else {
            format!("{}{}{}", &value[..caret], self.marked, &value[caret..])
        };
        // Match hit testing to the exact glyph advances and horizontal scroll
        // used by this paint. No second shaping pass or global geometry state.
        let hit = Rc::new(RefCell::new(None));
        let painted = hit.clone();
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty { skin.secondary } else { skin.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.into(),
                    px(fonts::FIELD_SIZE),
                    &[run],
                    None,
                );
                let advance = line.x_for_index(end);
                let inset = (advance + px(3.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let y = bounds.top();
                let cursor =
                    Bounds::new(point(x + advance, y + px(1.)), size(px(1.5), px(LINE - 2.)));
                if selected && start == end {
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(line.width, px(LINE))),
                        rgba(skin.soft),
                    ));
                }
                if end > start {
                    let at = line.x_for_index(start);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(x + at, y + px(LINE - 1.)),
                            size((advance - at).max(px(1.)), px(1.)),
                        ),
                        rgb(skin.accent),
                    ));
                }
                let _ = line.paint(
                    point(x + if empty { px(4.) } else { px(0.) }, y),
                    px(LINE),
                    window,
                    cx,
                );
                window.paint_quad(fill(cursor, rgb(skin.accent)));
                entity.update(cx, |s, _| s.ime = cursor);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                *painted.borrow_mut() = Some((x, line));
            },
        )
        .w_full()
        .h(px(LINE));
        div()
            .flex()
            .items_center()
            .bg(rgb(skin.canvas))
            .border_1()
            .border_color(rgb(skin.accent))
            .rounded(px(6.))
            .h(px(40.))
            .px(px(12.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus);
                    cx.stop_propagation();
                    if !s.marked.is_empty() || s.hub.busy {
                        return;
                    }
                    let Some(Prompt {
                        mode: Mode::Hub,
                        value,
                    }) = s.prompt.as_ref()
                    else {
                        return;
                    };
                    if let Some((x, line)) = hit.borrow().as_ref() {
                        s.hub.selected = e.click_count > 1 && !value.is_empty();
                        s.hub.caret = if s.hub.selected {
                            value.len()
                        } else {
                            floor(value, line.closest_index_for_x(e.position.x - *x))
                        };
                        cx.notify();
                    }
                }),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, edit, insert, menu_step};

    #[test]
    fn editing_preserves_graphemes_and_fixes_misaligned_offsets() {
        let mut value = String::from("a界e\u{301}👩‍💻!");
        let mut caret = 2;
        let mut selected = false;
        edit(&mut value, &mut caret, &mut selected, "right");
        assert_eq!(&value[..caret], "a界");
        edit(&mut value, &mut caret, &mut selected, "delete");
        assert_eq!(value, "a界👩‍💻!");
        edit(&mut value, &mut caret, &mut selected, "right");
        edit(&mut value, &mut caret, &mut selected, "backspace");
        assert_eq!(value, "a界!");
        insert(&mut value, &mut caret, &mut selected, "名称").unwrap();
        assert_eq!(value, "a界名称!");
        assert_eq!(&value[..caret], "a界名称");
        edit(&mut value, &mut caret, &mut selected, "home");
        edit(&mut value, &mut caret, &mut selected, "backspace");
        assert_eq!(caret, 0);
        edit(&mut value, &mut caret, &mut selected, "end");
        assert_eq!(caret, value.len());
    }

    #[test]
    fn bad_paste_preserves_selection_until_valid_replacement() {
        let mut value = String::from("build");
        let mut caret = value.len();
        let mut selected = true;
        for text in [
            "host\nrun",
            "host\tname",
            "x\u{202e}y",
            &"x".repeat(LIMIT + 1),
        ] {
            assert!(insert(&mut value, &mut caret, &mut selected, text).is_err());
            assert_eq!(value, "build");
            assert!(selected);
        }
        insert(&mut value, &mut caret, &mut selected, "user@host").unwrap();
        assert_eq!(value, "user@host");
        assert_eq!(caret, value.len());
        assert!(!selected);
    }

    #[test]
    fn menu_wraps_and_never_selects_unavailable_commands() {
        assert_eq!(menu_step(0, 0, true, |_| true), None);
        assert_eq!(menu_step(1, 3, false, |_| false), None);
        assert_eq!(menu_step(0, 4, false, |i| i != 3), Some(2));
        assert_eq!(menu_step(2, 4, true, |i| i == 1), Some(1));
    }
}
