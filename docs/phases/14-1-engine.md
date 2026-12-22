# ForgeTerm 0.14.1 六项底层优化

2026-12-22，Windows x64，分支 `ui-nordlys`。保留原交互修订和版本号。安装包放在工程旁的 `ForgeTerm-0.14.1-Engine` 目录。旧交付目录 `ForgeTerm-0.14.1-Ergonomic` 保留供对照。没有执行真实安装、更新远端主机或重建用户索引。

## 变更范围与边界

以下为相对前一轮交互修订新增或修改的文件。表内源码路径相对各 crate 的 `src/`。

| 模块 | 实现与验证 | 文件 |
| --- | --- | --- |
| 远端符号 | 4 MiB 分段排序、归并并原子发布，保留原锁和权限校验。对声明按字节排序的索引在已打开的同一个文件上二分定位首条记录，向后收集同名项。旧索引、折叠排序和未排序头走顺序扫描。ASCII 模糊比较不分配候选小写字符串，Unicode 仍保留原有小写规则。 | remote-agent 的 `tags.rs`、`tags/{cache,sorted,tests}.rs` |
| SFTP | 以完整目标字符串区分账号、主机及端口。每个读取会话上限 4 个子系统，满池先校验目标，再关闭最久未用的子系统并发起握手。各自闲置 60 秒回收，空池不轮询。被动跟随只能用已有连接。协议或传输失败只丢弃当前通道，显式断开清空全池。 | remote 的 `browser/session.rs`、`browser/session/{tests,project}.rs`、`browser/session/project/{log,tests}.rs`，app 的 `files.rs` |
| 串口 | 后台枚举、去重和自然排序，允许手填 COM1–COM4096。点选保留原波特率，空输入预填 115200，回车后才打开。8N1，DTR/RTS 禁用。读写断开后约 500 ms 重试原 COM 号和波特率，重试等待每 100 ms 检查关闭。保留屏幕与记录，清掉未发字节和未完成的 ANSI 解码状态。测试覆盖 Win32 995 与正常空闲超时的区别。 | terminal 的 `lib.rs`、`serial.rs`、`paste.rs`、`serial_log.rs`、`serial_log/tests.rs`，app 的 `serial_picker.rs`、`main.rs`、`input.rs`、`view.rs`、`smoke/editor_smoke.rs` |
| 文字排版 | 窗口独享 256 组、每组 4 项的 ShapedLine 缓存。按借用文本、字体、字号、行高及前景色验证，DPI 变化清空，超过 512 字节的片段直接排版。保留原有字素切分、列锚点和 ASCII 定宽策略。覆盖中英文、组合字符、Emoji、碰撞替换及缩放。 | app 的 `view/shapes.rs`、`view.rs`、`main.rs`、`view/gallery/typography.rs`、`smoke/motion_smoke.rs` |
| 语言服务 | 单槽信箱用同一把锁交接等待和执行状态。新任务标记取消运行中的请求，替换排队请求并关闭旧回复通道。连续四次提交只执行首尾两项。空闲 60 秒后重置两个服务，再阻塞等候新请求。回收测试用缩短的等待时间。 | app 的 `language.rs` |
| 北欧天气 | 按列预计算极光边缘及两条丝带。每个窗口最多一个贴图生成任务，GPUI 后台执行器生成像素。完成后按种子、天气类型和明暗状态校对，替换、过期和销毁走 drop_image。夜景用一位标记每个天空像素。将读取本地小时放在桌面端的 landscape.rs，Windows 使用 GetLocalTime，Unix 使用 localtime_r，独立画册编译器仍可直接包含 north.rs。 | app 的 `weather.rs`、`landscape.rs`、`landscape/north.rs`、`main.rs`、`smoke/motion_smoke.rs`，`crates/app/Cargo.toml` 与 `Cargo.lock` 仅增加 Unix 端对已锁定 libc 的直接依赖 |

安装 Windows 客户端不会替换服务器上的 Linux 代理。部署新代理并重新构建一次模块索引才能让原来无序的索引启用二分。未给旧索引伪造排序标记。仍由原 SSH 标签和项目物理根授权。SFTP 新修订要求独占暂存、硬链接和路径核对。OSC 52 仍禁用。没有改动凭据、文件锁或用户配置。

## 实测范围

### 索引与天气

