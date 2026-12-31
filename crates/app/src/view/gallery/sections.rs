//! Motion, weather, workspace chrome, and backdrop scenery preference sections.
use super::*;
use crate::appearance::MotionLevel;

impl Workspace {
    pub(super) fn motion_row(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.prefs.motion_level();
        let hint = match current {
            MotionLevel::Reduced => "立即切换",
            MotionLevel::Standard => "标签、侧栏和设置页轻微缓动",
            MotionLevel::Rich => "列表和搜索面板也使用缓动",
        };
        let mut track = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(R_MD))
            .bg(rgb(p.canvas));
        for (id, label, level) in [
            (37, "减少", MotionLevel::Reduced),
            (38, "标准", MotionLevel::Standard),
            (39, "细腻", MotionLevel::Rich),
        ] {
            track = track.child(self.chip(id, label, current == level, Choice::Motion(level), cx));
        }
        let managed = self.config_file.manages(Choice::Motion(current));
        group(p).child(preferences::heading("界面过渡")).child(
            preferences::row(h)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child("动画强度")
                                .when(managed, |d| d.child(managed_badge(p))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.secondary))
                                .child(hint),
                        ),
                )
                .child(track),
        )
    }

    pub(super) fn weather_options(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut area = group(p)
            .child(preferences::heading("长命令完成时的天气反馈"))
            .child(self.setting_toggle(
                44.,
                "启用长命令天气反馈",
                "命令运行超过 10 秒完成时显示极光或遮云",
                self.prefs.weather_feedback,
                Choice::WeatherFeedback,
                cx,
            ));
        for (id, outcome, title, sky) in [
            (32, "命令成功", "预览极光", crate::weather::Sky::Aurora),
            (33, "命令失败", "预览遮云", crate::weather::Sky::Cloud),
        ] {
            area = area.child(
                preferences::row(44.)
                    .child(preferences::label(outcome))
                    .child(self.chip(id, title, false, Choice::Sky(sky), cx)),
            );
        }
        area
    }

    pub(super) fn workspace_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let flags = self.prefs.flags();
        let simple = self.appearance.backdrop.minimal_tabs;
        let h = if compact { 44. } else { 52. };
        let toggle = |i: usize, name: &'static str, hint: &'static str| {
            let enabled = flags[i] ^ matches!(i, 0 | 1 | 4);
            self.setting_toggle(h, name, hint, enabled, Choice::Option(i), cx)
        };
        let mut bars = group(p)
            .child(preferences::heading("标签与面板"))
            .child(
                preferences::row(h)
                    .child(preferences::label("标签栏样式"))
                    .child(self.chip(35, "圆角滑轨", !simple, Choice::Minimal(false), cx))
                    .child(self.chip(36, "极简线条", simple, Choice::Minimal(true), cx)),
            )
            .child(toggle(0, "显示标签编号", "适用于标签栏和已打开列表"))
            .child(self.setting_toggle(
                h,
                "默认显示左侧栏",
                "侧栏显示与宽度调整均自动记住 · Ctrl+Shift+B",
                !self.prefs.hide_sidebar,
                Choice::SidebarVisible,
                cx,
            ));
        if self.prefs.sidebar_width != crate::view::BAR as u16 {
            bars = bars.child(
                preferences::row(36.)
                    .child(preferences::note(
                        p,
                        format!("左侧栏宽度 · {} px", self.prefs.sidebar_width),
                    ))
                    .child(self.chip(43, "重置宽度", false, Choice::ResetSidebarWidth, cx)),
            );
        }
        bars = bars
            .child(toggle(3, "紧凑侧栏", "减小侧栏列表的行距"))
            .child(
                preferences::row(h)
                    .child(preferences::label("右侧面板"))
                    .child(self.chip(
                        45,
                        "收起",
                        self.prefs.right_panel == 0,
                        Choice::RightPanel(0),
                        cx,
                    ))
                    .child(self.chip(
                        46,
                        "快捷键",
                        self.prefs.right_panel == 1,
                        Choice::RightPanel(1),
                        cx,
                    ))
                    .child(self.chip(
                        47,
                        "会话",
                        self.prefs.right_panel == 2,
                        Choice::RightPanel(2),
                        cx,
                    )),
            )
            .child(toggle(1, "显示状态栏", "隐藏后仍显示重要消息和传输进度"));
        let startup = group(p)
            .child(preferences::heading("启动与恢复"))
            .child(toggle(
                4,
                "首页插图",
                "使用纯色背景时，在宽窗口显示峡湾插图",
            ))
            .child(self.setting_toggle(
                h,
                "恢复上次工作区",
                "恢复本地文件、位置、分屏与项目目录（窗口尺寸自动记住）",
                self.prefs.restore,
                Choice::Restore,
                cx,
            ))
            .child(
                preferences::row(h)
                    .child(preferences::label("启动引导"))
                    .child(self.chip(44, "重新打开引导…", false, Choice::OpenWelcome, cx)),
            );
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(12.))
            .child(bars)
            .child(startup)
    }

    pub(super) fn scenery(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let bg = &self.appearance.backdrop;
        let preset = bg.preset();
        let mut area = group(p).child(preferences::heading("背景与材质")).child(
            preferences::row(44.)
                .child(preferences::label("背景类型"))
                .child(self.chip(10, "纯色", !bg.has_source(), Choice::Plain, cx))
                .child(self.chip(
                    17,
                    "内置壁纸",
                    preset.is_some(),
                    Choice::Scene(preset.unwrap_or(0)),
                    cx,
                ))
                .child(self.chip(
                    15,
                    "自定义图片…",
                    bg.has_source() && preset.is_none(),
                    Choice::Picture,
                    cx,
                )),
        );
        if let Some(selected) = preset {
            let mut scenes = preferences::row(44.).child(preferences::label("壁纸"));
            for (i, title) in crate::backdrop::LANDSCAPES.into_iter().enumerate() {
                scenes = scenes.child(self.chip(
                    if i == 3 { 16 } else { 11 + i },
                    title,
                    selected == i,
                    Choice::Scene(i),
                    cx,
                ));
            }
            area = area.child(scenes);
        }
        area = area.child(self.opacity_slider(cx));
        let scrim = bg.scrim;
        let mut mask = preferences::row(44.).child(preferences::label("壁纸遮罩"));
        if bg.image().is_some() {
            mask = mask
                .child(self.chip(37, "清透", scrim == 1, Choice::Scrim(1), cx))
                .child(self.chip(38, "均衡", scrim == 0, Choice::Scrim(0), cx))
                .child(self.chip(39, "护眼", scrim == 2, Choice::Scrim(2), cx));
        } else {
            mask = mask.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("选择壁纸后可用"),
            );
        }
        area = area.child(mask).child(self.setting_toggle(
            52.,
            "磨砂效果",
            "柔化侧栏和菜单背景",
            self.prefs.glass,
            Choice::Glass,
            cx,
        ));
        if self.appearance.can_restore_picture() {
            area = area.child(preferences::row(44.).justify_end().child(self.chip(
                14,
                "还原背景",
                false,
                Choice::Original,
                cx,
            )));
        }
        area
    }
}
