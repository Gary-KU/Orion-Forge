//! Editorial start view. Only mounted when no tab (or prompt) owns the canvas.
use super::*;
use crate::icons::icon;

impl Workspace {
    fn home_items(&self) -> [(&'static str, &'static str, Action); 4] {
        [
            (
                "新建终端",
                match self.prefs.shell {
                    2 => "PowerShell",
                    3 => "Git Bash",
                    4 => "WSL",
                    0 if self.powershell => "PowerShell",
                    _ if cfg!(windows) => "CMD",
                    _ => "Shell",
                },
                self.new_terminal(),
            ),
            ("连接主机", "SSH", Action::Ssh),
            ("打开项目", "本地目录", Action::Folder),
            ("打开文件", "Ctrl+O", Action::Open),
        ]
    }
    pub(crate) fn home_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let i = self.motion.home_index;
        let next = match key {
            "up" | "tab" if shift || key == "up" => Some(i.map_or(3, |v| (v + 3) % 4)),
            "down" | "tab" => Some(i.map_or(0, |v| (v + 1) % 4)),
            "escape" => None,
            "enter" | "1" | "2" | "3" | "4" => {
                let j = key.parse::<usize>().ok().map(|k| k - 1).or(i).unwrap_or(0);
                self.motion.focus_home(None);
                self.act(self.home_items()[j].2.clone(), cx);
                return true;
            }
            _ => return false,
        };
        self.motion.focus_home(next);
        true
    }

    pub(super) fn home(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let wide = width >= 642. && height >= 340. && !self.prefs.hide_figure;
        let compact = height < 468.;
        let measure = if wide {
            (width * 0.87).min(872.)
        } else {
            (width - 36.).clamp(0., 438.)
        };
        let figure = (measure * 0.405).min((height - 128.).max(0.) * 0.9);
        let hour = crate::landscape::Hour::now();
        let (moment, quiet) = match hour {
            crate::landscape::Hour::Dawn => ("晨光微亮", "一切安静 · 按 Ctrl+Shift+T 开始新的一天"),
            crate::landscape::Hour::Day => ("北境工作台", "简洁、专注 · 让终端与代码在同一张桌面"),
            crate::landscape::Hour::Dusk => ("暮色渐沉", "天色转暖 · 适合收尾今天的改动"),
            crate::landscape::Hour::Night => ("极夜时刻", "小屋已亮灯 · 按 Ctrl+Shift+T 生一堆火"),
        };
        let mut sheet = div().flex().flex_col().w(px(measure)).child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .pb(px(if compact { 9. } else { 15. }))
                .border_b_1()
                .border_color(rgba(p.edge))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.secondary))
                                .child(moment),
                        ),
                )
                .child(
                    div()
                        .font_family(fonts::mono())
                        .text_size(px(12.))
                        .text_color(rgb(p.muted))
                        .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                ),
        );
        let mut links = div().flex().flex_col().flex_1().min_w_0().child(
            div()
                .flex()
                .flex_col()
                .gap(px(if compact { 2. } else { 5. }))
                .mb(px(if compact { 8. } else { 18. }))
                .child(
                    div()
                        .text_size(px(if compact { 23. } else { 31. }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(if compact { 30. } else { 40. }))
                        .child("开始工作"),
                )
                .when(!compact, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child(quiet),
                    )
                }),
        );
        let items = self.home_items();
        for (i, (title, hint, action)) in items.into_iter().enumerate() {
            let level = self.motion.home_level(i).clamp(0., 1.);
            let focused = self.motion.home_index == Some(i);
            links = links.child(
                div()
                    .id(("home", i))
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(if compact { 43. } else { 56. }))
                    .pr(px(14. - 5. * level))
                    .pl(px(10. + 4. * level))
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .bg(rgba((p.hover << 8) | ((level * 211.) as u32)))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |s, hovered: &bool, _, cx| {
                        if *hovered {
                            s.motion.focus_home(Some(i));
                        } else if s.motion.home_index == Some(i) {
                            s.motion.focus_home(None);
                        }
                        cx.notify();
                    }))
                    .active(move |d| d.bg(rgb(p.active)))
                    .child(
                        div()
                            .w(px(37.))
                            .font_family(fonts::mono())
                            .text_size(px(13.))
                            .text_color(rgb(p.accent))
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .mr(px(14. + 5. * level))
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child(self.keys.hint(hint).into_owned()),
                    )
                    .child(icon(
                        "arrow",
                        16.,
                        if focused { p.accent } else { p.secondary },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.motion.focus_home(None);
                        s.act(action.clone(), cx);
                    })),
            );
        }
        let body = div()
            .flex()
            .items_center()
            .my(px(if compact { 12. } else { 24. }))
            .when(wide, |d| {
                let height = (figure * 1.15).min((height - 166.).max(222.));
                d.gap(px(measure * 0.075))
                    .child(crate::welcome::plate(figure, height, false))
            })
            .child(links);
        sheet = sheet
            .child(body)
            .child(
                div()
                    .border_t_1()
                    .border_color(rgba(p.edge))
                    .when(!compact, |d| {
                        d.pt(px(14.))
                            .flex()
                            .justify_between()
                            .items_center()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .child("↑ ↓   选择       Enter   打开")
                            .when(wide, |d| {
                                d.child(format!(
                                    "{}     快速切换标签",
                                    self.keys.hint("Ctrl+Shift+P")
                                ))
                            })
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(sheet)
    }
}
