//! Ctrl+R uses only the opt-in, volatile history of the focused terminal.
//! A frame update invalidates the dialog. Never erase terminal input to
//! replace a prefix, and never send the search string or a trailing Enter.
use super::*;
use std::rc::Weak;

#[derive(Clone)]
pub(crate) struct Search {
    owner: Weak<()>,
    frame: Weak<Frame>,
}

impl Search {
    fn current(&self, sh: &Session) -> bool {
        self.owner.ptr_eq(&Rc::downgrade(&sh.id))
            && self.frame.ptr_eq(&Rc::downgrade(&sh.frame))
            && sh.recall.enabled
            && !sh.term.exited()
    }
}

// Prefer literal words, then contiguous fragments, then ordered subsequences.
// The vector index breaks ties in favour of recent commands.
fn score(line: &str, needle: &str) -> Option<usize> {
    if line.starts_with(needle) {
        return Some(0);
    }
    if let Some(i) = line.find(needle) {
        let boundary = line[..i].ends_with(|c: char| !c.is_alphanumeric());
        return Some(if boundary { 1 } else { 2 });
    }
    let mut tail = line;
    let mut gaps = 0;
    for (pos, c) in needle.chars().enumerate() {
        let i = tail.find(c)?;
        if pos > 0 {
            gaps += i;
        }
        tail = &tail[i + c.len_utf8()..];
    }
    Some(3 + gaps)
}

fn hits(recent: &[String], prefix: &str, query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut ranked = recent
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            if !line.starts_with(prefix) || line.len() == prefix.len() {
                return None;
            }
            let lower = line.to_lowercase();
            let cost = query.split_whitespace().try_fold(0, |total, word| {
                score(&lower, word).map(|delta| total + delta)
            })?;
            Some((usize::from(lower != query), cost, index))
        })
        .collect::<Vec<_>>();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, _, index)| index).collect()
}

