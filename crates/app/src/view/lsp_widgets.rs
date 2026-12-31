//! Calm, Nordlys/Carbon-themed GPUI helper widgets for upgraded LSP views:
//! hover cards, diagnostic summary pills, and compact call hierarchy rows.
use super::*;
use crate::icons::{IconSize, icon};

const HOVER_MAX_WIDTH: f32 = 520.;
const HOVER_MAX_DOC_CHARS: usize = 600;
const CALL_ROW_HEIGHT: f32 = 24.;
const CALL_INDENT_STEP: f32 = 14.;
const CALL_MAX_DEPTH: usize = 12;

/// Truncate hover documentation text to at most `max_chars` Unicode scalar values
/// without splitting multi-byte UTF-8 sequences.
pub(crate) fn truncate_hover_doc(doc: &str, max_chars: usize) -> String {
    if max_chars == 0 || doc.is_empty() {
        return String::new();
    }
    let mut chars = doc.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

/// Format a compact `file:line` location label for call hierarchy rows.
pub(crate) fn format_location(file_label: &str, line: usize) -> String {
    if file_label.is_empty() {
        String::new()
    } else if line > 0 {
        format!("{file_label}:{line}")
    } else {
        file_label.to_owned()
    }
}

/// Plain-text summary for LSP diagnostic counts, used by tooltips and status cues.
pub(crate) fn format_diag_counts(errors: usize, warnings: usize) -> String {
    match (errors, warnings) {
        (0, 0) => String::new(),
        (e, 0) => format!("{e} 错误"),
        (0, w) => format!("{w} 警告"),
        (e, w) => format!("{e} 错误 · {w} 警告"),
    }
}

/// Recessed floating hover card displaying an optional monospace signature,
/// subtle accent macro expansion badge, concise doc lines, and a quiet footer hint.
pub(crate) fn hover_card(
    p: Palette,
    signature: Option<&str>,
    macro_value: Option<&str>,
    doc: &str,
    pinned: bool,
) -> Div {
    let sig = signature.map(str::trim).filter(|s| !s.is_empty());
    let expanded = macro_value.map(str::trim).filter(|s| !s.is_empty());
    let doc_trimmed = truncate_hover_doc(doc.trim(), HOVER_MAX_DOC_CHARS);
    let has_body = expanded.is_some() || !doc_trimmed.is_empty();
    let has_content = sig.is_some() || has_body;

    let mut card = div()
        .occlude()
        .flex()
        .flex_col()
        .gap(px(6.))
        .max_w(px(HOVER_MAX_WIDTH))
        .p(px(10.))
        .rounded(px(R_MD))
        .bg(rgb(p.elevated))
        .border_1()
        .border_color(rgba(p.edge))
        .shadow_md()
        .text_color(rgb(p.primary));

    if let Some(sig_text) = sig {
        let mut header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .min_w_0();
        if has_body {
            header = header.pb(px(6.)).border_b_1().border_color(rgba(p.hairline));
        }
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(fonts::mono())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(rgb(p.primary))
                .child(sig_text.to_owned()),
        );
        card = card.child(header);
    }

    if let Some(value) = expanded {
        let badge = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .max_w_full()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(R_SM))
            .bg(rgba(p.soft))
            .border_1()
            .border_color(rgba((p.accent << 8) | 0x38))
            .text_size(px(11.))
            .line_height(px(15.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.accent))
                    .child("宏展开"),
            )
            .child(
                div()
                    .min_w_0()
                    .font_family(fonts::mono())
                    .text_color(rgb(p.primary))
                    .child(value.to_owned()),
            );
        card = card.child(div().flex().items_start().child(badge));
    }

    if !doc_trimmed.is_empty() {
        let mut prose = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_w_0()
            .font_family(fonts::ui())
            .text_size(px(11.5))
            .line_height(px(16.5))
            .text_color(rgb(p.secondary));
        for line in doc_trimmed.lines() {
            if line.trim().is_empty() {
                prose = prose.child(div().h(px(4.)));
            } else {
                prose = prose.child(div().min_w_0().child(line.to_owned()));
            }
        }
        card = card.child(prose);
    }

    let footer_hint = if pinned {
        "已固定 · Esc 关闭"
    } else {
        "Esc 关闭"
    };
    let mut footer = div()
        .flex()
        .items_center()
        .justify_end()
        .font_family(fonts::ui())
        .text_size(px(forge_ui::TEXT_CAPTION))
        .line_height(px(14.))
        .text_color(rgb(p.secondary));
    if has_content {
        footer = footer.pt(px(4.)).border_t_1().border_color(rgba(p.hairline));
    }
    card = card.child(footer.child(footer_hint));

    card
}

