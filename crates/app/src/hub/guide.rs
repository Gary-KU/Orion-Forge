//! Read-only quick reference. Opening help never grants access or sends input.
use super::*;

impl Workspace {
    pub(super) fn ft_guide(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let compact = width < 760. || height < 560.;
        let inset = if compact { 16. } else { 26. };
        let hint = |key| self.keys.hint(key).into_owned();
        let peer = hint("Ctrl+Shift+J");
        let save = hint("Ctrl+S");
        let steps = [
            ("01", "连接 SSH", "工具  →  ft · 连接时自动加载".to_string(),
                "新版默认在新连接加载 Bash 集成。旧版设置沿用原选择。按主机开关，不改远端启动文件。".to_string()),
            ("02", "打开项目", "cd kernel-6.1/     →     ft .".to_string(),
                "首次核对主机和实际目录，按 Ctrl+Enter 记住读取权限。支持 /mnt 挂载项目，需要 SFTP 公钥访问。".to_string()),
            ("03", "跳到源码", "ft init/main.c:120:5".to_string(),
                format!("在右侧定位到第 120 行、第 5 列。再开同一文件会保留编辑进度。按 {peer} 在代码与原终端之间切换。")),
            ("04", "保存与编译", format!("{save}     →     {peer}     →     F8"),
                "先核对保存结果，再运行项目的编译命令。F8 / Shift+F8 在报错之间跳转，也可按住 Ctrl 点击终端里的文件路径。".to_string()),
        ];
        let mut body = div().flex().flex_col();
        for (n, label, example, detail) in steps {
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .py(px(if compact { 10. } else { 15. }))
                    .child(
                        div()
                            .w(px(24.))
                            .font_family(fonts::mono())
                            .text_color(rgb(p.accent))
                            .child(n),
                    )
                    .child(
                        div()
                            .w(px(if compact { 88. } else { 118. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(fonts::mono())
                                    .text_size(px(15.))
                                    .child(example),
                            )
                            .child(
                                div()
                                    .text_color(rgb(p.secondary))
                                    .line_height(px(20.))
                                    .whitespace_normal()
                                    .child(detail),
                            ),
                    ),
            );
        }
        let available = self.ft_destination().is_some();
        let action = if available {
            if self.auto_ft_enabled() {
                "关闭自动加载"
            } else {
                "开启自动加载"
            }
        } else {
            "打开 SSH"
        };
        div()
            .w(px((width - 28.).clamp(0., 736.)))
            .max_h(px((height - 28.).max(0.)))
            .flex()
            .flex_col()
            .p(px(inset))
            .rounded(px(12.))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_md()
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .font_family(fonts::UI)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap_3()
                    .pb_4()
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(22.))
                            .text_color(rgb(p.accent))
                            .child("ft"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("从 SSH 终端到源码"),
                    )
                    .child(
                        div()
                            .id("close-ft-guide")
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .rounded(px(6.))
                            .text_color(rgb(p.secondary))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child("关闭   Esc")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.close_hub();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("ft-guide-steps")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pt_4()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .whitespace_normal()
                            .child("仅影响后续连接 · 需要 Linux、Bash、base64 和 gzip"),
                    )
                    .child(
                        div()
                            .id("load-ft")
                            .rounded(px(7.))
                            .px_4()
                            .py_2()
                            .cursor_pointer()
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.canvas))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|d| d.opacity(0.9))
                            .child(action)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.close_hub();
                                if available {
                                    s.toggle_auto_ft(false, cx);
                                } else {
                                    s.act(Action::Ssh, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
    }
}
