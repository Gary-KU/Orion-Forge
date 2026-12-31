use super::preferences::{note, row};
use super::*;
use crate::language::index::{Catalog, Op, State};
use forge_remote::{bootstrap, browser::ProjectRoot, toolchain::Tool};

mod banner;
mod compdb;
mod ctags;
mod env;
mod hints;
mod tools;

struct PanelCtx<'a> {
    p: Palette,
    desk: &'a crate::bridge::Desk,
    root: Option<&'a ProjectRoot>,
    state: &'a State,
    catalog: Option<&'a Catalog>,
    check: Option<&'a bootstrap::Check>,
    granted: bool,
    idle: bool,
}

impl PanelCtx<'_> {
    fn found(&self, tool: Tool) -> bool {
        self.catalog
            .is_some_and(|c| c.report.get(tool).found.is_ok())
    }
}

fn tool_card_id(tool: Tool) -> usize {
    6200 + tool as usize * 100
}

/// Strip trailing copyright/vendor tails (e.g. `, Copyright (C) ...`) from a
/// tool version banner so the binary path stays legible in the compact detail row.
fn short_version(version: &str) -> &str {
    version
        .split(',')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(version)
}

fn is_tool_ready(tool: Tool, tool_ok: bool, java_ok: bool) -> bool {
    tool_ok && (tool != Tool::Jdtls || java_ok)
}

fn is_indexing_active(state: &State) -> bool {
    state.building() || state.busy.is_some_and(|b| b.contains("索引"))
}

fn is_tools_error(status: &str) -> bool {
    if status.starts_with('✓') {
        return false;
    }
    const NEEDLES: &[&str] = &[
        "失败",
        "错误",
        "无法",
        "未能",
        "未找到",
        "未收到",
        "未就绪",
        "未写入",
        "未完成",
        "缺少",
        "缺失",
        "拒绝",
        "禁止",
        "已阻止",
        "已失效",
        "已断开",
        "不支持",
        "不可用",
        "无效",
        "不匹配",
        "不完整",
        "超时",
        "仍为空",
    ];
    if NEEDLES.iter().any(|needle| status.contains(needle)) {
        return true;
    }
    let lower = status.to_ascii_lowercase();
    [
        "error",
        "failed",
        "permission denied",
        "not found",
        "timed out",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn indexing_badge(p: Palette) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(R_XS))
        .bg(rgba(p.soft))
        .border_1()
        .border_color(rgba((p.accent << 8) | 0x55))
        .text_size(px(forge_ui::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.accent))
        .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
        .child("索引中…")
}

fn section_title(p: Palette, title: &'static str, hint: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .pt_2()
        .pb_1()
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.primary))
                .child(title),
        )
        .when(!hint.is_empty(), |d| d.child(note(p, hint)))
}

