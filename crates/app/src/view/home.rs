//! The workbench start page uses the same focus springs and actions as tabs.
use super::*;
use crate::{icons::icon, recent::Entry};

#[derive(PartialEq, Debug)]
enum HomeKey {
    Focus(Option<usize>),
    Activate(usize),
}

fn home_action(index: Option<usize>, key: &str, shift: bool) -> Option<HomeKey> {
    let next = match key {
        "tab" if shift => index.map_or(3, |i| (i + 3) % 4),
        "tab" => index.map_or(0, |i| (i + 1) % 4),
        // Horizontal movement wraps in the same row, vertical in the same column.
        "left" | "right" => index.map_or(if key == "left" { 3 } else { 0 }, |i| i ^ 1),
        "up" | "down" => index.map_or(if key == "up" { 3 } else { 0 }, |i| i ^ 2),
        "escape" => return Some(HomeKey::Focus(None)),
        "enter" => return Some(HomeKey::Activate(index.unwrap_or(0))),
        "1" | "2" | "3" | "4" => {
            return Some(HomeKey::Activate(usize::from(key.as_bytes()[0] - b'1')));
        }
        _ => return None,
    };
    Some(HomeKey::Focus(Some(next)))
}

struct HomeLayout {
    left: f32,
    cards: f32,
    figure: Option<f32>,
    compact: bool,
    rows: usize,
}

impl HomeLayout {
    fn new(width: f32, height: f32, scenery: bool, hide_figure: bool) -> Self {
        let cards = (width - 32.).clamp(0., 312.);
        let figure = (!scenery && !hide_figure && width >= 732. && height >= 420.)
            .then(|| (width * 0.36).min((height - 96.) / 1.15).min(336.));
        let centered = (width - cards - figure.map_or(0., |f| f + 56.)) * 0.5;
        let left = if scenery {
            centered.min(width * 0.105)
        } else {
            centered
        };
        let compact = height < 440.;
        // Leave a little breathing room even in the minimum 660 × 420 window.
        let (fixed, row) = if compact { (238., 32.) } else { (338., 36.) };
        let rows = ((height - fixed) / row).floor().clamp(3., 5.) as usize;
        Self {
            left: left.max(0.),
            cards,
            figure,
            compact,
            rows,
        }
    }
}

