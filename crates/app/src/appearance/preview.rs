//! A window admits one active raster job and one replaceable choice. Picker
//! replies and raster jobs only keep a weak ticket, so even closing a window
//! invalidates outstanding work. The foreground is the sole queue writer.
use super::*;
use std::sync::Weak;

#[derive(Clone)]
enum Job {
    Scene(usize),
    File(PathBuf),
}

enum Request {
    Picker,
    Load(Job),
}

#[derive(Default)]
pub(super) struct Queue {
    wanted: Option<Arc<Request>>,
    // A cancelled decoder can still be inside a synchronous codec call.
    running: bool,
}

impl Queue {
    pub(super) fn busy(&self) -> bool {
        self.wanted.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.wanted = None;
    }

    fn choose(&mut self, request: Request) -> Weak<Request> {
        let value = Arc::new(request);
        let ticket = Arc::downgrade(&value);
        self.wanted = Some(value);
        ticket
    }

    fn start(&mut self) -> Option<(Job, Weak<Request>)> {
        if self.running {
            return None;
        }
        let wanted = self.wanted.as_ref()?;
        let Request::Load(job) = wanted.as_ref() else {
            return None;
        };
        self.running = true;
        Some((job.clone(), Arc::downgrade(wanted)))
    }

    fn finish(&mut self, ticket: &Weak<Request>) -> bool {
        self.running = false;
        if ticket.strong_count() == 0 {
            return false;
        }
        self.cancel();
        true
    }
}

impl Workspace {
    pub(super) fn pick_picture(&mut self, cx: &mut Context<Self>) {
        let ticket = self.appearance.preview.choose(Request::Picker);
        let chooser = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择背景图片".into()),
        });
        cx.spawn(async move |this, cx| {
            let reply = chooser.await;
            let _ = this.update(cx, |s, cx| {
                // Validate before touching a path, including after closing and
                // reopening preferences while the native dialog was pending.
                if ticket.strong_count() == 0 {
                    return;
                }
                s.appearance.preview.cancel();
                if !s.appearance_open() {
                    return;
                }
                match reply {
                    Ok(Ok(paths)) => {
                        if let Some(path) = paths.and_then(|mut p| p.pop()) {
                            s.preview_local_path(path, cx);
                        }
                    }
                    _ => s.appearance.error = "无法打开文件选择器，请重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn preview_local_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.appearance_open() {
            return;
        }
        self.appearance.error.clear();
        self.appearance
            .preview
            .choose(Request::Load(Job::File(path)));
        self.pump_preview(cx);
        cx.notify();
    }

    pub(super) fn preview_scene(&mut self, index: usize, cx: &mut Context<Self>) {
        let a = &mut self.appearance;
        if a.backdrop.preset() == Some(index) {
            a.preview.cancel();
        } else if let Some((_, cached)) = &a.original
            && cached.preset() == Some(index)
        {
            let original = cached.clone();
            a.preview.cancel();
            self.swap_picture(original, cx);
        } else if !matches!(a.preview.wanted.as_deref(),
            Some(Request::Load(Job::Scene(n))) if *n == index)
        {
            a.preview.choose(Request::Load(Job::Scene(index)));
            self.pump_preview(cx);
        }
    }

    fn pump_preview(&mut self, cx: &mut Context<Self>) {
        let Some((job, ticket)) = self.appearance.preview.start() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let worker = ticket.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let cancelled = || worker.strong_count() == 0;
                    match job {
                        Job::Scene(index) => Backdrop::landscape(index, &cancelled),
                        Job::File(path) => Backdrop::load(path, &cancelled),
                    }
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                let current = s.appearance.preview.finish(&ticket);
                if !s.appearance_open() {
                    s.appearance.preview.cancel();
                    return;
                }
                if !current {
                    drop(result);
                    s.pump_preview(cx);
                    return;
                }
                match result {
                    Ok(bg) => {
                        s.swap_picture(bg, cx);
                        s.save_settings(cx);
                    }
                    Err(e) => s.appearance.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Job, Queue, Request};

    #[test]
    fn superseded_decode_cannot_publish_or_overlap_its_replacement() {
        let mut q = Queue::default();
        q.choose(Request::Load(Job::File("large.jpg".into())));
        let (_, old) = q.start().unwrap();
        for i in 0..100 {
            q.choose(Request::Load(Job::Scene(i % 3)));
            assert!(q.start().is_none());
        }
        assert_eq!(old.strong_count(), 0);
        assert!(!q.finish(&old));
        assert!(q.busy());
        let (job, latest) = q.start().unwrap();
        assert!(matches!(job, Job::Scene(0)));
        assert!(q.finish(&latest));
        assert!(!q.busy());
        assert!(q.start().is_none());
    }

    #[test]
    fn cancel_reopen_and_window_drop_invalidate_picker_and_worker() {
        let mut q = Queue::default();
        let picker = q.choose(Request::Picker);
        q.cancel();
        assert!(!q.busy());
        q.choose(Request::Load(Job::Scene(1)));
        assert_eq!(picker.strong_count(), 0);
        let (_, old) = q.start().unwrap();
        q.cancel();
        assert!(!q.busy());
        let new_picker = q.choose(Request::Picker);
        assert!(!q.finish(&old));
        assert!(q.busy());
        assert!(q.start().is_none());
        assert_eq!(new_picker.strong_count(), 1);
        drop(q);
        assert_eq!(new_picker.strong_count(), 0);
    }
}
