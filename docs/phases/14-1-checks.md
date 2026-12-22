# 0.14.1 四轮复核

2026-12-22，Windows x86_64，分支 `ui-nordlys`。基线为 `0a20741`。参见[前一轮窗口和三台远端代理的记录](14-1-rail-agent.md)。沿用现有依赖和锁文件。四轮只改桌面和终端，远端代理、协议和主机认证策略均未变更。

## 第一轮 · 会话与输入

- 单行字段拒绝多行、不可见控制符或过长输入时，框里仍保留旧值。以前按 Enter 或 Ctrl+S 可能提交旧目标。现在用协议和字段记住拒绝状态，切换焦点或纠正别的字段不能误解锁。纠正原字段、Ctrl+U 或有效的端口及波特率预设可解除。粘贴超过 1 MiB 的内容也先走表单的 1024 字节上限。
- Telnet 保存和连接共用纯校验。旧设备库中历史上允许的无效主机仍可打开修正。保存或删除在途时阻止窗口关闭。SSH 或 Shell 无法创建本地 PTY 时恢复输入，已保存的 SSH 收藏重试不会再次添加。已启动的 SSH 进程自行显示认证或网络错误。
- 测试覆盖旧地址、跨字段切换、旧设备库与真实连接规则。编辑器 smoke 使用注入的 PTY 启动失败和超限粘贴，不会向旧地址连接。
- 修改范围包括 `app/src/{session_dialog,devices,main.rs,input.rs}` 和 `terminal/src/telnet.rs`。

## 第二轮 · 串口与重连

- 串口断线、手动断开和重连成功改变连接代次。HEX 发送和历史重发、快捷命令、粘贴确认均捕获原代次，在最终入队的串口状态锁内核验。旧对话框不能向重新枚举的设备提交。粘贴仍核对括号粘贴模式，HEX 不转换换行。
- 短写、Interrupted 后继续写入前复核连接。保留在途字节预算，断开后到达的旧读结果不交给解析器。等待态可停止重试，重复点击重连不会中断健康连接。操作系统已经接受的字节无法撤销。
- 连续 CR 进度覆盖只占一条屏幕记录，导出仍保留原记录。叠加时间戳时同时逆序遍历接收记录和覆盖记录。使用模拟串口验证断线、短写、迟到读取、重连、过期弹窗和 CR 覆盖，未连接实体 RK3566 或 USB-UART。
- 修改范围包括 `terminal/src/{lib.rs,paste.rs,serial.rs,serial/tests.rs,serial_log.rs}` 以及 `app/src/{serial_tools,serial_tools.rs,connect.rs,board.rs,hub/shortcuts.rs,input.rs,main.rs}`。

## 第三轮 · SSH、代理与 Git

- 区分远端 Git 通道不可用、请求超时、协议无效与项目拒绝。提交读取失败保留错误和重试入口，隐藏文件受限时不显示虚假的干净状态。侧栏状态重试只请求状态，保留正在看的提交和 Diff。
- 满 10000 条的窗口直到有效新页确实放不下才替换。空页、读取失败保留原列表与偏移。用户新选中的详情优先于将要替换当前窗口的旧回复。覆盖稀疏搜索、尾页、失败重试和回包顺序。
- 已失效的编辑器绑定直接返回无会话。仍有绑定时逐一核对主机和会话身份。集成测试交换两个同主机标签再复原，检查关联随原会话移动。现场 112 / 113 的公钥通道、118 的手动密码登录和 v2 代理验证见上一轮文档。118 的后台公钥登录仍受限。此轮未更改远端文件、授权或凭据。
- 修改范围包括 `app/src/{bridge.rs,git.rs,git/actions.rs,git/tests.rs,view/graph.rs,smoke/bridge_smoke.rs,smoke/editor_smoke/graph.rs}`。

## 第四轮 · 界面与性能

- 同名标签的主机、用户、端口和父目录消歧只在身份或顺序变化时执行。窗口宽度变化仅重做裁切和碰撞编号。100 个同名文件、六档宽度逐项比对无缓存输出。每个标签额外保留一份已消歧的短标题，随标签集合更新。
- 会话列表在计算预取范围后才把负坐标转换为行号。完全屏外的 SSH 主机、设备、收藏分组仅保留同高度占位，保留边缘拖动监听。覆盖折叠、筛选、空组、小数位置、两种行高和 100 标签。
- 修改范围包括 `app/src/{view.rs,view/labels.rs,motion.rs,hub/rows.rs,devices/panel.rs,profile_tree/panel.rs}`。
- 调试构建，100 个不同目录下的 main.rs，预热后执行 36 次宽度变化，每轮总耗时以 µs 计。旧代码为 232675、223630、231920，新代码为 11784、12075、11615。仅计标题处理，不含排版、GPUI 绘制、GPU 或显示器呈现。

### 发布程序对照

Windows，1190 × 760，缩放 1，100 标签，每背景、动作各 640 个样本，先测基线再测本版。表格为每轮动作分派加 GPUI 绘制的 P95，单位 µs。测试不含显示器呈现，无法据此推算 GPU 占用或承诺帧率。

| 场景 | 0a20741，Rail | 本版，Checked |
| --- | --- | --- |
| 纯色切换 | 2322 / 2373 / 2465 | 2264 / 2251 / 2301 |
| 森林切换 | 2387 / 2340 / 2259 | 2251 / 2326 / 2274 |
| 纯色滚动 | 1227 / 1296 / 1257 | 1139 / 1190 / 1129 |
| 森林滚动 | 1296 / 1285 / 1294 | 1316 / 1334 / 1159 |

