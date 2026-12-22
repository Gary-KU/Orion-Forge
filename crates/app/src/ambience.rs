//! One optional, window-bound output. GPUI publishes control changes only.
//! There is no device or worker until a sound actually needs playback.
use super::Workspace;
use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::{
    sync::{Arc, Mutex},
    thread,
};
#[cfg(any(windows, test))]
#[path = "chime.rs"]
mod chime;
#[cfg(not(any(windows, test)))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CueStyle {
    #[default]
    Marimba,
    WoodStone,
}
#[cfg(not(any(windows, test)))]
impl CueStyle {
    pub(crate) const ALL: [Self; 2] = [Self::Marimba, Self::WoodStone];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Marimba => "毛毡木琴",
            Self::WoodStone => "松木溪石",
        }
    }
    pub(crate) fn hint(self, ok: bool) -> &'static str {
        match (self, ok) {
            (Self::Marimba, true) => "木琴双音",
            (Self::Marimba, false) => "低音木琴",
            (Self::WoodStone, true) => "松木轻敲与水声",
            (Self::WoodStone, false) => "低沉落木声",
        }
    }
}
#[cfg(any(windows, test))]
pub(crate) use chime::CueStyle;
#[cfg(any(windows, test))]
mod mixer;
#[cfg(windows)]
mod output;
#[cfg(any(windows, test))]
mod scenes;

