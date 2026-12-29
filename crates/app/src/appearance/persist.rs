//! One writer per window. A second edit replaces the queued snapshot, never
//! the in-flight one. Compare each file against its own acknowledged version.
use super::*;

#[derive(Clone)]
pub(super) struct Snapshot {
    theme: theme::Theme,
    picture: Backdrop,
    keys: bindings::Bindings,
    prefs: Options,
    for_disk: Options,
    disk_options: Options,
    audio: ambience::Preferences,
    updates: support::Preferences,
    logs: serial_log::Preferences,
    reset: bool,
}

impl Snapshot {
    pub(super) fn capture(s: &Workspace) -> Self {
        let a = &s.appearance;
        Self {
            theme: s.theme,
            picture: a.backdrop.clone(),
            keys: s.keys.clone(),
            prefs: s.prefs,
            for_disk: s.config_file.for_disk(s.prefs, a.disk_options),
            disk_options: a.disk_options,
            audio: a.audio,
            updates: a.updates,
            logs: a.log_draft.clone(),
            reset: a.reset_requested,
        }
    }

    fn matches(&self, other: &Self) -> bool {
        self.theme == other.theme
            && self.picture.same_image(&other.picture)
            && self.picture.opacity() == other.picture.opacity()
            && self.picture.chime == other.picture.chime
            && self.picture.minimal_tabs == other.picture.minimal_tabs
            && self.picture.scrim == other.picture.scrim
            && self.keys == other.keys
            && self.prefs == other.prefs
            && self.audio == other.audio
            && self.updates == other.updates
            && self.logs == other.logs
            && !self.reset
    }

    // The storage files are separately atomic. Record each successful write
    // even if a later file conflicts. Never reuse a stale expected value.
    fn write(&mut self, next: Self) -> (Option<serial_log::Config>, Vec<String>) {
        let mut errors = Vec::new();
        let mut logs = None;
        let mut check = |result: Result<(), String>| match result {
            Ok(()) => true,
            Err(e) => {
                errors.push(e);
                false
            }
        };
        if self.theme != next.theme && check(next.theme.save()) {
            self.theme = next.theme;
        }
        if (!self.picture.same_image(&next.picture)
            || self.picture.opacity() != next.picture.opacity()
            || self.picture.chime != next.picture.chime
            || self.picture.minimal_tabs != next.picture.minimal_tabs
            || self.picture.scrim != next.picture.scrim)
            && check(next.picture.save())
        {
            self.picture = next.picture;
        }
        if self.keys != next.keys && check(next.keys.save()) {
            self.keys = next.keys;
        }
        if next.reset || self.prefs != next.prefs {
            match next
                .for_disk
                .save((!next.reset).then_some(self.prefs.ty), self.disk_options)
            {
                Ok(actual) => {
                    self.prefs = next.prefs;
                    self.disk_options = actual;
                }
                Err(e) => {
                    check(Err(e));
                }
            }
        }
        if self.updates != next.updates && check(next.updates.save(self.updates)) {
            self.updates = next.updates;
        }
        if self.audio != next.audio && check(next.audio.save(self.audio)) {
            self.audio = next.audio;
        }
        if self.logs != next.logs {
            match next.logs.save(&self.logs) {
                Ok(config) => {
                    self.logs = next.logs;
                    logs = Some(config);
                }
                Err(e) => errors.push(e),
            }
        }
        (logs, errors)
    }
}

impl Workspace {
    pub(crate) fn apply_terminal_timestamps(&mut self, enabled: bool) {
        for tab in &self.tabs {
            if let Content::Shell(sh) = &tab.content {
                if enabled {
                    let _ = sh.term.enable_session_log();
                }
                sh.term.set_serial_timestamps(enabled);
            }
        }
        self.interaction.selection = None;
        self.interaction.terminal_drag = false;
    }

    pub(crate) fn sync_minimap_from_prefs(&mut self) {
        self.minimap.hidden = !self.prefs.minimap;
        if self.minimap.hidden {
            self.minimap.drag = false;
            self.minimap.hover = false;
            self.minimap.grab = None;
            self.minimap.rect.set(None);
            self.minimap.layout.set(None);
            self.minimap.cache.clear();
        }
    }

