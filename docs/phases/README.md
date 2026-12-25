# ForgeTerm 技术文档 · 阶段索引

[使用说明](../../README.md) · [0.4 真实验收](../performance/0.4-windows.md) · [0.4 工作区决策](../adr/0004-workspace.md) · [0.3 历史记录](../performance/0.3-windows.md) · [0.2 验收记录](../performance/0.2-windows.md) · [0.1 历史结果](../performance/windows.md)

**[0.14.13 · 可拖动代码缩略图 Minimap](14-13-minimap-drag.md)**

**[0.14.12 · 编辑器代码缩略图 Minimap](14-12-minimap.md)**

**[0.14.11 · 远程项目快开与路径面包屑](14-11-navigation.md)**

**[0.14.10 · 认证重试、ft 目录与色盘](14-10-auth-picker.md)**

**[0.14.9 · 项目根目录授权与上级仓库发现](14-9-project-roots.md)**

**[0.14.8 · Git 元数据兼容修复](14-8-git-paths.md)**

**[0.14.7 · 全终端实时时间戳](14-7-timestamps.md)**

**[0.14.6 · 编辑器与终端行号显示](14-6-line-numbers.md)**

**[0.14.5 · JetBrains Mono 网格修复、自定义字体与选区颜色](14-5-fonts.md)**

**[0.14.4 · 运行库自动安装、Diff 偏移修复与临时滚动条](14-4-scroll.md)**

**[0.14.3 · SSH 直接看提交图、可选开发工具与挂载搜索](14-3-ssh.md)**

**[0.14.2 · DevTools 交付与验收](14-2-devtools.md)** · [SSH 工作目录与 Git Graph](14-2-ssh-graph.md) · [离线工具打包](../../packaging/README.md)

**[0.14.1 · Windows 窗口、编辑器定位与终端复制粘贴](14-1-window.md)**

**[0.14.0 · 编译反馈、历史、日志与挂载上传](14-kernel.md)** · [项目索引预览](14-project-index.md)

**[0.13.3 · 从编辑器返回 SSH 与动效设置](13-3-motion.md)** · [动效性能对照](../performance/0.13.3-motion.md)

**[0.13.2 · 挂载工程与 SSH 编辑](13-2-projects.md)**

**[0.13.1 · 安装位置与 SSH 启动](13-1-setup-and-ft.md)** · [进阶使用](../guides/productivity.md)

**RK3566 · 0.12.0 研发预览**

- [A · 编辑器与设置](rk3566-a.md) · [B · 远程开发](rk3566-b.md) · [C · 设备工作流与验收](rk3566-c.md)
- [排版、清屏、主题、更新与打包验收](rk3566-d.md) · [ADR 0021](../adr/0021-rk3566.md) · [本轮文件清单](rk3566-changes.md)

**0.12 本地实验**

- 04　[快速切换、阻尼与密集侧栏](12-motion.md) · [ADR 0020](../adr/0020-motion.md)
- 03　[多会话标题复用与七组截图对比](12-captions.md) · [ADR 0019](../adr/0019-shared-captions.md)
- 02　[停止换图、大幅 JPEG 与二十对性能复测](12-preview.md) · [ADR 0018](../adr/0018-preview-queue.md)
- 01　[换图缓存、阅读保护与十轮性能复测](12-background.md) · [ADR 0017](../adr/0017-background-preview.md)

**0.11.0 Windows x64 研发预览**　[终端与编辑器联动](11-native-workspace.md) · [设置与迁移](../architecture/preferences-011.md) · [设计决策](../adr/0016-ft-editor.md) · [验收记录](../performance/0.11-windows.md)

**同阶段实验**　[0.11 多标签与可读性实验](11-density.md) · [100 标签基准](../performance/0.11-density.md)

**0.10.0** [多标签、设置与远端保存](10-appearance-and-save.md) · [验收](../performance/0.10-windows.md) · [设计取舍](../adr/0014-appearance-save.md)

