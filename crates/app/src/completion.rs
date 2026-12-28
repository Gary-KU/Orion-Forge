//! Bounded command feedback. Only a session number, code and duration may
//! leave the app. Remote bytes never supply the toast text or an action.
use crate::{Content, Workspace};
use forge_terminal::CommandResult;
use gpui::{prelude::*, *};
use std::time::{Duration, Instant};

const LONG_MS: u32 = 10_000;

pub(crate) struct Monitor {
    pub last: Option<CommandResult>,
    muted: bool,
    since: Instant,
    pub notified: Option<bool>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            last: None,
            muted: false,
            since: Instant::now(),
            notified: None,
        }
    }
}

fn duration(ms: u32) -> String {
    let sec = ms / 1000;
    match sec {
        0 => format!("{ms} ms"),
        1..60 => format!("{sec}.{:02} s", ms % 1000 / 10),
        60..3600 => format!("{}m {:02}s", sec / 60, sec % 60),
        _ => format!("{}h {:02}m {:02}s", sec / 3600, sec / 60 % 60, sec % 60),
    }
}

impl Monitor {
    fn accept(&mut self, c: CommandResult, now: Instant) -> bool {
        if self.last.is_some_and(|old| old.started_us == c.started_us) {
            return false;
        }
        self.last = Some(c);
        // A remote shell can forge a report. Require local elapsed time as
        // well and never use the report as proof of success for any operation.
        let elapsed = now.saturating_duration_since(self.since);
        self.since = now;
        !self.muted
            && c.elapsed_ms >= LONG_MS
            && elapsed + Duration::from_millis(500) >= Duration::from_millis(LONG_MS.into())
    }
}

fn summary(c: CommandResult) -> String {
    format!("{}  ·  退出 {}", duration(c.elapsed_ms), c.code)
}

impl Workspace {
    pub(crate) fn command_finished(
        &mut self,
        owner: &std::rc::Weak<()>,
        c: CommandResult,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = owner.upgrade() else {
            return;
        };
        let Some((index, sh)) =
            self.tabs
                .iter_mut()
                .enumerate()
                .find_map(|(i, t)| match &mut t.content {
                    Content::Shell(sh) if std::rc::Rc::ptr_eq(&owner, &sh.id) => Some((i, sh)),
                    _ => None,
                })
        else {
            return;
        };
        let announce = sh.timing.accept(c, Instant::now());
        if index == self.active {
            cx.notify();
        }
        if !announce {
            return;
        }
        // Tell the result through the sky behind the terminal: an aurora
        // for success, a passing cloud for failure. The code alone decides.
        if self.prefs.weather_feedback {
            self.weather.trigger(if c.code == 0 {
                crate::weather::Sky::Aurora
            } else {
                crate::weather::Sky::Cloud
            });
        }
        self.audio.completed(c.code == 0);
        sh.timing.notified = None;
        let info = format!("终端 {}  ·  {}", index + 1, summary(c));
        if self.status.is_empty() && self.prompt.is_none() && self.jobs.operation.is_none() {
            self.status = format!("命令完成  ·  {info}");
        }
        cx.notify();
        let target = std::rc::Rc::downgrade(&owner);
        let work = cx.background_executor().spawn(async move { native(&info) });
        cx.spawn(async move |this, cx| {
            let ok = work.await;
            let _ = this.update(cx, |s, cx| {
                for (i, tab) in s.tabs.iter_mut().enumerate() {
                    if let Content::Shell(sh) = &mut tab.content
                        && target.ptr_eq(&std::rc::Rc::downgrade(&sh.id))
                    {
                        sh.timing.notified = Some(ok);
                        if i == s.active {
                            cx.notify();
                        }
                        break;
                    }
                }
            });
        })
        .detach();
    }
    pub(crate) fn completion_chip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let Content::Shell(sh) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let c = sh.timing.last?;
        let p = self.theme.palette();
        let suffix = if sh.timing.muted {
            "  静音"
        } else if sh.timing.notified == Some(false) {
            "  仅应用内"
        } else {
            ""
        };
        Some(
            div()
                .id("command-elapsed")
                .flex_none()
                .cursor_pointer()
                .rounded(px(4.))
                .px_1()
                .hover(move |d| d.bg(rgb(p.hover)))
                .text_color(rgb(if c.code == 0 { p.ok } else { p.error }))
                .child(format!("{}{suffix}", summary(c)))
                .on_click(cx.listener(|s, _, w, cx| {
                    if s.prompt.is_none()
                        && s.picker.is_none()
                        && s.jobs.operation.is_none()
                        && let Some(Content::Shell(sh)) =
                            s.tabs.get_mut(s.active).map(|t| &mut t.content)
                    {
                        sh.timing.muted = !sh.timing.muted;
                        s.status = if sh.timing.muted {
                            "本会话已关闭长命令完成通知"
                        } else {
                            "本会话已开启完成通知 · 10 秒及以上"
                        }
                        .into();
                        w.focus(&s.focus);
                        cx.notify();
                    }
                    cx.stop_propagation();
                })),
        )
    }
}