pub(super) const NAMES: [&str; 5] = ["林间微风", "小雨", "溪流", "壁炉", "峡湾夜"];
#[cfg(any(windows, test))]
const RATE: usize = 48_000;
#[cfg(any(windows, test))]
const HZ: f32 = RATE as f32;
#[cfg(any(windows, test))]
const BLOCK: usize = RATE / 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    pub enabled: [bool; 5],
    pub volume: [u8; 5],
    pub master: u8,
    pub muted: bool,
    pub success: bool,
    pub failure: bool,
    #[serde(default)]
    pub cue_style: CueStyle,
    pub minutes: u8,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: [false; 5],
            volume: [55; 5],
            master: 40,
            muted: false,
            success: false,
            failure: false,
            cue_style: CueStyle::default(),
            minutes: 25,
        }
    }
}
impl Preferences {
    pub fn valid(self) -> bool {
        self.master <= 100
            && self.volume.iter().all(|v| *v <= 100)
            && self.enabled.into_iter().filter(|v| *v).count() <= 2
            && matches!(self.minutes, 25 | 50)
    }
    pub fn toggle(&mut self, i: usize) -> Result<(), String> {
        if i >= 5 || !self.enabled[i] && self.enabled.into_iter().filter(|v| *v).count() >= 2 {
            return Err("最多叠加两种声景，请先关闭一种".into());
        }
        self.enabled[i] = !self.enabled[i];
        Ok(())
    }
    pub fn audible(self) -> bool {
        !self.muted && self.master > 0
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct Commands {
    prefs: Option<Preferences>,
    cue: Option<bool>,
    preview: Option<Option<usize>>,
    focus: Option<bool>,
    exit: bool,
}

#[cfg(windows)]
struct Worker {
    thread: thread::JoinHandle<()>,
    mailbox: Arc<Mutex<Commands>>,
}
#[cfg(windows)]
impl Worker {
    fn send(&self, c: Commands) {
        {
            let mut m = self.mailbox.lock().unwrap_or_else(|e| e.into_inner());
            m.prefs = c.prefs.or(m.prefs);
            m.preview = c.preview.or(m.preview);
            m.focus = c.focus.or(m.focus);
            m.cue = c.cue.or(m.cue);
            m.exit |= c.exit;
        }
        self.thread.thread().unpark();
    }
}
#[cfg(windows)]
enum Event {
    Error(String),
    FocusEnd,
    PreviewEnd(usize),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    #[default]
    Off,
    Running,
    Finished,
}

#[derive(Default)]
pub(super) struct Audio {
    pub saved: Preferences,
    current: Preferences,
    pub preview: Option<usize>,
    pub focus: Focus,
    #[cfg(windows)]
    hwnd: isize,
    #[cfg(windows)]
    worker: Option<Worker>,
    #[cfg(windows)]
    events: Option<async_channel::Sender<Event>>,
}

impl Audio {
    pub fn start(&mut self, window: &Window, prefs: Preferences, cx: &mut Context<Workspace>) {
        self.saved = prefs;
        #[cfg(windows)]
        {
            self.hwnd = output::hwnd(window);
            let (tx, rx) = async_channel::bounded(16);
            self.events = Some(tx);
            cx.spawn(async move |this, cx| {
                while let Ok(event) = rx.recv().await {
                    if this
                        .update(cx, |s, cx| {
                            match event {
                                Event::Error(reason) => {
                                    if s.appearance_open() {
                                        s.appearance.error = reason;
                                    } else {
                                        s.status = reason;
                                    }
                                    s.audio.preview = None;
                                }
                                Event::FocusEnd => {
                                    if s.audio.focus == Focus::Running {
                                        s.audio.focus = Focus::Finished;
                                    }
                                }
                                Event::PreviewEnd(i) => {
                                    if s.audio.preview == Some(i) {
                                        s.audio.preview = None;
                                    }
                                }
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        #[cfg(not(windows))]
        let _ = (window, cx);
        self.update(prefs, None);
    }
    #[cfg(windows)]
    fn send(&mut self, c: Commands) {
        if self.worker.is_none() {
            let Some(tx) = self.events.clone() else {
                return;
            };
            if !self.current.audible()
                || !(self.current.enabled.contains(&true)
                    || c.cue.is_some()
                    || self.preview.is_some()
                    || self.focus == Focus::Running)
            {
                return;
            }
            let hwnd = self.hwnd;
            let prefs = self.current;
            let mailbox = Arc::new(Mutex::new(Commands::default()));
            let queue = mailbox.clone();
            let notify = tx.clone();
            match thread::Builder::new()
                .name("forge-ambience".into())
                .spawn(move || run(hwnd, prefs, queue, notify))
            {
                Ok(thread) => self.worker = Some(Worker { thread, mailbox }),
                Err(e) => {
                    let _ = tx.try_send(Event::Error(format!("音频线程不可用 · {e}")));
                    return;
                }
            }
        }
        if let Some(worker) = &self.worker {
            worker.send(c);
        }
    }
    pub fn update(&mut self, p: Preferences, focus: Option<bool>) {
        if let Some(start) = focus {
            self.focus = if start { Focus::Running } else { Focus::Off };
        }
        self.current = p;
        self.preview = None;
        #[cfg(windows)]
        self.send(Commands {
            prefs: Some(p),
            focus,
            preview: Some(None),
            ..Default::default()
        });
    }
    pub fn audition(&mut self, i: usize) {
        self.preview = if self.preview == Some(i) {
            None
        } else {
            Some(i)
        };
        #[cfg(windows)]
        self.send(Commands {
            preview: Some(self.preview),
            ..Default::default()
        });
    }
    pub fn level(&mut self, p: Preferences) {
        self.current = p;
        #[cfg(windows)]
        self.send(Commands {
            prefs: Some(p),
            ..Default::default()
        });
    }
    pub fn cue(&mut self, ok: bool) {
        #[cfg(not(windows))]
        let _ = ok;
        #[cfg(windows)]
        if self.current.audible() {
            self.send(Commands {
                cue: Some(ok),
                ..Default::default()
            });
        }
    }
    pub fn completed(&mut self, ok: bool) {
        let enabled = if ok {
            self.current.success
        } else {
            self.current.failure
        };
        if enabled {
            self.cue(ok);
        }
    }
    pub fn shutdown(&mut self) {
        #[cfg(windows)]
        if let Some(w) = self.worker.take() {
            w.send(Commands {
                exit: true,
                ..Default::default()
            });
            let _ = w.thread.join();
        }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(windows)]
fn run(
    hwnd: isize,
    prefs: Preferences,
    mailbox: Arc<Mutex<Commands>>,
    events: async_channel::Sender<Event>,
) {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut mixer = mixer::Mixer::new(seed, prefs);
    let mut device: Option<output::Device> = None;
    let mut pcm = [0i16; BLOCK * 2];
    let mut suspended = false;
    let mut check = Instant::now();
    let mut preview = None;
    loop {
        let mut c = std::mem::take(&mut *mailbox.lock().unwrap_or_else(|e| e.into_inner()));
        let exit = c.exit;
        if exit && device.is_none() {
            break;
        }
        if check <= Instant::now() && !exit {
            suspended = output::suspended(hwnd);
            check = Instant::now() + Duration::from_millis(350);
        }
        if let Some(i) = c.preview {
            preview = i;
        }
        if suspended {
            c.cue = None;
        }
        mixer.commands(c, suspended);
        if !mixer.needs_audio() || mixer.paused() || (suspended && device.is_none()) {
            if let Some(mut d) = device.take()
                && let Err(e) = d.drain()
            {
                let _ = events.try_send(Event::Error(e));
            }
            if exit {
                break;
            }
            if suspended && mixer.needs_audio() && mixer.unmuted() {
                thread::park_timeout(Duration::from_millis(500));
            } else {
                thread::park();
            }
            check = Instant::now();
            continue;
        }
        let result = (|| -> Result<(), String> {
            if device.is_none() {
                device = Some(output::Device::open()?);
            }
            mixer.render(&mut pcm);
            device.as_mut().unwrap().write(&pcm)
        })();
        if let Err(reason) = result {
            device = None;
            let _ = events.try_send(Event::Error(reason));
            if exit {
                break;
            }
            // A failed or unplugged device must never cause a busy retry loop.
            mixer.clear_transients();
            thread::park();
            check = Instant::now();
            continue;
        }
        if std::mem::take(&mut mixer.ended) {
            let _ = events.try_send(Event::FocusEnd);
        }
        if std::mem::take(&mut mixer.preview_done)
            && let Some(i) = preview.take()
        {
            let _ = events.try_send(Event::PreviewEnd(i));
        }
        if exit {
            if let Some(mut d) = device.take() {
                let _ = d.drain();
            }
            break;
        }
    }
}
