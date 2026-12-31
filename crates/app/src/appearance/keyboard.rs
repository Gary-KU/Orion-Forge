use super::*;
use crate::view::gallery::PAGE_ORDER;

fn next_page(current: usize, back: bool) -> usize {
    let i = PAGE_ORDER.iter().position(|&p| p == current).unwrap_or(0);
    let n = PAGE_ORDER.len();
    PAGE_ORDER[(i + if back { n - 1 } else { 1 }) % n]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyContext {
    recording: bool,
    font_editor: bool,
    color_editor: bool,
    search_focused: bool,
    has_search: bool,
    log_editor: bool,
    log_palette: bool,
    log_editing: bool,
    duration_picker: bool,
    controls_focused: bool,
    page: usize,
    has_prompt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeAction {
    FontCancel,
    SelectionCancel,
    LogCancelColor,
    LogCancelEdit,
    LogClearInput,
    LogExit,
    CloseDurationPicker,
    ClearSearch,
    ClearHotkeyFilter,
    CloseSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreeditAction {
    Proceed,
    CancelPreedit,
    PassToIme,
}

const CAPTURE_HINT: &str =
    "请按 F1–F12（可选 Shift/Alt/Ctrl），或 Ctrl 加字母/数字/标点；按 Backspace 解绑";

fn is_function_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.len() < 2 || bytes.len() > 3 || !bytes[0].eq_ignore_ascii_case(&b'f') {
        return false;
    }
    matches!(&bytes[1..], [b'1'..=b'9'] | [b'1', b'0'..=b'2'])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureAction {
    Ignore,
    Cancel,
    Clear,
    Assign { ctrl: bool, shift: bool, alt: bool },
    InvalidHint,
}

fn resolve_capture_key(key: &str, m: Modifiers, is_held: bool) -> CaptureAction {
    if key == "escape" && !m.modified() {
        if is_held {
            CaptureAction::Ignore
        } else {
            CaptureAction::Cancel
        }
    } else if matches!(key, "backspace" | "delete") && !m.modified() {
        if is_held {
            CaptureAction::Ignore
        } else {
            CaptureAction::Clear
        }
    } else if is_held || matches!(key, "control" | "alt" | "shift" | "meta") {
        CaptureAction::Ignore
    } else if is_function_key(key) {
        if m.platform {
            CaptureAction::InvalidHint
        } else {
            CaptureAction::Assign {
                ctrl: m.control,
                shift: m.shift,
                alt: m.alt,
            }
        }
    } else if !m.control || m.platform {
        CaptureAction::InvalidHint
    } else {
        CaptureAction::Assign {
            ctrl: true,
            shift: m.shift,
            alt: m.alt,
        }
    }
}

/// While an IME composition is active, bare `Esc` clears preedit without
/// closing the settings sheet, and every other key stays with the IME.
fn resolve_preedit(marked: &str, key: &str, modifiers: Modifiers) -> PreeditAction {
    if marked.is_empty() {
        PreeditAction::Proceed
    } else if key == "escape" && !modifiers.modified() {
        PreeditAction::CancelPreedit
    } else {
        PreeditAction::PassToIme
    }
}

/// Global `Ctrl+Z` rollback must not hijack active text sub-inputs or recording.
fn blocks_global_undo(ctx: KeyContext) -> bool {
    ctx.recording
        || ctx.font_editor
        || ctx.color_editor
        || ctx.search_focused
        || (ctx.log_editor
            && (ctx.log_palette || ctx.log_editing || (!ctx.controls_focused && ctx.has_prompt)))
        || (ctx.page == 2 && !ctx.controls_focused && ctx.has_prompt)
}

/// Resolve `Esc` progressively from the innermost active sub-editor/filter outward.
fn resolve_escape(ctx: KeyContext) -> EscapeAction {
    if ctx.font_editor {
        EscapeAction::FontCancel
    } else if ctx.color_editor {
        EscapeAction::SelectionCancel
    } else if ctx.log_editor {
        if ctx.log_palette {
            EscapeAction::LogCancelColor
        } else if ctx.log_editing {
            EscapeAction::LogCancelEdit
        } else if ctx.has_prompt {
            EscapeAction::LogClearInput
        } else {
            EscapeAction::LogExit
        }
    } else if ctx.duration_picker {
        EscapeAction::CloseDurationPicker
    } else if ctx.search_focused || ctx.has_search {
        EscapeAction::ClearSearch
    } else if ctx.page == 2 && ctx.has_prompt {
        EscapeAction::ClearHotkeyFilter
    } else {
        EscapeAction::CloseSettings
    }
}

impl Workspace {
    fn settings_key_context(&self) -> KeyContext {
        let a = &self.appearance;
        KeyContext {
            recording: a.recording.is_some(),
            font_editor: a.font_editor.is_some(),
            color_editor: a.color_editor.is_some(),
            search_focused: a.search_focused,
            has_search: !a.search.is_empty(),
            log_editor: a.log_editor,
            log_palette: a.rule_editor.palette.is_some(),
            log_editing: a.rule_editor.editing.is_some(),
            duration_picker: a.duration_picker.is_some(),
            controls_focused: a.controls.focused(),
            page: a.page,
            has_prompt: self.prompt.as_ref().is_some_and(|p| !p.value.is_empty()),
        }
    }

    fn escape_settings(&mut self, cx: &mut Context<Self>) {
        match resolve_escape(self.settings_key_context()) {
            EscapeAction::FontCancel => self.style_choice(Choice::FontCancel, cx),
            EscapeAction::SelectionCancel => self.style_choice(Choice::SelectionCancel, cx),
            EscapeAction::LogCancelColor => self.style_choice(Choice::Log(Log::CancelColor), cx),
            EscapeAction::LogCancelEdit => self.style_choice(Choice::Log(Log::CancelEdit), cx),
            EscapeAction::LogClearInput => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.value.clear();
                }
                self.interaction.marked.clear();
            }
            EscapeAction::LogExit => self.style_choice(Choice::Page(3), cx),
            EscapeAction::CloseDurationPicker => {
                self.appearance.duration_picker = None;
            }
            EscapeAction::ClearSearch => {
                self.appearance.search.clear();
                self.appearance.search_focused = false;
                self.appearance.controls.blur();
                self.interaction.marked.clear();
                self.appearance
                    .results_scroll
                    .set_offset(point(px(0.), px(0.)));
            }
            EscapeAction::ClearHotkeyFilter => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.value.clear();
                }
                self.interaction.marked.clear();
                self.appearance.error.clear();
            }
            EscapeAction::CloseSettings => self.close_settings(cx),
        }
    }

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
        match resolve_preedit(&self.interaction.marked, k, m) {
            PreeditAction::Proceed => {}
            PreeditAction::CancelPreedit => {
                self.interaction.marked.clear();
                cx.notify();
                cx.stop_propagation();
                return;
            }
            PreeditAction::PassToIme => return,
        }
        let ctrl = m.control && !m.shift && !m.alt && !m.platform;
        if let Some(index) = self.appearance.recording {
            match resolve_capture_key(k, m, event.is_held) {
                CaptureAction::Ignore => {}
                CaptureAction::Cancel => {
                    self.appearance.recording = None;
                    self.appearance.error.clear();
                }
                CaptureAction::Clear => match self.keys.clear(index) {
                    Ok(()) => {
                        let name = crate::bindings::COMMANDS
                            .get(index)
                            .map_or("", |&(name, _)| name);
                        self.appearance.recording = None;
                        self.appearance.error.clear();
                        self.appearance.notice =
                            format!("已清除「{name}」快捷键（可按还原恢复默认）");
                        self.save_settings(cx);
                    }
                    Err(e) => self.appearance.error = e,
                },
                CaptureAction::InvalidHint => {
                    self.appearance.error = CAPTURE_HINT.into();
                }
                CaptureAction::Assign { ctrl, shift, alt } => {
                    match self.keys.assign_chord(index, k, ctrl, shift, alt) {
                        Ok(()) => {
                            self.appearance.recording = None;
                            self.appearance.error.clear();
                            self.appearance.notice.clear();
                            self.save_settings(cx);
                        }
                        Err(e) => self.appearance.error = e,
                    }
                }
            }
        } else if k == "tab" && m.control && !m.alt && !m.platform {
            self.style_choice(Choice::Page(next_page(self.appearance.page, m.shift)), cx);
        } else if ctrl && k == "z" {
            if blocks_global_undo(self.settings_key_context()) {
                cx.stop_propagation();
                return;
            }
            if !event.is_held {
                self.undo_settings(cx);
            }
        } else if ctrl && k == "f" {
            self.focus_settings_search(cx);
        } else if k == "escape" {
            if !event.is_held {
                self.escape_settings(cx);
            }
        } else if self.appearance.font_editor.is_some() || self.appearance.color_editor.is_some() {
            match k {
                "enter" => {
                    if let Some(editor) = self.appearance.font_editor {
                        self.style_choice(Choice::FontCommit(editor), cx);
                    } else if let Some(part) = self.appearance.color_editor {
                        self.style_choice(Choice::SelectionCommit(part), cx);
                    }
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
    use super::{
        CaptureAction, EscapeAction, KeyContext, Modifiers, PAGE_ORDER, PreeditAction,
        blocks_global_undo, is_function_key, next_page, resolve_capture_key, resolve_escape,
        resolve_preedit,
    };

    fn idle_ctx() -> KeyContext {
        KeyContext {
            recording: false,
            font_editor: false,
            color_editor: false,
            search_focused: false,
            has_search: false,
            log_editor: false,
            log_palette: false,
            log_editing: false,
            duration_picker: false,
            controls_focused: false,
            page: 0,
            has_prompt: false,
        }
    }

    #[test]
    fn tab_round_trip_includes_every_visible_category() {
        for (i, &p) in PAGE_ORDER.iter().enumerate() {
            assert_eq!(next_page(p, false), PAGE_ORDER[(i + 1) % PAGE_ORDER.len()]);
            assert_eq!(next_page(next_page(p, true), false), p);
        }
    }

    #[test]
    fn global_undo_is_blocked_in_active_sub_inputs() {
        let base = idle_ctx();
        assert!(!blocks_global_undo(base));
        assert!(blocks_global_undo(KeyContext {
            recording: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            font_editor: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            color_editor: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            search_focused: true,
            ..base
        }));
        assert!(!blocks_global_undo(KeyContext {
            log_editor: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            log_editor: true,
            has_prompt: true,
            ..base
        }));
        assert!(!blocks_global_undo(KeyContext {
            log_editor: true,
            controls_focused: true,
            has_prompt: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            log_editor: true,
            log_palette: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            log_editor: true,
            controls_focused: true,
            log_editing: true,
            ..base
        }));
        assert!(blocks_global_undo(KeyContext {
            page: 2,
            has_prompt: true,
            ..base
        }));
        assert!(!blocks_global_undo(KeyContext {
            page: 2,
            has_prompt: false,
            ..base
        }));
    }

    #[test]
    fn escape_dismisses_nested_layers_before_closing_sheet() {
        let base = idle_ctx();
        assert_eq!(resolve_escape(base), EscapeAction::CloseSettings);
        assert_eq!(
            resolve_escape(KeyContext {
                font_editor: true,
                search_focused: true,
                ..base
            }),
            EscapeAction::FontCancel
        );
        assert_eq!(
            resolve_escape(KeyContext {
                color_editor: true,
                ..base
            }),
            EscapeAction::SelectionCancel
        );
        assert_eq!(
            resolve_escape(KeyContext {
                log_editor: true,
                log_palette: true,
                log_editing: true,
                ..base
            }),
            EscapeAction::LogCancelColor
        );
        assert_eq!(
            resolve_escape(KeyContext {
                log_editor: true,
                log_editing: true,
                ..base
            }),
            EscapeAction::LogCancelEdit
        );
        assert_eq!(
            resolve_escape(KeyContext {
                log_editor: true,
                has_prompt: true,
                ..base
            }),
            EscapeAction::LogClearInput
        );
        assert_eq!(
            resolve_escape(KeyContext {
                log_editor: true,
                ..base
            }),
            EscapeAction::LogExit
        );
        assert_eq!(
            resolve_escape(KeyContext {
                duration_picker: true,
                ..base
            }),
            EscapeAction::CloseDurationPicker
        );
        assert_eq!(
            resolve_escape(KeyContext {
                search_focused: true,
                ..base
            }),
            EscapeAction::ClearSearch
        );
        assert_eq!(
            resolve_escape(KeyContext {
                has_search: true,
                ..base
            }),
            EscapeAction::ClearSearch
        );
        assert_eq!(
            resolve_escape(KeyContext {
                page: 2,
                has_prompt: true,
                ..base
            }),
            EscapeAction::ClearHotkeyFilter
        );
    }

    #[test]
    fn preedit_guard_cancels_on_bare_escape_and_delegates_other_keys_to_ime() {
        let bare = Modifiers::default();
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_preedit("zhong", "escape", bare),
            PreeditAction::CancelPreedit
        );
        assert_eq!(
            resolve_preedit("zhong", "backspace", bare),
            PreeditAction::PassToIme
        );
        assert_eq!(
            resolve_preedit("zhong", "enter", bare),
            PreeditAction::PassToIme
        );
        assert_eq!(
            resolve_preedit("zhong", "z", ctrl),
            PreeditAction::PassToIme
        );
        assert_eq!(
            resolve_preedit("zhong", "escape", shift),
            PreeditAction::PassToIme
        );
        assert_eq!(resolve_preedit("", "escape", bare), PreeditAction::Proceed);
        assert_eq!(
            resolve_preedit("", "backspace", bare),
            PreeditAction::Proceed
        );
    }

    #[test]
    fn capture_accepts_fn_chords_clear_keys_and_rejects_unmodified_non_fn() {
        let bare = Modifiers::default();
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let all = Modifiers {
            control: true,
            shift: true,
            alt: true,
            ..Default::default()
        };
        let platform = Modifiers {
            platform: true,
            ..Default::default()
        };

        for f in [
            "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "F1", "F12",
        ] {
            assert!(is_function_key(f), "{f}");
            assert_eq!(
                resolve_capture_key(f, bare, false),
                CaptureAction::Assign {
                    ctrl: false,
                    shift: false,
                    alt: false,
                }
            );
            assert_eq!(
                resolve_capture_key(f, shift, false),
                CaptureAction::Assign {
                    ctrl: false,
                    shift: true,
                    alt: false,
                }
            );
            assert_eq!(
                resolve_capture_key(f, alt, false),
                CaptureAction::Assign {
                    ctrl: false,
                    shift: false,
                    alt: true,
                }
            );
            assert_eq!(
                resolve_capture_key(f, all, false),
                CaptureAction::Assign {
                    ctrl: true,
                    shift: true,
                    alt: true,
                }
            );
            assert_eq!(
                resolve_capture_key(f, platform, false),
                CaptureAction::InvalidHint
            );
            assert_eq!(resolve_capture_key(f, bare, true), CaptureAction::Ignore);
        }
        for bad in ["f0", "f13", "f100", "f", "k"] {
            assert!(!is_function_key(bad), "{bad}");
        }

        assert_eq!(
            resolve_capture_key("escape", bare, false),
            CaptureAction::Cancel
        );
        assert_eq!(
            resolve_capture_key("escape", bare, true),
            CaptureAction::Ignore
        );
        assert_eq!(
            resolve_capture_key("escape", shift, false),
            CaptureAction::InvalidHint
        );

        for clear in ["backspace", "delete"] {
            assert_eq!(
                resolve_capture_key(clear, bare, false),
                CaptureAction::Clear
            );
            assert_eq!(
                resolve_capture_key(clear, bare, true),
                CaptureAction::Ignore
            );
            assert_eq!(
                resolve_capture_key(clear, shift, false),
                CaptureAction::InvalidHint
            );
        }

        assert_eq!(
            resolve_capture_key("k", bare, false),
            CaptureAction::InvalidHint
        );
        assert_eq!(
            resolve_capture_key("k", ctrl, false),
            CaptureAction::Assign {
                ctrl: true,
                shift: false,
                alt: false,
            }
        );
        assert_eq!(
            resolve_capture_key("k", all, false),
            CaptureAction::Assign {
                ctrl: true,
                shift: true,
                alt: true,
            }
        );
        assert_eq!(
            resolve_capture_key(
                "k",
                Modifiers {
                    control: true,
                    platform: true,
                    ..Default::default()
                },
                false
            ),
            CaptureAction::InvalidHint
        );
    }
}
