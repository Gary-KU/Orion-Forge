# 0.12 实验轮 03 · 多会话标题复用

2026-12-21 · Windows x64 本机实验，继续使用 0.11.0 的版本标识。未安装、未推送、未覆盖原包。承接[停止换图和大图验证](12-preview.md)，取舍见 [ADR 0019](../adr/0019-shared-captions.md)。

## 改动与体验

在同一个窗口打开多份同名文件，切换会话、拉伸窗口，观察顶部和侧栏保留下来的路径差异。切回工作区时原有的活动条、编号、侧栏位置和关闭方式保留。只改了绘制前的文字和元素准备。

- `crates/app/src/view.rs` 保留共享的缩写标题及编号，仅宽度变化时只重算顶部的缩写。文件名、完整路径、目标地址、排列变化会刷新两处标题。
- `crates/app/src/view/chrome.rs` 复用标题及序号，并只在满足显示条件时构建关闭按钮。
- `crates/app/src/view/labels.rs` 增加缓存共享、失效与编号边界测试。

## 验证

```powershell
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo build --offline --locked --release -p forgeterm
```

```text
test view::labels::tests::shared_captions_follow_width_path_order_and_count ... ok
test result: ok. 117 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 2.29s
Finished `release` profile [optimized] target(s) in 1m 05s
forgeterm.exe --smoke-appearance exit=0
forgeterm.exe --smoke-backdrop exit=0
forgeterm.exe --smoke-bridge exit=0
forgeterm.exe --smoke-editor exit=0
forgeterm.exe --smoke-hosts exit=0
forgeterm.exe --smoke-settings exit=0
forgeterm.exe --smoke-sftp exit=0
```

117 项为桌面应用测试。整个工作区合计 **283 通过、0 失败、17 忽略**。默认跳过的独立环境与压力测试仍未执行，详见 test.log。格式、Clippy、Release 编译和上述七项冒烟均返回 0。沿用上一轮隔离配置、本地 Git Bash 和 SFTP 子系统。没有连接用户服务器。构建环境仍报告链接器输出及 proc-macro-error2 2.0.1 的未来兼容性警告。

两版各运行一次 `--smoke-appearance --inspect`。对测试进程的 1190 × 760 客户区使用 PrintWindow 采集。外观、工作区、快捷键、首页、常规标签、极简标签、切换器共七张截图逐一对比，PNG 文件 SHA-256 均相同。归档 screens 保存 03 的截图，verification/gallery.log 保存双方摘要。该结果仅涉及本机这些稳定帧。

## 密集会话回归

```powershell
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab02 -Rounds 10
& ./benchmarks/density.ps1 -Exe $candidate -Baseline $lab02 -Rounds 10
```

两批 20 对交替先后。每个进程分别在 12、100 个标签下预热 20 次、采样 120 次，窗口 1190 × 760、缩放 1.0。每一轮均验证返回侧栏后第 100 项仍可见。版本列为每轮对应分位数的中位数，配对变化先在同轮计算相对差再取中位数。测试涵盖选择和驱动 GPUI 绘制，不含最终屏幕呈现。

| 标签 | 指标 | 02 μs | 03 μs | 配对变化 | 03 更慢 |
|---:|---|---:|---:|---:|---:|
| 12 | P50 | 946.5 | 947.5 | −1.06% | 6/20 |
| 12 | P95 | 1451.5 | 1451 | −0.31% | 9/20 |
| 12 | P99 | 1706.5 | 1752.5 | −4.85% | 7/20 |
| 100 | P50 | 1940 | 1967 | +0.55% | 11/20 |
| 100 | P95 | 2888 | 2860.5 | −1.36% | 9/20 |
| 100 | P99 | 3435 | 3381 | +4.07% | 11/20 |

保留可由代码和测试确认的文字共享、按需创建按钮。100 标签的 P95 略降，P99 配对变化仍有 +4.07%，11 对变慢。两列独立中位数和配对变化的方向可能不一致，不能据此认定整机加速。原始结果在 verification/density.csv 和 density-repeat.csv。当前基准的 120 个样本中 P99 取第 119 个，容易受单次抖动影响。下一轮将保留此基准，并单独测量长序列的选择耗时、绘制耗时、带背景时的滚动和空闲刷新情况。