- 65,536 条倒序符号经分段归并，五组查询覆盖首尾、同名 129 项取前 100、近似前缀和未命中。与同内容无头文件扫描结果一致。二分调用 22–26 次 read 与 18–26 次 seek，读取 53,741–106,496 字节。全扫含头探测调用 152 次 read 与 1 次 seek，读取 9,823,390 字节。这些数字统计 File 接口调用，不能直接推算磁盘耗时。另测了超长 UTF-8 行、CRLF 和末行无换行。
- 在同机提取前后版本的像素函数，以 rustc -O、固定种子 42、每种模式 11 次独立测量。深色极光生成中位耗时 56.039 → 40.977 ms，浅色 50.691 → 40.337 ms。深色云层 11.190 → 11.299 ms，浅色 11.210 → 10.602 ms。四组原始像素 SHA-256 前后一致。贴图生成现已异步执行。
- 1920 × 1080 峡湾图有 697 行天空，遮挡标记从 5,352,960 字节降至 167,280 字节。遮挡按实际绘制位置更新，山色与天空相同时也能判断。
- 三轮新版窗口测到调度极光任务的首帧绘制记录耗时 1.589–4.166 ms，贴图就绪约 41–46 ms（含轮询等待）。已检查替换和减少动效后的旧图片强引用释放。未测显存驻留量、GPU 提交峰值及显示器呈现时间，无法据此保证零卡顿。

### 100 标签工作负载

旧版交互修订与本轮 Release 交替执行三轮。窗口 1190 × 760，缩放 100%，每种负载预热 32 次、记录 640 次。下列单位为毫秒，取三轮各分位数的中位数。计时覆盖 GPUI 的绘制命令记录，不含显示器呈现。

| 负载 | 旧版 P50 / P95 / P99 | 新版 P50 / P95 / P99 |
| --- | --- | --- |
| 纯色切换 | 1.736 / 2.549 / 3.304 | 1.723 / 2.670 / 3.204 |
| 纯色滚动 | 0.899 / 1.260 / 1.550 | 0.965 / 1.408 / 1.920 |
| 雾林切换 | 1.729 / 2.421 / 3.261 | 1.711 / 2.622 / 3.433 |
| 雾林滚动 | 0.917 / 1.357 / 1.810 | 0.960 / 1.461 / 1.920 |

三轮新版分别命中 30,187 / 30,268、30,099 / 30,180 和 29,985 / 30,066 次排版查询。合成文档高度重复，不能外推为实际工程命中率。切换 P50 略降，四种场景 P95 均有上升，尚不能认定整帧更快。该场景包含侧栏布局、标签变化和语法任务。六次空闲观测均为 0 次通知，没有待处理工作。

### 双终端和较长文档

在独立的 `--smoke-motion --motion-compare` 中设置 `FORGETERM_MOTION_AB=on`，依次运行新版、旧版、旧版、新版，再交换运行顺序。先用每个文档 40 行的 100 标签工作区测量 4 秒空闲，再在两个本地 CMD /D 窗格测量回显。其中一个窗格每轮输出 4,096 行，另一个窗格逐个输入可打印字符。只计入在并发输出结束前收到的回显。以下单位为毫秒，每格按每个版本的实际运行顺序列出四次读数。

| 负载 | 旧版 | 新版 |
| --- | --- | --- |
| 高输出下键入到工作区可见 P50 | 0.194 / 0.182 / 0.210 / 0.171 | 0.187 / 0.200 / 0.188 / 0.179 |
| 同上 P95 | 0.438 / 0.547 / 15.587 / 0.629 | 0.439 / 14.773 / 0.880 / 16.332 |
| 正常回显 P95 | 14.436 / 14.166 / 15.098 / 15.387 | 14.212 / 15.176 / 1.140 / 15.116 |
| 输出至末行 P50 | 332.752 / 334.870 / 327.294 / 341.503 | 336.812 / 339.211 / 337.389 / 352.927 |
| 4 秒空闲工作区绘制次数 | 0 / 0 / 4 / 0 | 0 / 0 / 14 / 13 |

每轮高输出下键入样本为 57–60 个。新旧两版都出现过约 15–16 ms 的尾延迟，新版在高输出时四轮中出现两次。新版本中两次空闲窗口也有绘制。当前探针不能区分操作系统窗口事件与应用主动重绘，数据不支持断言输入延迟、空闲开销或整体渲染性能已改善。后续应在排除外部输入的环境中配合逐帧跟踪确认来源。

## 验收与复测

仓库根目录为 `outputs/ForgeTerm`。本机使用 Windows PowerShell 7，TEMP 与 TMP 指向 `%LOCALAPPDATA%\Temp\eda_work`。所有构建命令使用已锁定依赖和离线缓存。

