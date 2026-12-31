use super::*;
use forge_remote_agent::git::Detail;

fn civil_from_epoch(seconds: i64) -> Option<(i64, i64, i64, i64, i64, i64)> {
    let days = seconds.div_euclid(86_400);
    if !(-719_162..=2_932_896).contains(&days) {
        return None;
    }
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let yr = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let yday = day - (365 * yr + yr / 4 - yr / 100);
    let mp = (5 * yday + 2) / 153;
    let d = yday - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yr + era * 400 + i64::from(m <= 2);
    let t = seconds.rem_euclid(86_400);
    Some((y, m, d, t / 3600, t / 60 % 60, t % 60))
}

fn format_offset(seconds: i64, offset_secs: i64, suffix: &str) -> String {
    let Some(shifted) = seconds.checked_add(offset_secs) else {
        return "—".into();
    };
    let Some((y, m, d, hh, mm, ss)) = civil_from_epoch(shifted) else {
        return "—".into();
    };
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}{suffix}")
}

#[cfg_attr(windows, allow(dead_code))]
fn utc(seconds: i64) -> String {
    format_offset(seconds, 0, " UTC")
}

#[cfg(windows)]
fn local_offset_secs() -> i64 {
    use std::{
        sync::{Mutex, PoisonError},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        System::SystemInformation::{GetLocalTime, GetSystemTime},
    };
    const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
    static CACHE: Mutex<Option<(Instant, i64)>> = Mutex::new(None);

    let now = Instant::now();
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((updated_at, offset)) = *cache
        && now.saturating_duration_since(updated_at) < REFRESH_INTERVAL
    {
        return offset;
    }

    fn epoch_secs(st: SYSTEMTIME) -> i64 {
        let mut y = i64::from(st.wYear);
        let m = i64::from(st.wMonth);
        let d = i64::from(st.wDay);
        if m <= 2 {
            y -= 1;
        }
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        days * 86_400
            + i64::from(st.wHour) * 3600
            + i64::from(st.wMinute) * 60
            + i64::from(st.wSecond)
    }
    let mut utc_st = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
    let mut local_st = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
    // SAFETY: GetSystemTime and GetLocalTime initialize the entire SYSTEMTIME struct.
    let (utc_t, local_t) = unsafe {
        GetSystemTime(utc_st.as_mut_ptr());
        GetLocalTime(local_st.as_mut_ptr());
        (utc_st.assume_init(), local_st.assume_init())
    };
    let raw = epoch_secs(local_t) - epoch_secs(utc_t);
    let rounded = if raw >= 0 {
        (raw + 30) / 60 * 60
    } else {
        (raw - 30) / 60 * 60
    };
    let offset = rounded.clamp(-14 * 3600, 14 * 3600);
    *cache = Some((now, offset));
    offset
}

// Git returns epoch seconds; render in the system's local timezone when available.
fn local_time(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    if !(-719_162..=2_932_896).contains(&days) {
        return "—".into();
    }
    #[cfg(unix)]
    {
        if let Ok(t) = libc::time_t::try_from(seconds) {
            let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
            // SAFETY: both pointers live through this call; read `tm` only on non-null return.
            if !unsafe { libc::localtime_r(&t, local.as_mut_ptr()) }.is_null() {
                let tm = unsafe { local.assume_init() };
                return format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    i64::from(tm.tm_year) + 1900,
                    tm.tm_mon + 1,
                    tm.tm_mday,
                    tm.tm_hour,
                    tm.tm_min,
                    tm.tm_sec,
                );
            }
        }
        utc(seconds)
    }
    #[cfg(windows)]
    {
        format_offset(seconds, local_offset_secs(), "")
    }
    #[cfg(not(any(windows, unix)))]
    {
        utc(seconds)
    }
}

fn badge(reference: &str) -> String {
    reference
        .trim_start_matches("tag: ")
        .replace("refs/heads/", "")
        .replace("refs/remotes/", "")
        .replace("refs/tags/", "")
        .replace("HEAD -> ", "HEAD · ")
}

