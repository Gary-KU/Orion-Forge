# ForgeTerm 0.14.1 · 统一会话与 RK3566 串口

本轮在 `ui-nordlys` 上从本地提交 `f441618` 继续开发。前一提交包含工作台、六项引擎优化、代码导航和 Git Graph。本轮 Windows x64 安装包单独放在仓库同级的 `ForgeTerm-0.14.1-Sessions/`，保留原有发行包和已安装程序。

## 使用入口

从左侧「会话 → 新建会话」进入，或者从会话菜单直接进入 SSH、本地 Shell、串口或 Telnet。首次打开串口页只读枚举设备。未检测到设备仍可先手填端口、命名和保存。四个页签各自保留未提交的输入，编辑已有收藏时固定类型。

| 操作 | 行为 |
| --- | --- |
| Ctrl+Tab / Ctrl+Shift+Tab | 在新建会话弹窗切换类型 |
| Tab / Shift+Tab | 遍历当前页输入框 |
| Ctrl+A / Ctrl+U | 全选或清空当前字段 |
| Ctrl+S | 勾选「保存为常用会话」后只保存，不打开连接 |
| Enter | 连接。勾选收藏时先保存，写入失败时停留在表单 |
| Esc | 取消弹窗或放弃等待连接，已提交的保存不回滚。过期的连接结果不能新建标签 |
| Ctrl+K → 快捷键速查 | 右栏随当前标签变化。SSH 显示远程开发，SSH 和本地 Shell 显示 F8，串口和 SSH 显示 Ctrl+Alt+L |
| 右键「本地与设备」中的条目 | 修改参数或经确认删除，已打开的会话继续运行 |

SSH 支持 OpenSSH 别名、完整地址或单独填写用户名和端口。收藏仍使用 `profiles.tsv`，保留旧版读取与原有 SFTP 授权规则，不保存密码、私钥路径或 SSH 选项。Shell 仅使用既有的本机可用 Shell 标识，启动目录使用当前工作区。Telnet 分主机与端口两栏，默认 23，明文连接请勿传输敏感数据。

Shell、串口和 Telnet 另存于配置目录的 `devices-v1`。文件头为 `ForgeTerm/Devices/1`，最多 512 项，复用本机配置路径检查、512 KiB 限额、稳定锁与原子提交。冲突检查按旧条目内容进行，可合并其他条目的改动。拒绝重复名称、未知字段、无效分组与损坏数据，保留原文件。

## 板卡使用与边界

1. 点击自动发现的端口，核对描述与实际板卡。Windows 通过 SetupAPI 查询友好名称，缺失或互相冲突时只显示 COM 编号。端口按数值排序。可手输 COM1–COM4096，也可粘贴 `COM7 1500000` 拆分到两个字段，再改预设。
2. 默认 115200、8N1、无流控、回车 CR、本地回显关、断线自动重连开。按板卡要求选 1500000 · RK 或自定义 50–12000000，实际支持范围由驱动和设备决定。高级区可配置 5–8 数据位、奇偶校验、1/2 停止位、RTS/CTS 或 XON/XOFF、CR/LF/CRLF。
3. DTR 与 RTS 默认关闭。硬件流控时 RTS 由驱动接管。Windows 对锁定版本 serial2 的 RTS 模式设置作 DCB 校正，启用接收握手。实际打开时控制线瞬态依赖驱动，手动切换可能触发板卡复位。
4. 标签状态胶囊可断开或立即重连。意外断线时按约 500 ms 间隔重试同一端口，保留回滚、日志对象和录制状态，不重放旧输入。手动断开或关标签停止自动重试。COM 编号变化需手动确认新端口。断线期间设备发出的数据无法补录。
5. 串口工具支持清屏、录制、回显、控制线和时间戳。行首采用 UTC 毫秒时间，软折行不重复。混合回显等无法可靠定位的行省略时间，不改复制文本。HEX 原样发送，最近四条成功入队的指令仅存当前串口标签内存，跨标签拒绝重发。快捷命令和回车遵循串口换行设置。

## 模块边界

- `crates/app/src/session_dialog/` 管理各协议表单、输入、扫描票据和连接完成回调。界面在 `panel.rs` 与 `panel/serial.rs`，不在工作区渲染时打开设备。
- `devices.rs` 与 `devices/` 管理设备收藏和抽屉，`serial_tools.rs` 与 `serial_tools/hex.rs` 管理运行操作。右栏按会话类型在 `commands/reference.rs` 选择提示。主视图、菜单和输入入口负责分派与几何布局。
- `crates/terminal/src/serial.rs` 与 `serial/config.rs` 负责连接、重试、配置和流控。`serial_log.rs` 与 `render.rs` 处理接收记录及独立时间列。复用已有 serial2、windows-sys 和 serde，启用现有依赖的 Windows 功能。没有新增第三方依赖，Cargo.lock 未变。

## Windows x64 验收 · 2026-12-22

```powershell
Set-Location -LiteralPath 'C:/Users/11238/Documents/Codex/2026-12-18/d-app-windterm-windterm-qt/outputs/ForgeTerm'
$env:TEMP = 'C:/Users/11238/AppData/Local/Temp/eda_work'
$env:TMP = $env:TEMP
$env:CARGO_TARGET_DIR = "$env:TEMP/ft-work/target"
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo build --release --locked --offline -p forgeterm
```