impl Workspace {
    pub(crate) fn index_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let desk = self.tool_desk_index().and_then(|i| self.tabs[i].desk());
        let remote = desk.is_some();
        let indexing = desk.is_some_and(|d| is_indexing_active(&d.index));
        let label = self
            .index_label()
            .or_else(|| remote.then(|| "远端开发工具".into()))?;
        let p = self.theme.palette();
        Some(
            div()
                .id("project-index")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .px(px(9.))
                .py(px(2.))
                .cursor_pointer()
                .bg(if indexing {
                    rgba(p.soft)
                } else {
                    rgb(p.hover)
                })
                .text_color(rgb(if indexing { p.accent } else { p.primary }))
                .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                .when(indexing, |d| {
                    d.child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                })
                .child(middle_ellipsis(&label, 25))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.prompt.is_none() && s.picker.is_none() && s.jobs.operation.is_none() {
                        w.focus(&s.focus);
                        if remote {
                            s.open_dev_tools(cx);
                        } else {
                            s.open_appearance(cx);
                            if s.appearance_open() {
                                s.style_choice(Choice::Page(5), cx);
                                s.appearance.search = "代码索引".into();
                            }
                        }
                    }
                    cx.stop_propagation();
                })),
        )
    }

    pub(crate) fn dev_tools_panel(&self, room: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let indexing = self
            .tool_desk_index()
            .and_then(|i| self.tabs[i].desk())
            .is_some_and(|d| is_indexing_active(&d.index));
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .flex_none()
            .child(crate::icons::icon(
                "sliders",
                crate::icons::IconSize::Control,
                p.accent,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child("远端开发工具"),
                    )
                    .when(indexing, |d| d.child(indexing_badge(p))),
            )
            .child(
                div()
                    .id("tools-dismiss")
                    .flex_none()
                    .cursor_pointer()
                    .p_2()
                    .text_color(rgb(p.secondary))
                    .hover(move |d| d.text_color(rgb(p.accent)))
                    .child("关闭   Esc")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.dev_tools_open() {
                            s.prompt_key("escape", cx);
                        }
                    })),
            );
        self.appearance.controls.begin(true);
        let content = self.index_preferences(34., cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .shadow_md()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.elevated))
            .text_size(px(12.5))
            .text_color(rgb(p.primary))
            .w(px((room - 24.).clamp(240., 640.)))
            .max_h(px((height - 26.).max(100.)))
            .child(title)
            .child(
                div()
                    .id("tools-body")
                    .track_scroll(&self.appearance.controls.scroll)
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .when(!self.status.is_empty(), |d| {
                let note_color = if is_tools_error(&self.status) {
                    p.error
                } else {
                    p.secondary
                };
                d.child(
                    div()
                        .id("tools-note")
                        .max_h(px(44.))
                        .overflow_y_scroll()
                        .px_2()
                        .text_size(px(11.5))
                        .text_color(rgb(note_color))
                        .child(self.status.clone()),
                )
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .occlude()
            .bg(rgba(p.modal_scrim()))
            .child(body)
    }

    pub(super) fn index_preferences(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(desk) = self.tool_desk_index().and_then(|i| self.tabs[i].desk()) else {
            if let Some(local) = self.local_index_label() {
                return group(p)
                    .child(
                        row(h)
                            .child(div().w(px(104.)).flex_none().child("本地代码索引"))
                            .child(note(p, local))
                            .child(self.chip(
                                6105,
                                "跳转定义 · F12",
                                false,
                                Choice::Index(Op::LocalDefinition),
                                cx,
                            )),
                    )
                    .child(row(h).child(note(p, "首次启用需确认项目和程序路径")));
            }
            return group(p).child(
                row(h)
                    .child(div().w(px(104.)).flex_none().child("远端开发工具"))
                    .child(note(p, "连接 SSH 后按 Ctrl+Shift+I")),
            );
        };
        let root = desk.bound_project();
        let state = &desk.index;
        let idle = state.busy.is_none()
            && !self.jobs.tool_change
            && !self.is_publishing()
            && self.jobs.operation.is_none();
        let catalog = if root.is_some() {
            state.for_root(root).and_then(|s| s.catalog.as_ref())
        } else {
            state.catalog.as_ref()
        };
        let check = state.agent.as_ref();
        let granted = root.is_some_and(|r| {
            state
                .for_root(Some(r))
                .is_some_and(|s| s.authorized(&desk.owner()))
        });
        let ctx = PanelCtx {
            p,
            desk,
            root,
            state,
            catalog,
            check,
            granted,
            idle,
        };

        let banner = self.index_banner(&ctx, cx);
        let s3 = self.index_tools_card(&ctx, cx);
        let s_env = self.index_env_card(&ctx, cx);
        // Compact 1-line shortcut cheat sheet.
        let footer = div()
            .px_2()
            .pt_1()
            .text_size(px(11.))
            .text_color(rgb(p.muted))
            .child("F12 定义 · Shift+F12 引用 · Alt+F12 预览 · F2 重命名 · Ctrl+Shift+O 大纲 · Ctrl+T 搜符号");
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(banner)
            .child(s3)
            .child(s_env)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_tool_ready, is_tools_error, short_version};
    use forge_remote::toolchain::Tool;

    #[test]
    fn short_version_strips_trailing_copyright_tail() {
        assert_eq!(
            short_version("Universal Ctags 5.9.0, Copyright (C) 2015-2022 Universal Ctags Team"),
            "Universal Ctags 5.9.0"
        );
        assert_eq!(
            short_version("clangd version 18.1.3"),
            "clangd version 18.1.3"
        );
        assert_eq!(short_version(", trailing"), ", trailing");
    }

    #[test]
    fn jdtls_readiness_requires_both_jdtls_and_java() {
        assert!(is_tool_ready(Tool::Clangd, true, false));
        assert!(is_tool_ready(Tool::Ctags, true, false));
        assert!(!is_tool_ready(Tool::Jdtls, true, false));
        assert!(!is_tool_ready(Tool::Jdtls, false, true));
        assert!(is_tool_ready(Tool::Jdtls, true, true));
    }

    #[test]
    fn tools_error_classifier_marks_failures_not_copy_or_ready_notes() {
        assert!(is_tools_error("探测失败：Permission denied"));
        assert!(is_tools_error("未找到目标内核目录，请重新确认项目路径"));
        assert!(is_tools_error("gen_compile_commands.py 执行失败"));
        assert!(is_tools_error("SSH connection timed out"));
        assert!(!is_tools_error(
            "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）"
        ));
        assert!(!is_tools_error("✓ 已复制内核命令 · 到终端粘贴执行"));
        assert!(!is_tools_error("已生成 compile_commands.json（2.4 MB）"));
        assert!(!is_tools_error("索引已取消"));
    }
}
