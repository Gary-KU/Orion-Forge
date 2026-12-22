use super::*;
use crate::{appearance::Log, startup};

// Give each page a stable scroll id so a long preview never scrolls the footer away.
pub(super) fn scroll(id: &'static str, content: Div) -> Div {
    div().flex().flex_col().flex_1().min_h_0().child(
        div()
            .id(id)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(content),
    )
}

fn sections(compact: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(if compact { 8. } else { 14. }))
}

pub(super) fn row(p: Palette, h: f32, border: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(14.))
        .h(px(h))
        .when(border, |d| d.border_t_1().border_color(rgba(p.hairline)))
}

pub(super) fn note(p: Palette, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(12.))
        .text_color(rgb(p.secondary))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(text)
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
        row(p, h, true)
            .id(title)
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(div().w(px(128.)).child(title))
            .child(note(p, hint))
            .child(
                div()
                    .w(px(36.))
                    .h(px(21.))
                    .flex()
                    .items_center()
                    .px(px(3.))
                    .rounded_full()
                    .bg(rgb(if enabled { p.accent } else { p.active }))
                    .when(enabled, |d| d.justify_end())
                    .child(div().size(px(15.)).rounded_full().bg(rgb(if enabled {
                        p.canvas
                    } else {
                        p.secondary
                    }))),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.style_choice(op, cx);
            }))
    }

    pub(super) fn terminal_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 35. } else { 45. };
        let navigation = row(p, 36., false)
            .child(self.chip(
                410,
                "字体与行为",
                !self.appearance.log_editor,
                Choice::Page(3),
                cx,
            ))
            .child(self.chip(
                411,
                "高亮与日志",
                self.appearance.log_editor,
                Choice::Log(Log::Edit),
                cx,
            ));
        if self.appearance.log_editor {
            return scroll(
                "log-settings",
                sections(compact)
                    .child(navigation)
                    .child(self.log_preferences(compact, cx)),
            );
        }
        let prefs = self.prefs;
        let mut shell = row(p, h, false).child(div().w(px(90.)).child("默认 Shell"));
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
        let mut cursor = row(p, h, true).child(div().mr_1().child("光标"));
        for (id, label) in ["竖线", "方块", "下划线"].into_iter().enumerate() {
            cursor = cursor.child(self.chip(
                70 + id,
                label,
                id as u8 == prefs.cursor,
                Choice::Cursor(id as u8),
                cx,
            ));
        }
        cursor = cursor
            .child(div().flex_1())
            .child(div().mr_1().child("回滚行数"));
        for (id, n) in [2_000, 10_000, 50_000].into_iter().enumerate() {
            cursor = cursor.child(self.chip(
                75 + id,
                &n.to_string(),
                n == prefs.history,
                Choice::History(n),
                cx,
            ));
        }
        let behavior = group(p)
            .child(shell)
            .child(cursor)
            .child(self.setting_toggle(
                h,
                "选中自动复制",
                "松开鼠标时复制终端选区",
                prefs.auto_copy,
                Choice::AutoCopy,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "右键粘贴",
                "右键直接粘贴剪贴板中的文本",
                prefs.right_paste,
                Choice::RightPaste,
                cx,
            ));
        scroll(
            "terminal-settings",
            sections(compact)
                .child(navigation)
                .child(self.type_controls(false, compact, cx))
                .child(behavior),
        )
    }

    pub(super) fn editor_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 35. } else { 36. };
        let ty = self.current_typography();
        let mut indent = row(p, h, false).child(div().w(px(90.)).child("Tab 宽度"));
        for n in [2, 4, 8] {
            indent = indent.child(self.chip(
                80 + n,
                &n.to_string(),
                n == ty.tab_width,
                Choice::TabWidth(n),
                cx,
            ));
        }
        indent = indent
            .child(div().flex_1())
            .child(div().mr_1().child("默认换行符"))
            .child(self.chip(92, "LF", !self.prefs.crlf, Choice::Crlf, cx))
            .child(self.chip(93, "CRLF", self.prefs.crlf, Choice::Crlf, cx));
        let behavior = group(p)
            .child(indent)
            .child(self.setting_toggle(
                h,
                "按文件类型缩进",
                "内核与设备树用 Tab 8，脚本与配置用空格。手动调整后统一生效",
                ty.auto_indent,
                Choice::AutoIndent,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "使用空格缩进",
                "按 Tab 时插入空格，关闭后插入制表符",
                ty.spaces,
                Choice::Spaces,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "显示行号",
                "在代码左侧显示行号",
                ty.numbers,
                Choice::Numbers,
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "自动换行",
                "长行在窗口边缘折行，保留文件原文",
                self.prefs.wrap,
                Choice::Wrap,
                cx,
            ));
        scroll(
            "editor-settings",
            sections(compact)
                .child(self.type_controls(true, compact, cx))
                .child(behavior),
        )
    }

    pub(super) fn remote_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 49. } else { 65. };
        let ft_tab = self.prefs.ft_tab;
        let action = |glyph: &'static str, title: &'static str, op, cx: &mut Context<Self>| {
            div()
                .id(title)
                .h(px(31.))
                .px(px(11.))
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(7.))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .active(|d| d.opacity(0.76))
                .child(icon(glyph, 15., p.secondary))
                .child(title)
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.style_choice(op, cx);
                }))
        };
        let label = |name: &'static str| div().w(px(112.)).child(name);
        let integration = group(p)
            .child(
                row(p, h, false)
                    .child(label("Bash 集成"))
                    .child(note(p, self.integration_status()))
                    .child(action("copy", "复制启用命令", Choice::CopyIntegration, cx)),
            )
            .child(
                div()
                    .px(px(14.))
                    .pb(px(if compact { 10. } else { 15. }))
                    .text_size(px(12.))
                    .line_height(px(19.))
                    .text_color(rgb(p.secondary))
                    .child(
                        "在 SSH 的 Bash 提示符下，用「工具 → 远程编辑指南」启用 ft，无需上传脚本。",
                    )
                    .child(div().child(
                        "进入项目后按 Ctrl+Shift+E 核对目录，输入 ft main.c:120 打开文件。",
                    )),
            )
            .child(
                row(p, h, true)
                    .child(label("ft 打开方式"))
                    .child(note(p, "Ctrl+Shift+J 切换终端与代码"))
                    .child(self.chip(94, "并排", !ft_tab, Choice::FtTab, cx))
                    .child(self.chip(95, "标签", ft_tab, Choice::FtTab, cx)),
            )
            .child(
                if let Some((_, enabled)) = &self.appearance.fast_save
                    && let Some(d) = self.desk()
                {
                    self.setting_toggle(
                        h,
                        "快速原位保存",
                        format!(
                            "开发模式 · 仅本次 {} · 核对并备份，免输 SAVE，冲突退回审核",
                            d.host
                        ),
                        *enabled,
                        Choice::FastSave,
                        cx,
                    )
                    .into_any_element()
                } else {
                    row(p, h, true)
                        .child(label("快速原位保存"))
                        .child(note(p, "开发模式仅在已连接的 SSH 会话中可用"))
                        .into_any_element()
                },
            );
        let build = format!(
            "ForgeTerm {}   ·   {} {}   ·   {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            }
        );
        let general = group(p)
            .child(
                row(p, h, false)
                    .child(label("版本与配置"))
                    .child(note(p, build))
                    .child(action("folder", "打开配置目录", Choice::OpenConfig, cx)),
            )
            .child(
                row(p, h, true)
                    .child(label("重置偏好"))
                    .child(note(p, "包括外观、背景和快捷键。应用前仍可取消。"))
                    .child(action("sliders", "恢复默认值", Choice::Defaults, cx)),
            );
        scroll(
            "integration-settings",
            sections(compact)
                .child(integration)
                .child(self.index_preferences(h, cx))
                .child(general),
        )
    }
}

