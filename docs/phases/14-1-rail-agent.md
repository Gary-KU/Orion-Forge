# ForgeTerm 0.14.1 · 侧栏拖动与 Linux 代理验收

2026-12-22 在 Windows x64 上复核。分支 `ui-nordlys` 的 `f441618` 已保存工作台、六项引擎优化、索引导航和 Git Graph，`b48ca13` 已保存四种会话、设备收藏和专业串口。接手时工作区干净，没有重复提交这两批工作。

## 代码职责

| 文件 | b48ca13 行数 | 本次行数 | 复核结果 |
| --- | ---: | ---: | --- |
| main.rs | 1293 | 1097 | 工作区组装和动作分派。把创建 PTY、绑定 SSH 会话与接收终端事件的实现移到现有 connect.rs |
| view.rs | 1917 | 1320 | 工作区布局和合成。把通用选择器、输入框和提示面板移到 view/dialogs.rs |
| input.rs | 1195 | 1195 | 维持顶层事件路由。新建会话由 session_dialog/actions.rs 优先处理 |
| view/chrome.rs | 1141 | 1141 | 保留侧栏、标签栏与入口组合。设备行在 devices/panel.rs，提交图在 view/graph.rs，泳道在 view/lanes.rs |

未引入新 crate、服务或常驻线程。文件行数只用于说明职责分布，不用作性能指标。侧栏和标签仍是潜在绘制成本，未根据缓存命中率推断整帧瓶颈。

## 侧栏松开事件

原测试按顺序发送按下、移动、松开，间隔各 130 ms。旧发布程序本轮连续五次通过。另加原生测试，按下后直接在原 8 px 手柄之外松开，中间不发移动消息，也不等待下一帧。旧程序两次都在从 300 拖到 410 后的 (350,20) 命中 HTCLIENT，应为 HTCAPTION。未证明历史上带停顿的偶发失败也由同一原因引起。

旧实现等到下一帧才监听手柄外的松开，结束事件没有提交最终横坐标。现在初帧即监听区域外松开，仅在持有拖动状态时消费事件，按抓取偏移和宽度限制提交位置。拖动层避开顶部标题行。保留原命中断言与时序，增加失败阶段、DPI 和窗口尺寸。新用例还会从 410 拖回 300，复查标题和标签可点击。

最终发布程序连续五轮均通过两项 Windows 原生测试。每次用全新的测试窗口，不接管用户的桌面窗口。普通拖动、快速松开、折叠重开、双击最大化及还原均经过检查。

## 动效和空闲

两组探针分别测量约 500 ms 的静止区间与 4 秒空闲。新诊断同时记录 GPUI 实体通知次数、Workspace 的实际 render 次数、动画、语法任务、活动标签、视口、指针和窗口状态。采样期间不强制绘制，不延长既有等待，不改变原断言。通知与实际渲染分别计数，均无法直接换算为 GPU Present 或功耗。

对照为已交付的 Sessions 安装包同源程序与本轮 Rail 发布程序，均为 Windows x64 release，1190×760。先测对照再测本轮。每种背景和动作各做三轮，每轮 100 个标签、640 样本。表内是三次独立 P95，单位为 µs，包含动作分派和 GPUI 绘制，未测显示器呈现延迟。

| 操作 | Sessions | Rail |
| --- | --- | --- |
| 纯色切换 | 2404 / 2307 / 2383 | 2322 / 2373 / 2465 |
| 森林切换 | 2506 / 2500 / 2335 | 2387 / 2340 / 2259 |
| 纯色滚动 | 1311 / 1300 / 1346 | 1227 / 1296 / 1257 |
| 森林滚动 | 1521 / 1318 / 1383 | 1296 / 1285 / 1294 |

新程序三轮均有 80 次排版未命中，查询总数分别为 30229、30260、30167。两版六轮短空闲采样均为 0 次通知且 pending=false。新版三轮实际渲染次数也均为 0。没有复现旧记录的短空闲 pending=true。

4 秒测试使用 `FORGETERM_MOTION_AB=on`，含后续两个本机 CMD /D 窗格的并发回显。前三轮对照为 0 / 0 / 0 次工作区渲染；新版为 0 / 0 / 9，通知数为 0 / 0 / 3。第三轮窗口由活动变为非活动，鼠标位置也变化，采样首尾的动画与语法任务均为零。额外绘制确有发生，不能把这轮视为持续静止状态或归因于应用定时器。


另以新版、旧版、旧版、新版顺序交替复测。四个窗口分别记录 2、0、0、0 次工作区渲染。首个窗口内指针移出，0 次实体通知，采样前后均无待处理动画或语法任务。末轮窗口状态稳定，0 通知、0 渲染。保留异常读数，不根据这组数据改动生产动画策略。

| 窗格回显 P95，µs | 前三轮 | 交替复测中的两轮 |
| --- | --- | --- |
| Sessions 正常 | 15369 / 15422 / 1186 | 1136 / 14077 |
| Rail 正常 | 14408 / 15712 / 15376 | 14871 / 2305 |
| Sessions 并发输出 | 482 / 753 / 366 | 438 / 15683 |
| Rail 并发输出 | 15653 / 13153 / 15596 | 395 / 660 |

