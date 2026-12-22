//! Live previews are reversible. Persist preferences only on Apply.
use super::*;
use backdrop::Backdrop;
use std::sync::Arc;
mod logs;
mod sounds;
pub(crate) use sounds::Sound;
mod preview;
mod storage;
pub(crate) use logs::Log;

#[derive(Default)]
pub(super) struct Settings {
    pub audio: ambience::Preferences,
    pub focus_change: Option<bool>,
    pub page: usize,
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
    prefs: Options,
    keys: bindings::Bindings,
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
    Theme(theme::Theme),
    Picture,
    Original,
    StopPreview,
    Scene(usize),
    Plain,
    Strength(u8),
    Chime,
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
    FtTab,
    CopyIntegration,
    OpenConfig,
    Defaults,
    Cancel,
    Apply,
}
impl Settings {
    pub(crate) fn gallery_columns(&self) -> usize {
        if self.compact_gallery.get() { 5 } else { 7 }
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
        cx.defer(move |cx| cx.drop_image(image, None));
    }
}
impl Workspace {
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
        if self.appearance.saving || self.saving_theme || self.appearance.busy() {
            self.status = "正在加载或写入外观设置，请稍候".into();
        } else {
            self.dismiss();
            self.status.clear();
            self.marked.clear();
            self.appearance.error.clear();
            self.appearance.notice.clear();
            self.appearance.updates = self.support.prefs;
            self.appearance.audio = self.audio.saved;
            self.appearance.focus_change = None;
            self.appearance.log_draft = self.logging.prefs.clone();
            self.appearance.log_editor = false;
            self.appearance.fast_save = self.desk_index().and_then(|i| {
                if let Content::Shell(sh) = &self.tabs[i].content
                    && !sh.term.exited()
                {
                    Some((sh.desk.as_ref()?.owner(), self.fast_save_enabled(i)))
                } else {
                    None
                }
            });
            self.appearance.keys = self.keys.clone();
            self.appearance.prefs = self.prefs;
            self.appearance.preview_strength = self
                .appearance
                .backdrop
                .has_source()
                .then(|| self.appearance.backdrop.opacity());
            self.appearance.reset_requested = false;
            self.appearance.page = 0;
            self.appearance.recording = None;
            self.appearance.original = Some((self.theme, self.appearance.backdrop.clone()));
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
                    let previous = std::mem::replace(&mut s.appearance.backdrop, fresh);
                    discard(&previous, &s.appearance.backdrop, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub(crate) fn appearance_key(&mut self, k: &str, cx: &mut Context<Self>) {
        if self.appearance.page != 0 {
            if matches!(k, "enter" | "escape") {
                self.finish_appearance(k == "enter", cx);
            }
            return;
        }
        let themes = theme::Theme::ALL;
        let choice = match k {
            "escape" => Choice::Cancel,
            "enter" => Choice::Apply,
            _ => {
                let Some(index) = gallery_index(
                    self.theme as usize,
                    k,
                    self.appearance.gallery_columns(),
                    themes.len(),
                ) else {
                    return;
                };
                Choice::Theme(themes[index])
            }
        };
        self.style_choice(choice, cx);
    }
    pub(crate) fn style_choice(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if !self.appearance_open() {
            return;
        }
        self.appearance.error.clear();
        self.appearance.notice.clear();
        let previous = self.prefs;
        match choice {
            Choice::Index(op) => self.ask_index(op),
            Choice::Sound(op) => self.sound_choice(op),
            Choice::Log(action) => self.log_choice(action, cx),
            Choice::Support(op) => self.support_action(op, cx),
            Choice::Page(page) => {
                if self.appearance.page == 7 && page != 7 && self.audio.preview.is_some() {
                    self.audio.update(self.appearance.audio, None);
                }
                self.appearance.log_editor = false;
                self.appearance.log_picker = None;
                self.appearance.page = page;
                self.marked.clear();
                self.appearance.recording = None;
                self.ask(if page == 2 {
                    Mode::Keys
                } else {
                    Mode::Appearance
                });
            }
            Choice::Minimal(value) => self.appearance.backdrop.minimal_tabs = value,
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
            }
            Choice::Wrap => self.prefs.wrap = !self.prefs.wrap,
            Choice::Restore => self.prefs.restore = !self.prefs.restore,
            Choice::AutoCopy => self.prefs.auto_copy = !self.prefs.auto_copy,
            Choice::RightPaste => self.prefs.right_paste = !self.prefs.right_paste,
            Choice::Crlf => self.prefs.crlf = !self.prefs.crlf,
            Choice::FastSave => {
                if let Some((_, enabled)) = self.appearance.fast_save.as_mut() {
                    *enabled = !*enabled;
                }
            }
            Choice::AutoIndent => self.prefs.ty.auto_indent = !self.prefs.ty.auto_indent,
            Choice::Spaces => {
                self.prefs.ty = self.current_typography();
                self.prefs.ty.auto_indent = false;
                self.prefs.ty.spaces = !self.prefs.ty.spaces;
            }
            Choice::Numbers => self.prefs.ty.numbers = !self.prefs.ty.numbers,
            Choice::FtTab => self.prefs.ft_tab = !self.prefs.ft_tab,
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
                self.appearance.notice =
                    "已复制内置脚本命令。仅在可信远端 Bash 的空提示符下粘贴".into();
            }
            Choice::OpenConfig => match storage::directory() {
                Ok(dir) => cx.open_with_system(&dir),
                Err(e) => self.appearance.error = e,
            },
            Choice::Defaults => {
                self.appearance.audio = Default::default();
                self.appearance.focus_change = Some(false);
                self.audio.update(self.appearance.audio, None);
                self.appearance.log_draft = Default::default();
                self.appearance.rule_editor = Default::default();
                self.appearance.log_picker = None;
                if self.appearance.log_editor
                    && let Some(prompt) = &mut self.prompt
                {
                    prompt.value.clear();
                }
                self.appearance.updates = Default::default();
                if let Some((_, enabled)) = self.appearance.fast_save.as_mut() {
                    *enabled = false;
                }
                self.appearance.preview.cancel();
                self.appearance.preview_strength = None;
                self.appearance.reset_requested = true;
                self.appearance.recording = None;
                self.keys = bindings::Bindings::default();
                self.prefs = Options::default();
                self.paint_theme(theme::Theme::default());
                if let Some((_, original)) = &self.appearance.original {
                    discard(&self.appearance.backdrop, original, cx);
                }
                self.appearance.backdrop = Backdrop::default();
                self.appearance.notice = "已预览默认设置，点击应用后保存".into();
            }
            Choice::Cancel => self.finish_appearance(false, cx),
            Choice::Apply => self.finish_appearance(true, cx),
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
            Choice::Chime => self.appearance.backdrop.chime = !self.appearance.backdrop.chime,
            Choice::Sky(sky) => self.weather.trigger(sky),
            Choice::Picture => self.pick_picture(cx),
            Choice::Scene(index) => self.preview_scene(index, cx),
            Choice::StopPreview => self.appearance.preview.cancel(),
        }
        if self.prefs != previous {
            self.reveal_layout = true;
        }
        cx.notify();
    }
    fn swap_picture(&mut self, mut next: Backdrop, cx: &mut Context<Self>) {
        let a = &mut self.appearance;
        if next.has_source() {
            let strength = *a.preview_strength.get_or_insert(next.opacity());
            next.set_opacity(strength);
        }
        next.chime = a.backdrop.chime;
        next.minimal_tabs = a.backdrop.minimal_tabs;
        if let Some((_, initial)) = &a.original {
            discard(&a.backdrop, initial, cx);
        }
        a.backdrop = next;
    }
    pub(crate) fn finish_appearance(&mut self, apply: bool, cx: &mut Context<Self>) {
        if apply && self.appearance.busy() {
            return;
        }
        let Some((theme, bg)) = self.appearance.original.take() else {
            return;
        };
        self.appearance.log_picker = None;
        self.appearance.log_editor = false;
        self.prompt = None;
        self.marked.clear();
        self.appearance.recording = None;
        self.appearance.preview.cancel();
        let fast_save = self.appearance.fast_save.take();
        let update_prefs = (self.appearance.updates != self.support.prefs)
            .then_some((self.appearance.updates, self.support.prefs));
        if !apply {
            self.audio.update(self.audio.saved, None);
            discard(&self.appearance.backdrop, &bg, cx);
            self.appearance.backdrop = bg;
            self.keys = self.appearance.keys.clone();
            self.prefs = self.appearance.prefs;
            self.reveal_layout = true;
            self.paint_theme(theme);
        } else {
            discard(&bg, &self.appearance.backdrop, cx);
            let keys = (self.keys != self.appearance.keys).then(|| self.keys.clone());
            let prefs = (self.appearance.reset_requested || self.prefs != self.appearance.prefs)
                .then_some(self.prefs);
            let baseline = (!self.appearance.reset_requested).then_some(self.appearance.prefs.ty);
            // Shrinking scrollback is irreversible. Defer it until every
            // selected preference has been committed successfully.
            let history_changed = self.prefs.history != self.appearance.prefs.history;
            let chosen = self.theme;
            let logs = (self.appearance.log_draft != self.logging.prefs).then(|| {
                (
                    self.appearance.log_draft.clone(),
                    self.logging.prefs.clone(),
                )
            });
            let selected = self.appearance.backdrop.clone();
            self.appearance.saving = true;
            let next_audio = self.appearance.audio;
            let prior_audio = self.audio.saved;
            let focus_change = self.appearance.focus_change.take();
            self.audio.update(next_audio, None);
            let play_apply = selected.chime;
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        chosen.save()?;
                        selected.save()?;
                        if let Some(keys) = keys {
                            keys.save()?;
                        }
                        if let Some(prefs) = prefs {
                            prefs.save(baseline)?;
                        }
                        if let Some((next, old)) = update_prefs {
                            next.save(old)?;
                        }
                        let logs = logs.map(|(next, old)| next.save(&old)).transpose()?;
                        let sound = if next_audio != prior_audio {
                            next_audio.save(prior_audio)
                        } else {
                            Ok(())
                        };
                        Ok::<_, String>((logs, sound))
                    })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.appearance.saving = false;
                    match result {
                        Err(e) => {
                            s.audio.update(prior_audio, None);
                            if history_changed {
                                s.prefs.history = s.appearance.prefs.history;
                            }
                            s.status = format!("设置已应用，部分偏好未保存。{e}");
                        }
                        Ok((logs, sound)) => {
                            match sound {
                                Ok(()) => {
                                    s.audio.saved = next_audio;
                                    s.audio.update(next_audio, focus_change);
                                    if play_apply {
                                        s.audio.cue(true);
                                    }
                                }
                                Err(e) => {
                                    s.audio.update(prior_audio, None);
                                    s.status = format!("声音设置未保存 · {e}");
                                }
                            }
                            if let Some(config) = logs {
                                s.logging = config;
                                for tab in &s.tabs {
                                    if let Content::Shell(sh) = &tab.content {
                                        s.logging.apply(sh);
                                    }
                                }
                            }
                            if let Some((next, _)) = update_prefs {
                                s.support.prefs = next;
                            }
                            if let Some((owner, enabled)) = fast_save {
                                s.apply_fast_save(&owner, enabled);
                            }
                            if history_changed {
                                s.apply_history();
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MotionLevel {
    Reduced,
    Standard,
    Rich,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub hide_numbers: bool,
    pub hide_status: bool,
    pub reduce_motion: bool,
    pub rich_motion: bool,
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
}
impl Default for Options {
    fn default() -> Self {
        Self {
            hide_numbers: false,
            hide_status: false,
            reduce_motion: false,
            rich_motion: false,
            dense: false,
            hide_figure: false,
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
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub family: u8,
    pub size: u8,
    pub height: u8,
}
impl Default for Face {
    fn default() -> Self {
        Self {
            family: 0,
            size: 16,
            height: 21,
        }
    }
}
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
    pub(crate) const TERMINAL: Self = Self {
        family: 1,
        size: 14,
        height: 18,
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
        size: 13,
        height: 15,
    };
    pub fn name(self) -> &'static str {
        Self::FAMILIES
            .get(self.family as usize)
            .copied()
            .unwrap_or(Self::FAMILIES[0])
    }
    fn bounded(self) -> Self {
        let size = self.size.clamp(10, 30);
        Self {
            family: if (self.family as usize) < Self::FAMILIES.len() {
                self.family
            } else {
                0
            },
            size,
            height: self.height.clamp(size + 2, 48),
        }
    }
    pub(crate) fn reset_zoom(&mut self, editor: bool) {
        *self = Self {
            family: self.family,
            ..Self::for_pane(editor)
        };
    }
    pub(crate) fn zoom(&mut self, delta: i8) {
        if delta != 0 {
            let size = self.size.saturating_add_signed(delta).clamp(10, 30);
            self.height = size
                .saturating_add(self.height.saturating_sub(self.size))
                .clamp(size + 2, 48);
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

    fn set_motion(&mut self, level: MotionLevel) {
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
        let mut opts = Self::default();
        for (i, b) in raw.iter().enumerate() {
            if *b == b'1' {
                opts.toggle(i);
            }
        }
        Ok(opts)
    }
}
#[cfg(test)]
mod tests {
    use super::{MotionLevel, Options, Settings, gallery_index, theme::Theme};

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
        assert_eq!(prefs.flags(), [false, false, true, true, false]);
    }

    #[test]
    fn navigation_tracks_the_displayed_columns_and_skips_empty_tiles() {
        let settings = Settings::default();
        for (compact, columns) in [(true, 5), (false, 7)] {
            settings.compact_gallery.set(compact);
            assert_eq!(settings.gallery_columns(), columns);
        }
        for columns in [4, 5, 6, 7] {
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
