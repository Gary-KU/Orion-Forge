//! Live settings with an opening snapshot and a single background writer.
use super::*;
use backdrop::Backdrop;
use std::sync::{Arc, Mutex, OnceLock};
mod controls;
mod keyboard;
pub(crate) use controls::SettingClick;
mod logs;
mod persist;
mod sounds;
pub(crate) use sounds::Sound;
mod preview;
mod storage;
pub(crate) use logs::Log;

#[derive(Default)]
pub(super) struct Settings {
    pub controls: controls::Controls,
    pub audio: ambience::Preferences,
    pub focus_change: Option<bool>,
    pub duration_picker: Option<bool>,
    pub page: usize,
    pub theme_filter: u8,
    pub opacity_drag: Option<u8>,
    pub font_editor: Option<bool>,
    pub color_editor: Option<SelectionPart>,
    pub log_editor: bool,
    pub rule_editor: logs::RuleEditor,
    pub log_draft: serial_log::Preferences,
    log_picker: Option<Rc<()>>,
    pub updates: support::Preferences,
    // The view updates this on resize. Arrow navigation uses the actual grid.
    pub(crate) compact_gallery: std::cell::Cell<bool>,
    pub fast_save: Option<(std::rc::Weak<()>, bool)>,
    pub recording: Option<usize>,
    pub backdrop: Backdrop,
    pub search: String,
    pub search_focused: bool,
    // The explicit weather preview replaces the whole GPUI element tree.
    // Keep scroll positions outside that tree while the sheet is unmounted.
    pub category_scroll: ScrollHandle,
    pub appearance_scroll: ScrollHandle,
    pub motion_scroll: ScrollHandle,
    pub results_scroll: ScrollHandle,
    opened: Option<persist::Snapshot>,
    written: Option<persist::Snapshot>,
    queued: Option<persist::Snapshot>,
    initial_fast: Option<(std::rc::Weak<()>, bool)>,
    pub page_motion: Option<(std::time::Instant, f32)>,
    pub opened_at: Option<std::time::Instant>,
    disk_options: Options,
    original: Option<(theme::Theme, Backdrop)>,
    preview: preview::Queue,
    preview_strength: Option<u8>,
    reset_requested: bool,
    pub saving: bool,
    restoring_picture: bool,
    pub error: String,
    pub notice: String,
}

#[derive(Clone, Copy)]
pub(crate) enum Choice {
    Index(language::index::Op),
    Sound(Sound),
    Sky(crate::weather::Sky),
    Log(Log),
    Support(support::Command),
    Page(usize),
    Option(usize),
    Motion(MotionLevel),
    Minimal(bool),
    Glass,
    Scrim(u8),
    Theme(theme::Theme),
    FontEdit(bool),
    FontCommit(bool),
    FontReset(bool),
    FontCancel,
    SelectionEdit(SelectionPart),
    SelectionCommit(SelectionPart),
    SelectionSet(SelectionPart, Option<u32>),
    SelectionCancel,
    Picture,
    Original,
    StopPreview,
    Scene(usize),
    Plain,
    Strength(u8),
    Face(bool, Face),
    Wrap,
    Restore,
    AutoCopy,
    RightPaste,
    Cursor(u8),
    History(usize),
    Shell(u8),
    Crlf,
    TabWidth(usize),
    FastSave,
    AutoIndent,
    Spaces,
    Numbers,
    TerminalNumbers,
    TerminalTimestamps,
    Minimap,
    CodeFolding,
    IndentGuides,
    RainbowBrackets,
    PlatformHints,
    AutoReveal(u8),
    WeatherFeedback,
    FtTab,
    SidebarVisible,
    RightPanel(u8),
    ResetSidebarWidth,
    OpenWelcome,
    CopyIntegration,
    OpenConfig,
    Defaults,
}
impl Settings {
    pub(crate) fn with_options(disk_options: Options) -> Self {
        Self {
            disk_options,
            ..Self::default()
        }
    }
    pub(crate) fn saved_face(&self, editor: bool) -> Face {
        if editor {
            self.disk_options.ty.editor
        } else {
            self.disk_options.ty.terminal
        }
    }
    pub(crate) fn gallery_columns(&self) -> usize {
        if self.compact_gallery.get() { 3 } else { 4 }
    }
    pub(crate) fn can_restore_picture(&self) -> bool {
        self.original.as_ref().is_some_and(|(_, initial)| {
            initial.has_source()
                && (!initial.same_image(&self.backdrop)
                    || initial.opacity() != self.backdrop.opacity())
        })
    }
    pub(crate) fn busy(&self) -> bool {
        self.restoring_picture || self.preview.busy() || self.log_picker.is_some()
    }
}

