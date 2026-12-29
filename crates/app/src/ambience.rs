//! One optional, window-bound output. GPUI publishes control changes only.
//! There is no device or worker until a sound actually needs playback.
use super::Workspace;
mod pomodoro;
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
            (Self::WoodStone, true) => "清脆双敲",
            (Self::WoodStone, false) => "低沉单敲",
        }
    }
}
#[cfg(any(windows, test))]
pub(crate) use chime::CueStyle;
#[cfg(any(windows, test))]
mod mixer;
#[cfg(any(windows, test))]
pub(crate) mod music;
#[cfg(windows)]
mod output;
#[cfg(any(windows, test))]
mod recordings;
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
#[serde(rename_all = "snake_case")]
pub(crate) enum FocusSource {
    Minecraft,
    #[serde(untagged)]
    Nature(usize),
}

impl FocusSource {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Minecraft => "Minecraft 音效",
            Self::Nature(i) => NAMES[i],
        }
    }

    pub(crate) fn valid(self) -> bool {
        match self {
            Self::Minecraft => cfg!(windows),
            Self::Nature(i) => i < NAMES.len(),
        }
    }
}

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
    // Accept obsolete switches from 0.14.27 without applying or saving them.
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "discard_switch",
        rename = "focus_sound"
    )]
    legacy_sound: (),
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "discard_switch",
        rename = "focus_chime"
    )]
    legacy_chime: (),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_scene: Option<FocusSource>,
    pub minutes: u8,
    #[serde(default = "default_break")]
    pub break_minutes: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_volume: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_noise: Option<u8>,
}
fn discard_switch<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
    bool::deserialize(d).map(|_| ())
}
fn default_break() -> u8 {
    5
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: [false; 5],
            volume: [55; 5],
            master: 30,
            muted: false,
            success: false,
            failure: false,
            cue_style: CueStyle::default(),
            legacy_sound: (),
            legacy_chime: (),
            focus_scene: None,
            minutes: 25,
            break_minutes: default_break(),
            music_volume: None,
            music_noise: None,
        }
    }
}
impl Preferences {
    pub fn music_levels(self) -> [u8; 2] {
        [
            self.music_volume.unwrap_or(20),
            self.music_noise.unwrap_or(7),
        ]
    }

    pub fn valid(self) -> bool {
        self.music_levels().into_iter().all(|level| level <= 100)
            && self.focus_scene.is_none_or(FocusSource::valid)
            && self.master <= 100
            && self.volume.iter().all(|v| *v <= 100)
            && self.enabled.into_iter().filter(|v| *v).count() <= 2
            && (1..=120).contains(&self.minutes)
            && (1..=60).contains(&self.break_minutes)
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
    focus: Option<Focus>,
    ring: bool,
    left: Option<u64>,
    hold: Option<bool>,
    exit: bool,
    music: Option<music::Command>,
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
            if c.focus.is_some() {
                m.focus = c.focus;
                m.ring = c.ring;
                m.left = c.left;
            }

            m.hold = c.hold.or(m.hold);
            m.cue = c.cue.or(m.cue);
            m.exit |= c.exit;
            m.music = c.music.or(m.music.take());
        }
        self.thread.thread().unpark();
    }
}
#[cfg(windows)]
enum Event {
    Error(String),
    PreviewEnd(usize),
    MusicEnd(u64),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    #[default]
    Off,
    Running,
    Break,
    Finished,
}

