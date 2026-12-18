# 阶段 01 · 选择原生架构

[阶段索引](README.md) · [上一阶段](00-baseline.md) · [下一阶段](02-workspace.md)

**0.1 已完成 12 个上游项目关键路径的源码研究。** [核心架构决策](../adr/0001-core.md)和[运行时调研](../research-runtime.md)保留对应提交、源文件及行号。发布包实际采用的版本以 [Cargo.lock](../../Cargo.lock) 为准。

## 已交付的技术选择

| 参考项目 | 需要解决的问题 | 本地实现或取舍 |
|---|---|---|
| Zed | 窗口状态和文本模型如何隔离 | [Workspace](../../crates/app/src/main.rs) 串行更新窗口，[编辑器](../../crates/editor/src/lib.rs) 用 Ropey 保存文本和历史 |
| Alacritty、Rio | 如何在持续输出中减少重复采集 | [终端核心](../../crates/terminal/src/lib.rs) 保持解析状态，[帧快照](../../crates/terminal/src/render.rs) 复用未变行 |
| Ghostty、kitty | 字宽、整形与绘制设备如何协作 | [视图](../../crates/app/src/view.rs) 根据列定位，GPUI 管理整形和 Windows 绘制设备 |
| WezTerm、Russh | 如何管理会话、子进程和 SSH | 本地会话使用 portable-pty，[远程入口](../../crates/remote/src/lib.rs) 构造 OpenSSH 参数，内嵌通道待评估 |
| Tokio、Lapce | 后台任务如何限流和退出 | 终端使用有界队列，[工具传输](../../crates/tools/src/transport.rs) 单独处理外部服务进程 |
| ripgrep、Tree-sitter、simdutf | 如何控制搜索、解析与 UTF-8 边界成本 | [项目检索](../../crates/project/src/lib.rs) 限定结果与文件大小，[高亮](../../crates/editor/src/highlight.rs) 采用单行词法，增量语法树和专用 SIMD 库留待测量 |

研究记录中的候选方案与最终接入范围可能不同。例如，0.1 已有受限的工作区检索，而文档内查找仍使用跨 Rope 块的 KMP。两者分开测试。

## 如何重验

在仓库根目录对照实际依赖树、终端快照一致性以及项目过滤策略。

~~~powershell
cargo tree --locked -p forgeterm --depth 1
cargo tree --locked -p forge-terminal --depth 1
cargo test --locked -p forge-terminal damage_tracks_scroll_resize_cursor_and_ansi
cargo test --locked -p forge-project --lib
~~~

依赖树用于区分直接依赖和传递依赖。测试应验证增量帧与全量帧一致，检索需跳过忽略项、二进制与常见密钥文件，并在取消后停止交付结果。

## 剩余验收条件

1. 依据[许可材料](../licenses/README.md)核对实际打包组件，补齐许可文本缺口。上游设计研究和第三方代码分发分别审查。
2. 在长时间滚屏与多标签并发时采集绘制、锁等待及字形整形成本，再决定是否增加专用渲染器。
3. 以相同文档比较完整解析与增量解析，验证中文、组合字符、CRLF 和旧版本任务取消。Linux、macOS 仍需原机验证。
