# 阶段 03 · 打通终端输入、解析和绘制

[阶段索引](README.md) · [上一阶段](02-workspace.md)

**0.1 已验证 Windows 本地交互、两栏显示、增量帧一致性和关闭回收。** 终端字节流按顺序处理，窗口仅合并重绘通知。解析、生成快照和实际显示的成本分开统计。

## 已交付

| 环节 | 设计及证据 |
|---|---|
| 读取 | [终端核心](../../crates/terminal/src/lib.rs) 使用阻塞读取线程、16 KiB 复用缓冲和持续存在的 VT 解析器。历史上限 4,000 行 |
| 输入 | [键盘与粘贴](../../crates/app/src/input.rs) 交给有界队列。单次上限 1 MiB，总预算 2 MiB，最多排队 128 条。超限整条拒收，入队成功仍需等待对端处理 |
| 重绘 | 隐藏标签继续解析。脏状态唤醒窗口，[帧更新](../../crates/terminal/src/render.rs)按变化行重采集。每会话只有一个增量消费者，额外读取者使用独立快照 |
| 视图 | [GPUI 绘制](../../crates/app/src/view.rs)显示当前标签和可选的第二栏。点击右栏交换焦点。字体回退和字形绘制使用同一设备 |
| 生命周期 | [核心测试](../../crates/terminal/src/tests.rs)覆盖 UTF-8 分块、ANSI 样式、光标、回滚、备用屏、调整尺寸、交互和释放活动终端 |

## 0.1 结果

[Windows 末轮记录](../performance/windows.md)中，同一行刷新从全量 39.225 µs 降至增量 0.721 µs，追加滚屏从 40.372 µs 降至 26.272 µs。两组都包含解析及快照，不含 GPU 绘制。与[早期微基准](../terminal-bench.md)相比可见批次波动。

[100 会话用例](../../crates/terminal/tests/sessions.rs)启动真实 CMD，全部首次返回结果用时 1.296 秒。第二轮从入队至观察到计算结果的 P95 为 14.361 ms。这项测试没有经过远端网络和屏幕呈现，无法代表 SSH 延迟或键盘到屏幕的延迟。

## 如何重验

在仓库根目录执行。最后一条会同时启动 100 个本地 Shell，需要有足够空闲资源的 Windows 环境。

~~~powershell
cargo test --release --locked -p forge-terminal --lib
cargo run --release --locked -p forge-terminal --example terminal_bench
cargo test --release --locked -p forge-terminal --test sessions -- --ignored --nocapture
~~~

[基准源码](../../crates/terminal/examples/terminal_bench.rs)分别采集纯解析、含网格更新和含可见快照的耗时。先检查增量和全量最终结果相同，再比较耗时。资源测试还需确认 100 个子进程全部退出。

## 剩余验收条件

- 用相同字体和 DPI 检验中文输入法、组合字符、表情序列以及跨屏缩放。当前列坐标测试不能覆盖实际像素。
- 逐项复测软折行复制、鼠标上报、任意方向拆分和标签切换时的选区保留。
- 采集可见窗口的 GPU 帧时间、锁等待和端到端输入延迟，记录持续滚屏下的分位数和丢帧情况。