impl Workspace {
    fn home_items(&self) -> [(&'static str, &'static str, &'static str, Action); 4] {
        [
            (
                "terminal",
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
            ("server", "连接主机", "SSH", Action::Ssh),
            ("folder", "打开项目", "本地目录", Action::Folder),
            ("file", "打开文件", "Ctrl+O", Action::Open),
        ]
    }

    pub(crate) fn home_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        match home_action(self.paint.motion.home_index, key, shift) {
            Some(HomeKey::Focus(index)) => self.paint.motion.focus_home(index),
            Some(HomeKey::Activate(index)) => {
                self.paint.motion.focus_home(None);
                self.act(self.home_items()[index].3.clone(), cx);
            }
            None => return false,
        }
        true
    }

    fn recent_row(
        &self,
        i: usize,
        entry: &Entry,
        height: f32,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let p = self.theme.palette();
        let (glyph, title, detail) = match entry {
            Entry::Host(_) => {
                let host = entry.host(&self.hub.entries)?;
                let title = hub::server_of(&host.label).map_or_else(
                    || host.label.clone(),
                    |(name, server)| format!("{server} · {name}"),
                );
                let detail = if host.label == host.destination {
                    "SSH".into()
                } else {
                    host.destination.clone()
                };
                ("server", title, detail)
            }
            Entry::File(path) | Entry::Project(path) => (
                if matches!(entry, Entry::File(_)) {
                    "file"
                } else {
                    "folder"
                },
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                path.parent()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_default(),
            ),
        };
        let item = entry.clone();
        Some(
            div()
                .id(("home-recent", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.))
                .px(px(10.))
                .h(px(height))
                .rounded(px(R_MD))
                .cursor_pointer()
                .hover(move |d| d.bg(rgba((p.hover << 8) | 0xe6)))
                .active(move |d| d.bg(rgb(p.active)))
                .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .truncate()
                        .child(labels::fit(&title, 20)),
                )
                .child(
                    div()
                        .max_w(px(131.))
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .truncate()
                        .child(labels::fit(&detail, 17)),
                )
                .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                    if s.prompt.is_some()
                        || s.picker.is_some()
                        || s.jobs.operation.is_some()
                        || !s.tabs.is_empty()
                        || s.recents.items.get(i) != Some(&item)
                        || !s
                            .hub
                            .accept_connection_click(event, std::time::Instant::now())
                    {
                        return;
                    }
                    w.focus(&s.focus);
                    s.paint.motion.focus_home(None);
                    match &item {
                        Entry::Host(_) => {
                            if !s.hub.busy
                                && let Some(host) = item.host(&s.hub.entries)
                            {
                                s.act(
                                    Action::Host(host.label.clone(), host.destination.clone()),
                                    cx,
                                );
                            } else {
                                s.status = "请先在会话中核对 SSH 主机".into();
                            }
                        }
                        Entry::Project(path) | Entry::File(path) => {
                            s.reopen_local(path.clone(), matches!(item, Entry::File(_)), cx);
                        }
                    }
                    cx.notify();
                })),
        )
    }

    // A former local path can now point through a junction or mapped drive.
    // Check it in the background, and honour cancellation before opening it.
    fn reopen_local(&mut self, path: PathBuf, file: bool, cx: &mut Context<Self>) {
        let ticket = self.ticket("正在核对本地路径…");
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    backdrop::local(&target)?;
                    layout::inspect(&target, file, false)
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                match result {
                    Err(error) => s.status = format!("最近项目无法打开 · {error}"),
                    Ok(()) if file => s.open(path, cx),
                    Ok(()) => s.open_project(path, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn home(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        // Even a missing custom image has a source. Reserve its space while it loads.
        let scene = self.appearance.backdrop.has_source() || self.appearance.busy();
        let plan = HomeLayout::new(width, height, scene, self.prefs.hide_figure);
        let compact = plan.compact;
        let mut content = div().flex().flex_none().flex_col().w(px(plan.cards)).child(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(if compact { 32. } else { 40. }))
                .mb(px(if compact { 8. } else { 16. }))
                .child(icon(
                    "terminal",
                    crate::icons::IconSize::Feature,
                    p.secondary,
                ))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("ForgeTerm"),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family(fonts::mono())
                        .text_color(rgb(p.secondary))
                        .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                ),
        );
        let gap = if compact { 8. } else { 12. };
        let mut grid = div().flex().flex_col().gap(px(gap));
        for (row, pair) in self.home_items().chunks_exact(2).enumerate() {
            let mut line = div().flex().gap(px(gap));
            for (column, (glyph, title, hint, action)) in pair.iter().cloned().enumerate() {
                let i = 2 * row + column;
                let focused = self.paint.motion.home_index == Some(i);
                let level = self.paint.motion.home_level(i).clamp(0., 1.);
                let surface = if focused {
                    p.active
                } else if scene {
                    p.surface
                } else {
                    p.elevated
                };
                // Lift the inner surface only. Moving the hit box under a stationary
                // pointer would retrigger hover on its bottom edge.
                let card = div()
                    .relative()
                    .top(px(-2. * level))
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .rounded(px(R_MD))
                    .px(px(14.))
                    .py(px(if compact { 6. } else { 12. }))
                    .bg(rgba((surface << 8) | if scene { 0xd8 } else { 0xff }))
                    .border_1()
                    .border_color(rgba(if focused { p.edge } else { p.hairline }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(icon(
                                glyph,
                                crate::icons::IconSize::Feature,
                                if focused { p.accent } else { p.secondary },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_family(fonts::mono())
                                    .text_color(rgb(p.secondary))
                                    .child((i + 1).to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(rgb(p.secondary))
                                    .truncate()
                                    .child(self.keys.hint(hint).into_owned()),
                            ),
                    );
                line = line.child(
                    div()
                        .id(("home", i))
                        .flex_1()
                        .min_w_0()
                        .h(px(if compact { 68. } else { 92. }))
                        .cursor_pointer()
                        .active(|d| d.opacity(0.84))
                        .on_hover(cx.listener(move |s, hovered: &bool, _, cx| {
                            if *hovered {
                                s.paint.motion.focus_home(Some(i));
                            } else if s.paint.motion.home_index == Some(i) {
                                s.paint.motion.focus_home(None);
                            }
                            cx.notify();
                        }))
                        .child(card)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.paint.motion.focus_home(None);
                            s.act(action.clone(), cx);
                        })),
                );
            }
            grid = grid.child(line);
        }
        content = content.child(grid);
        let mut recent = self
            .recents
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| self.recent_row(i, item, if compact { 32. } else { 36. }, cx))
            .take(plan.rows)
            .peekable();
        if recent.peek().is_some() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .mt(px(if compact { 4. } else { 12. }))
                    .child(
                        div()
                            .flex()
                            .h(px(32.))
                            .items_center()
                            .justify_between()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child("最近")
                            .child(
                                div()
                                    .id("home-clear-recent")
                                    .cursor_pointer()
                                    .h(px(32.))
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(R_MD))
                                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                    .child("清空")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.recents.clear();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(recent),
            );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .pl(px(plan.left))
            .child(content)
            .when_some(plan.figure, |d, side| {
                d.gap(px(56.))
                    .child(crate::welcome::plate(side, side * 1.15, false))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HomeKey::{Activate, Focus},
        HomeLayout, home_action,
    };

    #[test]
    fn home_cards_cover_physical_arrows_tab_and_direct_actions() {
        assert_eq!(home_action(None, "down", false), Some(Focus(Some(0))));
        assert_eq!(home_action(None, "tab", true), Some(Focus(Some(3))));
        assert_eq!(home_action(Some(0), "tab", true), Some(Focus(Some(3))));
        assert_eq!(home_action(Some(3), "tab", false), Some(Focus(Some(0))));
        assert_eq!(home_action(Some(0), "right", false), Some(Focus(Some(1))));
        assert_eq!(home_action(Some(1), "down", false), Some(Focus(Some(3))));
        assert_eq!(home_action(Some(3), "left", false), Some(Focus(Some(2))));
        assert_eq!(home_action(Some(2), "up", false), Some(Focus(Some(0))));
        assert_eq!(home_action(Some(1), "escape", false), Some(Focus(None)));
        assert_eq!(home_action(Some(2), "enter", false), Some(Activate(2)));
        for (i, key) in ["1", "2", "3", "4"].into_iter().enumerate() {
            assert_eq!(home_action(None, key, false), Some(Activate(i)));
        }
        assert_eq!(home_action(None, "5", false), None);
    }

    #[test]
    fn home_illustration_requires_solid_wide_canvas_and_opt_in() {
        let scene = HomeLayout::new(1100., 690., true, false);
        assert!(scene.figure.is_none());
        assert!(scene.left + scene.cards <= 550.);
        assert_eq!(scene.rows, 5);
        assert!(HomeLayout::new(900., 620., false, true).figure.is_none());
        assert!(HomeLayout::new(900., 620., false, false).figure.is_some());
        let small = HomeLayout::new(408., 352., false, false);
        assert!(small.figure.is_none());
        assert!(small.left + small.cards <= 408.);
        assert!(small.compact);
        assert_eq!(small.rows, 3);
    }
}
