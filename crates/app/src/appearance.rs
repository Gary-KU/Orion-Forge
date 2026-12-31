//! Live settings with an opening snapshot and a single background writer.
use super::*;
use backdrop::Backdrop;
use std::sync::Arc;
mod controls;
mod dispatch;
mod keyboard;
mod logs;
mod options;
mod persist;
mod preview;
mod sounds;
mod storage;
pub(crate) use controls::SettingClick;
pub(crate) use logs::Log;
pub(crate) use options::{
    Face, MotionLevel, Options, SelectionColors, SelectionPart, Typography, hex_color,
};
pub(crate) use sounds::Sound;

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

#[cfg(test)]
mod tests {
    use super::{Settings, gallery_index, theme::Theme};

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
}
