# ForgeTerm 0.8.0 · Windows x64 研发预览

Orion Forge 仓库中的 Rust 原生终端和编辑工作区。使用 GPUI、Alacritty 终端内核和 Rope 文本缓冲区。

## 安装与首次启动

运行 **ForgeTerm-Setup-0.8.0-x64.exe**，或解压便携包后运行 **ForgeTerm.exe**。安装版只为当前用户添加开始菜单快捷方式和卸载项。安装器不会创建桌面图标或设置开机自启。[0.4.1 安装向导截图](docs/media/installer.png) · [打包与卸载说明](packaging/README.md) · [本版验证](docs/performance/0.8-windows.md)

![首次选择默认终端](docs/media/welcome.png)

1. 选 CMD 或 PowerShell，再点「下一步」。选择「仅本次跳过」会打开原默认终端，不保存草稿。
2. [选择本次操作](docs/media/start.png)，可以打开本地终端、输入 SSH 地址、选择项目目录或打开已有文件。点「开始使用」才会保存默认终端。SSH 仍需输入目标并确认。
3. 再次启动会直达默认终端。在侧栏点「欢迎与启动设置」可以重新选择，也可以运行 `ForgeTerm.exe --welcome`。方向键或 Tab 切换，Enter 继续，Backspace 返回，Esc 取消。直接传入文件路径时沿用旧版启动行为。

## 版本记录

**0.8 加入远程项目搜索、下载中断恢复与同文件多断点。** 在图形 SFTP 的项目子目录按 F 搜索服务器上的代码，需预先部署[可选 Linux 代理](crates/remote-agent/README.md)。下载在连接中断后最多重连一次，核对已有内容后继续写入。Windows 大项目 CSS 引用查找改为小批量复用目录句柄。

**0.7 支持复用图形 SFTP 连接和本地图形调试。** 从「远程文件」进入同一主机的多个目录，按 E 读取文本时沿用已有连接。按 N 新建目录、S 排序、D 断开。调试本机程序时，用 F9 在已保存的源文件中设置断点，F5 选择程序并确认。安装包不含调试工具，使用前请阅读[LLDB 配置和权限](docs/phases/06-remote-debug.md)。

**0.6 加入项目文件树、跨文件定义跳转与引用查找。** 在「打开项目目录」中选中 [navigation 样例](crates/app/tests/fixtures/navigation)。从文件树打开 panel.css，将光标放到 `--accent` 上，按 F12 跳到 tokens.css 第 2 行，再按 Shift+F12 查看使用位置。按 Enter 跳转，Alt+← 返回。这个样例可以离线使用。TypeScript 等语言需要[配置本机语言服务](docs/phases/05-editor.md)。

[九阶段技术文档](docs/phases/README.md) · [0.4 验收记录](docs/performance/0.4-windows.md) · [0.3 验收记录](docs/performance/0.3-windows.md) · [0.2 验收记录](docs/performance/0.2-windows.md) · [0.1 历史基线](docs/performance/windows.md)

**0.4 新增本地布局恢复、Rust 和 CSS 增量着色、SSH 保活和断开后的手动重连。** 首个本地终端与 GPUI 窗口并行初始化。 远程 Ctrl+S 经确认后会在同目录创建新修订，原文件仍保留在原路径。应用、脚本和服务不会自动切换到新修订。

仅向可信且目标目录及其父目录由自己独占写入的服务器上传。远端需要支持 OpenSSH 硬链接扩展，下载路径也需支持硬链接。网络中断时请先检查目标及暂存目录，详见[阶段 04 的写入限制](docs/phases/04-sessions.md)。

旧版 WindTerm、Qt、Python、Rust 编译器均无需安装。已在 Windows x64 上编译验证。系统需提供 ConPTY、Direct3D 11、DirectWrite、系统字体和 Microsoft Visual C++ x64 运行库。若提示缺少 VCRUNTIME140.dll，请使用微软官方安装包。当前程序未签名，未通过产品发布验收。

原程序和配置保留原状。程序不导入 WindTerm 密码、历史、主机信任记录或私有图标。新开窗口是独立进程。关闭活动终端会结束其中的进程，不保留远端连接。

## 使用