#[cfg(not(windows))]
fn native(_: &str) -> bool {
    false
}

// New Windows desktop identities can lack a settings row until Show has
// accepted the first toast. Only this exact lookup error is inconclusive.
// Show still applies the user's OS notification and focus policies.
#[cfg(windows)]
fn can_submit(
    setting: ::windows::core::Result<::windows::UI::Notifications::NotificationSetting>,
) -> ::windows::core::Result<bool> {
    match setting {
        Ok(s) => Ok(s == ::windows::UI::Notifications::NotificationSetting::Enabled),
        Err(e) if e.code().0 as u32 == 0x8007_0490 => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn native(info: &str) -> bool {
    use ::windows::{
        Data::Xml::Dom::XmlDocument,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::{HSTRING, Result, h},
    };
    fn submit(info: &str) -> Result<bool> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(h!(r#"<toast duration="short"><visual><binding template="ToastGeneric"><text>ForgeTerm · 命令完成</text><text/></binding></visual><audio silent="true"/></toast>"#))?;
        let body = xml.GetElementsByTagName(h!("text"))?.Item(1)?;
        body.SetInnerText(&HSTRING::from(info))?;
        let app = h!("OrionForge.ForgeTerm");
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(app)?;
        if !can_submit(notifier.Setting())? {
            return Ok(false);
        }
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        if std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--smoke-bridge")
        {
            // Exercise the real OS queue without displaying a synthetic
            // failure. Only touch our uniquely tagged test item.
            let tag = HSTRING::from(format!("ft{}", std::process::id()));
            let group = h!("smoke");
            toast.SetSuppressPopup(true)?;
            toast.SetTag(&tag)?;
            toast.SetGroup(group)?;
            notifier.Show(&toast)?;
            let history = ToastNotificationManager::History()?;
            let probe = || -> Result<bool> {
                for _ in 0..16 {
                    std::thread::sleep(Duration::from_millis(125));
                    let list = history.GetHistoryWithId(app)?;
                    for i in 0..list.Size()? {
                        let item = list.GetAt(i)?;
                        if item.Tag()? == tag && item.Group()? == *group {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            };
            let result = probe();
            history.RemoveGroupedTagWithId(&tag, group, app)?;
            return result;
        }
        notifier.Show(&toast)?;
        Ok(true)
    }
    // A dedicated MTA keeps WinRT setup off the UI thread and does not alter
    // GPUI's apartment. Balance every successful initialization on that thread.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("forge-toast".into())
            .spawn_scoped(scope, move || {
                // SAFETY: this is a fresh thread and all COM objects die in submit.
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    return false;
                }
                let result = submit(info);
                unsafe { RoUninitialize() };
                match result {
                    Ok(enabled) => enabled,
                    Err(err) => {
                        eprintln!("ForgeTerm notification unavailable: {:?}", err.code());
                        false
                    }
                }
            })
            .is_ok_and(|h| h.join().unwrap_or(false))
    })
}

#[cfg(test)]
mod tests {
    use super::{CommandResult, Duration, Monitor, duration, summary};
    #[test]
    #[cfg(windows)]
    fn first_notification_can_initialize_but_disabled_and_denied_stay_blocked() {
        use ::windows::{
            UI::Notifications::NotificationSetting,
            core::{Error, HRESULT},
        };
        assert!(
            super::can_submit(Err(Error::from_hresult(HRESULT(0x8007_0490u32 as i32)))).unwrap()
        );
        assert!(!super::can_submit(Ok(NotificationSetting::DisabledForApplication)).unwrap());
        assert!(
            super::can_submit(Err(Error::from_hresult(HRESULT(0x8007_0005u32 as i32)))).is_err()
        );
    }

    #[test]
    fn notification_requires_elapsed_time_and_never_replays_or_exposes_text() {
        let mut m = Monitor::default();
        let now = m.since;
        let mut c = CommandResult {
            code: 2,
            elapsed_ms: 61008,
            started_us: 1,
        };
        assert_eq!(summary(c), "1m 01s  ·  退出 2");
        assert!(!m.accept(c, now)); // forged long report at startup
        c.started_us += 1;
        assert!(m.accept(c, now + Duration::from_secs(61)));
        assert!(!m.accept(c, now + Duration::from_secs(62)));
        m.muted = true;
        c.started_us += 1;
        assert!(!m.accept(c, now + Duration::from_secs(122)));
        m.muted = false;
        c.started_us += 1;
        c.elapsed_ms = 9999;
        assert!(!m.accept(c, now + Duration::from_secs(133)));
        assert_eq!(duration(0), "0 ms");
        assert_eq!(duration(3662000), "1h 01m 02s");
    }
}
