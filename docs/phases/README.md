# ForgeTerm 技术文档 · 阶段索引

[使用说明](../../README.md) · [0.4 真实验收](../performance/0.4-windows.md) · [本轮架构决策](../adr/0004-workspace.md) · [0.3 历史记录](../performance/0.3-windows.md) · [0.2 验收记录](../performance/0.2-windows.md) · [0.1 历史结果](../performance/windows.md)

**当前为 0.7.0 Windows x64 研发预览。** [0.7 验收](../performance/0.7-windows.md) · [SFTP 与调试决策](../adr/0009-subsystem-debug.md) · [0.6 验收](../performance/0.6-windows.md) · [项目导航决策](../adr/0008-project-navigation.md) · [0.5 验收](../performance/0.5-windows.md) · [语言服务决策](../adr/0006-language.md) · [0.4.1 安装与引导验证](../performance/0.4.1-windows.md)。

| 阶段与入口 | 本轮状态 | 已验证或可查看的结果 | 下一验收条件 |
|---|---|---|---|
| [00 原工程基线](00-baseline.md) | 基线归档 | 原包 1,367 项文件摘要、模块依赖、迁移矩阵 | 原 .2 版同场景回归 |
| [01 源码研究与选型](01-research.md) | 首轮完成 | 12 个上游工程、关键实现与选型依据 | 用实测决定渲染与长连接方案 |
| [02 Rust 工作区](02-workspace.md) | **0.4 新增** | 本地布局保存与合并恢复、脏文档保护 | Linux 与 macOS 构建及窗口自测 |
| [03 终端与 GPU](03-terminal.md) | 回归通过 | ConPTY、VT、增量快照、分屏、100 会话 | 像素级宽字符、输入法和帧时间 |
| [04 会话与传输](04-sessions.md) | **0.7 新增** | SFTP 浏览连接复用、建目录、排序、SSH 回环公钥认证 | 异地链路、传输中断与恢复 |
| [05 编辑器与项目](05-editor.md) | **0.7 复测** | 项目树、CSS 引用、TypeScript 和 clangd 跨文件导航 | rust-analyzer、大仓库语义索引、多文档同步 |
| [06 远程开发与调试](06-remote-debug.md) | **0.7 新增** | 本机 LLDB 断点、栈、变量、单步、继续和停止 | 多断点、远端代理、远程调试和会话恢复 |
| [07 性能与回归](07-performance.md) | **0.7 实测** | 连接复用、调试交互、千文件导航、100 会话 | 物理呈现、广域网和大型仓库分析 |
| [08 审计与发布](08-release.md) | 研发预览 | 依赖、许可证、测试及本机构建 | 27 项许可材料、长稳、签名、跨平台验证 |

## 按职责查阅

- 接手维护时，从[原始功能清单](../migration.md)进入阶段 00–03，再读[0.2 决策记录](../adr/0002-app-integration.md)。
- 验证新功能时，从阶段 02、04 和 05 的操作步骤开始。测试结果与限制集中在[0.4 验收记录](../performance/0.4-windows.md)。任务等待详情见[只读排查记录](../performance/0.4-build-wait.md)。
- 发布前先核对[安全公告范围](../security.md)、[许可证原文清单](../licenses/README.md)和阶段 08 的未满足条件。

## 暂未验收

异地 SSH 主机、已认证连接的真实断网、多语言服务实机矩阵、远程进程恢复、跨平台交互和长期稳定性均待后续验证。旧版归档和测量结果独立保留。
