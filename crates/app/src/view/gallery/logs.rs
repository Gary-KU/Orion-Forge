use super::*;
use crate::appearance::Log;
use forge_terminal::KeywordColor;
use preferences::row;

impl Workspace {
    fn rule_color_button(
        &self,
        slot: usize,
        title: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let active = self.appearance.rule_editor.palette == Some(slot);
        let color = self
            .appearance
            .log_draft
            .color(slot)
            .unwrap_or(KeywordColor::CUSTOM);
        div()
            .id(("log-ink", slot))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(7.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(rgb(p.primary))
            .when(active, |d| d.bg(rgba(p.soft)))
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(
                div()
                    .size(px(11.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(p.edge))
                    .bg(rgb(color.resolve(&p.ansi()))),
            )
            .child(title)
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.style_choice(Choice::Log(Log::Palette(slot)), cx);
            }))
    }

    fn rule_color_picker(&self, slot: usize, prompt: &Prompt, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.appearance.log_draft.color(slot);
        let fallback = KeywordColor::BUILTINS
            .get(slot)
            .copied()
            .unwrap_or(KeywordColor::CUSTOM);
        let label = match current {
            Some(KeywordColor::Rgb(c)) => format!("#{c:06X}"),
            _ => "跟随主题".to_owned(),
        };
        let mut picker = row(p, 52., true).bg(rgb(p.canvas)).child(
            div()
                .text_color(rgb(p.secondary))
                .text_size(px(12.))
                .child(label),
        );
        for i in [1, 3, 2, 6, 4, 5] {
            let color = KeywordColor::Ansi(i);
            picker = picker.child(
                div()
                    .id(("log-tone", usize::from(i)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(23.))
                    .rounded_full()
                    .cursor_pointer()
                    .when(current == Some(color), |d| {
                        d.border_1().border_color(rgb(p.primary))
                    })
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(
                        div()
                            .size(px(13.))
                            .rounded_full()
                            .bg(rgb(color.resolve(&p.ansi()))),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.style_choice(Choice::Log(Log::Color(color)), cx);
                    })),
            );
        }
        picker
            .child(self.chip(5001, "默认", false, Choice::Log(Log::Color(fallback)), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.prompt_input(prompt, "#RRGGBB", cx)),
            )
            .child(self.chip(5002, "设色", false, Choice::Log(Log::Add), cx))
            .child(self.chip(5003, "取消", false, Choice::Log(Log::CancelColor), cx))
    }

    pub(super) fn log_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let prefs = &self.appearance.log_draft;
        let h = if compact { 36. } else { 40. };
        let mut scope = row(p, h, false).child(
            div()
                .w(px(112.))
                .font_weight(FontWeight::MEDIUM)
                .child("关键词高亮"),
        );
        for (id, title, enabled, action) in [
            (420, "SSH", prefs.ssh, Log::Ssh),
            (421, "串口", prefs.serial, Log::Serial),
        ] {
            scope = scope.child(self.chip(id, title, enabled, Choice::Log(action), cx));
        }
        scope = scope.child(div().flex_1()).child(
            div()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child("保留原有 ANSI 配色"),
        );
        let mut builtin = row(p, h, true).child(div().w(px(112.)).child("内置规则"));
        for (id, title, enabled, action) in [
            (422, "ERROR / WARN", prefs.levels, Log::Levels),
            (423, "IPv4", prefs.addresses, Log::Addresses),
            (424, "file.c:123", prefs.sources, Log::Sources),
        ] {
            builtin = builtin.child(self.chip(id, title, enabled, Choice::Log(action), cx));
        }
        let editor = &self.appearance.rule_editor;
        let mut colors = row(p, h, true).child(
            div()
                .w(px(if compact { 72. } else { 112. }))
                .child("规则颜色"),
        );
        for (slot, title) in ["ERROR", "WARN", "OK", "INFO", "IPv4", "源码"]
            .into_iter()
            .enumerate()
        {
            colors = colors.child(self.rule_color_button(slot, title, cx));
        }
        let mut rules = group(p).child(scope).child(builtin).child(colors);
        if let Some(prompt) = self.prompt.as_ref() {
            if let Some(slot) = editor.palette {
                if slot < KeywordColor::BUILTINS.len() {
                    rules = rules.child(self.rule_color_picker(slot, prompt, cx));
                }
            } else {
                let editing = editor.editing.is_some();
                let hint = if editor.regex {
                    "正则 · 例如 ttyUSB[0-9]+"
                } else {
                    "自定义关键词 · 区分大小写，最多 8 条"
                };
                let mut input = row(p, 54., true)
                    .child(self.chip(
                        5004,
                        "纯文本",
                        !editor.regex,
                        Choice::Log(Log::Regex(false)),
                        cx,
                    ))
                    .child(self.chip(
                        5005,
                        "正则",
                        editor.regex,
                        Choice::Log(Log::Regex(true)),
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.prompt_input(prompt, hint, cx)),
                    )
                    .child(self.chip(
                        425,
                        if editing { "更新" } else { "添加" },
                        false,
                        Choice::Log(Log::Add),
                        cx,
                    ));
                if editing {
                    input = input.child(self.chip(
                        5006,
                        "取消",
                        false,
                        Choice::Log(Log::CancelEdit),
                        cx,
                    ));
                }
                rules = rules.child(input);
            }
        }
        for (i, term) in prefs.terms.iter().enumerate() {
            let slot = KeywordColor::BUILTINS.len() + i;
            rules = rules.child(
                row(p, h, true)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .w(px(56.))
                            .child(if term.regex { "正则" } else { "纯文本" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(term.text.clone()),
                    )
                    .child(self.rule_color_button(slot, "颜色", cx))
                    .child(self.chip(
                        5010 + i,
                        "编辑",
                        editor.editing == Some(i),
                        Choice::Log(Log::Change(i)),
                        cx,
                    ))
                    .child(self.chip(430 + i, "移除", false, Choice::Log(Log::Remove(i)), cx)),
            );
            if editor.palette == Some(slot)
                && let Some(prompt) = self.prompt.as_ref()
            {
                rules = rules.child(self.rule_color_picker(slot, prompt, cx));
            }
        }
        let dir = prefs.folder.as_ref().map_or_else(
            || "配置目录 / logs".to_owned(),
            |dir| dir.display().to_string(),
        );
        let folder = row(p, h, false)
            .child(
                div()
                    .w(px(112.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("日志目录"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(dir),
            )
            .child(self.chip(440, "更改…", false, Choice::Log(Log::Pick), cx))
            .when(prefs.folder.is_some(), |d| {
                d.child(self.chip(441, "默认", false, Choice::Log(Log::DefaultFolder), cx))
            });
        let logging = group(p)
            .child(folder)
            .child(self.setting_toggle(
                h,
                "串口自动记录",
                "对新建串口生效，SSH 需要手动开启",
                prefs.automatic,
                Choice::Log(Log::Automatic),
                cx,
            ))
            .child(self.setting_toggle(
                h,
                "行时间戳",
                "以 UTC 标记接收时间，精确到毫秒",
                prefs.timestamps,
                Choice::Log(Log::Time),
                cx,
            ));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(if compact { 8. } else { 14. }))
            .child(rules)
            .child(logging)
    }
}