impl Workspace {
    pub(super) fn support_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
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
                .h(px(31.))
                .child(title)
                .rounded(px(6.))
                .px_3()
                .bg(rgb(if strong { p.accent } else { p.elevated }))
                .text_color(rgb(if strong { p.canvas } else { p.primary }))
                .border_1()
                .border_color(rgba(p.edge))
                .hover(move |d| d.border_color(rgb(p.accent)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.style_choice(Choice::Support(op), cx);
                }))
        };
        let title = row(p, h, false)
            .gap_2()
            .child(icon("terminal", 17., p.accent))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("ForgeTerm"))
            .child(note(
                p,
                format!(
                    "{}  ·  {}  /  {}",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
            ))
            .when(!center.busy(), |d| {
                d.child(button("检查更新", Check, false))
            })
            .child(button("发布页", Website, false));
        let mut actions = div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(14.))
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
        if !center.error {
            panel = panel.child(self.setting_toggle(
                h,
                "自动检查更新",
                "启动后检查稳定版，下载和安装由你确认",
                prefs.auto,
                Choice::Support(Automatic),
                cx,
            ));
            if cfg!(windows) {
                panel = panel.child(self.setting_toggle(
                    h,
                    "访问私有发布",
                    "使用本机已登录的 GitHub CLI 访问 Orion-Forge",
                    prefs.cli,
                    Choice::Support(Cli),
                    cx,
                ));
            }
        }
        let contact = group(p)
            .child(
                row(p, h, false)
                    .gap_2()
                    .child(icon("globe", 15., p.secondary))
                    .child("问题反馈")
                    .child(note(p, "GitHub Issues · 需要仓库访问权限"))
                    .child(button("提交问题", Issue, false)),
            )
            .child(
                row(p, h, true)
                    .gap_2()
                    .child(icon("copy", 15., p.secondary))
                    .child("邮件反馈")
                    .child(note(p, crate::support::MAIL))
                    .child(button("复制地址", CopyMail, false))
                    .child(button("写邮件", Email, false)),
            );
        scroll(
            "support-settings",
            sections(compact).child(panel).child(contact).child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("反馈仅打开草稿，不会附加主机、路径、日志或代码。"),
            ),
        )
    }
}
