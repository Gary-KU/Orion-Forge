//! Optional SSH and serial receive history. Filter, clipboard and export actions
//! operate on inert text. No control ever writes back to the device.
mod config;
pub(crate) mod output;
mod rows;
pub(crate) use config::{Config, Preferences};

use super::*;
use crate::view::{R_MD, R_SM, R_XL};
use forge_terminal::SerialLog;
use std::cell::RefCell;

pub(crate) struct Panel {
    log: SerialLog,
    id: Rc<()>,
    rows: RefCell<rows::Visible>,
    timestamps: bool,
    choosing: bool,
    capacity: std::cell::Cell<usize>,
    recording: std::cell::Cell<bool>,
    note: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Time,
    Latest,
    Export,
    StartRecord,
    StopRecord,
    Folder,
    Close,
}

fn log_offset(key: &str, offset: usize, count: usize, capacity: usize) -> usize {
    let last = count.saturating_sub(capacity);
    let page = capacity.saturating_sub(1).max(1);
    match key {
        "home" => last,
        "end" => 0,
        "up" => offset.saturating_add(1),
        "down" => offset.saturating_sub(1),
        "pageup" => offset.saturating_add(page),
        "pagedown" => offset.saturating_sub(page),
        _ => offset,
    }
    .min(last)
}

impl Workspace {
    fn log_session(&self) -> Option<&Session> {
        match &self.tabs.get(self.active)?.content {
            Content::Shell(sh) if sh.desk.is_some() || sh.term.serial_log().is_some() => Some(sh),
            _ => None,
        }
    }

    pub(crate) fn can_session_log(&self) -> bool {
        self.log_session().is_some()
    }

    pub(crate) fn log_recording(&self) -> bool {
        self.log_session()
            .is_some_and(|sh| sh.term.session_log().is_some_and(|l| l.recording()))
    }

    pub(crate) fn configure_log(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Content::Shell(sh) = &self.tabs[index].content
            && sh.term.serial_log().is_some()
        {
            self.logging.apply(sh);
            if self.logging.prefs.automatic {
                self.start_log(index, self.logging.prefs.timestamps, String::new(), cx);
            }
        }
    }

    pub(super) fn start_log(
        &mut self,
        index: usize,
        timestamps: bool,
        filter: String,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[index];
        if tab.writing_log() {
            return;
        }
        let Content::Shell(sh) = &mut tab.content else {
            return;
        };
        let Some(log) = sh.term.session_log() else {
            return;
        };
        if sh.term.exited() {
            return;
        }
        sh.log_pending = true;
        let owner = Rc::downgrade(&sh.id);
        let name = sh
            .desk
            .as_ref()
            .map_or_else(|| tab.name.clone(), |d| d.host.clone());
        let folder = self.logging.prefs.folder.clone();
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor()
                    .spawn(async move {
                        output::record(&log, folder.as_deref(), &name, timestamps, filter)
                    })
                    .await;
            let _ = this.update(cx, |s, cx| {
                for (index, tab) in s.tabs.iter_mut().enumerate() {
                    if let Content::Shell(sh) = &mut tab.content
                        && owner.ptr_eq(&Rc::downgrade(&sh.id))
                    {
                        sh.log_pending = false;
                        match result {
                            Ok(path) => {
                                sh.log_path = Some(path);
                            }
                            Err(msg) => {
                                s.status = format!("无法记录会话日志。{msg}");
                                if index == s.active
                                    && let Some(Prompt {
                                        mode: Mode::SerialLog(panel),
                                        ..
                                    }) = &mut s.prompt
                                {
                                    panel.note = s.status.clone();
                                }
                            }
                        }
                        cx.notify();
                        break;
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn log_indicator(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let on = self.log_recording();
        div()
            .id("session-record")
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .rounded(px(forge_ui::R_XS))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(if on { p.error } else { p.muted })),
            )
            .child(if on { "记录中" } else { "日志" })
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                if s.prompt.is_none() && s.picker.is_none() && s.jobs.operation.is_none() {
                    s.open_serial_log();
                    cx.notify();
                }
                cx.stop_propagation();
            }))
    }