impl Workspace {
    pub(crate) fn open_history(&mut self, held: bool, cx: &mut Context<Self>) -> bool {
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return false;
        };
        if sh.history_prefix().is_none() {
            // Leave native reverse search and full-screen programs alone.
            return false;
        }
        if !held {
            let search = Search {
                owner: Rc::downgrade(&sh.id),
                frame: Rc::downgrade(&sh.frame),
            };
            self.show_hub(Page::History(search), String::new(), cx);
        }
        true
    }

    // A held Enter must not execute what its first key event just filled in.
    pub(crate) fn repeated_history_enter(&mut self, held: bool) -> bool {
        if !held {
            self.hub.filled = Weak::new();
            return false;
        }
        matches!(self.tabs.get(self.active).map(|t| &t.content), Some(Content::Shell(sh))
            if self.hub.filled.ptr_eq(&Rc::downgrade(&sh.id)))
    }

    fn history_results(&self, search: &Search) -> Option<(&Session, Vec<usize>)> {
        let Content::Shell(sh) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        if !search.current(sh) {
            return None;
        }
        let prefix = sh.history_prefix()?;
        let query = &self.prompt.as_ref()?.value;
        Some((sh, hits(&sh.recall.recent, &prefix, query)))
    }

    fn choose_history(&mut self, position: usize) {
        let Page::History(search) = &self.hub.page else {
            return;
        };
        if !self.hub_open() || !self.interaction.marked.is_empty() {
            return;
        }
        let Some((sh, results)) = self.history_results(search) else {
            self.hub.error = "终端已变化，请重新打开历史搜索".into();
            return;
        };
        let Some(&idx) = results.get(position) else {
            return;
        };
        let line = sh.recall.recent[idx].clone();
        let Content::Shell(sh) = &mut self.tabs[self.active].content else {
            return;
        };
        match sh.fill_history(&line) {
            Ok(()) => {
                self.hub.filled = Rc::downgrade(&sh.id);
                self.close_hub();
                self.status = "已填入当前终端 · 未回车".into();
            }
            Err(e) => self.hub.error = e.into(),
        }
    }

    pub(super) fn history_key(&mut self, event: &KeyDownEvent, _cx: &mut Context<Self>) -> bool {
        let Page::History(search) = &self.hub.page else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        match key {
            "escape" => self.close_hub(),
            "enter" => {
                if !event.is_held && !m.modified() {
                    self.choose_history(self.hub.menu_index);
                }
            }
            "up" | "down" | "tab" | "r" if key != "r" || m.control => {
                let n = self
                    .history_results(search)
                    .map_or(1, |(_, hits)| hits.len().max(1));
                let prev = key == "up" || (key == "tab" && m.shift);
                self.hub.menu_index =
                    (self.hub.menu_index.min(n - 1) + if prev { n - 1 } else { 1 }) % n;
            }
            _ => {
                if matches!(key, "backspace" | "delete") || key == "x" && (m.control || m.platform)
                {
                    self.hub.menu_index = 0;
                }
                return false;
            }
        }
        true
    }

    fn scroll_history(&mut self, delta: isize) {
        let Page::History(search) = &self.hub.page else {
            return;
        };
        let Some((_, results)) = self.history_results(search) else {
            return;
        };
        if results.is_empty() {
            return;
        }
        let last = results.len() - 1;
        let current = self.hub.menu_index.min(last);
        self.hub.menu_index = if delta > 0 {
            current.saturating_add(delta as usize).min(last)
        } else {
            current.saturating_sub(delta.unsigned_abs())
        };
    }

    pub(super) fn history_panel(
        &self,
        search: &Search,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let mut card = div()
            .w(px((width - 24.).clamp(0., 664.)))
            .max_h(px((height - 24.).max(0.)))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .rounded(px(crate::view::R_XL))
            .shadow_md()
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .on_scroll_wheel(cx.listener(|s, event: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(event.delta.pixel_delta(px(30.)).y);
                if dy != 0. {
                    s.scroll_history(if dy < 0. { 1 } else { -1 });
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("当前会话历史"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child("仅保存在内存"),
                    )
                    .child(
                        div()
                            .id("history-close")
                            .cursor_pointer()
                            .rounded(px(crate::view::R_SM))
                            .px_2()
                            .py_1()
                            .text_color(rgb(p.secondary))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child("关闭  Esc")
                            .on_click(cx.listener(|s, _, _, cx| {
                                if matches!(s.hub.page, Page::History(_)) {
                                    s.close_hub();
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(self.hub_field("输入命令片段，空格分隔多个关键词", cx));
        let Some((sh, results)) = self.history_results(search) else {
            return card.child(
                div()
                    .text_color(rgb(p.warn))
                    .child("提示符已变化，按 Esc 关闭后重试"),
            );
        };
        if results.is_empty() {
            return card.child(div().text_color(rgb(p.secondary)).child(
                if sh.recall.recent.is_empty() {
                    "尚无历史。仅记录启用后在可识别提示符下回显的命令。"
                } else {
                    "没有匹配项。若终端已有输入，只显示可补全该前缀的命令。"
                },
            ));
        }
        // Include the inter-row gap in capacity so the current row and footer
        // are never clipped when a long history fills a short window.
        let reserve = if self.hub.error.is_empty() {
            188.
        } else {
            226.
        };
        let n = (((height - reserve) / 38.) as usize).clamp(1, 9);
        let count = results.len();
        let selected = self.hub.menu_index.min(count - 1);
        let start = selected.saturating_sub(n / 2).min(count.saturating_sub(n));
        for (position, &index) in results.iter().enumerate().skip(start).take(n) {
            let line = sh.recall.recent[index].clone();
            card = card.child(
                div()
                    .id(("history-result", index))
                    .cursor_pointer()
                    .px_2()
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded(px(crate::view::R_SM))
                    .when(position == selected, |d| {
                        d.bg(rgb(p.active)).text_color(rgb(p.accent))
                    })
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(line),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.choose_history(position);
                        cx.notify();
                    })),
            );
        }
        if !self.hub.error.is_empty() {
            card = card.child(div().text_color(rgb(p.error)).child(self.hub.error.clone()));
        }
        card.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child(format!(
                    "{} / {}    ↑ ↓ / 滚轮选择    Enter 仅填入，无回车",
                    selected + 1,
                    count
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::hits;

    #[test]
    fn history_rank_handles_subsequences_multiple_words_and_recency() {
        let lines = [
            "git add drivers",
            "git status --short",
            "git stash",
            "git status",
            "cd 编译日志",
        ]
        .map(String::from);
        assert_eq!(hits(&lines, "", ""), [0, 1, 2, 3, 4]);
        assert_eq!(hits(&lines, "", "STA git"), [1, 2, 3]);
        assert_eq!(hits(&lines, "", "git status"), [3, 1]);
        assert_eq!(hits(&lines, "", "stt shrt"), [1]);
        assert_eq!(hits(&lines, "", "编日"), [4]);
        assert!(hits(&lines, "", "git xyz").is_empty());
    }

    #[test]
    fn suggestions_require_a_literal_prefix_and_never_replace_input() {
        let lines = ["ls", "ls -a", "git ls-files", "LS -d"].map(String::from);
        assert_eq!(hits(&lines, "ls", ""), [1]);
        assert!(hits(&lines, "ls", "files").is_empty());
    }
}
