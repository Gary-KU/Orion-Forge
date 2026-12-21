use super::*;
use crate::appearance::Log;
use preferences::row;

impl Workspace {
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
        let mut rules = group(p).child(scope).child(builtin);
        if let Some(prompt) = self.prompt.as_ref() {
            rules = rules.child(
                row(p, 54., true)
                    .child(div().flex_1().min_w_0().child(self.prompt_input(
                        prompt,
                        "添加纯文本 · 区分大小写，最多 8 条",
                        cx,
                    )))
                    .child(self.chip(425, "添加", false, Choice::Log(Log::Add), cx)),
            );
        }
        for (i, term) in prefs.terms.iter().enumerate() {
            rules = rules.child(
                row(p, h, true)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(p.ansi()[5]))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(term.clone()),
                    )
                    .child(self.chip(430 + i, "移除", false, Choice::Log(Log::Remove(i)), cx)),
            );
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