[SSH 终端与远程编辑](09-remote-workspace.md) · [0.9 验收](../performance/0.9-windows.md) · [会话与目录边界](../adr/0013-ssh-workspace.md) · [0.8 工作台视觉预览](08-ui-preview.md)

[0.8 验收](../performance/0.8-windows.md) · [目录句柄](../adr/0010-css.md) · [中断恢复](../adr/0011-download.md) · [搜索代理](../adr/0012-agent.md)

[0.7 验收](../performance/0.7-windows.md) · [SFTP 与调试决策](../adr/0009-subsystem-debug.md) · [0.6 验收](../performance/0.6-windows.md) · [项目导航决策](../adr/0008-project-navigation.md) · [0.5 验收](../performance/0.5-windows.md) · [语言服务决策](../adr/0006-language.md) · [0.4.1 安装与引导验证](../performance/0.4.1-windows.md)。

| 阶段与入口 | 本轮状态 | 已验证或可查看的结果 | 下一验收条件 |
|---|---|---|---|
| [00 原工程基线](00-baseline.md) | 基线归档 | 原包 1,367 项文件摘要、模块依赖、迁移矩阵 | 原 .2 版同场景回归 |
| [01 源码研究与选型](01-research.md) | 首轮完成 | 12 个上游工程、关键实现与选型依据 | 用实测决定渲染与长连接方案 |
| [02 Rust 工作区](02-workspace.md) | **0.4 新增** | 本地布局保存与合并恢复、脏文档保护 | Linux 与 macOS 构建及窗口自测 |
| [03 终端与 GPU](03-terminal.md) | 回归通过 | ConPTY、VT、增量快照、分屏、100 会话 | 像素级宽字符、输入法和帧时间 |
| [04 会话与传输](04-sessions.md) | **0.8 新增** | 下载在 SSH 断开后重连、比对前缀、恢复写入 | 跨重启恢复、异地链路 |
| [05 编辑器与项目](05-editor.md) | **0.8 优化** | 千文件 CSS 引用、TypeScript 和 clangd 导航 | rust-analyzer、大仓库语义索引、多文档同步 |
| [06 远程开发与调试](06-remote-debug.md) | **0.8 新增** | Linux 只读搜索代理、结果定位、本地多断点 | 远程调试、语言服务、会话恢复 |
| [07 性能与回归](07-performance.md) | **0.8 实测** | 0.7 与 0.8 交替测量、调试交互、100 会话 | 物理呈现、广域网和大型仓库分析 |
| [08 审计与发布](08-release.md) | 研发预览 | 依赖、许可证、测试及本机构建 | 27 项许可材料、长稳、签名、跨平台验证 |
| [09 SSH 工作区](09-remote-workspace.md) | **0.9 新增** | 提示符报告目录、选定范围内跟随、切回原 PTY、终端编辑并排 | 异地链路、远程语言服务、发布冲突比较 |
| [10 标签与远端保存](10-appearance-and-save.md) | **0.10 新增** | 标题消歧、主题与键位、差异检查、Linux 文件替换、单文档 CSS | 异地联调、独立桌面平台、长时间稳定性 |

## 按职责查阅

- 接手维护时，从[原始功能清单](../migration.md)进入阶段 00–03，再读[0.2 决策记录](../adr/0002-app-integration.md)。
- 验证新功能时，从阶段 02、04 和 05 的操作步骤开始。测试结果与限制集中在[0.4 验收记录](../performance/0.4-windows.md)。任务等待详情见[只读排查记录](../performance/0.4-build-wait.md)。
- 发布前先核对[安全公告范围](../security.md)、[许可证原文清单](../licenses/README.md)和阶段 08 的未满足条件。

## 暂未验收

异地 SSH 主机、已认证连接的真实断网、多语言服务实机矩阵、远程进程恢复、跨平台交互和长期稳定性均待后续验证。旧版归档和测量结果独立保留。
