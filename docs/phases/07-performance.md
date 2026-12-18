# 阶段 07 · 性能基线与复测

[阶段索引](README.md) · [Windows 测量记录](../performance/windows.md) · [原始输出](../performance/verification.txt)

## 0.8 交替测试

[同机对照](../performance/0.8-windows.md) · [原始输出](../performance/0.8-results.txt) · [Windows 目录句柄复用](../adr/0010-css.md)

三组配对的千文件 CSS 查询均命中 32 处。短批次复用后 P50 约为原来的四分之一。计时分布随并行构建与磁盘负载变化，保留所有组，不按不同时间点的最快与最慢值计算比率。

## 0.7 SFTP 和本机调试

[本机实测](../performance/0.7-windows.md) · [命令输出](../performance/0.7-results.txt) · [调试回归脚本](../../benchmarks/debug.ps1)

分别测量启动本地 SFTP 子进程、复用子进程和 SSH 回环加密连接。前两项采用同一目录的九次列举，回环单独记录首次和九次热请求。DAP 分别记录命中、单步与退出。窗口自测检查光标和生命周期，未测显示器呈现延迟。

## 0.6 项目导航

[Windows 记录](../performance/0.6-windows.md) · [原始输出](../performance/0.6-results.txt) · [固定样本生成器](../../crates/project/examples/navigation_bench.rs)

运行 `cargo run --release --locked -p forge-project --example navigation_bench`。每项先校验一次结果，随后采 21 次，按升序取第 11、第 20 项和最大值。文件准备和清理解耦于计时，文件系统缓存未清空。旧列表、首层目录和跨文件引用的返回量不同，分别报告，不能直接折算成相同任务的加速比。

## 0.4 同程序启动对照

[最终实测](../performance/0.4-windows.md)与[12 次原始样本](../performance/0.4-startup.csv)单独归档。用 [startup.ps1](../../benchmarks/startup.ps1) 对同一 EXE 连跑三组「串行、并行、并行、串行」。启动探针中位数从 307.995 ms 降至 233.296 ms，未计物理呈现。另见[构建等待排查](../performance/0.4-build-wait.md)。

## 旧版记录

**以下测量数字仅对应 0.1 的历史运行。** 该次程序 SHA-256 以 `AF91B5EA32CA` 开头。后续采样见 [0.2](../performance/0.2-windows.md) 与 [0.3](../performance/0.3-windows.md)。0.3 窗口探针和终端基准各运行三次，比较时请区分单次测量与中位数。

## 0.1 已测结果

测试机使用 Intel Core i5-14400、32 GB 内存和 Windows x64，构建使用 Rust 1.97.1 MSVC、Release 与 Thin LTO。CPU 频率和文件缓存未固定。

| 测量项 | 0.1 结果 | 可解释的范围 |
|---|---:|---|
| 启动探针 | 298.517 ms | 从 Rust main 到 CMD 运算结果进入显式绘制的 GPUI 场景，单次样本，未测显示呈现 |
| 隐藏窗口空闲 | 工作集 57.71 MiB，私有提交 76.96 MiB | 仅应用进程，未合并 CMD 和显存 |
| 100 个本地 CMD 返回首轮结果 | 1.296 s | 每个网格 90 × 24，未连接 SSH，未启动 GPU 渲染 |
| 同批第二轮命令 | P50 14.338 ms，P95 14.361 ms，P99 14.362 ms | 从入队至观察到运算结果，包含管道、CMD 和扫描等待 |
| 10 GiB 加 13 字节的稀疏文件 | 首尾两块合计 7.1846 ms | NTFS 文件首尾采样，未读取中间 163,839 块 |

## 终端热路径

[基准程序](../../crates/terminal/examples/terminal_bench.rs)区分纯 VTE 扫描、带历史网格的解析和可见画面采集。0.1 最后一轮 ASCII 纯扫描为 3,011.29 MB/s，计入真实网格后为 113.70 MiB/s。两者的计量单位和执行工作不同。

[增量快照](../../crates/terminal/src/render.rs)根据脏行复用上帧。单行进度覆盖从全量 39.225 µs 降至 0.721 µs，滚动追加从 40.372 µs 降至 26.272 µs。两组均未包含 GPU。滚屏会使更多行失效，单行收益不能外推至整屏刷新。

[早期微基准](../terminal-bench.md)是另一轮 0.1 样本。应按相同输入重复运行，并保留全量和增量最终画面一致性断言。

## 工作区根目录复测

先核对测量对象的 SHA-256，替换最后一条命令中的程序路径即可测另一份构建。默认忽略的两项资源测试分别启动 100 个本地会话和创建 NTFS 稀疏文件，请分开运行。

~~~powershell
Get-FileHash -LiteralPath ./ForgeTerm.exe -Algorithm SHA256
cargo run --locked --release -p forge-terminal --example terminal_bench
cargo test --locked --release -p forge-terminal --test sessions -- --ignored --nocapture
cargo test --locked --release -p forge-editor --test large -- --include-ignored --nocapture
./benchmarks/measure.ps1 -Exe ./ForgeTerm.exe
~~~

[进程探针](../../benchmarks/measure.ps1)调用[窗口测量入口](../../crates/app/src/smoke.rs)。在其他电脑运行前要核对脚本的临时目录。另见 [100 会话测试](../../crates/terminal/tests/sessions.rs)和[大文件测试](../../crates/editor/tests/large.rs)。

## 仍待测量

逐版本记录冷、热启动分布、前台按键到呈现的延迟、GPU 帧时间、后台会话 CPU 和内存峰值。真实 SSH 网络、密集 10 GB 日志、长时稳定性和同机竞品对照均未由这组基线验证。
