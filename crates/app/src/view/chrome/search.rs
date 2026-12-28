//! The line number is independent of the truncating filename and excerpt.
use super::*;
use crate::project::SearchHit;
use std::sync::Arc;

impl Workspace {
    pub(super) fn search_hit(
        &self,
        index: usize,
        hit: &Arc<SearchHit>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let details = hit.clone();
        let target = hit.clone();
        div()
            .id(("project-hit", index))
            .flex()
            .flex_col()
            .flex_none()
            .min_h(px(32.))
            .min_w_0()
            .mx(px(8.))
            .px(px(8.))
            .py(px(6.))
            .gap(px(2.))
            .rounded(px(R_SM))
            .line_height(px(17.))
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon("file", crate::icons::IconSize::Control, p.secondary))
                    .child(div().flex_1().min_w_0().truncate().child(hit.title.clone()))
                    .when_some(hit.excerpt.as_ref(), |d, excerpt| {
                        d.child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .font_family(fonts::mono())
                                .text_size(px(12.))
                                .text_color(rgb(p.secondary))
                                .child(excerpt.line.clone()),
                        )
                    }),
            )
            .when_some(hit.excerpt.as_ref(), |d, excerpt| {
                let text = StyledText::new(excerpt.compact.clone()).with_highlights(
                    excerpt
                        .highlight
                        .iter()
                        .map(|r| (r.clone(), rgb(p.accent).into())),
                );
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::mono())
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child(text),
                )
            })
            .hoverable_tooltip(move |_, cx| {
                cx.new(|_| Details {
                    hit: details.clone(),
                    palette: p,
                })
                .into()
            })
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    // A different search may have replaced this index since mouse-down.
                    if s.project
                        .hits
                        .get(index)
                        .is_some_and(|h| Arc::ptr_eq(h, &target))
                    {
                        w.focus(&s.focus);
                        s.act(Action::Hit(index), cx);
                    }
                })
            })
    }
}

struct Details {
    hit: Arc<SearchHit>,
    palette: Palette,
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let viewport = window.viewport_size();
        div()
            .id("search-details")
            .w(px((f32::from(viewport.width) - 24.).clamp(1., 440.)))
            .max_h(px((f32::from(viewport.height) - 24.).clamp(1., 320.)))
            .overflow_y_scroll()
            .p(px(12.))
            .rounded(px(R_MD))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .font_family(fonts::mono())
            .text_size(px(12.))
            .line_height(px(18.))
            .whitespace_normal()
            .text_color(rgb(p.primary))
            .child(div().child(self.hit.full_path.clone()))
            .when_some(self.hit.excerpt.as_ref(), |d, excerpt| {
                let preview = match excerpt
                    .highlight
                    .as_ref()
                    .and_then(|r| excerpt.compact.get(r.clone()))
                    .filter(|needle| !needle.is_empty())
                {
                    Some(needle) => StyledText::new(excerpt.preview.clone()).with_highlights(
                        excerpt
                            .preview
                            .match_indices(needle)
                            .take(64)
                            .map(|(at, _)| {
                                (
                                    at..at + needle.len(),
                                    HighlightStyle {
                                        color: Some(rgb(p.accent).into()),
                                        background_color: Some(rgba(p.soft).into()),
                                        font_weight: Some(FontWeight::SEMIBOLD),
                                        ..Default::default()
                                    },
                                )
                            }),
                    ),
                    None => StyledText::new(excerpt.preview.clone()),
                };
                d.child(
                    div()
                        .mt(px(6.))
                        .text_color(rgb(p.accent))
                        .child(excerpt.line.clone()),
                )
                .child(div().child(preview))
            })
    }
}
