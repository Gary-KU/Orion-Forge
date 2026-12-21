use super::*;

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
        match action {
            Log::Edit => {
                self.appearance.log_editor = true;
                self.marked.clear();
                self.ask(Mode::Keys);
            }
            Log::Ssh => prefs.ssh = !prefs.ssh,
            Log::Serial => prefs.serial = !prefs.serial,
            Log::Automatic => prefs.automatic = !prefs.automatic,
            Log::Time => prefs.timestamps = !prefs.timestamps,
            Log::Levels => prefs.levels = !prefs.levels,
            Log::Addresses => prefs.addresses = !prefs.addresses,
            Log::Sources => prefs.sources = !prefs.sources,
            Log::Remove(index) => {
                if index < prefs.terms.len() {
                    prefs.terms.remove(index);
                }
            }
            Log::Add => {
                if let Some(prompt) = &mut self.prompt {
                    match prefs.add(&prompt.value) {
                        Ok(()) => prompt.value.clear(),
                        Err(e) => self.appearance.error = e,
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
                        Ok(Some(path)) => s.appearance.log_draft.folder = Some(path),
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