| 检查 | 结果 |
| --- | --- |
| 工作区 | 600 通过，0 失败，28 默认忽略 |
| Clippy | 退出码 0，项目代码无诊断。Cargo 另提示上游 proc-macro-error2 2.0.1 将来版本兼容性，MSVC 链接器报告创建 .lib / .exp |
| 格式 | 本轮存续的 36 个 Rust 文件通过 rustfmt 检查，git diff --check 通过 |
| 补跑默认忽略项目 | OpenSSH 配置和握手 2 项，Git Bash / 本地 SFTP / 粘贴和 ft 14 项，标题栏 1 项，全部通过。仍有 11 项未运行 |
| 串口与 Telnet | 注入读写错误、重连与关标签、旧队列清空、DCB 位域、相同文本回显及软换行、回滚、HEX 隔离、换行转换、串口配置、自然排序。Telnet 使用本机回环 TCP 实测协商、收发和关闭 |
| 隔离窗口 | bridge、appearance、settings、hosts、editor、backdrop、motion、workspace 八项退出码均为 0 |
| 交互回归 | 非法 SSH 和 Telnet 端口保留输入。模拟 COM 列表、1500000 和高级项可选。取消后校验旧请求标识失效。隔离配置下新建、改端口、重新读取与删除 Telnet 收藏，标签数保持不变 |
| 拖拽 | benchmarks/hosts.ps1 返回 reordered=true connected=false。window_caption 通过欢迎页及工作台双击最大化还原和侧栏 300 → 410 测试。单次通过不足以排除已知偶发命中问题 |

### 补跑与打包命令

```powershell
$env:FORGETERM_TEST_SFTP_SERVER = 'D:/App/git/Git/usr/lib/ssh/sftp-server.exe'
$env:FORGETERM_TEST_BASH = 'D:/App/git/Git/usr/bin/bash.exe'
$env:PATH += ';D:/App/git/Git/usr/bin'
cargo test --locked --offline -p forge-remote --lib openssh_tests:: -- --ignored --test-threads=1
cargo test --locked --offline --workspace -- --ignored --test-threads=1 'ft_bootstrap::' 'paste::' 'project_launcher_checks_both_physical_roots_before_sending_a_document' 'browser::' --skip openssh_tests --skip loopback
$dest = Join-Path (Split-Path -Parent (Get-Location).Path) 'ForgeTerm-0.14.1-Sessions'
$exe = Join-Path $dest 'ForgeTerm.exe'
$setup = Join-Path $dest 'ForgeTerm-Setup-0.14.1-x64.exe'
$packDir = Join-Path $env:TEMP 'forge-pack-041'
# 此处的 $exe 是上面 release 构建的 forgeterm.exe 的同内容副本。
& ./packaging/build.ps1 -Executable $exe -Iscc "$packDir/iscc/tools/ISCC.exe" -ChineseFile "$packDir/ChineseSimplified.isl" -OutputDir $dest
& ./packaging/verify.ps1 -Setup $setup -Executable $exe -WorkDir $env:TEMP -SmokeTest
$env:FORGETERM_TEST_CAPTION_EXE = $exe
cargo test --locked --offline -p forgeterm --test window_caption -- --ignored --nocapture
& ./benchmarks/hosts.ps1 -Exe $exe
& ./benchmarks/workspace.ps1 -Exe $exe
```

其余七个窗口测试分别用独立的 TEMP、TMP 及尚不存在的 FORGETERM_CONFIG_DIR（临时目录的 hosts-probe-<GUID> 子目录）运行发布版 `--smoke-bridge`、`--smoke-appearance`、`--smoke-settings`、`--smoke-hosts`、`--smoke-editor`、`--smoke-backdrop` 和 `--smoke-motion`。SSH 桥使用本地测试夹具。

本次 motion 的 100 标签切换每种背景 640 个样本，纯色总耗时 P95 为 2444 µs，森林为 2299 µs。排版缓存 30315 次查询中命中 30234 次。空闲采样 510 ms，动画回调 0 次。这些是本次测试程序内部计时，未测显示器呈现延迟，也未复测四秒压力场景。

### 产物与实测范围

- `ForgeTerm-Setup-0.14.1-x64.exe`，11268643 字节，SHA-256 `20E5AA2775340EFA2252D5CA88C061F358878537DE7E303FA369461E2A078217`。
- `ForgeTerm.exe`，32733184 字节，SHA-256 `673E501AADB053B421796138ABAEE5FA4048C84B820A12F48469000576DF42E2`。
- 解包退出 0，拒绝写入非空目录，核对 7 个文件，注册项和快捷方式存在性未变，提取后的程序 smoke 退出 0。没有覆盖安装。
- 未接入 RK3566、CH340 或 CP210x。真实端口友好名、1500000 实际收发、掉电重枚举和 DTR/RTS 电平仍需实机验证。未核验 Linux / macOS 串口驱动，未向用户 SSH 服务器部署程序。另有 11 项带环境或压力条件的忽略测试未运行，包括 100 个真实 ConPTY、稀疏大文件、CSS、ctags、隔离 sshd、rclone、音频和磁盘计时。
