use super::*;

impl Workspace {
    pub(super) fn compdb_helper_row(&self, ctx: &PanelCtx<'_>, cx: &Context<Self>) -> Div {
        let p = ctx.p;
        let root = ctx.root;
        let state = ctx.state;
        let idle = ctx.idle;

        let active_remote = self.tabs.get(self.active).and_then(Tab::remote_file);
        let active_is_cpp = active_remote.is_some_and(|f| {
            forge_remote_agent::index::preferred(&f.path)
                == forge_remote_agent::index::Provider::Clangd
        });
        let root_is_kernel = root.is_some_and(|r| {
            crate::language::index::compdb::detect_kernel_dir(r.physical(), None).is_some()
        });
        let active_is_kernel = root.is_some_and(|r| {
            active_remote.is_some_and(|f| {
                crate::language::index::physical_file(r, &f.path)
                    .as_deref()
                    .and_then(|phys| {
                        crate::language::index::compdb::detect_kernel_dir(r.physical(), Some(phys))
                    })
                    .is_some()
            })
        });
        let aosp_copied = self.status.starts_with("✓ 已复制 AOSP")
            || self.status.starts_with("已复制 AOSP");
        let kernel_copied = self.status.starts_with("✓ 已复制内核")
            || self.status.starts_with("已复制内核");
        let compdb_msg = if self.appearance_open() && !self.appearance.error.is_empty() {
            self.appearance.error.as_str()
        } else {
            self.status.as_str()
        };
        let compdb_done = self.status.starts_with("已生成 compile_commands.json")
            || self.status.starts_with("检测到已有 compile_commands.json");
        let is_no_script =
            compdb_msg.contains("gen_compile_commands.py") && compdb_msg.contains("没有");
        let compdb_fail_kind = if compdb_msg.contains("未找到 KERNEL_OBJ") || is_no_script {
            Some(0u8) // No KERNEL_OBJ / no kernel script -> steer to Ctags
        } else if compdb_msg.contains("执行失败")
            || compdb_msg.contains("仍为空")
            || compdb_msg.contains("未收到 compile_commands.json")
            || compdb_msg.contains("未找到目标内核目录")
            || compdb_msg.contains("未能执行自动生成")
            || compdb_msg.contains("不是内置原生 SSH")
        {
            Some(1u8) // Script/SSH issue -> steer to manual kernel cmd
        } else {
            None
        };
        let compdb_busy = self.jobs.operation.is_some()
            || state.busy.is_some()
            || self.jobs.tool_change
            || self.is_publishing();

        let primary_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(R_SM))
                .bg(rgba(p.soft))
                .border_1()
                .border_color(rgba((p.accent << 8) | 0x55))
                .text_color(rgb(p.accent))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .active(|d| d.opacity(0.78))
                .child(label)
        };
        let secondary_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(R_SM))
                .bg(rgb(p.hover))
                .border_1()
                .border_color(rgba(p.edge))
                .text_color(rgb(p.primary))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                .active(|d| d.opacity(0.78))
                .child(label)
        };
        let recheck_btn = || {
            primary_btn("recheck-after-compdb", "执行完点重新检查").setting_click(
                self,
                cx,
                move |s, cx| {
                    s.appearance.error.clear();
                    s.ask_index(Op::Probe, cx);
                    cx.notify();
                },
            )
        };

        let mut actions_line = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .pt_1();

        if compdb_busy {
            let busy_text = if self.jobs.operation.is_some() {
                "正在生成编译库，完成后会自动刷新…"
            } else {
                "正在执行远端操作，完成后会自动刷新…"
            };
            actions_line = actions_line.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .text_size(px(11.5))
                    .text_color(rgb(p.accent))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                    .child(busy_text),
            );
        } else if compdb_done {
            actions_line = actions_line
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.ok))
                        .child("✓ 编译库已就绪，按 F12 即可语义跳转"),
                )
                .when(idle, |d| d.child(recheck_btn()));
        } else if let Some(kind) = compdb_fail_kind {
            // Hide the failed generate button and steer straight to the next step.
            let retry_link = div()
                .id("retry-kernel-compdb")
                .h(px(26.))
                .px(px(6.))
                .flex()
                .flex_none()
                .items_center()
                .text_size(px(11.5))
                .text_color(rgb(p.secondary))
                .cursor_pointer()
                .hover(move |d| d.text_color(rgb(p.primary)))
                .child("重试")
                .setting_click(self, cx, move |s, cx| {
                    s.appearance.error.clear();
                    s.generate_compdb_one_click(false, cx);
                    cx.notify();
                });
            if kind == 0 {
                actions_line = actions_line
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(p.warn))
                            .child(if is_no_script {
                                "非内核目录，无编译库生成脚本"
                            } else {
                                "未找到内核编译产物"
                            }),
                    )
                    .when(ctx.found(Tool::Ctags), |d| {
                        d.child(
                            primary_btn("fallback-ctags-build", "改用 Ctags 索引模块…")
                                .setting_click(self, cx, move |s, cx| {
                                    s.appearance.error.clear();
                                    s.ask_index(Op::Build, cx);
                                    cx.notify();
                                }),
                        )
                    })
                    .when(!is_no_script, |d| d.child(retry_link));
            } else {
                actions_line = actions_line
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(p.warn))
                            .child("自动生成未完成"),
                    )
                    .child(
                        primary_btn("fallback-copy-kernel", "复制内核命令排查").setting_click(
                            self,
                            cx,
                            move |s, cx| {
                                let cmd = crate::language::index::KERNEL_COMPDB_CMD;
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                                s.appearance.error.clear();
                                s.status = "✓ 已复制内核命令 · 到终端粘贴执行排查（完成后直接按 F12）"
                                    .into();
                                cx.notify();
                            },
                        ),
                    )
                    .child(retry_link);
            }
        } else if aosp_copied || kernel_copied {
            // Keep a recopy action visible while guiding the user to the next step.
            let next_step = if aosp_copied {
                "✓ 已复制 · 到 alps/ 终端粘贴执行，跑完再点："
            } else {
                "✓ 已复制 · 到内核目录终端粘贴执行，跑完再点："
            };
            let recopy_is_aosp = aosp_copied;
            actions_line = actions_line
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.ok))
                        .child(next_step),
                )
                .child(
                    secondary_btn("recopy-compdb", "再次复制").setting_click(
                        self,
                        cx,
                        move |s, cx| {
                            let (cmd, status) = if recopy_is_aosp {
                                (
                                    crate::language::index::AOSP_COMPDB_CMD,
                                    "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）",
                                )
                            } else {
                                (
                                    crate::language::index::KERNEL_COMPDB_CMD,
                                    "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）",
                                )
                            };
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                            s.appearance.error.clear();
                            s.status = status.into();
                            cx.notify();
                        },
                    ),
                )
                .when(idle, |d| d.child(recheck_btn()));
        } else if active_is_cpp && active_is_kernel {
            // Kernel file: keep kernel actions focused.
            actions_line = actions_line
                .child(
                    primary_btn("run-kernel-compdb", "一键生成编译库").setting_click(
                        self,
                        cx,
                        move |s, cx| {
                            s.appearance.error.clear();
                            s.generate_compdb_one_click(false, cx);
                            cx.notify();
                        },
                    ),
                )
                .child(
                    secondary_btn("copy-kernel-compdb", "复制内核命令").setting_click(
                        self,
                        cx,
                        move |s, cx| {
                            let cmd = crate::language::index::KERNEL_COMPDB_CMD;
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                            s.appearance.error.clear();
                            s.status = "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）".into();
                            cx.notify();
                        },
                    ),
                )
                .child(note(p, "自动探测 out / out_krn 的 KERNEL_OBJ"));
        } else if active_is_cpp {
            // AOSP / HAL / Native C/C++ file.
            actions_line = actions_line
                .child(
                    primary_btn("copy-aosp-compdb", "复制 AOSP 命令").setting_click(
                        self,
                        cx,
                        move |s, cx| {
                            let cmd = crate::language::index::AOSP_COMPDB_CMD;
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                            s.appearance.error.clear();
                            s.status = "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）"
                                .into();
                            cx.notify();
                        },
                    ),
                )
                .child(note(p, "在 alps/ 粘贴执行，无需全编镜像"));
        } else {
            // Connected to remote Linux host/workspace before opening a C/C++ file:
            // expose AOSP/Kernel compdb copy helpers immediately.
            actions_line = actions_line
                .when(root_is_kernel, |d| {
                    d.child(
                        primary_btn("run-kernel-compdb", "一键生成编译库").setting_click(
                            self,
                            cx,
                            move |s, cx| {
                                s.appearance.error.clear();
                                s.generate_compdb_one_click(false, cx);
                                cx.notify();
                            },
                        ),
                    )
                })
                .child(
                    if root_is_kernel {
                        secondary_btn("copy-aosp-compdb", "复制 AOSP 命令")
                    } else {
                        primary_btn("copy-aosp-compdb", "复制 AOSP 命令")
                    }
                    .setting_click(self, cx, move |s, cx| {
                        let cmd = crate::language::index::AOSP_COMPDB_CMD;
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                        s.appearance.error.clear();
                        s.status = "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）"
                            .into();
                        cx.notify();
                    }),
                )
                .child(
                    secondary_btn("copy-kernel-compdb", "复制内核命令").setting_click(
                        self,
                        cx,
                        move |s, cx| {
                            let cmd = crate::language::index::KERNEL_COMPDB_CMD;
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                            s.appearance.error.clear();
                            s.status = "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）".into();
                            cx.notify();
                        },
                    ),
                )
                .child(note(p, "复制后在远端终端粘贴生成 compile_commands.json"));
        }

        actions_line
    }
}