| 操作 | 入口 |
|---|---|
| 创建或切换终端 | Ctrl+Shift+T 或标签栏加号打开默认终端，Ctrl+Tab 切换。侧栏可直接选择 CMD 或 PowerShell。左右分屏并排显示两个标签，单击右栏交换焦点 |
| 本地工作区 | 侧栏「保存布局」记录目录、本地文件位置和分屏。「恢复布局」确认后合并已有标签。不会保存正文、终端或远程凭据。布局内的文件路径为明文 |
| 语法着色 | .rs 和 .css 正文不超过 1 MiB 时使用 Tree-sitter。状态栏显示解析状态。其他文档和等待解析时使用逐行着色 |
| 重新连接 | 交互 SSH 或 SFTP 退出后，点「重新连接」打开新标签。图形 SFTP 对瞬时失败的只读请求最多重试一次，不重放写操作 |
| 复制与粘贴 | 拖选后 Ctrl+Shift+C，未选中时复制当前屏幕。Ctrl+Shift+V 粘贴。包含控制字符时要求确认。Ctrl+C 在终端发送中断 |
| 连接 | 新建 SSH 或 SFTP，输入 user@host:port 或 SSH 配置别名。需要系统 OpenSSH。交互式 SFTP 支持 get、put 等操作 |
| 收藏 | 在「收藏 SSH」或「收藏 SFTP」输入 `测试机 \| dev@board:22`，用「我的收藏」连接，Delete 确认删除。只保存显示名和目标，不保存密码 |
| 远程文件 | 「远程文件」进入图形浏览，要求已信任的 SSH 主机和公钥认证。方向键选择，Enter 进入目录或下载，R 刷新，U 选择本地文件上传，重名停止 |
| 远程编辑 | 选中文件按 E 打开 1 MiB 以内的 UTF-8 文本。Ctrl+S 确认发布新修订，若远端原文发生变化会停止。用 Ctrl+Shift+S 在本地另存副本 |
| 传输队列 | 侧栏查看上传、下载和发布记录。每窗口串行，最多 16 项，Delete 取消等待项。选定上传文件后程序在本机暂存快照，请预留磁盘空间 |
| 代码导航 | F12 查定义，Shift+F12 查引用。CSS、SCSS、Less 自定义属性内置查找。Rust、C/C++、JS/TS 支持外部语言服务，仅在手动打开项目和授权后启动。用方向键和 Enter 选择，Esc 取消，Alt+← 返回 |
| 代码补全 | CSS、SCSS、Less 文件中按 Ctrl+Space，方向键选择，Tab 或 Enter 接受。补全和普通文档内 F12 会把当前文档文本交给本机可信 CSS 服务，JS 版本需要 Node.js。本地服务按窗口复用，空闲 60 秒释放 |
| 设备 | 串口输入 COM3 115200，8N1，无流控。十六进制发送输入 41 42 0D 并确认，原始字节立即入队。ADB Shell 要求已配置 adb 和授权设备 |
| Telnet | 输入 host:port，默认 23。明文传输，仅在可信环境中使用，不要发送敏感信息。未实现 NAWS、终端类型或二进制协商 |
| 编辑 | Ctrl+O 打开已有 UTF-8 文件，Ctrl+S 保存，Ctrl+Z / Ctrl+Y 撤销与重做，Ctrl+F 查找。Ctrl+Shift+W 关闭标签，脏文件先确认 |
| 大文件 | 超过 16 MiB 自动切换为 64 KiB 只读分块查看。Ctrl+PgUp / PgDn 翻块，Ctrl+Home / End 首尾块。行号和查找限定于当前块。超长行可能跨块，非 UTF-8 字节以替代字符显示 |
| 项目 | 打开目录后点击「项目文件」中的目录展开或收起，单击文件打开。后续终端和 Git 使用新工作目录。Ctrl+Shift+F 搜索区分大小写的文本，最多列出 100 项结果。Git 状态需要 git |
| 本机调试 | 将 `FORGETERM_LLDB_DAP` 设为可信 lldb-dap 的绝对路径。F9 增删当前行断点，Shift+F9 清空，支持同文件 64 个断点。F5 选择程序或继续，F10 单步跳过，Shift+F5 停止。见 [Rust 样例](benchmarks/debuggee.rs) |

## 构建与验证

在仓库根目录使用 PowerShell 7、Rust 1.97.1 x64 MSVC、Visual Studio C++ 生成工具和 Windows SDK。MSVC 用于系统链接及第三方依赖。首次 Cargo 构建需下载依赖。根 Cargo.lock 固定依赖版本，不承诺不同系统生成逐字节相同的文件。

~~~powershell
cargo build --locked --release --workspace --bins --examples
cargo test --locked --workspace --all-targets
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo run --locked --release -p forge-terminal --example terminal_bench
cargo run --locked --release -p forge-project --example navigation_bench
cargo run --manifest-path fuzz/Cargo.toml --locked --release
~~~

默认构建产物位于 target/release/forgeterm.exe。设置 CARGO_TARGET_DIR 后以实际目录为准。预编译程序提供 --smoke-test，成功返回 0。--measure 还会输出首个计算结果的内部计时并额外停留 8 秒。两种模式都使用新建的本地会话，不连接远程服务器。

## 技术资料与验收

优先阅读[按阶段组织的开发文档](docs/phases/README.md)，[阶段 02](docs/phases/02-workspace.md) 说明布局恢复，[阶段 04](docs/phases/04-sessions.md) 记录 SSH 行为，[阶段 05](docs/phases/05-editor.md) 介绍着色、导航和语言服务。另见[本轮架构决策](docs/adr/0008-project-navigation.md)。

- [0.1 架构与验收基线](docs/architecture/status.md) · [终端与渲染 ADR](docs/adr/0001-core.md) · [其他七个项目源码研究](docs/research-runtime.md)
- [原工程与迁移矩阵](docs/migration.md) · [文件依赖与摘要](docs/module-deps.csv)
- [实际性能记录](docs/performance/0.4-windows.md) · [微基准方法](docs/terminal-bench.md) · [确定性差分测试](fuzz/README.md)
- [许可证清单及原文](docs/licenses/README.md) · [RustSec 核查](docs/security.md)

**使用边界**　这是能运行的开发版本。远端代理当前只做搜索，下载恢复限定在同一任务内。仍缺少远端调试、终端进程恢复、跨重启续传和完整编辑工作流。请保留原有工作环境，不要直接对外分发。
