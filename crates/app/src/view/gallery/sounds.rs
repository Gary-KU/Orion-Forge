use super::*;
use crate::{
    ambience::{CueStyle, Focus, NAMES},
    appearance::Sound,
};
use preferences::row;

impl Workspace {
    fn volume_control(&self, which: Option<usize>, volume: u8, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let id = 740 + which.unwrap_or(5) * 2;
        div()
            .flex()
            .items_center()
            .flex_none()
            .child(self.chip(id, "−", false, Choice::Sound(Sound::Volume(which, -5)), cx))
            .child(
                div()
                    .w(px(45.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(format!("{volume}%")),
            )
            .child(self.chip(
                id + 1,
                "+",
                false,
                Choice::Sound(Sound::Volume(which, 5)),
                cx,
            ))
    }

    pub(super) fn sound_card(&self, card: Card, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let a = &self.appearance;
        let sound = a.audio;
        let h = if compact { 37. } else { 42. };
        if card == Card::Master {
            return group(p).child(
                row(h)
                    .child(div().font_weight(FontWeight::MEDIUM).child("总音量"))
                    .child(self.volume_control(None, sound.master, cx))
                    .child(div().flex_1())
                    .child(self.chip(
                        700,
                        if sound.muted {
                            "取消静音"
                        } else {
                            "一键静音"
                        },
                        sound.muted,
                        Choice::Sound(Sound::Mute),
                        cx,
                    )),
            );
        }
        if card == Card::Cues {
            let mut style_row = row(h).child(div().w(px(90.)).child("提示音色"));
            for (i, style) in CueStyle::ALL.into_iter().enumerate() {
                style_row = style_row.child(self.chip(
                    705 + i,
                    style.label(),
                    sound.cue_style == style,
                    Choice::Sound(Sound::Style(style)),
                    cx,
                ));
            }
            let mut notifications = group(p).child(style_row);
            for (ok, title, value, action) in [
                (true, "长命令成功", sound.success, Sound::Success),
                (false, "长命令失败", sound.failure, Sound::Failure),
            ] {
                let desc = sound.cue_style.hint(ok);
                notifications = notifications.child(
                    div()
                        .flex()
                        .items_center()
                        .pr(px(10.))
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
            notifications = notifications.child(self.setting_toggle(
                h,
                "保存设置时提示",
                "按所选音色播放一次",
                a.backdrop.chime,
                Choice::Chime,
                cx,
            ));
            return notifications;
        }
        if card == Card::Beds {
            let mut beds = group(p);
            for (i, name) in NAMES.into_iter().enumerate() {
                let solo = self.audio.preview == Some(i);
                beds = beds.child(
                    div()
                        .flex()
                        .items_center()
                        .pr(px(10.))
                        .child(div().flex_1().min_w_0().child(self.setting_toggle(
                            h,
                            name,
                            if compact {
                                ""
                            } else {
                                [
                                    "树梢与远鸟",
                                    "檐下雨滴",
                                    "浅滩流水",
                                    "松木细响",
                                    "潮声与夜风",
                                ][i]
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
        let focused = a.focus_change.unwrap_or(self.audio.focus != Focus::Off);
        let label = if !focused {
            "开始专注"
        } else if self.audio.focus == Focus::Finished {
            "恢复声景"
        } else {
            "结束专注"
        };
        group(p)
            .child(
                row(h)
                    .child(div().w(px(90.)).child("专注计时"))
                    .child(self.chip(
                        730,
                        "25 分钟",
                        sound.minutes == 25,
                        Choice::Sound(Sound::Minutes(25)),
                        cx,
                    ))
                    .child(self.chip(
                        731,
                        "50 分钟",
                        sound.minutes == 50,
                        Choice::Sound(Sound::Minutes(50)),
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(self.chip(732, label, focused, Choice::Sound(Sound::Focus), cx)),
            )
            .child(
                row(32.)
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(if self.audio.focus == Focus::Finished {
                        "专注已结束 · 环境声已暂停"
                    } else {
                        "最后 5 秒淡出，以一声远鸟鸣结束"
                    }),
            )
    }
}