每次 60 个键入样本，终点为工作区观察到回显。前三轮新版并发输出长尾偏高，交替复测中两版均能出现 15 ms 左右的长尾。当前证据不足以确认稳定的性能改善或排除回归。尚未对 GPU 呈现与系统调度做因果归因。

## Linux 代理

从 `b48ca13` 构建 `forge-remote-agent` 0.10.0，校验已安装 Rust 1.97.1 的工具链清单后，仅在临时目录解出 x86_64-unknown-linux-musl 标准库，使用随工具链提供的 rust-lld 交叉链接。Cargo 依赖全部离线，未改全局工具链。WSL 的 file 和 readelf 确认 ELF64、x86-64、静态 PIE。二进制 3336144 字节，SHA-256 为 `b268fb2d8eec04c53c571c0b206acfaa1e6177808da9f6533477d9438841ae25`。本次变更仅涉及桌面源码、测试和文档，代理编译输入未变。

三台均已使用现有 known_hosts 中的 ED25519 主机密钥严格验证，复核 SSH 别名、用户、非特权 UID 和 Linux x86_64 架构。安装范围限用户目录 `~/.local/bin/forge-remote-agent`。三处原路径均不存在，实际是首次安装，没有旧文件需要替换或备份。没有调整现有目录权限，也没有修改 SSH 配置或授权公钥。

| 目标 | 正式路径 | 桌面同类的独立 SSH 公钥通道 |
| --- | --- | --- |
| 112 | v2 Git Log、Status、非法分页拒绝和有序符号定义通过 | 直接从 Windows 发帧，响应版本和 ID 匹配，超限请求被拒绝 |
| 113 | 同上 | 同上 |
| 118 | 同上，经用户在本机 OpenSSH 窗口输入密码 | 现有别名的批处理公钥认证被拒绝，桌面后台 Git / 索引尚不可用 |

在每台机器上使用私有暂存目录做独占写入和摘要比对。候选通过后，以同一文件系统硬链接独占发布，若目标已经出现则停止。正式路径再次检验所有权、摘要及模式 0700，重新启动短时 stdio 进程验证，退出时清理候选和隔离夹具。未连接真实工程或执行用户项目脚本。Git 使用临时单提交仓库，核对日志 SHA、状态查询及拒绝 limit=301。ctags 使用隔离 HOME 和自建有序 tags 查询已知符号，未运行仓库提供的工具，未重建用户索引。现有未排序索引仍可回退扫描。

需要停用时，先确认没有进行中的保存或索引操作，核对账号、文件为本人普通文件及摘要与上文相符，之后可将该文件移到同账号下不会覆盖其他文件的私有备份位置。程序按需运行，没有新增启动项或常驻服务。后续版本若目标已有文件，必须先为旧文件建立经校验的独立备份。

## 复验入口

在工作区根目录启动 PowerShell。测试临时目录为 `C:/Users/11238/AppData/Local/Temp/eda_work` 下的独立目录，`CARGO_TARGET_DIR` 固定为 `C:/Users/11238/AppData/Local/Temp/eda_work/ft-work/target`。

```powershell
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo build --release --locked --offline -p forgeterm
$env:FORGETERM_TEST_CAPTION_EXE = "$env:CARGO_TARGET_DIR/release/forgeterm.exe"
cargo test --locked --offline -p forgeterm --test window_caption -- --ignored --nocapture
```

对每轮使用新的 TEMP、TMP 和未创建的 FORGETERM_CONFIG_DIR（该轮临时目录下的 hosts-probe-<GUID>），分别运行发布程序的 `--smoke-motion` 和 `--smoke-motion --motion-compare`，后者设置 `FORGETERM_MOTION_AB=on`。前者记录 100 标签动作分位数和短空闲，后者记录 4 秒空闲和交互、回显。横向比较时须保持程序版本之外的环境一致。

Linux 交叉构建命令如下。将 SYSROOT 指向与 rustc 版本一致、已校验的 musl 标准库组件根目录，末级包含 lib/rustlib，链接器路径由本机工具链给出。

```powershell
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = "$(rustc --print sysroot)/lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = "--sysroot=$SYSROOT -C target-feature=+crt-static -C link-self-contained=yes -C linker-flavor=ld.lld"
cargo build --locked --offline --release --target x86_64-unknown-linux-musl -p forge-remote-agent --bin forge-remote-agent
```

## 构建验收

- 工作区 601 通过，0 失败，29 默认忽略。另运行两项 OpenSSH 和两项 Windows 窗口测试。严格 Clippy 通过。Cargo 提示上游 proc-macro-error2 未来兼容性，链接器输出 MSVC 创建库和导出文件的提示。
- 八组发布程序 smoke（bridge、appearance、settings、hosts、editor、backdrop、motion、workspace）通过。主机拖动排序通过，未发起连接。
- 使用 `packaging/build.ps1` 生成独立安装包，`packaging/verify.ps1 -SmokeTest` 解包和程序退出码均为 0，核验 7 个文件，非空目录拒绝写入，安装注册信息和快捷方式存在性保持不变。
- 安装包位于仓库同级的 `ForgeTerm-0.14.1-Rail/ForgeTerm-Setup-0.14.1-x64.exe`，11264086 字节，SHA-256 为 `281C253FDA4CAE6A3526ED28D1433C31FE1E572FB268DCEDAED07E9D132AA9C0`。未覆盖安装。
