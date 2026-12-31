//! Preference choice dispatch and nested font/selection editors.
use super::*;

impl Workspace {
    pub(crate) fn style_choice(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if self.dev_tools_open()
            && let Choice::Index(op) = choice
        {
            self.ask_index(op, cx);
            cx.notify();
            return;
        }
        if !self.appearance_open() {
            return;
        }
        if self.config_file.manages(choice) {
            self.appearance.notice = crate::config_file::MANAGED.into();
            cx.notify();
            return;
        }
        if (self.appearance.font_editor.is_some() || self.appearance.color_editor.is_some())
            && !matches!(
                choice,
                Choice::FontEdit(_)
                    | Choice::FontCommit(_)
                    | Choice::FontReset(_)
                    | Choice::FontCancel
                    | Choice::SelectionEdit(_)
                    | Choice::SelectionCommit(_)
                    | Choice::SelectionSet(_, _)
                    | Choice::SelectionCancel
            )
        {
            self.close_nested_editor();
        }
        if !matches!(choice, Choice::Sky(_)) {
            self.appearance.error.clear();
            self.appearance.notice.clear();
        }
        let previous = self.prefs;
        let was_log = self.appearance.log_editor;
        match choice {
            Choice::Index(op) => self.ask_index(op, cx),
            Choice::Sound(op) => self.sound_choice(op, cx),
            Choice::Log(action) => self.log_choice(action, cx),
            Choice::Support(op) => self.support_action(op, cx),
            Choice::Page(page) => {
                self.appearance.controls.reset();
                self.appearance.opacity_drag = None;
                self.appearance.search.clear();
                self.appearance.search_focused = false;
                if self.audio.preview.is_some() {
                    self.audio.update(self.appearance.audio, None, cx);
                }
                self.appearance.log_editor = false;
                self.appearance.font_editor = None;
                self.appearance.color_editor = None;
                self.appearance.log_picker = None;
                if page != self.appearance.page {
                    let from = self.page_position().0;
                    self.appearance.page_motion =
                        (!self.prefs.reduce_motion).then(|| (std::time::Instant::now(), from));
                }
                self.appearance.page = page;
                if let Some(slot) = crate::view::gallery::PAGE_ORDER
                    .iter()
                    .position(|&p| p == page)
                {
                    // The floating selection background precedes the category rows.
                    self.appearance.category_scroll.scroll_to_item(slot + 1);
                }
                self.interaction.marked.clear();
                self.appearance.recording = None;
                self.ask(if page == 2 {
                    Mode::Keys
                } else {
                    Mode::Appearance
                });
            }
            Choice::Glass => self.prefs.glass = !self.prefs.glass,
            Choice::Minimal(value) => self.appearance.backdrop.minimal_tabs = value,
            Choice::Scrim(level) => self.appearance.backdrop.scrim = level.min(2),
            Choice::Option(index) => {
                self.prefs.toggle(index);
            }
            Choice::Motion(level) => self.prefs.set_motion(level),
            Choice::Face(editor, value) => {
                let next = value.bounded();
                if editor {
                    self.prefs.ty.editor = next;
                } else {
                    self.prefs.ty.terminal = next;
                }
                self.close_nested_editor();
            }
            Choice::FontEdit(editor) => {
                self.open_font_editor(editor);
                cx.notify();
                return;
            }
            Choice::FontCommit(editor) => {
                if let Err(error) = self.commit_font(editor, cx) {
                    self.appearance.error = error;
                    cx.notify();
                    return;
                }
                self.appearance.notice = if editor {
                    "已应用自定义编辑器字体".into()
                } else {
                    "已应用自定义终端字体".into()
                };
            }
            Choice::FontReset(editor) => {
                let face = if editor {
                    &mut self.prefs.ty.editor
                } else {
                    &mut self.prefs.ty.terminal
                };
                face.family = Face::for_pane(editor).family;
                face.custom = None;
                self.close_nested_editor();
                self.appearance.notice = "已恢复默认字体".into();
            }
            Choice::FontCancel => {
                self.close_nested_editor();
                cx.notify();
                return;
            }
            Choice::SelectionEdit(part) => {
                self.open_selection_editor(part);
                cx.notify();
                return;
            }
            Choice::SelectionCommit(part) => {
                let raw = self
                    .prompt
                    .as_ref()
                    .map(|prompt| prompt.value.as_str())
                    .unwrap_or_default();
                match hex_color(raw) {
                    Ok(color) => {
                        self.set_selection_color(part, Some(color));
                        self.close_nested_editor();
                    }
                    Err(error) => {
                        self.appearance.error = error;
                        cx.notify();
                        return;
                    }
                }
            }
            Choice::SelectionSet(part, color) => {
                self.set_selection_color(part, color);
                self.close_nested_editor();
            }
            Choice::SelectionCancel => {
                self.close_nested_editor();
                cx.notify();
                return;
            }
            Choice::Wrap => self.prefs.wrap = !self.prefs.wrap,
            Choice::Restore => self.prefs.restore = !self.prefs.restore,
            Choice::AutoCopy => self.prefs.auto_copy = !self.prefs.auto_copy,
            Choice::RightPaste => self.prefs.right_paste = !self.prefs.right_paste,
            Choice::Crlf => self.prefs.crlf = !self.prefs.crlf,
            Choice::FastSave => {
                self.prefs.fast_save = !self.prefs.fast_save;
                if let Some((_, enabled)) = self.appearance.fast_save.as_mut() {
                    *enabled = self.prefs.fast_save;
                }
            }
            Choice::AutoIndent => self.prefs.ty.auto_indent = !self.prefs.ty.auto_indent,
            Choice::Spaces => {
                self.prefs.ty = self.current_typography();
                self.prefs.ty.auto_indent = false;
                self.prefs.ty.spaces = !self.prefs.ty.spaces;
            }
            Choice::Numbers => self.prefs.ty.numbers = !self.prefs.ty.numbers,
            Choice::TerminalNumbers => self.prefs.terminal_numbers = !self.prefs.terminal_numbers,
            Choice::TerminalTimestamps => {
                self.prefs.terminal_timestamps = !self.prefs.terminal_timestamps;
                self.apply_terminal_timestamps(self.prefs.terminal_timestamps);
            }
            Choice::Minimap => {
                self.prefs.minimap = !self.prefs.minimap;
                self.sync_minimap_from_prefs();
            }
            Choice::CodeFolding => self.prefs.code_folding = !self.prefs.code_folding,
            Choice::IndentGuides => self.prefs.indent_guides = !self.prefs.indent_guides,
            Choice::RainbowBrackets => self.prefs.rainbow_brackets = !self.prefs.rainbow_brackets,
            Choice::PlatformHints => self.prefs.platform_hints = !self.prefs.platform_hints,
            Choice::AutoReveal(mode) => self.prefs.auto_reveal = mode.min(2),
            Choice::WeatherFeedback => self.prefs.weather_feedback = !self.prefs.weather_feedback,
            Choice::FtTab => self.prefs.ft_tab = !self.prefs.ft_tab,
            Choice::SidebarVisible => {
                self.prefs.hide_sidebar = !self.prefs.hide_sidebar;
                self.panels.sidebar_hidden = self.prefs.hide_sidebar;
                if !self.panels.sidebar_hidden {
                    self.reveal_left();
                }
            }
            Choice::RightPanel(panel @ 0..=2) => {
                self.prefs.right_panel = panel;
                self.apply_right_panel_pref(panel);
            }
            Choice::RightPanel(_) => {
                self.appearance.error = "选项不可用，请选择其他值".into();
            }
            Choice::ResetSidebarWidth => {
                self.prefs.sidebar_width = crate::view::BAR as u16;
                self.panels.rail.preferred = crate::view::BAR;
                self.appearance.notice = "已重置左侧栏默认宽度".into();
            }
            Choice::OpenWelcome => {
                self.close_settings(cx);
                self.act(Action::Welcome, cx);
                return;
            }
            Choice::Cursor(value @ 0..=2) => self.prefs.cursor = value,
            Choice::History(value @ (2_000 | 10_000 | 50_000)) => self.prefs.history = value,
            Choice::TabWidth(value @ (2 | 4 | 8)) => {
                self.prefs.ty = self.current_typography();
                self.prefs.ty.auto_indent = false;
                self.prefs.ty.tab_width = value;
            }
            Choice::Shell(value) if value == 0 || startup::extra_shell(value).is_some() => {
                self.prefs.shell = value
            }
            Choice::Cursor(_) | Choice::History(_) | Choice::Shell(_) | Choice::TabWidth(_) => {
                self.appearance.error = "选项不可用，请选择其他值".into();
            }
            Choice::CopyIntegration => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    ft_bootstrap::session_command().into(),
                ));
                self.appearance.notice = "已复制，仅粘贴到可信 Bash 空行".into();
            }
            Choice::OpenConfig => match storage::directory() {
                Ok(dir) => cx.open_with_system(&dir),
                Err(e) => self.appearance.error = e,
            },
            Choice::Defaults => {
                self.appearance.audio = Default::default();
                self.appearance.focus_change = Some(false);
                self.audio.update(self.appearance.audio, None, cx);
                self.appearance.log_draft = Default::default();
                self.appearance.rule_editor = Default::default();
                self.appearance.log_picker = None;
                self.appearance.log_editor = false;
                self.appearance.search_focused = false;
                self.appearance.duration_picker = None;
                self.interaction.marked.clear();
                if let Some(prompt) = &mut self.prompt {
                    prompt.value.clear();
                }
                if was_log && self.appearance.page != 2 {
                    self.ask(Mode::Appearance);
                }
                self.appearance.updates = Default::default();
                if let Some((_, enabled)) = self.appearance.fast_save.as_mut() {
                    *enabled = true;
                }
                self.appearance.preview.cancel();
                self.appearance.preview_strength = None;
                self.appearance.reset_requested = true;
                self.appearance.recording = None;
                self.keys = bindings::Bindings::default();
                let (theme, prefs) = self.config_file.defaults();
                self.prefs = prefs;
                self.apply_options_side_effects();
                self.paint_theme(theme);
                if let Some((_, original)) = &self.appearance.original {
                    discard(&self.appearance.backdrop, original, cx);
                }
                self.appearance.backdrop = Backdrop::default();
                self.appearance.notice = "已恢复默认设置 · Ctrl+Z 撤销".into();
            }
            Choice::Theme(theme) => self.paint_theme(theme),
            Choice::Plain => {
                self.appearance.preview.cancel();
                self.swap_picture(Backdrop::default(), cx);
            }
            Choice::Original => {
                self.appearance.preview.cancel();
                if let Some((_, original)) = self.appearance.original.clone() {
                    self.appearance.preview_strength =
                        original.has_source().then(|| original.opacity());
                    self.swap_picture(original, cx);
                }
            }
            Choice::Strength(value) => {
                self.appearance.backdrop.set_opacity(value);
                self.appearance.preview_strength = Some(self.appearance.backdrop.opacity());
            }
            Choice::Sky(sky) => {
                self.weather
                    .preview(sky, self.prefs.motion_level() == MotionLevel::Reduced);
                cx.notify();
                return;
            }
            Choice::Picture => self.pick_picture(cx),
            Choice::Scene(index) => self.preview_scene(index, cx),
            Choice::StopPreview => {
                self.appearance.preview.cancel();
                self.appearance.log_picker = None;
            }
        }
        if was_log != self.appearance.log_editor {
            self.appearance.controls.reset();
        }
        if was_log != self.appearance.log_editor
            && matches!(choice, Choice::Log(Log::Edit) | Choice::Page(3))
        {
            self.appearance.page_motion = (!self.prefs.reduce_motion)
                .then(|| (std::time::Instant::now(), self.page_position().0));
        }
        if let Some(start) = self.appearance.focus_change.take() {
            self.set_pomodoro(start, cx);
        }
        if matches!(choice, Choice::FastSave | Choice::Defaults) {
            self.apply_fast_save_all(self.prefs.fast_save);
            if let Some((owner, enabled)) = self.appearance.fast_save.clone() {
                self.apply_fast_save(&owner, enabled);
            }
        }
        if self.appearance.error.is_empty()
            && !matches!(
                choice,
                Choice::Page(_)
                    | Choice::Index(_)
                    | Choice::FontCancel
                    | Choice::SelectionCancel
                    | Choice::OpenConfig
                    | Choice::CopyIntegration
                    | Choice::Picture
                    | Choice::StopPreview
                    | Choice::Sound(
                        Sound::Solo(_)
                            | Sound::Preview(_)
                            | Sound::Pause
                            | Sound::PickDuration(_)
                            | Sound::Stop
                    )
            )
        {
            self.save_settings(cx);
        }
        if self.prefs != previous {
            self.layout.reveal_layout = true;
        }
        cx.notify();
    }

    pub(crate) fn close_nested_editor(&mut self) {
        self.appearance.font_editor = None;
        self.appearance.color_editor = None;
        self.appearance.search_focused = false;
        self.interaction.marked.clear();
        self.ask(Mode::Appearance);
    }

    fn open_font_editor(&mut self, editor: bool) {
        self.appearance.font_editor = Some(editor);
        self.appearance.color_editor = None;
        self.appearance.log_editor = false;
        self.appearance.search_focused = false;
        self.interaction.marked.clear();
        self.ask(Mode::Keys);
        if let Some(prompt) = &mut self.prompt {
            let face = if editor {
                self.prefs.ty.editor
            } else {
                self.prefs.ty.terminal
            };
            if let Some(name) = face.custom {
                prompt.value.push_str(name);
            }
        }
    }

    fn commit_font(&mut self, editor: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let raw = self
            .prompt
            .as_ref()
            .map(|prompt| prompt.value.as_str())
            .unwrap_or_default();
        let name = Face::custom_font(raw)?;
        if !cx
            .text_system()
            .all_font_names()
            .iter()
            .any(|font| font.eq_ignore_ascii_case(name))
        {
            return Err(format!("系统未找到字体“{name}”，请确认已安装或核对名称"));
        }
        let face = if editor {
            &mut self.prefs.ty.editor
        } else {
            &mut self.prefs.ty.terminal
        };
        face.family = 0;
        face.custom = Some(name);
        self.close_nested_editor();
        Ok(())
    }

    fn open_selection_editor(&mut self, part: SelectionPart) {
        self.appearance.color_editor = Some(part);
        self.appearance.font_editor = None;
        self.appearance.log_editor = false;
        self.appearance.search_focused = false;
        self.interaction.marked.clear();
        self.ask(Mode::Keys);
        let (fg, bg) = self.theme.palette().selection_colors(self.prefs.selection);
        let color = match part {
            SelectionPart::Background => self.prefs.selection.bg.unwrap_or(bg),
            SelectionPart::Foreground => self.prefs.selection.fg.unwrap_or(fg),
        };
        if let Some(prompt) = &mut self.prompt {
            prompt.value = format!("#{color:06X}");
        }
    }

    fn set_selection_color(&mut self, part: SelectionPart, color: Option<u32>) {
        match part {
            SelectionPart::Background => self.prefs.selection.bg = color,
            SelectionPart::Foreground => self.prefs.selection.fg = color,
        }
        let label = if part == SelectionPart::Background {
            "背景"
        } else {
            "文字"
        };
        self.appearance.notice = match color {
            Some(color) => format!("已更新选区{label} #{color:06X}"),
            None => "选区颜色已恢复跟随主题".into(),
        };
    }
}
