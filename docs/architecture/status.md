# 0.1 交付状态与后续验收

本文保留 0.1 时点。当前实现和待办见[阶段索引](../phases/README.md)及[0.2 验收记录](../performance/0.2-windows.md)。

本工作区有六个实质性 crate。Rust 自研模块不链接旧应用 DLL。原始 .2 源码压缩包和旧安装未改动。Windows x64 研发版本可单独运行。

~~~mermaid
flowchart LR
  UI["forgeterm / GPUI Workspace"] --> PTY["forge-terminal"]
  UI --> DOC["forge-editor"]
  UI --> SEARCH["forge-project"]
  UI --> SSH["forge-remote"]
  PTY --> VT["alacritty_terminal / VTE"]
  PTY --> IO["ConPTY / TCP / serial2"]
  SSH --> ARGS["OpenSSH / Git / ADB 参数"]
  ARGS --> PTY
  DOC --> ROPE["Ropey"]
  SEARCH --> WALK["ignore + memchr"]
  CLI["独立工具示例"] --> TOOLS["forge-tools / LSP + DAP"]
  TOOLS --> CHILD["受限帧队列 / 外部进程"]
~~~

在数据通路上，PTY、Telnet、串口经独立读取线程把字节传给 VTE，只有网格变化使窗口失效。每个终端有 16 KiB 复用读缓冲。输入和终端响应共享有界队列，128 条、排队字节预算 2 MiB、单次上限 1 MiB。拒收时给出提示。写入失败会报告，但已交给系统管道的数据不能保证对端已处理。输入侧只显示非敏感错误类别。OSC 52 关闭。串口 8N1，无硬件或软件流控，外部设备超速的风险仍然存在。

工作区只关注两个可见标签。隐藏标签继续解析，脏位合并后直到消费才需要下一次通知。帧在界面线程中共享，有第二个引用时更新可能触发复制。高频数据不走 JSON。GPUI 负责 Windows 的 D3D11 设备、字形缓存和绘制合成。项目搜索和 Telnet 连接在后台执行。编辑器落盘仍同步，慢盘需继续隔离。文件保存前比对初始内容，随后同目录原子替换，校验与替换之间仍有竞态窗口。

## 各阶段结果

| 阶段 | 产出与验收 | 剩余事项 |
|---|---|---|
| 0 | [迁移审计](../migration.md)、1,367 个文件的摘要和依赖索引，.1 独立副本启动和渲染对照 | .2 同场景完整回归 |
| 1 | [原生架构 ADR](../adr/0001-core.md)、[运行时调研](../research-runtime.md)，12 个工程关键源码 | 许可证原文缺口和跨平台验证 |
| 2 | Cargo.toml、Cargo.lock、crates/app、.github/workflows/check.yml。Windows 原生程序编译和自测通过 | 托管 CI 仅创建配置，未提交、未执行 |
| 3 | crates/terminal 与 app 的视图、输入和分栏。ConPTY 与 ANSI、宽字符、回滚、备用屏和关闭生命周期测试通过 | 鼠标上报、软折行复制、任意拆分、输入法像素验收、物理帧时序 |
| 4 | crates/remote、terminal 的 serial.rs 和 telnet.rs。Telnet 真回环通过，串口仅模拟。SSH 和 SFTP 通过 OpenSSH 命令行 | 真实串口与远端、自动恢复、图形传输队列、跳板与转发 UI、会话树、加密持久化 |
| 5 | crates/editor、project。大文件首尾页、UTF-8、冲突保护、撤销、搜索与取消。Git 状态由外部工具提供 | Tree-sitter 增量语法、交互补全、多光标、完整文件树、Git 对比和提交 |
| 6 | crates/tools 的真实 CSS 语言服务器和模拟 LSP、DAP 子进程通过。CSS 样例取得 816 个补全项及变量定义区间 | 界面接入、真实调试器、远端代理与版本化 RPC、插件权限隔离 |
| 7 | [性能报告](../performance/windows.md)，增量快照优于重新生成整个可见区，收益取决于滚屏负载 | 完整采样剖析、GPU 计数器、物理键入延迟 |
| 8 | [RustSec](../security.md)、[许可证](../licenses/README.md)、确定性差分测试、100 会话实测 | 公开分发前的依赖复核、崩溃诊断、长稳与平台验收 |

## 质量记录

Windows 上 cargo fmt --all --check、cargo clippy --workspace --all-targets --locked -- -D warnings、cargo test --workspace --all-targets --locked 已通过。常规测试计数 44 项。另有自定义进程测试和 2 项默认忽略的资源测试，已单独执行。编辑器的确定性变异比对累计 137,184 步，未使用覆盖率引导或消毒器。上游 proc-macro-error2 2.0.1 触发 Cargo 的未来兼容性告警。工程未宣称工业级稳定或完整功能对等。

下一轮优先保障 SSH 与 SFTP 真实设备回归、会话恢复和中文输入法。之后才将语言服务与调试能力接入编辑器，并在同机同负载采集原软件及其他产品基准。
