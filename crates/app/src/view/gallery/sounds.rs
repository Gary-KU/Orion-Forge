use super::*;
use crate::{
    ambience::{CueStyle, Focus, FocusSource, NAMES},
    appearance::Sound,
};
use preferences::{heading, label, row};

impl Workspace {
    fn step_chip(
        &self,
        id: usize,
        label: &'static str,
        disabled: bool,
        op: Choice,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !disabled {
            return self.chip(id, label, false, op, cx).into_any_element();
        }
        let p = self.theme.palette();
        div()
            .id(("setting", id))
            .min_w(px(32.))
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(R_SM))
            .px(px(10.))
            .text_size(px(13.))
            .text_color(rgb(p.muted))
            .opacity(0.45)
            .child(label)
            .into_any_element()
    }

    fn volume_control(&self, which: Option<usize>, volume: u8, cx: &mut Context<Self>) -> Div {
        self.sound_steps(
            740 + which.unwrap_or(5) * 2,
            volume,
            |delta| Sound::Volume(which, delta * Sound::VOLUME_STEP),
            cx,
        )
    }

    fn sound_steps(
        &self,
        id: usize,
        volume: u8,
        change: impl Fn(i8) -> Sound,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        div()
            .flex()
            .items_center()
            .flex_none()
            .child(self.step_chip(id, "−", volume == 0, Choice::Sound(change(-1)), cx))
            .child(
                div()
                    .w(px(42.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(format!("{volume}%")),
            )
            .child(self.step_chip(id + 1, "+", volume >= 100, Choice::Sound(change(1)), cx))
    }

    pub(super) fn sound_card(&self, card: Card, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let sound = self.appearance.audio;
        let h = if compact { 37. } else { 42. };
        if card == Card::Master {
            return group(p).child(
                row(h)
                    .child(label("总音量").font_weight(FontWeight::MEDIUM))
                    .child(self.volume_control(None, sound.master, cx))
                    .child(self.chip(
                        700,
                        if sound.muted {
                            "取消静音"
                        } else {
                            "静音"
                        },
                        sound.muted,
                        Choice::Sound(Sound::Mute),
                        cx,
                    )),
            );
        }
        if card == Card::Cues {
            let mut style_row = row(h).child(label("音色"));
            for (i, style) in CueStyle::ALL.into_iter().enumerate() {
                style_row = style_row.child(self.chip(
                    705 + i,
                    style.label(),
                    sound.cue_style == style,
                    Choice::Sound(Sound::Style(style)),
                    cx,
                ));
            }
            let mut notifications = group(p).child(heading("提示音")).child(style_row);
            for (ok, title, value, action) in [
                (true, "长命令成功", sound.success, Sound::Success),
                (false, "长命令失败", sound.failure, Sound::Failure),
            ] {
                let desc = sound.cue_style.hint(ok);
                notifications = notifications.child(
                    div()
                        .flex()
                        .items_center()
                        .pr(px(forge_ui::SPACE_3))
                        .child(div().flex_1().min_w_0().child(self.setting_toggle(
                            h,
                            title,
                            desc,
                            value,
                            Choice::Sound(action),
                            cx,
                        )))
                        .child(self.chip(
                            701 + usize::from(ok),
                            "试听",
                            false,
                            Choice::Sound(Sound::Preview(ok)),
                            cx,
                        )),
                );
            }
            return notifications;
        }
        if card == Card::Beds {
            if self.audio.focus_active() {
                return group(p).child(
                    row(h).child(label("自然音效")).child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child("本轮结束后可调整"),
                    ),
                );
            }
            let mut beds = group(p).child(heading("自然音效"));
            for (i, name) in NAMES.into_iter().enumerate() {
                let solo = self.audio.preview == Some(i);
                beds = beds.child(
                    div()
                        .flex()
                        .items_center()
                        .pr(px(forge_ui::SPACE_3))
                        .child(div().flex_1().min_w_0().child(self.setting_toggle(
                            h,
                            name,
                            if compact {
                                ""
                            } else {
                                ["风声与鸟鸣", "细雨声", "流水声", "木柴声", "风声和潮声"][i]
                            },
                            sound.enabled[i],
                            Choice::Sound(Sound::Scene(i)),
                            cx,
                        )))
                        .child(self.volume_control(Some(i), sound.volume[i], cx))
                        .child(self.chip(
                            710 + i,
                            if solo { "停止" } else { "试听" },
                            solo,
                            Choice::Sound(Sound::Solo(i)),
                            cx,
                        )),
                );
            }
            return beds;
        }
        debug_assert_eq!(card, Card::Timer);
        self.timer_card(cx)
    }

    #[cfg(windows)]
    pub(super) fn music_card(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 37. } else { 42. };
        if self.audio.focus_active() {
            return group(p).child(
                row(h).child(label("Minecraft 音效")).child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child("本轮结束后可调整"),
                ),
            );
        }
        let playing = self.audio.music_playing.is_some();
        let title = self.audio.music_title.as_deref().unwrap_or(if playing {
            "正在读取曲目…"
        } else {
            crate::ambience::music::LIBRARY
        });
        let mut card = group(p).child(heading("Minecraft 音效")).child(
            row(h)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(p.secondary))
                        .child(title.to_owned()),
                )
                .child(self.chip(
                    793,
                    if playing { "停止" } else { "随机播放" },
                    playing,
                    Choice::Sound(Sound::ToggleMusic),
                    cx,
                )),
        );
        for (name, volume, noise, id) in self.music_levels() {
            card = card.child(row(h).child(label(name)).child(self.sound_steps(
                id,
                volume,
                |delta| Sound::MusicVolume(noise, delta * Sound::VOLUME_STEP),
                cx,
            )));
        }
        card
    }

    #[cfg(windows)]
    fn music_levels(&self) -> [(&'static str, u8, bool, usize); 2] {
        let [music, noise] = self.appearance.audio.music_levels();
        [
            ("音乐音量", music, false, 791),
            ("白噪声音量", noise, true, 794),
        ]
    }

    #[cfg(windows)]
    fn focus_music_levels(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut levels = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .pb(px(10.));
        for (name, volume, noise, id) in self.music_levels() {
            levels = levels.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child(name),
                    )
                    .child(self.sound_steps(
                        id,
                        volume,
                        |delta| Sound::MusicVolume(noise, delta * Sound::VOLUME_STEP),
                        cx,
                    )),
            );
        }
        levels
    }

    fn timer_card(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let settings = &self.appearance;
        let audio = settings.audio;
        let phase = self.audio.focus;
        let running = matches!(phase, Focus::Running | Focus::Break);
        let paused = self.audio.paused();
        let (left, fraction, rest) = self.audio.dial(audio);
        let time = format!("{:02}:{:02}", left / 60, left % 60);
        let (title, detail) = match phase {
            Focus::Off => ("番茄钟", "到点停止播放并提醒".to_owned()),
            Focus::Running => (
                if paused {
                    "专注已暂停"
                } else {
                    "专注中"
                },
                format!(
                    "{}  ·  随后休息 {rest} 分钟",
                    self.focus_source_label(audio.focus_scene)
                ),
            ),
            Focus::Break => (
                if paused {
                    "休息已暂停"
                } else {
                    "休息中"
                },
                "起来走走，放松一下".to_owned(),
            ),
            Focus::Finished => ("本轮完成", "准备好后再开始下一轮".to_owned()),
        };
        let (action, op) = if running {
            (if paused { "继续" } else { "暂停" }, Sound::Pause)
        } else {
            (
                if phase == Focus::Off {
                    "开始专注"
                } else {
                    "再来一轮"
                },
                Sound::Focus,
            )
        };
        let color = if paused {
            p.secondary
        } else if phase == Focus::Break {
            p.ok
        } else {
            p.accent
        };
        let ink = if crate::theme::ratio(p.primary, color) > crate::theme::ratio(p.canvas, color) {
            p.primary
        } else {
            p.canvas
        };
        let primary = div()
            .id(("setting", 732usize))
            .h(px(32.))
            .min_w(px(68.))
            .px(px(14.))
            .rounded(px(R_MD))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(ink))
            .bg(rgb(color))
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|d| d.opacity(0.88))
            .active(|d| d.opacity(0.7))
            .child(action)
            .setting_click(self, cx, move |s, cx| s.style_choice(Choice::Sound(op), cx));
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(primary)
            .when(phase == Focus::Break, |d| {
                d.child(self.chip(734, "跳过", false, Choice::Sound(Sound::Focus), cx))
            })
            .when(phase != Focus::Off, |d| {
                d.child(self.chip(
                    733,
                    if phase == Focus::Finished {
                        "完成"
                    } else {
                        "结束"
                    },
                    false,
                    Choice::Sound(Sound::Stop),
                    cx,
                ))
            });
        let info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(title),
            )
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .text_size(px(12.))
                    .child(detail),
            )
            .child(div().mt(px(6.)).child(actions.when(
                !running && (audio.minutes, audio.break_minutes) != (25, 5),
                |d| {
                    d.child(self.chip(
                        730,
                        "重置时长 (25/5)",
                        false,
                        Choice::Sound(Sound::Minutes(25)),
                        cx,
                    ))
                },
            )));
        let card = group(p).child(
            div()
                .flex()
                .items_center()
                .gap(px(22.))
                .px(px(20.))
                .py(px(16.))
                .child(dial(time, fraction, color, p))
                .child(info),
        );
        if phase == Focus::Running {
            let card = card.child(self.focus_scenes(cx));
            #[cfg(windows)]
            if audio.focus_scene == Some(FocusSource::Minecraft) {
                return card.child(self.focus_music_levels(cx));
            }
            return card;
        }
        if running {
            return card;
        }
        let mut fields = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .pb(px(12.));
        for (rest, name, value, (min, max), base) in [
            (false, "专注", audio.minutes, Sound::FOCUS_MIN_RANGE, 760),
            (
                true,
                "休息",
                audio.break_minutes,
                Sound::BREAK_MIN_RANGE,
                764,
            ),
        ] {
            let selected = settings.duration_picker == Some(rest);
            let field = div()
                .flex_1()
                .min_w(px(200.))
                .flex()
                .items_center()
                .rounded(px(R_MD))
                .bg(rgb(p.canvas))
                .pl(px(10.))
                .pr(px(4.))
                .py(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(p.secondary))
                        .child(name),
                )
                .child(self.step_chip(
                    base,
                    "−",
                    value <= min,
                    Choice::Sound(Sound::Adjust(rest, -1)),
                    cx,
                ))
                .child(self.chip(
                    base + 1,
                    &format!("{value} 分钟 ▾"),
                    selected,
                    Choice::Sound(Sound::PickDuration(rest)),
                    cx,
                ))
                .child(self.step_chip(
                    base + 2,
                    "+",
                    value >= max,
                    Choice::Sound(Sound::Adjust(rest, 1)),
                    cx,
                ));
            fields = fields.child(field);
        }
        let mut card = card.child(fields);
        if let Some(rest) = settings.duration_picker {
            let (value, options) = if rest {
                (audio.break_minutes, [1, 3, 5, 10, 15, 20, 30, 60])
            } else {
                (audio.minutes, [10, 15, 25, 30, 45, 50, 60, 90])
            };
            let mut choices = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .pb(px(12.));
            for (i, n) in options.into_iter().enumerate() {
                choices = choices.child(self.chip(
                    770 + i,
                    &n.to_string(),
                    value == n,
                    Choice::Sound(Sound::SetDuration(rest, n)),
                    cx,
                ));
            }
            card = card.child(choices);
        }
        card.child(self.focus_scenes(cx))
    }

    fn focus_source_label(&self, source: Option<FocusSource>) -> &str {
        #[cfg(windows)]
        if source == Some(FocusSource::Minecraft)
            && let Some(title) = self.audio.music_title.as_deref()
        {
            return title;
        }
        source.map_or("无伴音", FocusSource::label)
    }

    fn focus_scenes(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let audio = self.appearance.audio;
        let mut sounds = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .px(px(12.))
            .pb(px(12.))
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .text_size(px(12.))
                    .mr(px(6.))
                    .child("专注伴音"),
            );
        let sources = std::iter::once(None)
            .chain((0..NAMES.len()).map(|i| Some(FocusSource::Nature(i))))
            .chain(cfg!(windows).then_some(Some(FocusSource::Minecraft)));
        for (id, scene) in sources.enumerate() {
            let name = scene.map_or("无", FocusSource::label);
            sounds = sounds.child(self.chip(
                780 + id,
                name,
                audio.focus_scene == scene,
                Choice::Sound(Sound::FocusScene(scene)),
                cx,
            ));
        }
        sounds
    }
}

fn dial(time: String, fraction: f32, color: u32, p: Palette) -> Div {
    let ring = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let r = f32::from(bounds.size.width) / 2. - 4.;
            let steps = 96;
            for (part, tint) in [(1., p.hover), (fraction, color)] {
                if part <= 0. {
                    continue;
                }
                let mut path = gpui::PathBuilder::stroke(px(4.));
                path.move_to(point(center.x, center.y - px(r)));
                for k in 1..=steps {
                    let angle = std::f32::consts::TAU * part * k as f32 / steps as f32;
                    let (s, c) = angle.sin_cos();
                    path.line_to(point(center.x + px(s * r), center.y - px(c * r)));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(tint));
                }
            }
        },
    );
    div()
        .relative()
        .size(px(104.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(ring.absolute().inset_0().size_full())
        .child(
            div()
                .text_color(rgb(p.primary))
                .text_size(px(if time.len() > 5 { 21. } else { 24. }))
                .font_weight(FontWeight::SEMIBOLD)
                .child(time),
        )
}