/// Compact diagnostic summary pill showing crisp error/warning dots and counts.
/// Returns `None` when there are neither errors nor warnings.
pub(crate) fn diagnostic_pill(p: Palette, errors: usize, warnings: usize) -> Option<Div> {
    if errors == 0 && warnings == 0 {
        return None;
    }

    let segment = |color: u32, count: usize, label: &'static str| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().flex_none().size(px(6.)).rounded_full().bg(rgb(color)))
            .child(
                div()
                    .text_color(rgb(color))
                    .child(format!("{count} {label}")),
            )
    };

    let mut pill = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .bg(rgb(p.hover))
        .border_1()
        .border_color(rgba(p.hairline))
        .font_family(fonts::mono())
        .text_size(px(11.))
        .line_height(px(14.));

    if errors > 0 {
        pill = pill.child(segment(p.error, errors, "错误"));
    }
    if errors > 0 && warnings > 0 {
        pill = pill.child(div().flex_none().text_color(rgb(p.muted)).child("·"));
    }
    if warnings > 0 {
        pill = pill.child(segment(p.warn, warnings, "警告"));
    }

    Some(pill)
}

/// Compact 24px row for incoming/outgoing call hierarchy trees.
#[allow(clippy::too_many_arguments)]
pub(crate) fn call_hierarchy_row(
    p: Palette,
    depth: usize,
    name: &str,
    file_label: &str,
    line: usize,
    expanded: bool,
    loading: bool,
    is_cycle: bool,
    has_children: bool,
    selected: bool,
) -> Div {
    let indent = 8. + depth.min(CALL_MAX_DEPTH) as f32 * CALL_INDENT_STEP;
    let location = format_location(file_label, line);

    let mut disclosure = div()
        .flex_none()
        .w(px(14.))
        .h(px(14.))
        .flex()
        .items_center()
        .justify_center();
    if loading {
        disclosure = disclosure.child(icon("clock", IconSize::Marker, p.muted));
    } else if has_children && !is_cycle {
        disclosure = disclosure.child(icon(
            if expanded { "down" } else { "right" },
            IconSize::Marker,
            p.secondary,
        ));
    }

    let mut row = div()
        .w_full()
        .min_w_0()
        .h(px(CALL_ROW_HEIGHT))
        .pl(px(indent))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(R_SM))
        .overflow_hidden()
        .text_size(px(12.))
        .line_height(px(16.));

    if selected {
        row = row.bg(rgba(p.soft)).text_color(rgb(p.primary));
    } else {
        row = row
            .text_color(rgb(p.primary))
            .hover(move |d| d.bg(rgb(p.hover)));
    }

    row = row.child(disclosure).child(
        div()
            .flex_none()
            .max_w(px(240.))
            .font_family(fonts::mono())
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(rgb(if selected { p.accent } else { p.primary }))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(name.to_owned()),
    );

    if is_cycle {
        row = row.child(
            div()
                .flex_none()
                .px(px(5.))
                .py(px(1.))
                .rounded(px(R_XS))
                .bg(rgba((p.warn << 8) | 0x22))
                .border_1()
                .border_color(rgba((p.warn << 8) | 0x44))
                .text_size(px(forge_ui::TEXT_CAPTION))
                .line_height(px(14.))
                .text_color(rgb(p.warn))
                .child("循环"),
        );
    }

    if !location.is_empty() {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .font_family(fonts::mono())
                .text_size(px(11.))
                .text_color(rgb(p.muted))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(location),
        );
    }

    row
}

#[cfg(test)]
mod tests {
    use super::{format_diag_counts, format_location, truncate_hover_doc};

    #[test]
    fn formats_diagnostic_counts() {
        assert_eq!(format_diag_counts(2, 1), "2 错误 · 1 警告");
        assert_eq!(format_diag_counts(3, 0), "3 错误");
        assert_eq!(format_diag_counts(0, 1), "1 警告");
        assert_eq!(format_diag_counts(0, 0), "");
    }

    #[test]
    fn hover_card_doc_truncation_keeps_utf8_boundaries() {
        assert_eq!(truncate_hover_doc("你好世界abc", 3), "你好世…");
        assert_eq!(truncate_hover_doc("🚀✨🔥", 2), "🚀✨…");
        assert_eq!(truncate_hover_doc("你好", 2), "你好");
        assert_eq!(truncate_hover_doc("hello", 0), "");
        assert_eq!(truncate_hover_doc("", 10), "");
    }

    #[test]
    fn formats_call_hierarchy_location() {
        assert_eq!(format_location("src/main.rs", 42), "src/main.rs:42");
        assert_eq!(format_location("src/main.rs", 0), "src/main.rs");
        assert_eq!(format_location("", 42), "");
    }
}
