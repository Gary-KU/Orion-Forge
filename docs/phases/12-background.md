# 0.12 实验轮 01 · 背景切换和正文可读性

2026-12-21 · Windows x64 本机实验。实际二进制版本标识仍为 0.11.0，正式归档、安装包和原用户配置均保留。本轮没有发布或修改远端。[实现取舍](../adr/0017-background-preview.md)

## 使用

在设置 → 外观先选「本地图片…」，使用 PNG 或 JPEG。调到喜欢的可见度并应用。重新打开设置，连续切换雾林、峡湾、沙丘，最后一次选择生效。重选已加载风景会保留强度。点击「还原背景」回到本次进设置时的图片和可见度，可继续预览其余设置。Esc 撤销整个设置面板内的改动。

有终端或编辑器时会给背景限制可见度。举例来说，实窗中松墨主题配沙丘，用户选择 35%，首页 35%，正文 16%。设置底部显示两个数值。保留原始图片强度，在十套主题间切换时复用图片。极暗、极亮的局部像素可能让整张图更淡。

## 工程验证

沿用原 Cargo 工作区与离线依赖。在独立目录设置 TEMP、TMP，每次运行 backdrop、hosts、settings 时把 FORGETERM_CONFIG_DIR 指向 TEMP 下不同的全新 hosts-probe-<GUID> 路径。使用本机可信 Git Bash 和 OpenSSH SFTP 子系统，未连接用户主机。

```powershell
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo build --offline --locked --release -p forgeterm
.\ForgeTerm.exe --smoke-backdrop
.\ForgeTerm.exe --smoke-appearance
.\ForgeTerm.exe --smoke-settings
.\ForgeTerm.exe --smoke-hosts
.\ForgeTerm.exe --smoke-editor
.\ForgeTerm.exe --smoke-bridge
.\ForgeTerm.exe --smoke-sftp
```

格式、Clippy、Release 构建通过。工作区常规测试 276 通过、0 失败、17 项按默认标记忽略，未在本轮另启。Release 增量环境构建用时 1 分 08 秒。原有 proc-macro-error2 的 Cargo 未来兼容性警告仍存在。七组 Release 冒烟全部返回 0。新增测试使用独立 PNG 夹具，确认 10 套主题下 Arc 不变、35% 强度继承、三次快速切换、恢复图片、取消、应用重读与清理。GUI 调用实际加载和保存方法，没有操作系统文件选择器的自动化。已有 JPEG、破损文件和过大图像单测继续通过。真实 SSH 主机与跨平台渲染未复测。

```text
backdrop: png=true themes=10 same_arc=true strength=35 burst=0,1,2 latest=2 repeat_reused=true original_restored=true cancel_rollback=true apply_reload=true saved_preset_reused=true cleanup=true
links: pty_diagnostic=true hover=true ctrl_click=3:9 reused=true
ft: before_confirm=0 folder=true split_right=true cursor=3:5 reuse=true focus=true tab=true sftp_connections=1
```

## 性能复测

```powershell
pwsh -File benchmarks/density.ps1 -Exe <实验版> -Baseline <归档的0.11.0> -Rounds 5
```

重复两批，共 10 对，两版本交替先后。1190 × 760 逻辑像素，缩放 1.0。每次进程在 12、100 个标签下分别跳转 140 次并驱动窗口绘制，前 20 次预热，每档留下 120 次样本。两版本切回侧栏后都能看到第 100 项。这里测的是切换并调用 GPUI draw 的耗时，不含显示器呈现时间。新旧版本列均为每轮对应分位数的中位数，配对变化先在同一轮内算相对差，再对 10 个百分比取中位数。

| 标签 | 指标 | 0.11.0 μs | 实验版 μs | 配对变化 | 实验版更快 |
|---:|---|---:|---:|---:|---:|
| 12 | P50 | 1080 | 1054 | -2.0% | 6/10 |
| 12 | P95 | 1878 | 1869.5 | -1.2% | 6/10 |
| 12 | P99 | 2110.5 | 2154 | 0.9% | 5/10 |
| 100 | P50 | 2842 | 2421.5 | -1.8% | 6/10 |
| 100 | P95 | 3834 | 3770 | 0.8% | 5/10 |
| 100 | P99 | 4884.5 | 4607 | 1.1% | 4/10 |

两批绝对数值波动较大，100 标签的 P99 有 6 对稍慢。各分位数的配对中位变化在 ±2% 内。现有数据不足以宣称整体加速。重复选择预设避免再次构图由同一 Arc 身份断言验证。其 GPU 上传量与实际显存未单独测量。下一轮针对加载期间的取消与大幅 JPEG 预览做延迟和资源回归，继续跟踪滚动尾延迟。

## 文件

- 图片载入、合成上限与失焦文字在 `crates/app/src/backdrop.rs`、`backdrop/contrast.rs`、`theme.rs`。
- 预览状态、恢复操作和实际透明度显示在 `appearance.rs`、`view/gallery.rs`、`view.rs`。
- 隔离窗口验证在 `main.rs`、`smoke.rs`、`smoke/appearance_smoke.rs`。
- 日志与两批原始 CSV 在实验归档 verification 目录，文件名为 density.csv 和 density-repeat.csv。
