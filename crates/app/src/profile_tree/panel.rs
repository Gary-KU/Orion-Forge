use super::*;
use crate::icons::icon;

fn clipped(value: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(value)
}

fn draft_group<'a>(prompt: &'a Prompt, saved: &'a Tree) -> Option<&'a str> {
    prompt
        .value
        .split('|')
        .nth(2)
        .map(str::trim)
        .or(saved.target.as_deref())
}

impl Workspace {
    pub(crate) fn profile_matches(&self) -> String {
        format!(
            "侧栏显示 {} / {} 个收藏会话",
            self.saved.matches,
            self.saved.items.len()
        )
    }

    pub(crate) fn profile_group_choices(&self, prompt: &Prompt, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut head = div()
            .flex()
            .items_center()
            .gap_2()
            .text_color(rgb(p.secondary))
            .child("分组")
            .child(clipped(
                draft_group(prompt, &self.saved)
                    .unwrap_or("未分组")
                    .to_owned(),
            ));
        for (i, title) in ["SSH", "SFTP"].into_iter().enumerate() {
            let sftp = i == 1;
            head = head.child(
                div()
                    .id(("favorite-protocol", i))
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .child(title)
                    .when(sftp == matches!(prompt.mode, Mode::AddSftp), |d| {
                        d.bg(rgba(p.soft)).text_color(rgb(p.primary))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(form) = &mut s.prompt
                            && matches!(form.mode, Mode::AddSsh | Mode::AddSftp)
                        {
                            form.mode = if sftp { Mode::AddSftp } else { Mode::AddSsh };
                            cx.notify();
                        }
                    })),
            );
        }
        let count = 1 + self.saved.paths.len();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(head)
            .when(count > 1, |d| {
                d.child(
                    uniform_list(
                        "favorite-groups",
                        count,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            let mut rows = Vec::new();
                            for i in range {
                                let target =
                                    i.checked_sub(1).and_then(|n| s.saved.paths.get(n)).cloned();
                                let active = s
                                    .prompt
                                    .as_ref()
                                    .and_then(|form| draft_group(form, &s.saved))
                                    == target.as_deref();
                                rows.push(
                                    div()
                                        .id(("saved-path", i))
                                        .flex()
                                        .items_center()
                                        .px_2()
                                        .gap_2()
                                        .h(px(26.))
                                        .rounded(px(4.))
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(rgb(p.hover)))
                                        .child(icon(
                                            if active { "check" } else { "folder" },
                                            14.,
                                            if active { p.accent } else { p.secondary },
                                        ))
                                        .child(clipped(
                                            target.clone().unwrap_or_else(|| "未分组".into()),
                                        ))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            if let Some(form) = &mut s.prompt
                                                && matches!(form.mode, Mode::AddSsh | Mode::AddSftp)
                                            {
                                                // A direct choice replaces only the optional third field.
                                                if let Some((at, _)) =
                                                    form.value.match_indices('|').nth(1)
                                                {
                                                    form.value.truncate(at);
                                                }
                                                s.saved.target.clone_from(&target);
                                                w.focus(&s.focus);
                                                cx.notify();
                                            }
                                        })),
                                );
                            }
                            rows
                        }),
                    )
                    .h(px(count.min(3) as f32 * 26.))
                    .w_full(),
                )
            })
    }

    pub(crate) fn profile_rows(
        &self,
        mut side: Div,
        top: &mut f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let tree = &self.saved;
        let mut header = div()
            .h(px(41.))
            .pt(px(7.))
            .pl(px(13.))
            .pr(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .child(
                div()
                    .id("favorite-fold")
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_1()
                    .h(px(28.))
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child(self.motion.chevron(!tree.folded, 14., p.secondary, |b| {
                        matches!(b, crate::motion::Branch::Favorites)
                    }))
                    .child(if tree.failed {
                        "收藏读取失败"
                    } else {
                        "收藏会话"
                    })
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .ml_1()
                            .child(tree.matches.to_string()),
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.saved.failed {
                            s.load_profiles(cx);
                        } else {
                            s.saved.folded = !s.saved.folded;
                            s.motion
                                .disclose(crate::motion::Branch::Favorites, !s.saved.folded);
                        }
                        cx.notify();
                    })),
            );
        for (i, glyph) in ["plus", "search"].into_iter().enumerate() {
            header = header.child(
                div()
                    .id(("favorite-action", i))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon(glyph, 15., p.secondary))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.prompt.is_some() || s.picker.is_some() {
                            return;
                        }
                        w.focus(&s.focus);
                        s.saved.folded = false;
                        if i == 0 {
                            s.act(Action::AddSsh, cx);
                        } else {
                            s.dismiss();
                            s.prompt = Some(Prompt {
                                mode: Mode::FilterProfiles,
                                value: s.saved.applied.clone(),
                            });
                        }
                        cx.notify();
                    })),
            );
        }
        side = side.child(header);
        *top += 41.;
        if tree.folded {
            return side;
        }
        if !tree.query.is_empty() {
            *top += h;
            side = side.child(
                div()
                    .id("saved-filter")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(h))
                    .mx(px(10.))
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(rgba(p.soft))
                    .child(icon("search", 13., p.accent))
                    .child(clipped(tree.query.clone()))
                    .child(icon("close", 13., p.secondary))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(Prompt {
                            mode: Mode::FilterProfiles,
                            value,
                        }) = &mut s.prompt
                        {
                            value.clear();
                        } else {
                            s.saved.set_filter(String::new());
                        }
                        cx.notify();
                    })),
            );
        }
        let view = self.motion.session_viewport();
        let n = tree.rows.len();
        let start = (((view.start - *top) / h).floor() as usize)
            .saturating_sub(2)
            .min(n);
        let end = (((view.end - *top) / h).ceil() as usize)
            .saturating_add(2)
            .min(n);
        *top += h * n as f32;
        let gap = |count| div().flex_none().h(px(h * count as f32));
        if start > 0 {
            side = side.child(gap(start));
        }
        for i in start..end {
            let row = div()
                .id(("favorite-row", i))
                .flex()
                .flex_none()
                .items_center()
                .h(px(h))
                .mx(px(9.))
                .pr_1()
                .gap_1()
                .rounded(px(5.))
                .hover(move |d| d.bg(rgb(p.hover)));
            side = side.child(match &tree.rows[i] {
                Row::Group {
                    path,
                    count,
                    closed,
                } => {
                    let name = if path.is_empty() {
                        "未分组"
                    } else {
                        path.rsplit('/').next().unwrap_or(path)
                    };
                    let depth = path.matches('/').count() as f32;
                    let target = (!path.is_empty()).then(|| path.clone());
                    let key = path.clone();
                    let opening = *closed;
                    row.pl(px(10. + 12. * depth))
                        .child(
                            div()
                                .id(("saved-folder", i))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .child(self.motion.chevron(!*closed, 13., p.secondary, |b|
                                    matches!(b, crate::motion::Branch::Group(current) if current == path)))
                                .child(icon("folder", 14., p.secondary))
                                .child(clipped(name.to_owned()))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.secondary))
                                        .child(count.to_string()),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.saved.toggle(&key);
                                    s.motion.disclose(crate::motion::Branch::Group(key.clone()), opening);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id(("saved-new", i))
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.active)))
                                .child(icon("plus", 13., p.secondary))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if s.prompt.is_some() || s.picker.is_some() {
                                        return;
                                    }
                                    w.focus(&s.focus);
                                    s.dismiss();
                                    s.begin_profile(false, target.clone());
                                    cx.notify();
                                })),
                        )
                }
                Row::Item(index) => {
                    let item = tree.items[*index].clone();
                    let depth = item
                        .group
                        .as_deref()
                        .map_or(0, |path| path.matches('/').count());
                    row.pl(px(28. + 12. * depth as f32))
                        .pr_2()
                        .gap_2()
                        .cursor_pointer()
                        .child(icon(
                            if item.sftp { "transfer" } else { "server" },
                            14.,
                            p.secondary,
                        ))
                        .child(clipped(item.name.clone()))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(p.secondary))
                                .child(if item.sftp { "SFTP" } else { "SSH" }),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.prompt.is_some() || s.picker.is_some() {
                                return;
                            }
                            w.focus(&s.focus);
                            s.dismiss();
                            s.connect_profile(&item, cx);
                            cx.notify();
                        }))
                }
            });
        }
        side.when(end < n, |d| d.child(gap(n - end)))
    }
}