fn ref_color(reference: &str, p: Palette) -> u32 {
    if reference.starts_with("HEAD") {
        p.accent
    } else if reference.starts_with("tag:") {
        p.warn
    } else {
        p.info
    }
}

/// Composite `fg` at `alpha`/255 over an opaque `base` so pills stay legible
/// on any row background (hover, selection, graph rails).
fn over(base: u32, fg: u32, alpha: u32) -> u32 {
    let ch = |shift: u32| {
        let b = (base >> shift) & 0xff;
        let f = (fg >> shift) & 0xff;
        ((f * alpha + b * (255 - alpha) + 127) / 255) << shift
    };
    ch(16) | ch(8) | ch(0)
}

fn ref_pill(text: String, fg: u32, max_width: f32, pad_x: f32, base: u32, p: Palette) -> Div {
    let edge = if p.is_light() { 0x44 } else { 0x52 };
    label(text, fg)
        .flex_none()
        .text_size(px(forge_ui::TEXT_CAPTION))
        .line_height(px(14.))
        .max_w(px(max_width))
        .bg(rgb(over(base, fg, 0x18)))
        .border_1()
        .border_color(rgba((fg << 8) | edge))
        .px(px(pad_x))
        .py(px(1.))
        .rounded(px(R_XS))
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
    let row_group = SharedString::from(format!("git-row-{i}"));
    let mut d = div()
        .id(("git-row", i))
        .group(row_group.clone())
        .flex()
        .w_full()
        .h(px(28.))
        .pr(px(20.))
        .items_center()
        .gap_1()
        .overflow_hidden()
        .rounded(px(R_SM))
        .cursor_pointer()
        .when(selected, |d| d.bg(rgb(p.active)))
        .when(!selected, |d| d.hover(move |d| d.bg(rgb(p.hover))))
        .child(lanes::graph_row_in(
            row,
            m.layout.columns(),
            head,
            selected,
            None,
            (!selected).then_some(row_group),
            p,
        ))
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus);
            s.git_op(&repo, Op::Select(target.clone()), cx)
        }));
    if room > 280. {
        let shown = if room > 760. { 2 } else { 1 };
        let base = if selected { p.canvas } else { p.surface };
        for r in c.refs.iter().take(shown) {
            d = d.child(ref_pill(
                badge(r),
                ref_color(r, p),
                (room * 0.16).min(112.),
                5.,
                base,
                p,
            ));
        }
        let hidden = c.refs.len().saturating_sub(shown);
        if hidden > 0 {
            d = d.child(ref_pill(
                format!("+{hidden}"),
                p.secondary,
                40.,
                4.,
                base,
                p,
            ));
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
                    .text_size(px(forge_ui::TEXT_META))
                    .w(px(104.))
                    .flex_none(),
            )
        })
        .when(room > 620., |d| {
            d.child(
                label(
                    local_time(c.time).chars().take(10).collect::<String>(),
                    p.secondary,
                )
                .w(px(82.))
                .flex_none()
                .font_family(fonts::mono())
                .text_size(px(forge_ui::TEXT_META)),
            )
        });
    let sha_repo = g.clone();
    let sha_full = c.sha.clone();
    Some(
        d.child(
            div()
                .id(("git-sha", i))
                .flex()
                .items_center()
                .w(px(74.))
                .flex_none()
                .justify_end()
                .px(px(4.))
                .h(px(22.))
                .rounded(px(R_SM))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .font_family(fonts::mono())
                .text_size(px(forge_ui::TEXT_CAPTION))
                .child(label(
                    c.sha.get(..8).unwrap_or(&c.sha).to_owned(),
                    p.secondary,
                ))
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&s.focus);
                    s.git_op(&sha_repo, Op::Copy(sha_full.clone()), cx)
                })),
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
        let show_fill = self.has_live_git_terminal(g);
        let model = g.model.borrow();
        let info = div()
            .id(SharedString::from(format!("git-info-{sha}")))
            .track_scroll(&model.info_scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .py_2()
            .text_color(rgb(p.secondary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(p.primary))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{author}  ·  {}", local_time(*time))),
                    )
                    .when(show_fill, |d| {
                        d.child(
                            control("git-fill", "填入 git show", p, g, Op::Fill(sha.clone()), cx)
                                .flex_none()
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(px(forge_ui::TEXT_META))
                                .rounded(px(R_SM))
                                .bg(rgb(p.canvas))
                                .border_1()
                                .border_color(rgba(p.edge))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| explorer::Tip {
                                        text: "仅填入终端命令，不自动执行".into(),
                                        palette: p,
                                    })
                                    .into()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_META))
                    .text_color(rgb(p.secondary))
                    .child(sha.clone()),
            )
            .when(!refs.is_empty(), |d| {
                let overflow = refs.len().saturating_sub(3);
                let all_refs = refs.iter().map(|r| badge(r)).collect::<Vec<_>>().join("\n");
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .mt_1()
                        .children(
                            refs.iter()
                                .take(3)
                                .map(|r| ref_pill(badge(r), ref_color(r, p), 200., 6., p.surface, p)),
                        )
                        .when(overflow > 0, |row| {
                            row.child(
                                div()
                                    .id(SharedString::from(format!("git-refs-more-{sha}")))
                                    .flex_none()
                                    .text_size(px(forge_ui::TEXT_CAPTION))
                                    .line_height(px(14.))
                                    .text_color(rgb(p.secondary))
                                    .bg(rgba((p.secondary << 8) | 0x18))
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(R_XS))
                                    .cursor_default()
                                    .child(format!("+{overflow}"))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: all_refs.clone(),
                                            palette: p,
                                        })
                                        .into()
                                    }),
                            )
                        }),
                )
            })
            .child(
                div()
                    .py_1()
                    .text_color(rgb(p.primary))
                    .child(detail.message.clone()),
            )
            .children(parents.iter().map(|v| {
                div()
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_META))
                    .text_color(rgb(p.secondary))
                    .child(format!("父提交  {v}"))
            }));
        let files_w = (w * 0.44).clamp(240., 560.).min((w - 180.).max(160.));
        let row_w = (files_w - 18.).max(180.);
        let dir_chars = (((row_w - 92.).max(80.)) / 6.5) as usize;
        let dir_chars = dir_chars.clamp(16, 58);
        let files =
            div()
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .w(px(files_w))
                .min_w_0()
                .border_l_1()
                .border_color(rgba(p.edge))
                .child(
                    div()
                        .w_full()
                        .h(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl_2()
                        .pr(px(14.))
                        .border_b_1()
                        .border_color(rgba(p.edge))
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(p.secondary))
                        .child(
                            label(format!("文件 {}", detail.files.len()), p.secondary)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(forge_ui::TEXT_CAPTION))
                                .text_color(rgb(p.secondary))
                                .child(if model.file_cursor.is_some() {
                                    "Enter 查看"
                                } else {
                                    "Tab"
                                }),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .pl_1()
                        .pr(px(10.))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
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
                                                    (dir_chars, row_w),
                                                    p,
                                                    cx,
                                                )
                                                .when(m.file_cursor == Some(i), |d| {
                                                    d.bg(rgb(p.active)).child(forge_ui::focus_ring(
                                                        div().absolute().inset_0(),
                                                        R_SM,
                                                        p.accent,
                                                    ))
                                                }),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(model.file_scroll.clone())
                            .w_full()
                            .min_w_0()
                            .flex_1()
                            .min_h_0(),
                        ),
                );
        div()
            .flex_none()
            .flex()
            .w_full()
            .gap_2()
            .px_2()
            .h(px(h))
            .border_t_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.surface))
            .child(info)
            .child(files)
    }
}

#[cfg(test)]
mod tests {
    use super::{format_offset, utc};
    #[test]
    fn timestamps_on_each_side_of_epoch_are_stable() {
        assert_eq!(utc(-1), "1969-12-31 23:59:59 UTC");
        assert_eq!(utc(951782400), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc(i64::MAX), "—");
        assert_eq!(format_offset(0, 8 * 3600, ""), "1970-01-01 08:00:00");
        assert_eq!(format_offset(0, -5 * 3600, ""), "1969-12-31 19:00:00");
        assert_eq!(format_offset(i64::MAX, 8 * 3600, ""), "—");
    }
}