    pub(crate) fn open_serial_log(&mut self) {
        let Some(session) = self.log_session() else {
            self.status = "请先选择 SSH 或串口标签".into();
            return;
        };
        let log = session.term.enable_session_log();
        self.dismiss();
        self.interaction.marked.clear();
        self.prompt = Some(Prompt {
            mode: Mode::SerialLog(Box::new(Panel {
                log,
                id: Rc::new(()),
                rows: RefCell::default(),
                timestamps: self.logging.prefs.timestamps,
                choosing: false,
                capacity: Default::default(),
                recording: Default::default(),
                note: String::new(),
            })),
            value: String::new(),
        });
    }

    pub(crate) fn session_log_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(Prompt {
            mode: Mode::SerialLog(panel),
            value,
        }) = &self.prompt
        else {
            return false;
        };
        let m = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if m.control || m.platform || m.shift || !self.interaction.marked.is_empty() {
            return false;
        }
        let capacity = panel.capacity.get();
        if !m.alt {
            if !matches!(key, "up" | "down" | "pageup" | "pagedown" | "home" | "end") {
                return false;
            }
            let mut rows = panel.rows.borrow_mut();
            rows.offset = log_offset(key, rows.offset, rows.count(), capacity);
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        let action = match key {
            "t" => Control::Time,
            "r" => {
                if panel.recording.get() {
                    Control::StopRecord
                } else {
                    Control::StartRecord
                }
            }
            "f" => Control::Folder,
            "e" => Control::Export,
            _ => return false,
        };
        cx.stop_propagation();
        if event.is_held || capacity == 0 || panel.choosing {
            return true;
        }
        let pending = self.log_session().is_some_and(|s| s.log_pending);
        let state = panel.log.since(u64::MAX);
        // Pending native dialogs and a changed recording state can invalidate
        // a rendered button. Never turn a stale stop request into a new file.
        if matches!(action, Control::StartRecord | Control::StopRecord)
            && (panel.recording.get() != state.recording || pending)
        {
            return true;
        }
        if action == Control::Export
            && (pending
                || panel.rows.borrow().count() == 0
                || !panel.rows.borrow().filter().eq_ignore_ascii_case(value))
        {
            return true;
        }
        self.log_control(action, cx);
        true
    }