    pub(crate) fn apply_right_panel_pref(&mut self, panel: u8) {
        self.panels.zen_restore = None;
        self.panels.right_tools = panel == 2;
        self.panels.shortcut_rail = panel == 1;
        self.request_right(panel != 0);
    }

    pub(crate) fn apply_fast_save_all(&mut self, enabled: bool) {
        for tab in &mut self.tabs {
            if let Some(d) = tab.desk_mut() {
                d.set_fast_save(enabled);
            }
        }
    }

    pub(crate) fn apply_options_side_effects(&mut self) {
        self.apply_terminal_timestamps(self.prefs.terminal_timestamps);
        self.sync_minimap_from_prefs();
        self.apply_fast_save_all(self.prefs.fast_save);
        self.panels.sidebar_hidden = self.prefs.hide_sidebar;
        self.panels.rail.preferred = f32::from(self.prefs.sidebar_width.clamp(252, 532));
        self.apply_right_panel_pref(self.prefs.right_panel);
    }

    /// Persist a shortcut-only preference without opening Settings. Temporary
    /// Ctrl+/- zoom remains transient, and TOML-owned keys stay untouched.
    pub(crate) fn persist_options_toggle(&mut self, cx: &mut Context<Self>) {
        if self.appearance.original.is_some() {
            self.save_settings(cx);
            return;
        }
        if self.jobs.saving_options || self.appearance.saving {
            self.jobs.queued_options = true;
            return;
        }
        self.jobs.saving_options = true;
        let next = self
            .config_file
            .for_disk(self.prefs, self.appearance.disk_options);
        let expected = self.appearance.disk_options;
        let baseline = Some(self.prefs.ty);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { next.save(baseline, expected) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.saving_options = false;
                match result {
                    Ok(saved) => {
                        s.appearance.disk_options = saved;
                        if let Some(written) = s.appearance.written.as_mut() {
                            written.disk_options = saved;
                        }
                    }
                    Err(error) => s.status = format!("偏好未保存 · {error}"),
                }
                if std::mem::take(&mut s.jobs.queued_options) {
                    s.persist_options_toggle(cx);
                } else {
                    s.apply_pending_config(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn save_settings(&mut self, cx: &mut Context<Self>) {
        if self.appearance.original.is_none() {
            return;
        }
        let mut next = Snapshot::capture(self);
        self.appearance.reset_requested = false;
        if self.appearance.saving {
            if let Some(prev) = &self.appearance.queued {
                next.reset |= prev.reset;
            }
            self.appearance.queued = Some(next);
        } else {
            self.write_settings(next, cx);
        }
    }

    fn write_settings(&mut self, next: Snapshot, cx: &mut Context<Self>) {
        let Some(mut saved) = self.appearance.written.take() else {
            return;
        };
        if next.matches(&saved) {
            self.appearance.written = self.appearance.original.is_some().then_some(saved);
            return;
        }
        self.appearance.saving = true;
        let history = saved.prefs.history;
        cx.spawn(async move |this, cx| {
            let (saved, logs, errors) = cx
                .background_executor()
                .spawn(async move {
                    let (logs, errors) = saved.write(next);
                    (saved, logs, errors)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.appearance.saving = false;
                s.appearance.disk_options = saved.disk_options;
                s.audio.saved = saved.audio;
                s.support.prefs = saved.updates;
                if let Some(config) = logs {
                    s.logging = config;
                    for tab in &s.tabs {
                        if let Content::Shell(sh) = &tab.content {
                            s.logging.apply(sh);
                        }
                    }
                }
                let pending = s.appearance.queued.take();
                if !errors.is_empty() {
                    let message = format!("部分偏好未保存 · {}", errors.join(" · "));
                    s.status.clone_from(&message);
                    s.appearance.error = message;
                    if pending.is_none() && s.appearance_open() {
                        s.install_snapshot(&saved, cx);
                    }
                }
                // Do not truncate scrollback on a failed or superseded write.
                if saved.prefs.history != history && saved.prefs.history == s.prefs.history {
                    s.apply_history();
                }
                if let Some(next) = pending {
                    s.appearance.written = Some(saved);
                    s.write_settings(next, cx);
                } else {
                    if s.appearance.original.is_some() {
                        s.appearance.written = Some(saved);
                    } else if std::mem::take(&mut s.jobs.queued_options) {
                        s.persist_options_toggle(cx);
                    }
                    if std::mem::take(&mut s.jobs.queued_audio) {
                        if s.appearance.original.is_some() {
                            s.save_settings(cx);
                        } else {
                            s.persist_audio_toggle(cx);
                        }
                    }
                }
                s.apply_pending_config(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn install_snapshot(&mut self, state: &Snapshot, cx: &mut Context<Self>) {
        if let Some((_, original)) = &self.appearance.original {
            discard(&self.appearance.backdrop, original, cx);
        } else {
            discard(&self.appearance.backdrop, &state.picture, cx);
        }
        self.appearance.backdrop = state.picture.clone();
        self.appearance.preview_strength =
            state.picture.has_source().then(|| state.picture.opacity());
        self.paint_theme(state.theme);
        self.keys = state.keys.clone();
        self.prefs = state.prefs;
        self.apply_options_side_effects();
        self.appearance.log_draft = state.logs.clone();
        self.appearance.updates = state.updates;
        self.appearance.audio = state.audio;
        self.audio.update(state.audio, None, cx);
        self.layout.reveal_layout = true;
    }

    pub(crate) fn undo_settings(&mut self, cx: &mut Context<Self>) {
        let Some(initial) = self.appearance.opened.clone() else {
            return;
        };
        self.appearance.preview.cancel();
        self.appearance.log_picker = None;
        self.appearance.recording = None;
        self.appearance.rule_editor = Default::default();
        let was_nested =
            self.appearance.font_editor.is_some() || self.appearance.color_editor.is_some();
        self.appearance.font_editor = None;
        self.appearance.color_editor = None;
        self.appearance.duration_picker = None;
        self.appearance.opacity_drag = None;
        self.appearance.error.clear();
        self.interaction.marked.clear();
        if was_nested {
            self.ask(Mode::Appearance);
        }
        if self.appearance.log_editor
            && let Some(p) = &mut self.prompt
        {
            p.value.clear();
        }
        self.install_snapshot(&initial, cx);
        if self.audio.focus_active() {
            self.set_pomodoro(false, cx);
        }
        if let Some((owner, enabled)) = self.appearance.initial_fast.clone() {
            self.apply_fast_save(&owner, enabled);
            self.appearance.fast_save = Some((owner, enabled));
        }
        self.appearance.notice = "已撤销本次设置修改".into();
        self.save_settings(cx);
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        let Some((_, bg)) = self.appearance.original.take() else {
            return;
        };
        self.appearance.log_picker = None;
        self.appearance.log_editor = false;
        self.appearance.font_editor = None;
        self.appearance.color_editor = None;
        self.appearance.duration_picker = None;
        self.appearance.opacity_drag = None;
        self.appearance.search.clear();
        self.appearance.search_focused = false;
        self.prompt = None;
        self.interaction.marked.clear();
        self.appearance.recording = None;
        self.appearance.preview.cancel();
        self.appearance.opened = None;
        self.appearance.written = None;
        self.appearance.initial_fast = None;
        self.appearance.fast_save = None;
        if self.audio.preview.is_some() {
            self.audio.update(self.appearance.audio, None, cx);
        }
        discard(&bg, &self.appearance.backdrop, cx);
        self.apply_pending_config(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::Snapshot;

    #[test]
    fn detects_audio_edits_independently_of_the_legacy_chime_setting() {
        let initial = Snapshot {
            theme: Default::default(),
            picture: Default::default(),
            keys: Default::default(),
            prefs: Default::default(),
            for_disk: Default::default(),
            disk_options: Default::default(),
            audio: Default::default(),
            updates: Default::default(),
            logs: Default::default(),
            reset: false,
        };
        let mut edited = initial.clone();
        edited.picture.chime = true;
        let legacy = edited.clone();
        assert!(edited.matches(&legacy));
        edited.audio.music_volume = Some(19);
        edited.audio.music_noise = Some(8);
        assert!(!edited.matches(&legacy));
    }
}