```powershell
$env:CARGO_TARGET_DIR = 'C:\Users\11238\AppData\Local\Temp\eda_work\ft-work\target'
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo test --locked --offline -p forge-remote-agent --lib tags:: -- --nocapture
cargo build --release --locked --offline -p forgeterm
```

常规测试最终 537 通过、0 失败、28 忽略。额外单独运行 17 项，其中 10 项使用本地 OpenSSH SFTP 子系统，4 项使用本机 Bash，2 项使用 Windows OpenSSH 选项检查及回环握手，1 项为 Windows 原生标题栏与侧栏拖动。共 554 项通过，11 项未运行。Clippy 拒绝警告模式通过，无本项目 Clippy 诊断。MSVC 输出创建导入库消息，被 Rust 记为 linker_messages 警告。Cargo 提示第三方 proc-macro-error2 2.0.1 存在未来兼容性问题。

```powershell
$env:FORGETERM_TEST_SFTP_SERVER = 'D:\App\git\Git\usr\lib\ssh\sftp-server.exe'
$env:FORGETERM_TEST_BASH = 'D:\App\git\Git\usr\bin\bash.exe'
$env:Path += ';D:\App\git\Git\usr\bin'
cargo test --locked --offline --workspace -- --ignored --test-threads=1 'ft_bootstrap::' 'paste::' 'project_launcher_checks_both_physical_roots_before_sending_a_document' 'browser::' --skip openssh_tests --skip loopback
cargo test --locked --offline -p forge-remote --lib openssh_tests:: -- --ignored --test-threads=1
$env:FORGETERM_TEST_CAPTION_EXE = (Resolve-Path '../ForgeTerm-0.14.1-Engine/ForgeTerm.exe').Path
cargo test --locked --offline -p forgeterm --test window_caption -- --ignored --nocapture
```

Release 原生探针 `--smoke-bridge`、`--smoke-appearance`、`--smoke-settings`、`--smoke-hosts`、`--smoke-editor`、`--smoke-backdrop`、`--smoke-motion`、`benchmarks/workspace.ps1` 均完成。另跑了 `benchmarks/hosts.ps1`，模拟拖动主机没有触发连接。桥接场景在隔离目录验证了连续两次 `ft msm`、跨主机和越界拒绝、保存冲突保护与相同主机不同会话的权限隔离。串口面板以模拟列表验证点选、空列表、无效输入。双根 SFTP 测试中断一条本地子系统，另一条继续正常读取。

有两次单独的探针失败。Windows 标题栏测试第一次在侧栏模拟拖动后命中 (350, 20) 返回 HTCLIENT，预期 HTCAPTION。同一二进制随后连续三次通过。额外一轮动效压力对比在 514 ms 空闲观测中记录了 9 次通知和 pending=true，触发断言退出。随后完整三轮对比通过。未改动这两处断言，未定位到稳定复现条件。

未运行的 11 项涉及外部 Universal Ctags、受信 SSH 测试服务、rclone、CSS 语言服务器、NTFS 稀疏大文件、100 个真实 ConPTY、音频设备和额外磁盘计时。只安装了 Windows Rust 目标。未在 Linux 或 macOS 测试本地时区，未实测真实远端、USB-UART 拔插和控制线瞬态。COM 号变化需要手动选择新端口。

## 安装包

```powershell
$out = (Resolve-Path '../ForgeTerm-0.14.1-Engine').Path
$exe = Join-Path $out 'ForgeTerm.exe'
$tools = Join-Path $env:TEMP 'forge-pack-041'
Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR/release/forgeterm.exe" -Destination $exe
& ./packaging/build.ps1 -Executable $exe -Iscc "$tools/iscc/tools/ISCC.exe" -ChineseFile "$tools/ChineseSimplified.isl" -OutputDir $out
& ./packaging/verify.ps1 -Setup "$out/ForgeTerm-Setup-0.14.1-x64.exe" -Executable $exe -WorkDir $env:TEMP -SmokeTest
```

| 产物 | 字节 | SHA-256 |
| --- | ---: | --- |
| ForgeTerm-Setup-0.14.1-x64.exe | 10,989,029 | `86F7365D83951ECF6A97B8A65F956D0B239732B7EC3795C725A5432F05818135` |
| ForgeTerm.exe | 31,712,768 | `D68AC440E15F95135E86F42EF0F6C49EB0F5D34AF2B77390AE901A22983F2902` |

Inno Setup 编译成功。隔离解包退出码 0，核对 7 个文件，拒绝写入非空目录，解包后的程序启动检查退出码 0。注册项和快捷方式的存在状态未变。