    fn log_control(&mut self, action: Control, cx: &mut Context<Self>) {
        if action == Control::Close {
            self.prompt_key("escape", cx);
            return;
        }
        if action == Control::Folder {
            if let Some(path) = self
                .log_session()
                .and_then(|s| s.log_path.as_ref())
                .and_then(|p| p.parent())
            {
                match output::check_folder(path) {
                    Ok(dir) => cx.open_with_system(&dir),
                    Err(e) => self.status = e,
                }
            }
            cx.notify();
            return;
        }
        let pending = self.log_session().is_some_and(|s| s.log_pending);
        let Some(Prompt {
            mode: Mode::SerialLog(panel),
            value,
        }) = &mut self.prompt
        else {
            return;
        };
        let state = panel.log.since(u64::MAX);
        match action {
            Control::Latest => panel.rows.borrow_mut().offset = 0,
            Control::Time => panel.timestamps = !panel.timestamps,
            Control::StopRecord => {
                // Guard against a stale click after overflow/error/disconnect.
                if panel.recording.get() && state.recording {
                    panel.log.stop();
                    panel.note.clear();
                }
            }
            Control::StartRecord => {
                if !panel.recording.get()
                    && !pending
                    && !panel.choosing
                    && !state.recording
                    && !state.busy
                    && !state.ended
                {
                    panel.note.clear();
                    let filter = value.clone();
                    let timestamps = panel.timestamps;
                    self.start_log(self.active, timestamps, filter, cx);
                }
            }
            Control::Export if !panel.choosing && !state.busy => {
                let token = Rc::downgrade(&panel.id);
                let log = panel.log.clone();
                let filter = value.clone();
                let timestamps = panel.timestamps;
                panel.choosing = true;
                panel.note.clear();
                let dir = self
                    .logging
                    .prefs
                    .folder
                    .as_deref()
                    .filter(|p| p.is_dir())
                    .unwrap_or(&self.cwd);
                let chosen = cx.prompt_for_new_path(dir, Some("session.log"));
                cx.spawn(async move |this, cx| {
                    let choice = chosen.await;
                    // A closed/replaced prompt must not start a recording.
                    if token.upgrade().is_none() {
                        return;
                    }
                    let note = match choice {
                        Ok(Ok(Some(path))) => {
                            cx.background_executor()
                                .spawn(async move {
                                    output::begin(&log, &path, false, timestamps, filter)
                                        .err()
                                        .unwrap_or_default()
                                })
                                .await
                        }
                        Ok(Ok(None)) => "已取消，未创建日志".to_owned(),
                        _ => "无法选择本地日志位置".to_owned(),
                    };
                    let _ = this.update(cx, |s, cx| {
                        if let Some(Prompt {
                            mode: Mode::SerialLog(panel),
                            ..
                        }) = &mut s.prompt
                            && token.ptr_eq(&Rc::downgrade(&panel.id))
                        {
                            panel.choosing = false;
                            panel.note = note;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            _ => (),
        }
        cx.notify();
    }

    pub(crate) fn serial_log_panel(
        &self,
        p: &Prompt,
        panel: &Panel,
        room: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let width = (room - 16.).clamp(0., 940.);
        let small = height < 290.;
        let narrow = width < 480.;
        let padding = if narrow || small { 6. } else { 14. };
        let fixed = 2. * padding + if small { 108. } else { 138. };
        let capacity = (((height - fixed - 12.) / 22.).floor() as usize).clamp(1, 32);
        let mut cache = panel.rows.borrow_mut();
        let info = cache.refresh(&panel.log, &p.value, capacity);
        panel.capacity.set(capacity);
        panel.recording.set(info.recording);
        let session = self.log_session();
        let pending = session.is_some_and(|s| s.log_pending);
        let busy = pending || info.busy || panel.choosing;
        let count = cache.count();
        let control = |action: Control, label: &'static str, enabled: bool, selected: bool| {
            let color = if !enabled {
                skin.muted
            } else if selected {
                skin.accent
            } else {
                skin.primary
            };
            div()
                .id(("serial-log", action as usize))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .px(px(if narrow { 6. } else { 10. }))
                .h(px(28.))
                .text_size(px(12.))
                .text_color(rgb(color))
                .rounded(px(R_SM))
                .when(selected, |d| d.bg(rgba(skin.soft)))
                .when(!selected, |d| d.bg(rgb(skin.surface)))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(rgb(skin.hover)))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.log_control(action, cx);
                            cx.stop_propagation();
                        }))
                })
                .child(label)
        };
        let mut panel_view = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .w(px(width))
            .max_h(px((height - 4.).max(0.)))
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(skin.edge))
            .bg(rgb(skin.elevated))
            .text_size(px(13.))
            .text_color(rgb(skin.primary))
            .p(px(padding));
        if !small {
            let omitted = info.first.saturating_sub(1);
            let summary = if omitted > 0 {
                format!("匹配 {count}  ·  更早 {omitted} 行已移出")
            } else {
                format!("匹配 {count} 行")
            };
            panel_view = panel_view.child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(30.))
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child("会话日志"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_size(px(12.))
                            .text_color(rgb(skin.secondary))
                            .child(summary),
                    )
                    .child(control(Control::Close, "关闭", true, false)),
            );
        }
        let mut list = div()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .rounded(px(R_MD))
            .bg(rgb(skin.canvas))
            .h(px(capacity as f32 * 22.))
            .font_family(fonts::mono())
            .text_size(px(13.));
        let rules = session
            .and_then(|sh| self.logging.rules_for(sh))
            .map(AsRef::as_ref);
        for row in cache.visible(capacity) {
            list = list.child(rows::render(
                row,
                cache.filter(),
                panel.timestamps,
                narrow,
                skin,
                rules,
                cx,
            ));
        }
        if count == 0 {
            list = list.child(
                div()
                    .px_2()
                    .line_height(px(22.))
                    .text_color(rgb(skin.secondary))
                    .child(if !p.value.is_empty() {
                        "没有匹配行"
                    } else if info.ended {
                        "会话已断开"
                    } else {
                        "等待新输出…"
                    }),
            );
        }
        let note = if !panel.note.is_empty() {
            &panel.note
        } else if pending {
            "正在创建本地日志…"
        } else if panel.choosing {
            "请选择本地新文件，扩展名 .log 或 .txt"
        } else if info.recording && session.is_some_and(|s| s.desk.is_some()) {
            "SSH 仅记录本次开启后的匹配输出，关闭面板后继续"
        } else if info.recording {
            "录制中 · 沿用开始时的筛选与时间设置，关闭面板后继续"
        } else if info.ended {
            "会话已断开 · 可导出当前筛选结果"
        } else if session.is_some_and(|s| s.desk.is_some())
            && !info.busy
            && matches!(info.message, "" | "已写入本地日志")
        {
            "SSH 只记录开启后的新输出，可能含敏感信息 · 如需已有内容，请选「导出当前」"
        } else if !info.message.is_empty() {
            info.message
        } else {
            "记录当前及后续匹配行，可能包含敏感信息 · 可在设置 → 终端中更改日志目录"
        };
        let bar = div()
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap_1()
            .overflow_hidden()
            .child(control(Control::Time, "本地时间", true, panel.timestamps))
            .child(control(
                Control::Latest,
                "最新",
                cache.offset > 0,
                cache.offset > 0,
            ))
            .child(div().flex_1().min_w_0())
            .when(session.is_some_and(|s| s.log_path.is_some()), |d| {
                d.child(control(Control::Folder, "目录", true, false))
            })
            .child(control(
                Control::Export,
                if narrow { "导出" } else { "导出当前" },
                !busy && count > 0,
                false,
            ))
            .child(control(
                if info.recording {
                    Control::StopRecord
                } else {
                    Control::StartRecord
                },
                if info.recording {
                    "停止记录"
                } else if narrow {
                    "录制"
                } else {
                    "开始记录"
                },
                info.recording || (!busy && !info.ended),
                info.recording,
            ));
        panel_view = panel_view
            .child(self.prompt_input(p, "过滤会话输出…", cx))
            .child(bar)
            .child(list)
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .line_height(px(24.))
                    .text_size(px(12.))
                    .text_color(rgb(if info.recording {
                        skin.accent
                    } else {
                        skin.secondary
                    }))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(note.to_owned()),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba((skin.canvas << 8) | 0x62))
            .child(panel_view)
            .on_scroll_wheel(cx.listener(move |s, event: &ScrollWheelEvent, _, cx| {
                let delta = f32::from(event.delta.pixel_delta(px(22.)).y);
                if let Some(Prompt {
                    mode: Mode::SerialLog(panel),
                    ..
                }) = &s.prompt
                {
                    panel.rows.borrow_mut().scroll(delta, capacity);
                    cx.notify();
                }
                cx.stop_propagation();
            }))
    }
}

#[cfg(test)]
mod keyboard_tests {
    use super::log_offset;
    #[test]
    fn scroll_relative_to_latest_preserves_page_overlap() {
        assert_eq!(log_offset("home", 0, 100, 10), 90);
        assert_eq!(log_offset("pageup", 0, 100, 10), 9);
        assert_eq!(log_offset("pagedown", 90, 100, 10), 81);
        assert_eq!(log_offset("up", 90, 100, 10), 90);
        assert_eq!(log_offset("down", 0, 100, 10), 0);
        assert_eq!(log_offset("end", 90, 100, 10), 0);
        assert_eq!(log_offset("pageup", 0, 3, 1), 1);
        assert_eq!(log_offset("up", 2, 0, 3), 0);
    }
}
