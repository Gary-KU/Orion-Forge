# ForgeTerm 0.14.1 · RK3566 工作流预览 / Windows x64

Orion Forge 仓库中的 Rust 原生终端和编辑工作区。使用 GPUI、Alacritty 终端内核和 Rope 文本缓冲区。

## 0.14.1 侧栏拖动与 Linux 代理

快速拖动侧栏后，在原手柄外松开也会按最后位置确定宽度，拖动层避开标题栏。远端 Git Graph 和索引依赖支持 v2 的 Linux 代理，后台通道须能使用 SSH 公钥。详见[复测和部署说明](docs/phases/14-1-rail-agent.md)。

## 0.14.1 新建会话与设备收藏

用「会话」菜单里的 **SSH、Shell、串口或 Telnet** 打开统一弹窗。**Ctrl+Tab** 切换类型，**Tab** 移动到下一项。选中「保存为常用会话」后，**Ctrl+S** 只保存，**Enter** 保存并连接。SSH 仍由 OpenSSH 管理。Shell 和设备可在「本地与设备」中单击直连，右键修改或删除。

连接 RK3566 时先选实际 COM 口，再按板卡要求选 **1500000 · RK**。串口标签可快速重连、发 HEX、显示毫秒时间戳、录日志或控制 DTR / RTS。**Ctrl+K → 快捷键速查** 会跟随当前会话。详见[会话使用与验收](docs/phases/14-1-sessions.md)。

## 0.14.1 代码导航与 Git Graph

按 **Ctrl+K → 快捷键速查**，右栏按当前标签显示可用操作，底部可直接进入快捷键设置。**Ctrl+Shift+G** 打开本地或当前 SSH 项目的只读提交图，**Ctrl+F** 查提交正文、作者或 SHA。右键编辑器可查看当前文件历史。**Ctrl+单击** 或 **F12** 跳定义，**Alt+←** 返回。

远端需要这一版 Linux 代理的索引协议 v2。切换 SSH 会话或重新绑定目录后需要重新授权索引。详见[使用说明与验收](docs/phases/14-1-graph.md)。

## 0.14.1 交互修订

首页用方向键、Tab 或数字 1–4 选择操作。左侧「会话」支持直接筛选主机及本机会话。按 **Ctrl+,** 打开右侧设置，**Ctrl+F** 搜索，偏好自动保存。**Esc** 关闭并保留修改，**Ctrl+Z** 在设置面板内撤销本次修改。详见[工作台与设置验收](docs/phases/14-1-ergonomic.md)。

拖动顶栏空白或抽屉标题移动窗口。左上角标志打开应用菜单。拖动左侧栏边界调整宽度，双击恢复默认值。全文结果显示行号和命中摘录，悬停查看路径，单击定位到匹配文字。SSH 地址校验失败可在原输入框直接更正。详见[变更与验收记录](docs/phases/14-1-window.md)。

## 0.14.1 串口与性能修订

串口面板自动列出本机 COM 口。选择后校对波特率并回车，断线时只重试原端口，不重放旧输入。SFTP 最多复用四台主机。更新 Linux 代理并重新构建模块索引后，精确符号查询可走二分查找。详见[六项优化和验收数据](docs/phases/14-1-engine.md)。

## 0.14.0 内核开发

SSH Bash 会话的状态栏显示命令耗时与退出码，10 秒及以上任务可触发 Windows 完成通知。启用会话历史后按 **Ctrl+R** 模糊搜索。在远程树按住 **Shift** 点击日志文件，用 **F4** 追踪、**F8** 定位错误。往已确认的挂载项目拖入文件时，需单独批准本次上传。详见[使用与验证记录](docs/phases/14-kernel.md)。

## 0.14.1 安装与便携版

运行 **ForgeTerm-Setup-0.14.1-x64.exe**，在「选择安装位置」确认目录，或直接运行单独提供的 **ForgeTerm.exe**。可先查看 [ft 实战手册](docs/guides/ft.md)、[进阶指南](docs/guides/productivity.md) 和 [0.12 验收记录](docs/phases/rk3566-d.md)。参见 [RK3566 工作流、快捷键及测试范围](docs/phases/rk3566-c.md)、[远程服务配置](crates/remote-agent/CLANGD.md) 和 [文件清单](docs/phases/rk3566-changes.md)。代理需在 Linux 服务端按配套源码构建。请先阅读新版的草稿暂存和会话授权说明。

在 `ft` 打开的代码中按 **Esc** 可回到发起操作的 SSH 会话，文件与修改保留。按 **Ctrl+,** 在「工作区 → 动态效果」中预览「细腻」，默认维持「标准」。详见 [0.13.3 动效与 Esc 说明](docs/phases/13-3-motion.md)。

## 0.11.0 安装与首次启动（历史版本）

运行 **ForgeTerm-Setup-0.11.0-x64.exe**，或解压便携包后运行 **ForgeTerm.exe**。安装版只为当前用户添加开始菜单快捷方式和卸载项。安装器不会创建桌面图标或设置开机自启。[0.4.1 安装向导截图](docs/media/installer.png) · [打包与卸载说明](packaging/README.md) · [本版验证](docs/performance/0.11-windows.md)

