# 0.12 实验轮 02 · 停止换图和大图验证

2026-12-21 · Windows x64 本地实验，二进制仍标识为 0.11.0。未覆盖旧包、安装程序或用户设置。沿用[上一轮](12-background.md)的十套主题、图像缓存和正文阅读保护。[ADR 0018](../adr/0018-preview-queue.md)记录队列与取消边界。

## 体验路径

1. 打开设置 → 外观，选择一张本地 PNG 和合适的可见度，点击应用。
2. 重新打开设置，切换主题，再选一张大幅 JPEG。正在准备背景时点击底部的「停止加载」可以保留先前的图、刚选的主题和可见度。「取消」或 Esc 仍放弃整个设置面板的改动。小图可能快到看不到停止按钮。
3. 快速交替选图、选风景或切回纯色，最后一次选择生效。选中损坏的图片时，错误提示出现在面板底部，原预览仍保留。再次选择同一路径会重新读取。
4. 关闭窗口被未保存的编辑器文档拦截时，会回滚未应用的外观设置并定位到该文档。可以立即重开设置。

## 改动和验证

- `crates/app/src/appearance.rs`、`appearance/preview.rs` 管理选择器和单个在途任务。`view/gallery.rs` 提供停止操作。`main.rs` 修复关窗被拦截后预览状态滞留。
- `backdrop.rs`、`backdrop/tests.rs`、`landscape.rs` 在文件读取、图像准备和风景生成过程中检查取消。使用归档 01 的风景生成器和当前版本同机逐字节对比，三张 1920 × 1080 的 RGBA 图片每张 8,294,400 字节，全部一致。独立验证程序、命令和结果见 pixels.log。
- `smoke/appearance_smoke.rs` 从选择器返回路径之后的正式异步入口测试。新增 4K JPEG、替换 PNG、损坏 JPEG、停止、关闭被拦截和重新进入。`benchmarks/backdrop.ps1` 记录延迟及进程内存。无依赖和配置格式变化。

```powershell
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo build --offline --locked --release -p forgeterm
```

常规测试 **282 通过、0 失败、17 忽略**。忽略项为显式磁盘/百会话压力和需独立环境的 SSH、SFTP、语言服务等测试，逐项原因见 test.log。格式、Clippy 和 Release 构建均退出 0。复用构建缓存，Release 用时 1 分 03 秒。保留原有 MSVC 链接器消息和 proc-macro-error2 2.0.1 未来兼容性提示。

在隔离 TEMP 和 TMP 下使用全新的 FORGETERM_CONFIG_DIR。backdrop、settings、hosts 各用独立的 hosts-probe-<GUID> 目录。本机 Git Bash 和 OpenSSH SFTP 子系统用于测试，无用户服务器访问。Release 窗口分别启动下列七项，全部退出 0。debug 也跑过 backdrop。

```text
forgeterm.exe --smoke-backdrop exit=0
forgeterm.exe --smoke-settings exit=0
forgeterm.exe --smoke-hosts exit=0
forgeterm.exe --smoke-appearance exit=0
forgeterm.exe --smoke-editor exit=0
forgeterm.exe --smoke-bridge exit=0
forgeterm.exe --smoke-sftp exit=0
backdrop: JPEG 3840x2160 -> 2560x1440 request_to_idle=115.8 ms (includes 10 ms polling, not GPU timing)
backdrop: stop_preserves_edits=true close_rollback=true png=true async_files=true cancel_inflight=true reselect=true invalid_kept=true themes=10 same_arc=true strength=35 burst=0,1,2 latest=2 repeat_reused=true original_restored=true cancel_rollback=true apply_reload=true saved_preset_reused=true cleanup=true
ft: before_confirm=0 folder=true split_right=true cursor=3:5 reuse=true focus=true tab=true sftp_connections=1
```

通过 GPUI 窗口验证设置状态和切换，调用未保存文档的关窗拦截分支。未模拟点击系统文件对话框或系统关闭按钮。忙时取消的窗口测试覆盖回调前撤销，不保证此时编解码器已经开始执行。单测单独验证文件读取和像素循环中途退出。同步解码和缩放调用仍可能延迟下一张图。

## 测量

```powershell
& ./benchmarks/backdrop.ps1 -Exe $candidate -Rounds 7
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab01 -Rounds 5
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab01 -Rounds 5
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab01 -Rounds 10
```

7 次独立 Release 进程使用同一算法生成 3840 × 2160 渐变 JPEG，缓存尺寸均为 2560 × 1440。从提交路径到观察到预览就绪，耗时中位数 **116.4 ms**，范围 106.8–159.4 ms。包括 10 ms 间隔的就绪轮询，排除夹具生成和显式 draw，未测 GPU 呈现。上一轮没有同口径数据，这次建立基线。

以约 40 ms 间隔读取进程计数器，观测到的工作集峰值中位数 140.18 MiB，私有内存采样最大值中位数 155.96 MiB。范围分别为 140.08–140.38、155.67–164.33 MiB。包括启动、窗口、测试图生成和全部预览步骤，不能据此推算单次解码增量、空载占用或显存。

12、100 标签测试沿用 1190 × 760 窗口、缩放 1.0。每档预热 20 次，取 120 次切换及调用 GPUI draw 的样本。前两批 10 对中，100 标签 P95 配对变化为 +3.13%，追加 10 对复查。以下为全部 20 对。版本列取每轮分位数的中位数，配对变化先在同轮计算相对差再取中位数。所有进程切回会话分区后第 100 项均可见。

| 标签数 | 指标 | 01 μs | 02 μs | 配对变化 | 02 更慢 |
|---:|---|---:|---:|---:|---:|
| 12 | P50 | 955.5 | 943.5 | −1.18% | 8/20 |
| 12 | P95 | 1581.5 | 1452.5 | −1.57% | 9/20 |
| 12 | P99 | 1846 | 1723.5 | −4.27% | 8/20 |
| 100 | P50 | 1992 | 1960.5 | −2.43% | 8/20 |
| 100 | P95 | 2852 | 2922.5 | +3.13% | 11/20 |
| 100 | P99 | 3333 | 3440.5 | +0.64% | 11/20 |

100 标签的尾延迟仍有波动，不能宣称整体加速。下一轮重点检查密集标签和侧栏每帧的文字分配、不可见按钮创建，并使用相同测试做对照。原始记录在本轮归档的 verification 目录下，含 backdrop.csv、density.csv、density-repeat.csv、density-confirm.csv 和构建、测试及运行日志。
