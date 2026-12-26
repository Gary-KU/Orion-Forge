use super::*;
use crate::view::gallery::PAGE_ORDER;

fn next_page(current: usize, back: bool) -> usize {
    let i = PAGE_ORDER.iter().position(|&p| p == current).unwrap_or(0);
    let n = PAGE_ORDER.len();
    PAGE_ORDER[(i + if back { n - 1 } else { 1 }) % n]
}

impl Workspace {
    pub(crate) fn focus_settings_search(&mut self, cx: &mut Context<Self>) {
        self.appearance.recording = None;
        self.appearance.font_editor = None;
        self.appearance.color_editor = None;
        self.appearance.controls.blur();
        self.appearance.search_focused = true;
        self.interaction.marked.clear();
        cx.notify();
    }

    pub(crate) fn append_settings_search(&mut self, text: &str) {
        let value = &mut self.appearance.search;
        if value.len().saturating_add(text.len()) <= 256 && !text.contains(char::is_control) {
            value.push_str(text);
            // A previous dark/light filter must not hide matching theme names.
            self.appearance.theme_filter = 0;
            self.appearance
                .results_scroll
                .set_offset(point(px(0.), px(0.)));
        }
    }

    pub(crate) fn settings_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let ctrl = m.control && !m.shift && !m.alt && !m.platform;
        if let Some(index) = self.appearance.recording {
            if k == "escape" {
                self.appearance.recording = None;
                self.appearance.error.clear();
            } else if event.is_held || matches!(k, "control" | "alt" | "shift" | "meta") {
            } else if !m.control || m.platform {
                self.appearance.error = "请按 Ctrl 加上新按键".into();
            } else {
                match self.keys.assign(index, k, m.shift, m.alt) {
                    Ok(()) => {
                        self.appearance.recording = None;
                        self.appearance.error.clear();
                        self.save_settings(cx);
                    }
                    Err(e) => self.appearance.error = e,
                }
            }
        } else if k == "tab" && m.control && !m.alt && !m.platform {
            self.style_choice(Choice::Page(next_page(self.appearance.page, m.shift)), cx);
        } else if ctrl && k == "z" {
            if !event.is_held {
                self.undo_settings(cx);
            }
        } else if ctrl && k == "f" {
            self.focus_settings_search(cx);
        } else if self.appearance.font_editor.is_some() || self.appearance.color_editor.is_some() {
            match k {
                "escape" => self.style_choice(
                    if self.appearance.font_editor.is_some() {
                        Choice::FontCancel
                    } else {
                        Choice::SelectionCancel
                    },
                    cx,
                ),
                "enter" => {
                    let choice = if let Some(editor) = self.appearance.font_editor {
                        Choice::FontCommit(editor)
                    } else if let Some(part) = self.appearance.color_editor {
                        Choice::SelectionCommit(part)
                    } else {
                        unreachable!()
                    };
                    self.style_choice(choice, cx);
                }
                "backspace" => {
                    if let Some(prompt) = &mut self.prompt {
                        prompt.value.pop();
                    }
                }
                "v" if ctrl => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                        && let Some(prompt) = &mut self.prompt
                        && prompt.value.len().saturating_add(text.len()) <= 1024
                    {
                        prompt.value.push_str(&text);
                    }
                }
                _ => return,
            }
        } else if k == "escape" {
            if !event.is_held {
                self.close_settings(cx);
            }
        } else if self.settings_navigation(event, cx) {
            return;
        } else if self.appearance.search_focused {
            match k {
                "backspace" => {
                    self.appearance.search.pop();
                    self.appearance
                        .results_scroll
                        .set_offset(point(px(0.), px(0.)));
                }
                "v" if ctrl => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.append_settings_search(&text);
                    }
                }
                "enter" if self.appearance.search.is_empty() => {
                    self.appearance.search_focused = false
                }
                _ => return, // GPUI delivers committed text through the IME input handler.
            }
        } else if self.appearance.controls.focused() || !self.appearance.search.is_empty() {
            cx.stop_propagation();
            return;
        } else if self.appearance.log_editor
            && k == "enter"
            && self.prompt.as_ref().is_some_and(|p| !p.value.is_empty())
        {
            self.style_choice(Choice::Log(Log::Add), cx);
        } else if (self.appearance.page == 2 || self.appearance.log_editor) && k == "backspace" {
            if let Some(p) = &mut self.prompt {
                p.value.pop();
            }
        } else if (self.appearance.page == 2 || self.appearance.log_editor) && k != "enter" {
            return;
        } else if self.appearance.search.is_empty() {
            self.appearance_key(k, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::{PAGE_ORDER, next_page};
    #[test]
    fn tab_round_trip_includes_every_visible_category() {
        for (i, &p) in PAGE_ORDER.iter().enumerate() {
            assert_eq!(next_page(p, false), PAGE_ORDER[(i + 1) % PAGE_ORDER.len()]);
            assert_eq!(next_page(next_page(p, true), false), p);
        }
    }
}