[启动后先看到工作台](docs/media/home10.png)，按 Ctrl+Shift+T 新建终端。点左下角「启动设置」或用 `ForgeTerm.exe --welcome` 打开引导。按 **Ctrl+,** 打开设置，选择 10 套主题、3 幅内置风景或本地图片，调整标签外观与动效，自定义编辑器、终端与快捷键。下文使用默认键位。

[0.11 实操指南](docs/phases/11-native-workspace.md) · [设置迁移](docs/architecture/preferences-011.md) · [设计与安全边界](docs/adr/0016-ft-editor.md)

## 同时打开多个标签

![松墨与雾林，使用本机样例展示 12 个标签](docs/media/rail10.png)

标签优先保留主机尾号、串口号和文件扩展名。同名文件按需显示区分它们的上级目录。按 **Ctrl+Shift+P** 按主机、路径或名称筛选，输入 `#12` 可直接定位第 12 项。Ctrl+1 到 Ctrl+9 跳到对应标签，Ctrl+Shift+B 折叠侧栏。[设置与快捷键指南](docs/architecture/preferences-010.md) · [外观预览](docs/media/gallery10.png) · [阶段 10](docs/phases/10-appearance-and-save.md)

左栏 SSH 主机可拖动排序，右键可编辑、移除或恢复。所有改动只影响本应用。通过顶部「窗口」菜单选择左右或上下分屏。

## 在原 SSH 终端旁编辑代码

新配置在普通 SSH 连接中默认加载 Bash 集成，旧白名单沿用原选择。也可以在「工具 → ft · 连接时自动加载」更改后续连接的首选项。欢迎页按 F1 或工作区按 Ctrl+F1 打开[远程编辑指南](docs/guides/ft.md)。[手动加载与协议说明](integrations/README.md)。进入工程后运行 `ft .` 或 `ft msm`。首次核对主机和实际项目目录后按 **Ctrl+Enter** 记住读取权限。可以通过家目录链接进入 `/mnt`，不必更改服务器。输入 `ft main.c:120:5` 在右侧打开代码并定位，`ft .` 在侧栏打开目录。编译输出中的项目内路径也支持 Ctrl+单击。按 **Esc** 回到同一个终端。

![0.9 本机 Bash 和 SFTP 子系统联调实窗](docs/media/ssh-editor.png)

1. 在 SSH 标签按 **Ctrl+Shift+E**。手填 `~/project`，或核对 [Bash 提示符脚本](integrations/README.md) 提供的路径，按回车。留空打开 SFTP 登录目录。远程文件浏览需要另开的 SFTP 通道、受信任的主机密钥和公钥认证。
2. 点击「远程」中的文件，按 **Ctrl+Shift+J** 在代码和发起操作的终端之间切换。用「终端与代码并排」同时看两边。打开 Bash 报告的项目子目录并确认「跟随 cd」后，目录列表会随前台终端移动。
3. **Ctrl+S** 查看差异。默认用 Enter 发布新修订，保留原文件。**Ctrl+Shift+S** 另存本地。远端编译通常读取原路径。需要保存原文件时，先阅读[代理配置与风险](crates/remote-agent/README.md)，在满足限制的 Linux 主机上用 Ctrl+R 核对原文，Ctrl+Enter 后输入 SAVE 确认。仅支持 1 MiB 以内的 UTF-8 文本。
4. 配置代理与 CSS 语言服务后，Ctrl+F12 请求当前文档内定义，Ctrl+Alt+空格请求补全。确认后会向该主机发送当前草稿。

[操作与限制](docs/phases/09-remote-workspace.md) · [0.9 实测](docs/performance/0.9-windows.md)

## 版本记录

**0.8 加入远程项目搜索、下载中断恢复与同文件多断点。** 在图形 SFTP 的项目子目录按 F 搜索服务器上的代码，需预先部署[可选 Linux 代理](crates/remote-agent/README.md)。下载在连接中断后最多重连一次，核对已有内容后继续写入。Windows 大项目 CSS 引用查找改为小批量复用目录句柄。

**0.7 支持复用图形 SFTP 连接和本地图形调试。** 从「远程文件」进入同一主机的多个目录，按 E 读取文本时沿用已有连接。按 N 新建目录、S 排序、D 断开。调试本机程序时，用 F9 在已保存的源文件中设置断点，F5 选择程序并确认。安装包不含调试工具，使用前请阅读[LLDB 配置和权限](docs/phases/06-remote-debug.md)。

**0.6 加入项目文件树、跨文件定义跳转与引用查找。** 在「打开项目目录」中选中 [navigation 样例](crates/app/tests/fixtures/navigation)。从文件树打开 panel.css，将光标放到 `--accent` 上，按 F12 跳到 tokens.css 第 2 行，再按 Shift+F12 查看使用位置。按 Enter 跳转，Alt+← 返回。这个样例可以离线使用。TypeScript 等语言需要[配置本机语言服务](docs/phases/05-editor.md)。

