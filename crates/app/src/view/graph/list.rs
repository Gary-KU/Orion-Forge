use super::*;
use forge_remote_agent::git::Detail;

// Git returns epoch seconds. Keep dates unambiguous between workstations and SSH hosts.
fn utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    if !(-719_162..=2_932_896).contains(&days) {
        return "—".into();
    }
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let day = z.rem_euclid(146097);
    let yr = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let yday = day - (365 * yr + yr / 4 - yr / 100);
    let mp = (5 * yday + 2) / 153;
    let d = yday - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yr + era * 400 + i64::from(m <= 2);
    let t = seconds.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

fn badge(reference: &str) -> String {
    reference
        .replace("refs/heads/", "")
        .replace("refs/remotes/", "")
        .replace("refs/tags/", "")
        .replace("HEAD -> ", "HEAD · ")
}

fn commit_row(
    g: &Rc<Repo>,
    m: &Model,
    i: usize,
    width: f32,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Option<Stateful<Div>> {
    let (c, row) = m.rows.get(i)?;
    let head = m.status.as_ref().and_then(|s| s.head.as_ref()) == Some(&c.sha);
    let selected = m.selected.as_ref() == Some(&c.sha);
    let target = c.sha.clone();
    let repo = g.clone();
    let room = width - lanes::width(m.layout.columns());
    let mut d = div()
        .id(("git-row", i))
        .flex()
        .w_full()
        .h(px(36.))
        .items_center()
        .gap_1()
        .overflow_hidden()
        .rounded(px(R_SM))
        .cursor_pointer()
        .when(selected, |d| d.bg(rgb(p.active)))
        .when(!selected, |d| d.hover(move |d| d.bg(rgb(p.hover))))
        .child(lanes::graph_row(row, m.layout.columns(), head, selected, p))
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus);
            s.git_op(&repo, Op::Select(target.clone()), cx)
        }));
    if room > 280. {
        for r in c.refs.iter().take(if room > 760. { 2 } else { 1 }) {
            let fg = if r.starts_with("HEAD") {
                p.accent
            } else if r.starts_with("tag:") {
                p.warn
            } else {
                p.info
            };
            d = d.child(
                label(badge(r), fg)
                    .flex_none()
                    .text_size(px(11.))
                    .max_w(px((room * 0.22).min(148.)))
                    .bg(rgba((fg << 8) | 0x1a))
                    .px_2()
                    .py(px(2.))
                    .rounded_full(),
            );
        }
    }
    d = d
        .child(
            label(c.subject.clone(), if head { p.accent } else { p.primary })
                .flex_1()
                .px_1(),
        )
        .when(room > 490., |d| {
            d.child(
                label(c.author.clone(), p.secondary)
                    .text_size(px(12.))
                    .w(px(104.))
                    .flex_none(),
            )
        })
        .when(room > 620., |d| {
            d.child(
                label(
                    utc(c.time).chars().take(10).collect::<String>(),
                    p.secondary,
                )
                .w(px(82.))
                .flex_none()
                .text_size(px(12.)),
            )
        });
    Some(
        d.child(
            control(
                ("git-sha", i),
                c.sha[..8].to_owned(),
                p,
                g,
                Op::Copy(c.sha.clone()),
                cx,
            )
            .flex_none()
            .text_size(px(12.)),
        ),
    )
}

impl Workspace {
    pub(super) fn git_rows(
        &self,
        g: &Rc<Repo>,
        m: &Model,
        w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.theme.palette();
        let g = g.clone();
        let list = uniform_list(
            ("git-graph", Rc::as_ptr(&g) as usize),
            m.rows.len(),
            cx.processor(move |_, range: Range<usize>, win, cx| {
                let m = g.model.borrow();
                if range.end >= m.rows.len().saturating_sub(8) && m.next_on_scroll() {
                    let repo = Rc::downgrade(&g);
                    let skip = m.skip;
                    cx.defer_in(win, move |s, _, cx| {
                        if let Some(g) = repo.upgrade()
                            && s.active_git().is_some_and(|r| Rc::ptr_eq(&r, &g))
                            && g.model.borrow().skip == skip
                            && g.model.borrow().next_on_scroll()
                        {
                            s.git_op(&g, Op::AutoPage, cx)
                        }
                    });
                }
                range
                    .filter_map(|i| commit_row(&g, &m, i, w, p, cx))
                    .collect::<Vec<_>>()
            }),
        );
        self.git_list(list, &m.scroll, cx)
    }

    pub(super) fn git_detail(
        &self,
        g: &Rc<Repo>,
        detail: &Detail,
        w: f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let Commit {
            sha,
            author,
            time,
            parents,
            refs,
            ..
        } = &detail.commit;
        let repo = g.clone();
        let model = g.model.borrow();
        let info = div()
            .id(SharedString::from(format!("git-info-{sha}")))
            .track_scroll(&model.info_scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_2()
            .text_color(rgb(p.secondary))
            .child(
                div()
                    .text_color(rgb(p.primary))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{author}    ·    {}", utc(*time))),
            )
            .when(g.model.borrow().terminal.is_some(), |d| {
                d.child(
                    control(
                        "git-fill",
                        "填入 git show · 不执行",
                        p,
                        g,
                        Op::Fill(sha.clone()),
                        cx,
                    )
                    .bg(rgba(p.soft))
                    .mt_1(),
                )
            })
            .child(div().text_size(px(12.)).mt_1().child(sha.clone()))
            .when(!refs.is_empty(), |d| {
                d.child(
                    div().text_color(rgb(p.accent)).child(
                        refs.iter()
                            .map(|r| badge(r))
                            .collect::<Vec<_>>()
                            .join("    "),
                    ),
                )
            })
            .child(
                div()
                    .my_2()
                    .text_color(rgb(p.primary))
                    .child(detail.message.clone()),
            )
            .children(
                parents
                    .iter()
                    .map(|v| div().text_size(px(12.)).child(format!("父提交  {v}"))),
            );
        let files = div()
            .h_full()
            .flex()
            .flex_col()
            .w(px((w * 0.4).max(136.)))
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .py_1()
                    .px_2()
                    .child(format!("文件 {}", detail.files.len()))
                    .child(if model.file_cursor.is_some() {
                        "Enter 查看"
                    } else {
                        "Tab"
                    }),
            )
            .child(
                uniform_list(
                    SharedString::from(format!("git-files-{sha}")),
                    detail.files.len(),
                    cx.processor(move |_, range: Range<usize>, _, cx| {
                        let m = repo.model.borrow();
                        let Some(detail) = &m.detail else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|i| {
                                Some(
                                    change(
                                        detail.files.get(i)?,
                                        i,
                                        Some(&detail.commit.sha),
                                        &repo,
                                        p,
                                        cx,
                                    )
                                    .when(
                                        m.file_cursor == Some(i),
                                        |d| {
                                            d.bg(rgb(p.active))
                                                .border_1()
                                                .border_color(rgb(p.accent))
                                        },
                                    ),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(model.file_scroll.clone())
                .flex_1()
                .min_h_0(),
            );
        div()
            .flex_none()
            .flex()
            .gap_2()
            .px_2()
            .h(px(h))
            .bg(rgb(p.surface))
            .child(info)
            .child(files)
    }
}

#[cfg(test)]
mod tests {
    use super::utc;
    #[test]
    fn timestamps_on_each_side_of_epoch_are_stable() {
        assert_eq!(utc(-1), "1969-12-31 23:59:59 UTC");
        assert_eq!(utc(951782400), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc(i64::MAX), "—");
    }
}