/// Horizontal navigation follows catalog order. Vertical navigation wraps
/// within the same column even when the final row is only partly populated.
fn gallery_index(index: usize, key: &str, cols: usize, count: usize) -> Option<usize> {
    let column = index % cols;
    Some(match key {
        "left" => (index + count - 1) % count,
        "right" | "tab" => (index + 1) % count,
        "up" if index >= cols => index - cols,
        "up" => column + ((count - 1 - column) / cols) * cols,
        "down" if index + cols < count => index + cols,
        "down" => column,
        _ => return None,
    })
}

fn discard(old: &Backdrop, kept: &Backdrop, cx: &mut Context<Workspace>) {
    if let Some(image) = old.image()
        && kept
            .image()
            .is_none_or(|other| !Arc::ptr_eq(&image, &other))
    {
        if let Some(frost) = old.frost() {
            cx.defer(move |cx| cx.drop_image(frost, None));
        }
        cx.defer(move |cx| cx.drop_image(image, None));
    }
}
impl Workspace {
    pub(crate) fn page_position(&self) -> (f32, f32) {
        let target = crate::view::gallery::PAGE_ORDER
            .iter()
            .position(|&p| p == self.appearance.page)
            .unwrap_or(0) as f32;
        if !self.prefs.reduce_motion
            && let Some((start, from)) = self.appearance.page_motion
        {
            let remaining =
                1. - crate::motion::entrance(start.elapsed().as_secs_f32(), self.prefs.rich_motion);
            return (target + (from - target) * remaining, remaining);
        }
        (target, 0.)
    }
    pub(crate) fn appearance_open(&self) -> bool {
        matches!(
            self.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Appearance | Mode::Keys)
        )
    }
    pub(crate) fn open_appearance(&mut self, cx: &mut Context<Self>) {
        if self.appearance_open() {
            return;
        }
        if self.appearance.saving
            || self.jobs.saving_theme
            || self.jobs.saving_options
            || self.jobs.saving_audio
            || self.appearance.busy()
        {
            self.status = "正在加载或写入外观设置，请稍候".into();
        } else {
            self.dismiss();
            self.status.clear();
            self.interaction.marked.clear();
            self.appearance.error.clear();
            self.appearance.notice.clear();
            self.appearance.updates = self.support.prefs;
            self.appearance.audio = self.audio.saved;
            self.appearance.focus_change = None;
            self.appearance.duration_picker = None;
            self.appearance.log_draft = self.logging.prefs.clone();
            self.appearance.log_editor = false;
            self.appearance.font_editor = None;
            self.appearance.color_editor = None;
            self.appearance.fast_save = self.desk_index().and_then(|i| {
                if let Content::Shell(sh) = &self.tabs[i].content
                    && !sh.term.exited()
                {
                    Some((sh.desk.as_ref()?.owner(), self.fast_save_enabled(i)))
                } else {
                    None
                }
            });
            self.appearance.initial_fast = self.appearance.fast_save.clone();
            self.appearance.search.clear();
            self.appearance.search_focused = false;
            self.appearance.controls = Default::default();
            self.appearance.category_scroll = ScrollHandle::default();
            self.appearance.appearance_scroll = ScrollHandle::default();
            self.appearance.results_scroll = ScrollHandle::default();
            self.appearance.opened_at = (!self.prefs.reduce_motion).then(std::time::Instant::now);
            self.appearance.preview_strength = self
                .appearance
                .backdrop
                .has_source()
                .then(|| self.appearance.backdrop.opacity());
            self.appearance.reset_requested = false;
            self.appearance.page_motion = None;
            self.appearance.page = 0;
            self.appearance.theme_filter = 0;
            self.appearance.opacity_drag = None;
            self.appearance.motion_scroll = ScrollHandle::default();
            self.appearance.recording = None;
            self.appearance.original = Some((self.theme, self.appearance.backdrop.clone()));
            let snapshot = persist::Snapshot::capture(self);
            self.appearance.opened = Some(snapshot.clone());
            self.appearance.written = Some(snapshot);
            self.ask(Mode::Appearance);
        }
        cx.notify();
    }
    pub(crate) fn restore_background(&mut self, cx: &mut Context<Self>) {
        self.appearance.restoring_picture = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { Backdrop::read() })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.appearance.restoring_picture = false;
                match result {
                    Ok(bg) => {
                        if let Some(e) = bg.warning() {
                            s.status = e.to_owned();
                        }
                        s.appearance.backdrop = bg;
                    }
                    Err(msg) => s.status = msg,
                }
                cx.notify();
            });
        })
        .detach();
        self.watch_daylight(cx);
    }
    /// Repaint the Nordlys fjord when the local hour crosses into dawn, day,
    /// dusk or night. Checks every five minutes and never while the user is
    /// previewing settings, so an open dialog is never changed underneath.
    fn watch_daylight(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(300))
                    .await;
                let due = this.update(cx, |s, _| {
                    s.appearance.backdrop.stale_hour()
                        && !s.appearance_open()
                        && !s.appearance.busy()
                        && !s.appearance.restoring_picture
                });
                match due {
                    Err(_) => break,
                    Ok(false) => continue,
                    Ok(true) => {}
                }
                let fresh = cx
                    .background_executor()
                    .spawn(async { Backdrop::landscape(3, &|| false) })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    let Ok(mut fresh) = fresh else { return };
                    let old = &s.appearance.backdrop;
                    if old.preset() != Some(3) || s.appearance_open() {
                        return;
                    }
                    fresh.set_opacity(old.opacity());
                    fresh.chime = old.chime;
                    fresh.minimal_tabs = old.minimal_tabs;
                    fresh.scrim = old.scrim;
                    let previous = std::mem::replace(&mut s.appearance.backdrop, fresh);
                    discard(&previous, &s.appearance.backdrop, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub(crate) fn appearance_key(&mut self, k: &str, cx: &mut Context<Self>) {
        if k == "escape" {
            self.close_settings(cx);
        } else if self.appearance.page == 0
            && !self.appearance.controls.focused()
            && self.appearance.opacity_drag.is_none()
            && self.appearance.color_editor.is_none()
            && self.appearance.font_editor.is_none()
            && !self.appearance.search_focused
            && self.appearance.search.is_empty()
            && self.appearance.appearance_scroll.offset().y >= px(-120.)
            && matches!(k, "left" | "right" | "up" | "down")
        {
            let themes: Vec<_> = theme::Theme::ALL
                .into_iter()
                .filter(|&theme| {
                    crate::view::gallery::matches_theme(theme, self.appearance.theme_filter)
                })
                .collect();
            if themes.is_empty() {
                return;
            }
            let target = match themes.iter().position(|&theme| theme == self.theme) {
                Some(index) => {
                    gallery_index(index, k, self.appearance.gallery_columns(), themes.len())
                }
                None if matches!(k, "left" | "up") => Some(themes.len() - 1),
                None => Some(0),
            };
            if let Some(index) = target {
                self.appearance
                    .appearance_scroll
                    .set_offset(point(px(0.), px(0.)));
                self.style_choice(Choice::Theme(themes[index]), cx);
            }
        }
    }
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
    pub(super) fn close_nested_editor(&mut self) {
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

    fn swap_picture(&mut self, mut next: Backdrop, cx: &mut Context<Self>) {
        let a = &mut self.appearance;
        if next.has_source() {
            let strength = *a.preview_strength.get_or_insert(next.opacity());
            next.set_opacity(strength);
        }
        next.chime = a.backdrop.chime;
        next.minimal_tabs = a.backdrop.minimal_tabs;
        next.scrim = a.backdrop.scrim;
        if let Some((_, initial)) = &a.original {
            discard(&a.backdrop, initial, cx);
        }
        a.backdrop = next;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MotionLevel {
    Reduced,
    Standard,
    Rich,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionColors {
    pub bg: Option<u32>,
    pub fg: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionPart {
    Background,
    Foreground,
}

pub(crate) fn hex_color(input: &str) -> Result<u32, String> {
    let input = input.trim();
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("请输入六位十六进制颜色，如 #C98E52".into());
    }
    u32::from_str_radix(digits, 16).map_err(|_| "颜色无效".to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub hide_numbers: bool,
    pub hide_status: bool,
    pub reduce_motion: bool,
    pub rich_motion: bool,
    pub glass: bool,
    pub dense: bool,
    pub hide_figure: bool,
    pub ft_tab: bool,
    pub ty: Typography,
    pub wrap: bool,
    pub restore: bool,
    pub auto_copy: bool,
    pub right_paste: bool,
    pub cursor: u8,
    pub history: usize,
    pub shell: u8,
    pub crlf: bool,
    pub selection: SelectionColors,
    pub terminal_numbers: bool,
    pub terminal_timestamps: bool,
    pub minimap: bool,
    pub code_folding: bool,
    pub indent_guides: bool,
    pub rainbow_brackets: bool,
    /// Explorer auto-reveal policy: 0 = off, 1 = within current root, 2 = switch root across directories.
    pub auto_reveal: u8,
    /// Optional AOSP / MTK / RK path-layer hints (off by default to keep UI quiet for veterans).
    pub platform_hints: bool,
    pub weather_feedback: bool,
    pub fast_save: bool,
    pub hide_sidebar: bool,
    pub sidebar_width: u16,
    pub right_panel: u8,
}
#[cfg(windows)]
fn system_reduce_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    // SAFETY: `enabled` is a valid, aligned `BOOL` (`i32`) buffer matching
    // `SPI_GETCLIENTAREAANIMATION`'s `BOOL*` out-parameter contract.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && enabled == 0
}

#[cfg(not(windows))]
fn system_reduce_motion() -> bool {
    false
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hide_numbers: true,
            hide_status: false,
            reduce_motion: !cfg!(test) && system_reduce_motion(),
            rich_motion: false,
            glass: false,
            dense: false,
            hide_figure: true,
            ft_tab: false,
            ty: Typography::default(),
            wrap: false,
            restore: false,
            auto_copy: false,
            right_paste: false,
            cursor: 0,
            history: 10_000,
            shell: 0,
            crlf: false,
            selection: SelectionColors::default(),
            terminal_numbers: false,
            terminal_timestamps: false,
            minimap: true,
            code_folding: true,
            indent_guides: true,
            rainbow_brackets: true,
            auto_reveal: 1,
            platform_hints: false,
            weather_feedback: true,
            fast_save: true,
            hide_sidebar: false,
            sidebar_width: crate::view::BAR as u16,
            right_panel: 1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub family: u8,
    pub custom: Option<&'static str>,
    pub size: u8,
    pub height: u8,
}
impl Default for Face {
    fn default() -> Self {
        Self {
            family: 0,
            custom: None,
            size: 13,
            height: 20,
        }
    }
}
// A custom family is kept separately from the stable numeric preset list.
// Copyable, interned names let Options stay Copy for the async snapshot writer.
static FONT_NAMES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();

impl Face {
    // Persisted by position in workbench preferences. Append only.
    pub const FAMILIES: [&'static str; 8] = [
        "Consolas",
        "Cascadia Mono",
        "JetBrains Mono",
        "Courier New",
        "Lucida Console",
        "Source Code Pro",
        "Menlo",
        "DejaVu Sans Mono",
    ];
    pub(crate) fn custom_font(input: &str) -> Result<&'static str, String> {
        let name = input.trim();
        if name.is_empty() || name == "-" || name.len() > 128 || name.chars().any(char::is_control)
        {
            return Err("字体名称无效，最多 128 字节且不能含控制字符".into());
        }
        let names = FONT_NAMES.get_or_init(|| Mutex::new(Vec::new()));
        let mut names = names.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&known) = names.iter().find(|&&known| known == name) {
            return Ok(known);
        }
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        names.push(name);
        Ok(name)
    }

    pub(crate) const TERMINAL: Self = Self {
        family: 1,
        custom: None,
        size: 14,
        height: 20,
    };
    pub(crate) fn for_pane(editor: bool) -> Self {
        if editor {
            Self::default()
        } else {
            Self::TERMINAL
        }
    }
    pub(crate) const COMPACT: Self = Self {
        family: 0,
        custom: None,
        size: 13,
        height: 15,
    };
    pub fn name(self) -> &'static str {
        if let Some(custom) = self.custom {
            return custom;
        }
        Self::FAMILIES
            .get(self.family as usize)
            .copied()
            .unwrap_or(Self::FAMILIES[0])
    }
    pub(crate) fn bounded(self) -> Self {
        let size = self.size.clamp(10, 30);
        let custom = self.custom.filter(|name| {
            !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
        });
        Self {
            family: if (self.family as usize) < Self::FAMILIES.len() {
                self.family
            } else {
                0
            },
            custom,
            size,
            height: self.height.clamp(size + 2, 48),
        }
    }
    #[cfg(test)]
    pub(crate) fn reset_zoom(&mut self, editor: bool) {
        *self = Self {
            family: self.family,
            custom: self.custom,
            ..Self::for_pane(editor)
        };
    }
    pub(crate) fn zoom(&mut self, delta: i8) {
        if delta != 0 {
            let size = self.size.saturating_add_signed(delta).clamp(10, 30);
            if size == self.size {
                return;
            }
            let scaled =
                ((f32::from(self.height) / f32::from(self.size.max(1))) * f32::from(size)).round();
            let floor = (f32::from(size) * 1.25).round();
            self.height = scaled.max(floor).clamp(f32::from(size + 2), 48.) as u8;
            self.size = size;
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Typography {
    pub auto_indent: bool,
    pub tab_width: usize,
    pub spaces: bool,
    pub numbers: bool,
    pub terminal: Face,
    pub editor: Face,
}
impl Default for Typography {
    fn default() -> Self {
        Self {
            auto_indent: true,
            tab_width: 4,
            spaces: true,
            numbers: true,
            terminal: Face::TERMINAL,
            editor: Face::default(),
        }
    }
}
impl Editor {
    pub(crate) fn typography(&self, mut ty: Typography) -> Typography {
        if ty.auto_indent
            && let Some((width, spaces)) = forge_editor::indent_for_path(self.origin.syntax_path())
        {
            ty.tab_width = width;
            ty.spaces = spaces;
        }
        ty
    }
}
impl Workspace {
    pub(crate) fn current_typography(&self) -> Typography {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Code(ed)) => ed.typography(self.prefs.ty),
            _ => self.prefs.ty,
        }
    }
}
impl Options {
    pub(crate) fn motion_level(self) -> MotionLevel {
        if self.reduce_motion {
            MotionLevel::Reduced
        } else if self.rich_motion {
            MotionLevel::Rich
        } else {
            MotionLevel::Standard
        }
    }

    pub(crate) fn set_motion(&mut self, level: MotionLevel) {
        self.reduce_motion = level == MotionLevel::Reduced;
        self.rich_motion = level == MotionLevel::Rich;
    }

    // The v1 workspace bit positions are still used by later generations.
    // Rich motion is a separate record, never a shifted flag.
    pub(crate) fn flags(self) -> [bool; 5] {
        [
            self.hide_numbers,
            self.hide_status,
            self.reduce_motion,
            self.dense,
            self.hide_figure,
        ]
    }
    fn toggle(&mut self, i: usize) {
        if i == 2 {
            self.rich_motion = false;
        }
        if let Some(b) = [
            &mut self.hide_numbers,
            &mut self.hide_status,
            &mut self.reduce_motion,
            &mut self.dense,
            &mut self.hide_figure,
        ]
        .get_mut(i)
        {
            **b = !**b;
        }
    }
    fn decode(raw: &[u8]) -> Result<Self, String> {
        if raw.len() != 5 || raw.iter().any(|v| !matches!(v, b'0' | b'1')) {
            return Err("工作区偏好无效，已保留原文件".into());
        }
        // All workbench versions store absolute bits, independent of new-install defaults.
        Ok(Self {
            hide_numbers: raw[0] == b'1',
            hide_status: raw[1] == b'1',
            reduce_motion: raw[2] == b'1',
            dense: raw[3] == b'1',
            hide_figure: raw[4] == b'1',
            ..Self::default()
        })
    }
}
#[cfg(test)]
mod tests {
    use super::{
        Face, MotionLevel, Options, Settings, gallery_index, system_reduce_motion, theme::Theme,
    };

    #[test]
    fn terminal_default_leading_and_proportional_zoom() {
        assert_eq!((Face::TERMINAL.size, Face::TERMINAL.height), (14, 20));
        let mut face = Face::TERMINAL;
        face.zoom(10);
        assert_eq!(face.size, 24);
        assert!(face.height >= (24.0_f32 * 1.25).round() as u8);
        assert_eq!(face.height, 34);
        face.zoom(6);
        assert_eq!(face.size, 30);
        assert!(face.height >= (30.0_f32 * 1.25).round() as u8);
        assert_eq!(face.height, 43);
        let mut compact = Face::COMPACT;
        compact.zoom(11);
        assert_eq!(compact.size, 24);
        assert_eq!(compact.height, 30);
        let _ = system_reduce_motion();
    }

    #[test]
    fn motion_levels_are_exclusive_and_do_not_renumber_the_workspace_flags() {
        let mut prefs = Options::default();
        assert_eq!(prefs.motion_level(), MotionLevel::Standard);
        assert!(!prefs.reduce_motion && !prefs.rich_motion);
        for level in [
            MotionLevel::Reduced,
            MotionLevel::Rich,
            MotionLevel::Standard,
            MotionLevel::Rich,
        ] {
            prefs.set_motion(level);
            prefs.set_motion(level);
            assert_eq!(prefs.motion_level(), level);
            assert_eq!(prefs.reduce_motion, level == MotionLevel::Reduced);
            assert_eq!(prefs.rich_motion, level == MotionLevel::Rich);
        }
        prefs.toggle(3);
        assert!(prefs.dense && prefs.rich_motion);
        prefs.toggle(2);
        assert_eq!(prefs.motion_level(), MotionLevel::Reduced);
        assert!(!prefs.rich_motion);
        assert_eq!(prefs.flags(), [true, false, true, true, true]);
    }

    #[test]
    fn navigation_tracks_the_displayed_columns_and_skips_empty_tiles() {
        let settings = Settings::default();
        for (compact, columns) in [(true, 3), (false, 4)] {
            settings.compact_gallery.set(compact);
            assert_eq!(settings.gallery_columns(), columns);
        }
        for columns in [3, 4, 5, 6, 7] {
            for count in [Theme::ALL.len(), 1, 10, 13, 15] {
                let step = |i, key| gallery_index(i, key, columns, count).unwrap();
                for i in 0..count {
                    assert_eq!(step(step(i, "left"), "right"), i);
                    assert_eq!(step(step(i, "up"), "down"), i);
                    assert_eq!(step(i, "up") % columns, i % columns);
                    assert_eq!(step(i, "down") % columns, i % columns);
                    assert!(step(i, "up") < count && step(i, "down") < count);
                }
                assert_eq!(step(0, "left"), count - 1);
                assert_eq!(step(count - 1, "right"), 0);
            }
        }
    }
    #[test]
    fn workbench_flags_roundtrip() {
        assert!(Options::default().hide_numbers);
        assert!(!Options::decode(b"00001").unwrap().hide_numbers);
        for n in 0..32 {
            let b = [0, 1, 2, 3, 4].map(|i| if n & (1 << i) != 0 { b'1' } else { b'0' });
            let loaded = Options::decode(&b).unwrap();
            assert_eq!(loaded.flags(), b.map(|c| c == b'1'));
            assert!(!loaded.rich_motion);
        }
        assert!(Options::decode(b"01x00").is_err());
        assert!(Options::decode(b"111111").is_err());
    }
}
