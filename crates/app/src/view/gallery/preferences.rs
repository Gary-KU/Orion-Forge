use super::*;
use crate::{appearance::Log, startup};

// Give each page a stable scroll id so a long preview never scrolls the footer away.
pub(super) fn scroll(id: &'static str, content: Div, handle: Option<&ScrollHandle>) -> Div {
    div().flex().flex_col().flex_1().min_h_0().min_w_0().child(
        div()
            .id(id)
            .when_some(handle, |d, h| d.track_scroll(h))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(content),
    )
}

pub(super) fn row(h: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(4.))
        .min_h(px(h.max(36.)))
}

pub(super) fn heading(title: &'static str) -> Div {
    div()
        .flex_none()
        .px(px(12.))
        .pt(px(10.))
        .pb(px(2.))
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

pub(super) fn label(title: &'static str) -> Div {
    div().flex_1().min_w_0().child(title)
}

pub(super) fn description(p: Palette, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(p.secondary))
        .child(text)
}

pub(super) fn note(p: Palette, text: impl Into<SharedString>) -> Div {
    description(p, text)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
}

impl Workspace {
    pub(super) fn setting_toggle<H: Into<SharedString>>(
        &self,
        h: f32,
        title: &'static str,
        hint: H,
        enabled: bool,
        op: Choice,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<H> {
        let p = self.theme.palette();
        let managed = self.config_file.manages(op);
        let hint: SharedString = hint.into();
        row(h)
            .id(title)
            .gap(px(forge_ui::SPACE_3))
            .when(managed, |d| d.cursor_not_allowed().opacity(0.62))
            .when(!managed, |d| {
                d.cursor_pointer().hover(move |d| d.bg(rgb(p.hover)))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .py(px(3.))
                    .line_height(px(18.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(title)
                            .when(managed, |d| d.child(managed_badge(p))),
                    )
                    .when(!hint.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.secondary))
                                .child(hint),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(32.))
                    .flex_none()
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .px(px(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(if enabled {
                        (p.accent << 8) | 0xff
                    } else {
                        p.edge
                    }))
                    .bg(rgb(if enabled { p.accent } else { p.active }))
                    .when(enabled, |d| d.justify_end())
                    .child(div().size(px(12.)).rounded_full().bg(rgb(if enabled {
                        p.canvas
                    } else {
                        p.secondary
                    }))),
            )
            .setting_click(self, cx, move |s, cx| {
                s.style_choice(op, cx);
            })
    }

    pub(super) fn log_settings_link(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.theme.palette();
        div()
            .id(("setting", 411_usize))
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(R_SM))
            .px(px(10.))
            .cursor_pointer()
            .text_color(rgb(p.secondary))
            .when(self.appearance.log_editor, |d| {
                d.bg(rgba(p.soft))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.primary))
            })
            .hover(move |d| d.bg(rgb(p.hover)))
            .child("高亮与日志")
            .setting_click(self, cx, move |s, cx| {
                if s.appearance.page != 3 || !s.appearance.search.is_empty() {
                    s.style_choice(Choice::Page(3), cx);
                }
                if !s.appearance.log_editor {
                    s.style_choice(Choice::Log(Log::Edit), cx);
                }
            })
    }

    pub(super) fn terminal_nav(&self, cx: &mut Context<Self>) -> Div {
        row(40.)
            .child(self.chip(
                410,
                "字体与行为",
                !self.appearance.log_editor,
                Choice::Page(3),
                cx,
            ))
            .child(self.log_settings_link(cx))
    }

    pub(super) fn terminal_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 40. } else { 44. };
        let prefs = self.prefs;
        let mut shell = row(h)
            .flex_wrap()
            .justify_end()
            .child(label("默认 Shell").min_w(px(70.)));
        let choices = startup::available_shells();
        let current = choices
            .iter()
            .find(|(id, _)| *id == prefs.shell)
            .map_or(0, |(id, _)| *id);
        for (id, label) in choices {
            shell = shell.child(self.chip(
                60 + id as usize,
                label,
                id == current,
                Choice::Shell(id),
                cx,
            ));
        }
        let cursor_managed = self.config_file.manages(Choice::Cursor(prefs.cursor));
        let mut cursor = row(h).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child("光标")
                .when(cursor_managed, |d| d.child(managed_badge(p))),
        );
        for (id, label) in ["竖线", "方块", "下划线"].into_iter().enumerate() {
            cursor = cursor.child(self.chip(
                70 + id,
                label,
                id as u8 == prefs.cursor,
                Choice::Cursor(id as u8),
                cx,
            ));
        }
        let mut history = row(h).child(label("回滚行数"));
        for (id, n) in [2_000, 10_000, 50_000].into_iter().enumerate() {
            history = history.child(self.chip(
                75 + id,
                &n.to_string(),
                n == prefs.history,
                Choice::History(n),
                cx,
            ));
        }
        group(p)
            .child(heading("启动与显示"))
            .child(shell)
            .child(cursor)
            .child(history)
            .child(self.setting_toggle(
                h,
                "显示终端行号",
                "行号随滚动缓冲变化 · Ctrl+Shift+N",
                prefs.terminal_numbers,
                Choice::TerminalNumbers,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "显示终端时间戳",
                "行首显示本地接收时间 · Ctrl+Shift+H",
                prefs.terminal_timestamps,
                Choice::TerminalTimestamps,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "选中后自动复制",
                "松开鼠标时复制",
                prefs.auto_copy,
                Choice::AutoCopy,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "右键粘贴",
                "直接粘贴，跳过菜单",
                prefs.right_paste,
                Choice::RightPaste,
                cx,
            ))
    }

    pub(super) fn editor_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 35. } else { 36. };
        let ty = self.current_typography();
        let indent_managed = self.config_file.manages(Choice::TabWidth(ty.tab_width));
        let auto_indent_override = if ty.auto_indent {
            match self.tabs.get(self.active).map(|t| &t.content) {
                Some(Content::Code(ed)) => {
                    let path = ed.origin.syntax_path();
                    forge_editor::indent_for_path(path).and_then(|(width, spaces)| {
                        let differs =
                            width != self.prefs.ty.tab_width || spaces != self.prefs.ty.spaces;
                        differs.then(|| {
                            let file = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("当前文件");
                            let kind = if spaces { "空格" } else { "制表符" };
                            format!(
                                "当前文件 {file} 已按类型覆写为 {width} 列{kind}；手动调整 Tab 或空格将关闭自动缩进"
                            )
                        })
                    })
                }
                _ => None,
            }
        } else {
            None
        };
        let mut indent = row(h).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child("Tab 宽度")
                .when(indent_managed, |d| d.child(managed_badge(p))),
        );
        for n in [2, 4, 8] {
            indent = indent.child(self.chip(
                80 + n,
                &n.to_string(),
                n == ty.tab_width,
                Choice::TabWidth(n),
                cx,
            ));
        }
        let endings = row(h)
            .child(label("默认换行符"))
            .child(self.chip(92, "LF", !self.prefs.crlf, Choice::Crlf, cx))
            .child(self.chip(93, "CRLF", self.prefs.crlf, Choice::Crlf, cx));
        group(p)
            .child(heading("缩进与换行"))
            .child(indent)
            .child(self.setting_toggle(
                h,
                "按文件类型缩进",
                "内核和设备树用 8 列制表符",
                ty.auto_indent,
                Choice::AutoIndent,
                cx,
            ))
            .when_some(auto_indent_override, |d, info| {
                d.child(
                    div()
                        .px(px(12.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(p.secondary))
                        .child(info),
                )
            })
            .child(self.setting_toggle(
                h,
                "使用空格缩进",
                "关闭后按 Tab 插入制表符",
                ty.spaces,
                Choice::Spaces,
                cx,
            ))
            .child(endings)
            .child(self.setting_toggle(
                h,
                "显示行号",
                "显示在代码左侧 · Ctrl+Shift+N",
                ty.numbers,
                Choice::Numbers,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "自动换行",
                "仅改变显示，不插入换行",
                self.prefs.wrap,
                Choice::Wrap,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "显示代码缩略图",
                "显示在代码右侧 · Ctrl+Shift+M",
                self.prefs.minimap,
                Choice::Minimap,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "代码折叠",
                "按括号与缩进折叠代码块 · Ctrl+Shift+[",
                self.prefs.code_folding,
                Choice::CodeFolding,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "缩进参考线",
                "显示纵向缩进对齐参考线",
                self.prefs.indent_guides,
                Choice::IndentGuides,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "彩色括号高亮",
                "按嵌套层级为成对括号着色",
                self.prefs.rainbow_brackets,
                Choice::RainbowBrackets,
                cx,
            ))
            .child({
                let mut auto_reveal = row(h).child(label("文件栏自动定位"));
                for (mode, title) in ["关闭", "仅当前目录内", "跨目录切根"]
                    .into_iter()
                    .enumerate()
                {
                    auto_reveal = auto_reveal.child(self.chip(
                        480 + mode,
                        title,
                        mode as u8 == self.prefs.auto_reveal,
                        Choice::AutoReveal(mode as u8),
                        cx,
                    ));
                }
                auto_reveal
            })
            .child(self.setting_toggle(
                h,
                "AOSP / MTK / RK 路径提示",
                "默认关闭；开启后在状态栏和文件栏悬停提示目录层级职责",
                self.prefs.platform_hints,
                Choice::PlatformHints,
                cx,
            ))
    }

    pub(super) fn remote_preferences(
        &self,
        card: Card,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let h = if compact { 44. } else { 52. };
        let action = |glyph: &'static str, title: &'static str, op, cx: &mut Context<Self>| {
            div()
                .id(title)
                .h(px(32.))
                .flex_none()
                .px(px(11.))
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(R_SM))
                .bg(rgb(p.elevated))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .active(|d| d.opacity(0.76))
                .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
                .child(title)
                .setting_click(self, cx, move |s, cx| {
                    s.style_choice(op, cx);
                })
        };
        let label = |name: &'static str| {
            div()
                .flex_none()
                .w(px(if compact { 90. } else { 104. }))
                .child(name)
        };
        if card == Card::Shell {
            return group(p)
                .child(heading("SSH 与远程文件"))
                .child(
                    row(h)
                        .child(label("Bash 集成"))
                        .child(note(p, self.integration_status()))
                        .child(action("copy", "复制启用命令", Choice::CopyIntegration, cx)),
                )
                .child(
                    div()
                        .px(px(12.))
                        .pb(px(8.))
                        .text_size(px(12.))
                        .line_height(px(19.))
                        .text_color(rgb(p.secondary))
                        .child(format!(
                            "{} 核对目录 · ft main.c:120 跳至指定行",
                            self.keys.hint("Ctrl+Shift+E")
                        )),
                )
                .child(row(h).child(label("底部 SSH 终端")).child(note(
                    p,
                    format!("{} 在代码与终端间切换焦点", self.keys.hint("Ctrl+Shift+J")),
                )))
                .child(self.setting_toggle(
                    h,
                    "快速原位保存",
                    "默认对所有 SSH 会话生效，保存前自动备份 .ft-backup",
                    self.prefs.fast_save,
                    Choice::FastSave,
                    cx,
                ))
                .child(self.setting_toggle(
                    h,
                    "ft 以独立标签打开",
                    "关闭时默认与终端左右分屏查看代码",
                    self.prefs.ft_tab,
                    Choice::FtTab,
                    cx,
                ));
        }
        group(p).child(
            row(h)
                .child(label("配置目录"))
                .child(note(p, "forgeterm.toml 与本地偏好"))
                .child(action("folder", "打开配置目录", Choice::OpenConfig, cx)),
        )
    }
}

