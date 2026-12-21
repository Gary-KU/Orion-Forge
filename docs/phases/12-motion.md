# 0.12 实验轮 04 · 快速切换、阻尼与密集侧栏

2026-12-21 · Windows x64 本机实验，二进制版本标识仍为 0.11.0。[设计依据](../adr/0020-motion.md) · [上一轮](12-captions.md)

## 可以直接复核的变化

在同一窗口打开多份文档，让标签超过横向容纳范围。收起侧栏，用会话切换器从第一项跳到末项再跳回，观察激活项下方的短线。快速连续切换相邻项仍有滑动过渡。主动用滚轮浏览其他标签时，当前项可以离开视口。侧栏滚动时，序号右对齐，跨越两位数和三位数的图标不再横跳。

在 1190 × 760、缩放 1.0 的 GPUI 测试窗口中，收起侧栏后标签区域宽 966 px。下面是两个版本首帧从绘制状态计算的实际标记范围，按索引 0 到 99 及反向测量。

| 切换方向 | 03 版左端到右端 | 04 版左端到右端 |
|---|---:|---:|
| 第 1 项 → 第 100 项 | 978–1002 px | 889–913 px |
| 第 100 项 → 第 1 项 | −85 至 −61 px | 4–28 px |

```text
marker: from=0 to=99 left=889 width=24 strip=966 visible=true
marker: from=99 to=0 left=4 width=24 strip=966 visible=true
motion: idle_ms=510 callbacks=0 pending=false
```

## 实现和验证

- `crates/app/src/motion.rs` 限制激活项和短线的落后距离。修复微小像素输入频繁重置速度的问题。新增首帧、连续逐项切换、手动浏览、像素跟随及反转测试，包含行滚轮和像素事件。60、120、144、240 Hz 使用模拟时钟。
- `crates/app/src/view/chrome.rs` 合并会话序号和类型图标的绘制。标题和交互仍由每行处理。
- `crates/app/src/smoke.rs`、`smoke/appearance_smoke.rs`、`smoke/motion_smoke.rs` 增加独立长序列测试。`benchmarks/motion.ps1` 对齐两版窗口条件、样本数和检查结果。
- 原有外观、设置、主机管理、编辑器、远程联动和 SFTP 通过本地隔离测试。使用可信 Git Bash 和 OpenSSH 的本机 SFTP 子系统，未连接用户主机。没有修改旧归档、安装程序或用户配置。

```powershell
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo build --offline --locked --release -p forgeterm
```

工作区常规测试 **288 通过、0 失败、17 忽略**。其中应用测试 122 通过。默认忽略的压力、真实 SSH、语言服务器等专项环境测试见 test.log。格式、Clippy、Release 构建通过，复用缓存构建用时 1 分 03 秒。保留已有的链接器输出和 proc-macro-error2 2.0.1 未来兼容性警告。

```text
test motion::tests::first_frame_and_rapid_switches_keep_the_marker_in_view ... ok
test motion::tests::small_pixel_deltas_follow_consistently_across_refresh_rates ... ok
test result: ok. 122 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 2.33s
Finished `release` profile [optimized] target(s) in 1m 03s
forgeterm.exe --smoke-appearance exit=0
forgeterm.exe --smoke-backdrop exit=0
forgeterm.exe --smoke-bridge exit=0
forgeterm.exe --smoke-editor exit=0
forgeterm.exe --smoke-hosts exit=0
forgeterm.exe --smoke-settings exit=0
forgeterm.exe --smoke-sftp exit=0
```

## 复现方式

原 03 版没有长序列探针。复测时把 03 实验归档中的源码解压到隔离目录，将本轮 verification/03-probe-overlay.zip 的四个文件覆盖到**隔离副本**，使用上面的 Release 命令构建，得到 $lab03Probe。原有短序列仍以 03 归档内未经修改的可执行文件 $lab03 为基线。$candidate 指向 04 版 Release。测试脚本使用独立的临时配置，不读取个人会话。

```powershell
& ./benchmarks/motion.ps1 -Exe $candidate -Baseline $lab03Probe -Rounds 6
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab03 -Rounds 10
```

第一次构建探针时每 160 步反向、每步 18 px，总行程 2880 px，最小位置仍为 38 px，未覆盖滚动顶部，触发了探针断言。两版正式测量统一改为每步 24 px，并要求实际到达上下边缘 7 px 以内。失败的首轮未计入统计。