[分阶段技术文档](docs/phases/README.md) · [0.4 验收记录](docs/performance/0.4-windows.md) · [0.3 验收记录](docs/performance/0.3-windows.md) · [0.2 验收记录](docs/performance/0.2-windows.md) · [0.1 历史基线](docs/performance/windows.md)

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
| 复制与粘贴 | Ctrl+Shift+C 复制选区或当前屏幕，自动折行会拼回原行。Ctrl+Shift+V 粘贴，多行需确认。终端启用括号粘贴时不追加回车。未启用时 Ctrl+Enter 才会按原文发送，换行可能立即执行命令。Esc 取消。Ctrl+C 在终端发送中断 |
| 本地文件变更 | 重新激活窗口时检查活动文本。Ctrl+Shift+R 从磁盘重新加载，若有未保存内容，先按 Esc 取消并用 Ctrl+Shift+S 另存副本，或按 Ctrl+Enter 确认放弃修改 |
| 连接 | 新建 SSH 或 SFTP，输入 user@host:port 或 SSH 配置别名。需要系统 OpenSSH。交互式 SFTP 支持 get、put 等操作 |
| 收藏 | 在「收藏 SSH」或「收藏 SFTP」输入 `测试机 \| dev@board:22`，用「我的收藏」连接，Delete 确认删除。只保存显示名和目标，不保存密码 |
| 远程文件 | 「远程文件」进入图形浏览，要求已信任的 SSH 主机和公钥认证。方向键选择，Enter 进入目录或下载，R 刷新，U 选择本地文件上传，重名停止 |
| 远程编辑 | 选中文件按 E 打开 1 MiB 以内的 UTF-8 文本。修订模式下 Ctrl+S 打开审核，Ctrl+R 发布新修订，成功后同步当前会话对应目录。远端原文发生变化时停止。用 Ctrl+Shift+S 在本地另存副本 |
| 传输队列 | 侧栏查看上传、下载和发布记录。每窗口串行，最多 16 项，Delete 取消等待项。选定上传文件后程序在本机暂存快照，请预留磁盘空间 |
| 代码导航 | F12 查定义，Shift+F12 查引用。CSS、SCSS、Less 自定义属性内置查找。Rust、C/C++、JS/TS 支持外部语言服务，仅在手动打开项目和授权后启动。用方向键和 Enter 选择，Esc 取消，Alt+← 返回 |
| 代码补全 | CSS、SCSS、Less 文件中按 Ctrl+Space，方向键选择，Tab 或 Enter 接受。补全和普通文档内 F12 会把当前文档文本交给本机可信 CSS 服务，JS 版本需要 Node.js。本地服务按窗口复用，空闲 60 秒释放 |
| 设备 | 自动发现端口，也支持手输。默认 115200、8N1、无流控，点击「协议参数」可调整。HEX 发送原始字节，最近四条限本串口标签使用。ADB Shell 要求已配置 adb 和授权设备 |
| Telnet | 分别输入主机与端口，默认 23。明文传输，仅在可信环境中使用，不要发送敏感信息。未实现 NAWS、终端类型或二进制协商 |
| 编辑 | Ctrl+O 打开已有 UTF-8 文件，Ctrl+S 保存，Ctrl+Z / Ctrl+Y 撤销与重做，Ctrl+F 查找，Ctrl+H 替换，Ctrl+G 跳行，Ctrl+/ 注释。Ctrl+Shift+W 关闭标签，脏文件先确认 |
| 大文件 | 超过 16 MiB 自动切换为 64 KiB 只读分块查看。Ctrl+PgUp / PgDn 翻块，Ctrl+Home / End 首尾块。行号和查找限定于当前块。超长行可能跨块，非 UTF-8 字节以替代字符显示 |
| 项目 | 打开目录后点击「项目文件」中的目录展开或收起，单击文件打开。后续终端和 Git 使用新工作目录。本地工作区内 Ctrl+Shift+F 搜索区分大小写的文本，最多列出 100 项结果。Git 状态需要 git |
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

优先阅读[按阶段组织的开发文档](docs/phases/README.md)，[阶段 02](docs/phases/02-workspace.md) 说明布局恢复，[阶段 04](docs/phases/04-sessions.md) 记录 SSH 行为，[阶段 05](docs/phases/05-editor.md) 介绍着色、导航和语言服务。另见[本轮架构决策](docs/adr/0013-ssh-workspace.md)。

- [0.1 架构与验收基线](docs/architecture/status.md) · [终端与渲染 ADR](docs/adr/0001-core.md) · [其他七个项目源码研究](docs/research-runtime.md)
- [原工程与迁移矩阵](docs/migration.md) · [文件依赖与摘要](docs/module-deps.csv)
- [实际性能记录](docs/performance/0.11-windows.md) · [微基准方法](docs/terminal-bench.md) · [确定性差分测试](fuzz/README.md)
- [许可证清单及原文](docs/licenses/README.md) · [RustSec 核查](docs/security.md)

**使用边界**　这是能运行的开发版本。远端代理当前只做搜索，下载恢复限定在同一任务内。仍缺少远端调试、终端进程恢复、跨重启续传和完整编辑工作流。请保留原有工作环境，不要直接对外分发。
