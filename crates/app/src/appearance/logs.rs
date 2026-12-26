use super::*;
use forge_terminal::KeywordColor;

/// Transient selection and scratch text belong to the dialog, never to disk.
#[derive(Default)]
pub(crate) struct RuleEditor {
    pub regex: bool,
    pub editing: Option<usize>,
    pub palette: Option<usize>,
    saved: String,
}

impl RuleEditor {
    fn close_palette(&mut self, prompt: &mut Prompt) {
        if self.palette.take().is_some() {
            prompt.value = std::mem::take(&mut self.saved);
        }
    }

    fn open_palette(&mut self, slot: usize, prompt: &mut Prompt) {
        if self.palette == Some(slot) {
            self.close_palette(prompt);
        } else {
            if self.palette.is_none() {
                self.saved = std::mem::take(&mut prompt.value);
            }
            prompt.value.clear();
            self.palette = Some(slot);
        }
    }
}

fn hex_color(input: &str) -> Result<KeywordColor, String> {
    let input = input.trim();
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("请输入六位十六进制颜色，如 #C98E52".into());
    }
    u32::from_str_radix(digits, 16)
        .map(KeywordColor::Rgb)
        .map_err(|_| "颜色无效".to_owned())
}

#[derive(Clone, Copy)]
pub(crate) enum Log {
    Edit,
    Ssh,
    Serial,
    Automatic,
    Time,
    Levels,
    Addresses,
    Sources,
    Regex(bool),
    Change(usize),
    CancelEdit,
    Palette(usize),
    Color(KeywordColor),
    CancelColor,
    Add,
    Remove(usize),
    Pick,
    DefaultFolder,
}

impl Workspace {
    pub(super) fn log_choice(&mut self, action: Log, cx: &mut Context<Self>) {
        if self.appearance.page != 3 {
            return;
        }
        let prefs = &mut self.appearance.log_draft;
        let editor = &mut self.appearance.rule_editor;
        match action {
            Log::Edit => {
                *editor = RuleEditor::default();
                self.appearance.log_editor = true;
                self.interaction.marked.clear();
                self.ask(Mode::Keys);
            }
            Log::Ssh => prefs.ssh = !prefs.ssh,
            Log::Serial => prefs.serial = !prefs.serial,
            Log::Automatic => prefs.automatic = !prefs.automatic,
            Log::Time => prefs.timestamps = !prefs.timestamps,
            Log::Levels => prefs.levels = !prefs.levels,
            Log::Addresses => prefs.addresses = !prefs.addresses,
            Log::Sources => prefs.sources = !prefs.sources,
            Log::Regex(enabled) => editor.regex = enabled,
            Log::Change(index) => {
                if let Some(rule) = prefs.terms.get(index)
                    && let Some(prompt) = &mut self.prompt
                {
                    self.interaction.marked.clear();
                    editor.close_palette(prompt);
                    editor.editing = Some(index);
                    editor.regex = rule.regex;
                    prompt.value.clone_from(&rule.text);
                }
            }
            Log::CancelEdit => {
                *editor = RuleEditor::default();
                self.interaction.marked.clear();
                if let Some(prompt) = &mut self.prompt {
                    prompt.value.clear();
                }
            }
            Log::Palette(slot) => {
                if let Some(prompt) = &mut self.prompt
                    && prefs.color(slot).is_some()
                {
                    self.interaction.marked.clear();
                    editor.open_palette(slot, prompt);
                }
            }
            Log::Color(color) => {
                if let Some(slot) = editor.palette
                    && let Some(prompt) = &mut self.prompt
                {
                    self.interaction.marked.clear();
                    prefs.assign(slot, color);
                    editor.close_palette(prompt);
                }
            }
            Log::CancelColor => {
                if let Some(prompt) = &mut self.prompt {
                    self.interaction.marked.clear();
                    editor.close_palette(prompt);
                }
            }
            Log::Remove(index) => {
                if index < prefs.terms.len()
                    && let Some(prompt) = &mut self.prompt
                {
                    editor.close_palette(prompt);
                    if let Some(i) = editor.editing {
                        if index == i {
                            self.interaction.marked.clear();
                            prompt.value.clear();
                            *editor = RuleEditor::default();
                        } else if index < i {
                            editor.editing = Some(i - 1);
                        }
                    }
                    prefs.terms.remove(index);
                }
            }
            Log::Add => {
                if let Some(prompt) = &mut self.prompt {
                    if let Some(slot) = editor.palette {
                        match hex_color(&prompt.value) {
                            Ok(color) => {
                                prefs.assign(slot, color);
                                editor.close_palette(prompt);
                            }
                            Err(e) => self.appearance.error = e,
                        }
                    } else {
                        match prefs.update(editor.editing, &prompt.value, editor.regex) {
                            Ok(()) => {
                                editor.editing = None;
                                prompt.value.clear();
                            }
                            Err(e) => self.appearance.error = e,
                        }
                    }
                }
            }
            Log::DefaultFolder => {
                self.appearance.log_picker = None;
                prefs.folder = None;
            }
            Log::Pick => self.pick_log_folder(cx),
        }
    }

    fn pick_log_folder(&mut self, cx: &mut Context<Self>) {
        let token = Rc::new(());
        let ticket = Rc::downgrade(&token);
        self.appearance.log_picker = Some(token);
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择本地日志目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let answer = choice.await;
            if ticket.strong_count() == 0 {
                return;
            }
            let result = match answer {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                    let path = paths.pop().unwrap();
                    cx.background_executor()
                        .spawn(async move { serial_log::output::check_folder(&path).map(Some) })
                        .await
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err("无法选择本地日志目录".to_owned()),
            };
            let _ = this.update(cx, |s, cx| {
                if ticket.strong_count() == 0 {
                    return;
                }
                s.appearance.log_picker = None;
                if s.appearance_open() && s.appearance.log_editor {
                    match result {
                        Ok(Some(path)) => {
                            s.appearance.log_draft.folder = Some(path);
                            s.save_settings(cx);
                        }
                        Ok(None) => (),
                        Err(e) => s.appearance.error = e,
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn hex_colors_are_exactly_rgb_and_allow_an_optional_hash() {
        for value in ["#C98e52", "c98E52", "  #C98E52 "] {
            assert_eq!(hex_color(value).unwrap(), KeywordColor::Rgb(0xc98e52));
        }
        for value in [
            "#fff",
            "#ffffff00",
            "blue",
            "+12345",
            "0x1234",
            "##121212",
            "中文",
        ] {
            assert!(hex_color(value).is_err());
        }
    }

    #[test]
    fn palette_switches_do_not_overwrite_rule_input() {
        let mut editor = RuleEditor::default();
        let mut prompt = Prompt {
            mode: Mode::Keys,
            value: "rk[0-9]+".into(),
        };
        editor.open_palette(2, &mut prompt);
        assert!(prompt.value.is_empty());
        prompt.value = "#112233".into();
        editor.open_palette(3, &mut prompt);
        assert!(prompt.value.is_empty());
        editor.close_palette(&mut prompt);
        assert_eq!(prompt.value, "rk[0-9]+");
    }
}
