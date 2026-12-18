# ADR 0005 · 0.4.1 启动与安装

2026-12-18。范围为 Windows x64 预览。参见[验证记录](../performance/0.4.1-windows.md)。

## 取舍

墨翎 Inkwing 1.3.12 的 `packaging/installer.iss`、`inkwing/ui/dialogs/welcome.py` 和 `welcome_view.py` 将安装、首启选择和设置保存分开。借鉴首次显示、可返回的草稿、确认才保存、显式重开和跳过自动化的做法。界面、波纹与图标由 Rust 绘制。没有引入翻译器的脚本、翻译服务、语言包或启动任务。当前应用界面仍以中文为主，安装向导提供简体中文和英语。

## 行为与边界

- [启动分流](../../crates/app/src/welcome.rs)在创建 PTY 前决定是否进入欢迎页。首次和 `--welcome` 都不会预开 CMD，避免选 PowerShell、文件或 SSH 时多出隐藏会话。正常二启继续让首个 PTY 与 GPUI 并行初始化。传入文件路径和探针时保留原先的 CMD 路径，避免基准依赖用户配置。
- 欢迎页在原窗口内替代工作区渲染。独立按键处理和输入法保护避免文本落入已有终端。返回工作区保留原标签。点击 SSH 仅打开地址输入框，不发起连接。现有工作区的保存、传输和确认流程仍优先。
- [本地设置](../../crates/app/src/layout.rs)复用布局保存的路径检查、短期锁、同目录临时文件及替换逻辑。默认位于 `%APPDATA%\ForgeTerm\startup-v1`，测试通过 `FORGETERM_CONFIG_DIR` 隔离。只接受 `system` 或 `powershell`，不执行文件内容。取消不写配置。遇到无法识别的内容时保留原文件，可按 Esc 进入工作区。手动确认时写入少量字节，同步落盘在慢盘上可能造成短暂停顿。
- [安装器](../../packaging/installer.iss)使用 Inno Setup 管理开始菜单、卸载登记与按用户安装。它只参与安装过程。Rust 构建时使用 GPUI 已有的 `embed-resource` 和 Windows SDK 把编号 1 的 ICO 嵌入 EXE，匹配 GPUI 0.2.2 的 `platform/windows/platform.rs::load_icon`。图标和安装配图可用[独立 Rust 程序](../../packaging/icon.rs)重新生成。

## 后续验证

补测不同缩放比例、屏幕阅读器、干净 Windows 虚拟机的升级和卸载、输入法及 macOS 和 Linux。尚未承诺首启时间或绘制吞吐量。