#[derive(Default)]
pub(super) struct Audio {
    pub saved: Preferences,
    current: Preferences,
    pub preview: Option<usize>,
    pub focus: Focus,
    cycle: Option<pomodoro::Cycle>,
    pub(super) break_decision: Option<std::time::Instant>,
    timer_task: Option<gpui::Task<()>>,
    #[cfg(windows)]
    pub music_title: Option<String>,
    #[cfg(windows)]
    music_playlist: Arc<Mutex<music::Playlist>>,
    #[cfg(windows)]
    pub music_playing: Option<u64>,
    #[cfg(windows)]
    music_serial: u64,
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
                                    s.audio.music_playing = None;
                                    s.audio.music_title = None;
                                }
                                Event::MusicEnd(id) => {
                                    if s.audio.music_playing == Some(id) {
                                        s.audio.next_music(cx);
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
        let _ = window;
        self.update(prefs, None, cx);
    }
    #[cfg(windows)]
    fn send(&mut self, mut c: Commands) {
        if self.worker.is_none() {
            let Some(tx) = self.events.clone() else {
                return;
            };
            let starting_music = matches!(&c.music, Some(music::Command::Play { .. }));
            let other_audio = (self.focus == Focus::Off && self.current.enabled.contains(&true))
                || c.cue.is_some()
                || self.preview.is_some()
                || (self.focus == Focus::Running
                    && matches!(self.current.focus_scene, Some(FocusSource::Nature(_)))
                    && !self.paused())
                || c.ring;
            if !starting_music && !(self.current.audible() && other_audio) {
                return;
            }
            // A timer can be started while muted, before any worker exists.
            c.focus = Some(self.focus);
            c.hold = Some(self.paused());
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
        if c.focus == Some(Focus::Running) {
            c.left = Some(self.dial(self.current).0);
        }
        if let Some(worker) = &self.worker {
            worker.send(c);
        }
    }
    pub(crate) fn current_prefs(&self) -> Preferences {
        self.current
    }

    pub fn update(&mut self, p: Preferences, focus: Option<Focus>, cx: &mut Context<Workspace>) {
        #[cfg(windows)]
        let source_changed = self.current.focus_scene != p.focus_scene;
        #[cfg(windows)]
        let became_audible = !self.current.audible() && p.audible();
        if let Some(start) = focus {
            self.focus = start;
        }
        self.current = p;
        self.preview = None;
        #[cfg(windows)]
        let music = if (matches!(focus, Some(Focus::Off | Focus::Break | Focus::Finished))
            || (self.focus == Focus::Running && p.focus_scene != Some(FocusSource::Minecraft)))
            && self.music_playing.take().is_some()
        {
            self.music_title = None;
            Some(music::Command::Stop)
        } else {
            None
        };
        #[cfg(windows)]
        self.send(Commands {
            prefs: Some(p),
            focus,
            hold: focus.map(|_| false),
            ring: matches!(focus, Some(Focus::Break | Focus::Finished)) && p.audible(),
            preview: Some(None),
            music,
            ..Default::default()
        });
        #[cfg(windows)]
        if source_changed
            || focus == Some(Focus::Running)
            || (self.focus == Focus::Running && became_audible)
        {
            self.start_focus_music(cx);
        }
        #[cfg(not(windows))]
        let _ = cx;
    }

    pub(super) fn focus_active(&self) -> bool {
        matches!(self.focus, Focus::Running | Focus::Break)
    }

    #[cfg(windows)]
    pub(super) fn start_focus_music(&mut self, cx: &mut Context<Workspace>) {
        if self.focus == Focus::Running
            && self.current.focus_scene == Some(FocusSource::Minecraft)
            && !self.paused()
            && self.current.audible()
            && self.current.music_levels() != [0, 0]
            && self.music_playing.is_none()
            && self.events.is_some()
        {
            self.next_music(cx);
        }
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
        let stop_preview = self
            .preview
            .is_some_and(|i| !p.audible() || p.volume[i] == 0);
        if stop_preview {
            self.preview = None;
        }
        #[cfg(windows)]
        self.send(Commands {
            prefs: Some(p),
            preview: stop_preview.then_some(None),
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
    #[cfg(windows)]
    pub fn stop_music(&mut self) {
        self.music_title = None;
        if self.music_playing.take().is_some() {
            self.send(Commands {
                music: Some(music::Command::Stop),
                ..Default::default()
            });
        }
    }

    #[cfg(windows)]
    pub fn play_music(&mut self, cx: &mut Context<Workspace>) -> Result<(), &'static str> {
        if !self.current.audible() {
            return Err("请先取消静音，并调高总音量");
        }
        if self.current.music_levels() == [0, 0] {
            return Err("请先调高音乐或白噪声音量");
        }
        self.next_music(cx);
        Ok(())
    }

    #[cfg(windows)]
    fn next_music(&mut self, cx: &mut Context<Workspace>) {
        self.music_serial += 1;
        let id = self.music_serial;
        self.music_playing = Some(id);
        self.music_title = None;
        let playlist = self.music_playlist.clone();
        let load = cx.background_executor().spawn(async move {
            let candidates = {
                let mut guard = playlist.lock().unwrap_or_else(|e| e.into_inner());
                guard.candidates()
            };
            music::open_minecraft(candidates)
        });
        cx.spawn(async move |this, cx| {
            let loaded = load.await;
            let _ = this.update(cx, |workspace, cx| {
                let audio = &mut workspace.audio;
                if audio.music_playing != Some(id) {
                    return;
                }
                match loaded {
                    Ok((index, track)) => {
                        audio.music_title = Some(
                            track
                                .title
                                .strip_prefix("C418 - ")
                                .unwrap_or(&track.title)
                                .to_owned(),
                        );
                        audio
                            .music_playlist
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .started(index);
                        audio.send(Commands {
                            music: Some(music::Command::Play { id, track }),
                            ..Default::default()
                        });
                    }
                    Err(error) => {
                        audio.music_playing = None;
                        if workspace.appearance_open() {
                            workspace.appearance.error = error;
                        } else {
                            workspace.status = error;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
            match device.as_mut() {
                Some(dev) => dev.write(&pcm),
                None => Err("音频设备未就绪".into()),
            }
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
        if std::mem::take(&mut mixer.preview_done)
            && let Some(i) = preview.take()
        {
            let _ = events.try_send(Event::PreviewEnd(i));
        }
        if let Some(id) = mixer.music_done.take() {
            let _ = events.try_send(Event::MusicEnd(id));
        }
        if exit {
            if let Some(mut d) = device.take() {
                let _ = d.drain();
            }
            break;
        }
    }
}
