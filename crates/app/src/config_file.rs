//! User-maintained, read-only TOML overrides. The ordinary settings writer
//! continues to own only its existing files; it never edits this document.
use super::*;
use appearance::{Choice, Options};
use format::Layer;
use theme::Theme;

mod format;
pub(crate) mod smoke;
#[cfg(test)]
mod tests;
mod watch;

const FILE: &str = "forgeterm.toml";
pub(crate) const MANAGED: &str = "此项由 forgeterm.toml 管理";

#[derive(Default)]
pub(crate) struct State {
    layer: Layer,
    base: Option<(Theme, Options)>,
    pending: Option<Layer>,
    error: Option<String>,
    // Dropping the workspace cancels the sole background polling task.
    _worker: Option<Task<()>>,
}

impl State {
    pub(crate) fn controls_theme(&self) -> bool {
        self.layer.theme.is_some()
    }

    pub(crate) fn manages(&self, choice: Choice) -> bool {
        self.layer.manages(choice)
    }

    pub(crate) fn defaults(&self) -> (Theme, Options) {
        let mut options = Options::default();
        self.layer.merge(&mut options, None);
        (self.layer.theme.unwrap_or_default(), options)
    }

    /// Remove overrides *only* from the outgoing GUI snapshot. Include any
    /// unrelated GUI changes, but do not copy dotfile values to workbench-v4.
    pub(crate) fn for_disk(&self, mut prefs: Options, disk: Options) -> Options {
        self.layer.merge(&mut prefs, Some(disk));
        prefs
    }

    fn replace(&mut self, next: Layer, mut theme: Theme, mut prefs: Options) -> (Theme, Options) {
        if let Some((old_theme, old_prefs)) = self.base.take() {
            if self.controls_theme() {
                theme = old_theme;
            }
            self.layer.merge(&mut prefs, Some(old_prefs));
        }
        self.layer = next;
        if next != Layer::default() {
            self.base = Some((theme, prefs));
            next.merge(&mut prefs, None);
        }
        (next.theme.unwrap_or(theme), prefs)
    }
}

impl Workspace {
    pub(crate) fn start_config_file(&mut self, cx: &mut Context<Self>) {
        let path = match watch::path() {
            Ok(path) => path,
            Err(error) => {
                self.status = format!("{FILE} · {error}");
                return;
            }
        };
        // Initial bounded read matches the startup preference reads, before
        // the first paint. Subsequent IO and parsing run off the UI thread.
        let initial = watch::read(&path);
        if !matches!(initial, Ok(None)) {
            self.receive_config(watch::decode(&initial), cx);
        }
        let (tx, rx) = async_channel::bounded(1);
        self.config_file._worker = Some(
            cx.background_executor()
                .spawn(watch::run(path, initial, tx)),
        );
        cx.spawn(async move |this, cx| {
            while let Ok(change) = rx.recv().await {
                if this
                    .update(cx, |s, cx| s.receive_config(change, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn receive_config(&mut self, change: Result<Layer, String>, cx: &mut Context<Self>) {
        match change {
            Ok(layer) => {
                self.config_file.error = None;
                self.config_file.pending = Some(layer);
                if self.appearance_open() {
                    self.appearance.notice = "关闭设置后应用 forgeterm.toml".into();
                    cx.notify();
                }
                self.apply_pending_config(cx);
            }
            Err(reason) => {
                self.config_file.pending = None;
                let error = format!("{FILE} · {reason} · 保留原设置");
                self.status.clone_from(&error);
                if self.appearance_open() {
                    self.appearance.notice.clone_from(&error);
                }
                self.config_file.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(crate) fn apply_pending_config(&mut self, cx: &mut Context<Self>) {
        if self.config_file.pending.is_none()
            || self.appearance_open()
            || self.appearance.saving
            || self.jobs.saving_options
        {
            return;
        }
        if self.jobs.saving_theme {
            // The standalone theme shortcut coalesces writes by observing
            // self.theme. Let that transaction finish before changing it.
            cx.spawn(async move |this, cx| {
                Timer::after(std::time::Duration::from_millis(100)).await;
                let _ = this.update(cx, |s, cx| s.apply_pending_config(cx));
            })
            .detach();
            return;
        }
        let Some(next) = self.config_file.pending.take() else {
            return;
        };
        let (theme, prefs) = self.config_file.replace(next, self.theme, self.prefs);
        if theme != self.theme {
            self.paint_theme(theme);
        }
        if prefs != self.prefs {
            self.prefs = prefs;
            self.apply_options_side_effects();
            self.layout.reveal_layout = true;
        }
        if self.config_file.error.is_none() && self.status.starts_with(FILE) {
            self.status.clear();
        }
        cx.notify();
    }
}