纯色两项在本次机器上三次均低于基线。森林背景滚动两次偏高、一次偏低，不能认定所有场景都有提升。排版缓存命中与查询数为 30138/30218、29952/30032、30150/30230。短空闲窗口 515、513、512 ms 和长空闲窗口 4009、4007、4013 ms 内，三轮各自的工作区通知和渲染计数均为 0。前次记录中切换焦点时出现过额外渲染，仍保留该记录。

各轮使用本地 CMD 的 60 次输入到工作区回显，P95 和 P99 单位 µs。高输出每轮三批，每批 4096 行，20 次并发输入。

| 类型 | 基线 P95 | 本版 P95 | 本版 P99 |
| --- | --- | --- | --- |
| 普通 | 14408 / 15712 / 15376 | 781 / 2026 / 16413 | 16079 / 16246 / 19479 |
| 高输出 | 15653 / 13153 / 15596 | 352 / 371 / 341 | 15204 / 567 / 620 |

普通回显仍有约一帧的抖动。回显包含进程、ConPTY、调度和工作区更新，不能归因于单个组件。未测全链路显示延迟、远程输入延迟、GPU 功耗和 72 小时稳定性。

## 复现和验收

```powershell
$env:TEMP = 'C:/Users/11238/AppData/Local/Temp/eda_work'
$env:TMP = $env:TEMP
$env:CARGO_TARGET_DIR = "$env:TEMP/ft-work/target"
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo test --locked --offline -p forgeterm --bin forgeterm resize_same_name_tabs -- --ignored --nocapture
cargo test --locked --offline -p forge-editor --test large ten_gib_sparse_tail -- --ignored --nocapture
cargo test --locked --offline -p forge-terminal --test sessions -- --ignored --nocapture --test-threads=1
cargo build --release --locked --offline -p forgeterm
$dest = '../ForgeTerm-0.14.1-Checked'
$env:FORGETERM_TEST_CAPTION_EXE = (Resolve-Path "$dest/ForgeTerm.exe").Path
cargo test --locked --offline -p forgeterm --test window_caption -- --ignored --nocapture
```

构建脚本使用本地 Inno Setup 和简体中文语言文件。首次制包先把 release 的 forgeterm.exe 复制到新输出目录命名为 ForgeTerm.exe，再运行以下命令。GUI 测量与临时配置隔离方式见[基线记录](14-1-rail-agent.md)。

```powershell
$packDir = "$env:TEMP/forge-pack-041"
& ./packaging/build.ps1 -Executable "$dest/ForgeTerm.exe" -Iscc "$packDir/iscc/tools/ISCC.exe" -ChineseFile "$packDir/ChineseSimplified.isl" -OutputDir $dest
& ./packaging/verify.ps1 -Setup "$dest/ForgeTerm-Setup-0.14.1-x64.exe" -Executable "$dest/ForgeTerm.exe" -WorkDir $env:TEMP -SmokeTest
```

- 工作区 618 通过，0 失败，30 默认忽略。Clippy 严格检查通过，已修改 Rust 文件的 rustfmt 检查和 git diff --check 通过。Cargo 提示 proc-macro-error2 2.0.1 后续编译器兼容性，MSVC 在链接时提示创建导出文件。
- 30 项默认忽略的 Windows 用例中另外运行 27 项，均通过。含本机 OpenSSH 2 项、SFTP 子系统 10 项、Bash 集成和粘贴及项目启动器 4 项、CSS 语言服务 4 项、窗口标题栏 2 项、100 会话、10 GiB 文件、静音 waveOut、布局存取和标签改宽各 1 项。未提供受信任的 rclone、Universal Ctags 可执行文件或隔离 sshd 配置，相应 3 项未运行。Linux 专用测试不在这 30 项内。
- 实际启动 100 个本机 ConPTY，全部就绪用时 1.190 s。并发算术命令从入队至观察到结果，P50/P95/P99 为 16824/17279/17295 µs，全部退出。10 GiB NTFS 稀疏文件首尾页读取 6.8285 ms，未顺序读取整个文件。
- 使用已有 Git Bash、OpenSSH sftp-server 和 VS Code 自带 CSS 服务及 Node.js。CSS 服务使用独立进程的无文件文档测试，补全首次请求中位数 132274 µs，复用请求 17654 µs。真实 SSH 登录及硬件拔插不在这些本地夹具内。系统调用启动后取消弹窗会阻止迟到结果附着，不能保证操作系统立即中止已开始的连接调用。
- 八组发布版 smoke 通过，覆盖 bridge、appearance、settings、hosts、editor、backdrop、workspace、motion。主机拖动 `reordered=true connected=false`，Git 图 `commits=2 hunks=2`，本地 Bash + SFTP 夹具 `before_confirm=0 folder=true split_right=true cursor=3:5 reuse=true`。Windows 原生标题栏两项测试各连续五轮通过，含 300 → 410 拖动和手柄外快速松开。
- Windows 安装包在仓库同级 `ForgeTerm-0.14.1-Checked/ForgeTerm-Setup-0.14.1-x64.exe`，11282465 字节。SHA-256 为 `E657E95500C03A099693415FD3601B8004D4EE4D6F4B860548EFA699B86C2752`。解包和运行退出码均为 0，校验 7 个文件，非空目录写入被拒绝，注册信息和快捷方式存在性保持不变。未覆盖安装、未重启用户会话。