长序列每进程在 100 个文档下组合测试两种背景与两种操作。使用松墨主题，纯色和雾林使用同一组文档。每种组合预热 32 次，再测 640 次。选择按步长 37 跳转，滚动注入精细像素事件。每 32 步让出前台执行机会，等待时间在计时区间外。动作包含工作区更新，绘制包含 GPUI 布局和绘制调用。合计从动作前直接计到绘制返回。没有测显示器呈现延迟、用户输入设备、真实刷新率或 GPU 占用。

### 100 个标签的长序列

六轮成对交替先后。各版本数据为每轮分位数的中位数，配对变化为每轮相对变化的中位数。每个进程四种负载，两个版本共 30,720 个正式样本。

| 操作与背景 | 03 合计 P50 / P95 / P99（μs） | 04 合计 P50 / P95 / P99（μs） | 配对变化 P50 / P95 / P99 |
|---|---:|---:|---:|
| 切换 · 纯色 | 1917 / 3070 / 4077.5 | 1865.5 / 2920 / 3779.5 | −2.29% / −6.76% / −13.63% |
| 滚动 · 纯色 | 1001 / 1667.5 / 2198 | 899.5 / 1519 / 1969 | −10.29% / −10.32% / −11.73% |
| 切换 · 雾林 | 1956.5 / 2996.5 / 4000.5 | 1861.5 / 2862 / 3730 | −5.22% / −3.66% / −9.23% |
| 滚动 · 雾林 | 1020.5 / 1731.5 / 2193 | 903 / 1507 / 1940.5 | −12.03% / −14.62% / −9.90% |

| 操作与背景 | 动作 P95，03 → 04（ns） | 绘制 P95，03 → 04（μs） | 04 合计 P95 更慢 |
|---|---:|---:|---:|
| 切换 · 纯色 | 3250 → 3450 | 3065.5 → 2917.5 | 2/6 |
| 滚动 · 纯色 | 900 → 900 | 1666.5 → 1517.5 | 1/6 |
| 切换 · 雾林 | 3400 → 3550 | 2995.5 → 2859.5 | 2/6 |
| 滚动 · 雾林 | 900 → 800 | 1731.5 → 1506.5 | 1/6 |

两种背景下，滚动合计 P50 在六对中均降低。选择动作自身的 P95 增加 150–200 ns，合计改善主要出现在绘制阶段。调整了运动与布局两部分，本轮没有分别估计各自的独立贡献。样本来自本机窗口，不能推广为全平台加速承诺。

每进程收敛后再静置观察一次，共十二个 500–514 ms 窗口。工作区实体通知均为零，观察结束时没有待处理的阻尼动画或语法任务。没有测量整机空闲 CPU、进程唤醒或实际屏幕帧数。每个进程前后各跳一次，03 版的标记可见 0/12，04 版为 12/12。

### 原有短序列

原始 03 与 04 交替运行十对，各档每进程 120 次样本。所有进程返回侧栏后第 100 项仍可见。

| 标签数 | 03 合计 P50 / P95 / P99（μs） | 04 合计 P50 / P95 / P99（μs） | 配对变化 P50 / P95 / P99 |
|---:|---:|---:|---:|
| 12 | 962 / 1515 / 1849 | 895.5 / 1299.5 / 1528.5 | −6.41% / −17.36% / −19.23% |
| 100 | 1897 / 2925 / 3420.5 | 1841 / 2910.5 / 3278 | −3.73% / −0.52% / −2.36% |

### 界面和交互检查

两版均以 `--smoke-appearance --inspect` 采集七张窗口截图。外观、工作区、快捷键、首页四张完全一致。常规标签、极简标签、切换器三张各有 4728 个像素变化，均位于侧栏已打开列表内，横坐标 20 至 162，纵坐标 176 至 508。新序号与图标列使部分文字位置有约 1 px 的变化。另用 `benchmarks/hosts.ps1` 向独立测试窗口发送鼠标事件，确认 SSH 列表能拖动、重新载入顺序，且未发起连接。

```text
drag: x=22 from=564 to=284
drag: reordered=true connected=false
```

本轮归档的 verification 内含 motion.csv、density.csv、lab03-probe.log、release-motion.log、gallery.log、screens.log、host-drag.log 及编译、测试、冒烟记录。screens 目录保存本轮七张测试窗口截图。下一轮重点验证普通 Windows 行滚轮在连续反向、高密度列表与缩放下的行为，补测多位序号和字体回退。