impl Workspace {
    pub(super) fn support_preferences(
        &self,
        card: Card,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        use crate::support::Command::*;
        let p = self.theme.palette();
        let h = if compact { 43. } else { 53. };
        let center = &self.support;
        let prefs = self.appearance.updates;
        let button = |title: &'static str, op: crate::support::Command, strong: bool| {
            div()
                .id(title)
                .cursor_pointer()
                .flex_none()
                .flex()
                .items_center()
                .h(px(32.))
                .child(title)
                .rounded(px(R_SM))
                .px_3()
                .bg(rgb(if strong { p.accent } else { p.elevated }))
                .text_color(rgb(if strong { p.canvas } else { p.primary }))
                .hover(|d| d.opacity(0.78))
                .setting_click(self, cx, move |s, cx| {
                    s.style_choice(Choice::Support(op), cx);
                })
        };
        if card == Card::Updates {
            let title = row(h)
                .gap_2()
                .child(icon("terminal", crate::icons::IconSize::Control, p.accent))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("ForgeTerm {}", env!("CARGO_PKG_VERSION"))),
                )
                .child(note(
                    p,
                    format!("{}  /  {}", std::env::consts::OS, std::env::consts::ARCH),
                ))
                .when(!center.busy(), |d| {
                    d.child(button("检查更新", Check, false))
                })
                .child(button("发布页", Website, false));
            let mut actions = div()
                .flex()
                .items_center()
                .gap_2()
                .px(px(12.))
                .pb_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(if center.error { p.warn } else { p.secondary }))
                        .child(center.label()),
                );
            if !center.busy()
                && center.release.as_ref().is_some_and(|r| r.available())
                && prefs.cli == center.source_cli
            {
                if center.file.is_none() {
                    actions = actions.child(button("立即下载", Download, true));
                } else {
                    actions = actions.child(button("打开目录", Reveal, false));
                    if center.signed {
                        actions = actions.child(button("立即安装", Install, true));
                    }
                }
            }
            let mut panel = group(p).child(title).child(actions);
            // Keep the recovery controls reachable even if the current source failed.
            panel = panel.child(self.setting_toggle(
                h,
                "自动检查更新",
                "启动时检查，下载和安装需确认",
                prefs.auto,
                Choice::Support(Automatic),
                cx,
            ));
            if cfg!(windows) {
                panel = panel.child(self.setting_toggle(
                    h,
                    "访问私有发布",
                    "使用本机 GitHub CLI 账号",
                    prefs.cli,
                    Choice::Support(Cli),
                    cx,
                ));
            }
            return panel;
        }
        group(p)
            .child(heading("反馈与支持"))
            .child(
                row(h)
                    .gap_2()
                    .child(icon(
                        "terminal",
                        crate::icons::IconSize::Control,
                        p.secondary,
                    ))
                    .child("远程诊断")
                    .child(note(p, "仅本地 · 最近 256 条"))
                    .child(button("导出脱敏诊断", Diagnostics, false)),
            )
            .child(
                row(h)
                    .gap_2()
                    .child(icon("globe", crate::icons::IconSize::Control, p.secondary))
                    .child("问题反馈")
                    .child(note(p, "GitHub Issues"))
                    .child(button("提交问题", Issue, false)),
            )
            .child(
                row(h)
                    .gap_2()
                    .child(icon("copy", crate::icons::IconSize::Control, p.secondary))
                    .child("邮件反馈")
                    .child(note(p, crate::support::MAIL))
                    .child(button("复制地址", CopyMail, false))
                    .child(button("写邮件", Email, false)),
            )
            .child(
                row(40.)
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("邮件仅打开草稿，不附带会话或代码"),
            )
    }
}
