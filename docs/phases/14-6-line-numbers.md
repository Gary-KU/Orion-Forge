# 0.14.6 · 编辑器与终端行号

本轮增加编辑器与终端行号显示和快捷切换，保留 0.14.5 的字体、选区颜色、远端开发工具面板及其余功能。

## 使用方式

- 编辑器焦点按 **Ctrl+Shift+N**：切换编辑区左侧代码行号；原有「设置 → 编辑器 → 显示行号」继续有效。
- 终端焦点（本地、SSH、串口、Telnet）按 **Ctrl+Shift+N**：切换终端左侧行号栏。
- 状态栏短暂提示「已显示/隐藏编辑器行号」或「已显示/隐藏终端行号」。
- 「设置 → 终端」新增「显示终端行号」开关；`forgeterm.toml` 支持 `[terminal] line_numbers = true`。
- 快捷键速查中的终端和编辑器分组均列出「行号显示 Ctrl+Shift+N」。自定义键位保留 `Ctrl+Shift+N` 给行号显示，避免冲突。

## 终端行号行为

- 左侧行号栏显示终端缓冲的绝对行号：顶部行号随 shell 输出和滚轮回滚变化，行号栏与文本之间不覆盖字符。
- 行号栏占用固定列宽（按当前回滚容量位数计算，至少 3 位加 1 个分隔列），终端 PTY 列数相应减少；切换后本地/SSH 终端自动 `resize`，全屏程序会收到正常的窗口宽度变化。
- 在 vi/vim 等全屏程序下，终端按 SSH/PTY 原样输出绘制每行内容，行号栏仍显示屏幕行对应的终端缓冲行号。它不解析 Vim 文件内容，Vim 自己的文件行号仍由 Vim 的 `:set number` 控制。
- 串口时间戳和终端行号可同时开启：布局为 `[行号栏][时间戳][终端文本]`，时间戳偏移使用独立的行号前缀宽度，互不重叠。
- 行号绘制位于终端文本下层同一画布，不改变终端选择、复制文本、鼠标命中或内容缓存；行号栏不进入 PTY 输出与剪贴板。

## 持久化

偏好文件升级到 `workbench-v6`，新增 `terminal-numbers` 字段；`workbench-v5` 及更早版本继续兼容读取，保存时迁移到 v6。编辑器行号仍保存于原有 `editor` 行；`Ctrl+Shift+N` 在不打开设置时通过后台写入保存，TOML 接管的字段不会被覆盖，临时字号缩放仍不持久化。

## 验证

- `cargo test --locked --offline --workspace --no-fail-fast`：749 通过、0 失败、34 忽略（新增终端行号范围/回滚/全屏程序测试、v6 持久化与 TOML 行号测试）。
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`、`cargo fmt --all -- --check`、`git diff --check`：通过。
- 正式 Release GUI 冒烟 `appearance`、`settings`、`edges`、`test`、`hosts`、`config` 通过；`edges` 验证开启终端行号后预留列宽并正常绘制。
- 0.14.6 安装器 base（11 文件）与全工具（721 文件）EXTRACTONLY 验证通过，逐文件 SHA-256、内嵌运行库摘要、非空目录拒绝、注册表/快捷方式存在状态不变和 `smoke_exit=0` 均通过。
- 最终 Release 与安装包结果见最终交付说明。
