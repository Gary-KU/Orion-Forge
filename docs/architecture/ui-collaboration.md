# ForgeTerm 多人并行开发与独立 UI 审查架构指南

本指南沉淀 ForgeTerm 桌面工作台在多人（及多代理）并行改造下的前端分层架构、文件边界、视觉与人体工程学红线，以及 `Workspace` 面向领域化演进的长期路线。设计规范细节配合根目录 [DESIGN.md](../../DESIGN.md) 使用。

---

## 1. `forge-ui` 设计系统 Crate 边界

`crates/ui/`（crate 名 `forge-ui`）是整个工作台唯一的跨业务 UI 基础层，用于沉淀视觉 token、WCAG 对比度守卫与无状态 GPUI 布局原语，避免 10 个 UI 域各自硬编码圆角、间距、字号或明暗判断公式。

### 1.1 模块职责

| 模块 | 职责与公开导出 | 禁止放入的内容 |
| --- | --- | --- |
| `crates/ui/src/metrics.rs` | 4px 基准间距（`SPACE_1`–`SPACE_8`）、圆角标尺（`R_XS` / `R_SM` / `R_MD` / `R_LG` / `R_XL`）、字号标尺（`TEXT_CAPTION` ≥ 11px 至 `TEXT_TITLE`）、最小点击热区（`HIT_COMPACT` 26px / `HIT_CONTROL` 32px） | 具体窗口宽窄断点或特定面板私有尺寸 |
| `crates/ui/src/tokens.rs` | 语义常量（`CLOSE_ICON_ON_DANGER`）、明暗判定（`is_light_rgb`）、WCAG 2.1 相对亮度与对比度计算（`relative_luminance` / `contrast_ratio`） | 主题枚举持久化、终端 ANSI 表、配置文件读写 |
| `crates/ui/src/primitives.rs` | 无业务状态的 GPUI 组合原语（`focus_ring`、`icon_box_size`、`modal_shell`、`modal_body_scroll`、`danger_button_style`） | 直接引用 `Workspace`、`Choice`、`Action` 或会话状态 |
| `crates/ui/src/file_icons.rs` | 跨面板复用的文件类型视觉徽章与深浅双套 WCAG AA 配色映射（`FileBadgeSpec` / `lookup_badge`） | SFTP/本地文件系统 IO 或目录扫描 |

### 1.2 依赖方向铁律

```mermaid
flowchart LR
    UI["crates/ui (forge-ui)\n纯 Token & 无状态原语"]
    CORE["crates/terminal · editor · project · remote · tools"]
    APP["crates/app (forgeterm)\n10 大 UI 业务域"]
    UI --> APP
    CORE --> APP
```

- **单向依赖**：`forge-ui` 仅依赖 `gpui`（及必要轻量工具库），**严禁反向依赖** `forgeterm`、`forge-remote`、`forge-terminal`、`forge-editor` 或任何业务状态结构体。
- **单一数据源**：
  - 所有主题明暗分支统一调用 `Palette::is_light()`（底层以 `forge_ui::is_light_rgb` 为唯一真相源），禁止在视图文件中手写 `luma` 权重公式。
  - 所有微圆角/控件圆角统一使用 `forge_ui::R_XS`（4px）、`view::R_SM`（6px）、`view::R_MD`（10px）、`view::R_LG`（14px）、`view::R_XL`（20px），禁止散落裸 `px(4.)` / `px(6.)`。
  - 所有键盘焦点环统一采用 `2px` 强调色圆角样式（`forge_ui::focus_ring`，覆盖标签栏、左右面板 `panel_keys.rs`、设置页与会话弹窗），禁止残留 1px 直角 `outline()`。
- **变更治理**：修改 `crates/ui/` 或 `DESIGN.md` 必须单独发起小粒度 PR，经设计系统 Owner 审查通过后再由各业务域消费，防止并行分支之间出现 token 漂移。

---

## 2. 10 大 UI 业务域文件划分

为确保多人并行开发时「改一个功能不撞其他人的文件」，将 `crates/app/src/` 的 UI 与交互层划分为 **10 个高内聚业务域**，并与 `.github/CODEOWNERS` 一一对应：

| # | UI 业务域 | 核心目录与文件边界 | 关键职责与独占边界 |
| --- | --- | --- | --- |
| 1 | **设计系统与视觉主题域** | `crates/ui/**`、`crates/app/src/theme.rs`、`crates/app/src/theme/**`、`crates/app/src/icons.rs`、`crates/app/src/view/file_icons.rs` | 主题调色板、WCAG 对比度测试、SVG 图标集、共享原语 |
| 2 | **窗口框架、标签与侧边导轨域** | `crates/app/src/view/caption.rs`、`crates/app/src/view/chrome.rs`、`crates/app/src/view/chrome/tabs.rs`、`crates/app/src/view/chrome/rows.rs`、`crates/app/src/view/tab_groups.rs`、`crates/app/src/view/tab_groups/**`、`crates/app/src/view/tab_marks.rs`、`crates/app/src/view/labels.rs`、`crates/app/src/view/rail.rs` | 原生标题栏按钮、标签滑轨/溢出提示/分组、活动栏、左右栏响应式宽度计算 |
| 3 | **主工作区、终端与编辑器画布域** | `crates/app/src/view/panes.rs`、`crates/app/src/view/pane_titles.rs`、`crates/app/src/view/surface.rs`、`crates/app/src/view/code.rs`、`crates/app/src/view/grid.rs`、`crates/app/src/view/grid/**`、`crates/app/src/view/shapes.rs`、`crates/app/src/view/shapes/**`、`crates/app/src/view/minimap.rs`、`crates/app/src/view/scrollbars.rs`、`crates/app/src/view/scrollbars/**`、`crates/app/src/view/lanes.rs`、`crates/app/src/view/composition.rs`、`crates/app/src/view/composition/**` | 分屏渲染、终端网格与字形整形、代码编辑画布、缩略图与滚动条 |
| 4 | **首页、欢迎引导与动态氛围域** | `crates/app/src/view/home.rs`、`crates/app/src/view/weather_preview.rs`、`crates/app/src/view/glass.rs`、`crates/app/src/welcome.rs`、`crates/app/src/welcome/**`、`crates/app/src/weather.rs`、`crates/app/src/backdrop.rs`、`crates/app/src/backdrop/**`、`crates/app/src/landscape.rs`、`crates/app/src/landscape/**` | 空态首页、首次引导、磨砂材质、壁纸管线、极光/遮云天气反馈 |
| 5 | **文件树、项目面板与全局搜索域** | `crates/app/src/view/explorer.rs`、`crates/app/src/view/project_panel.rs`、`crates/app/src/view/chrome/sidebar.rs`、`crates/app/src/view/chrome/search.rs`、`crates/app/src/project.rs`、`crates/app/src/project/**` | 远端/本地目录树、面包屑折叠、项目切换与跨文件搜索结果 |
| 6 | **主机、连接对话、设备与串口域** | `crates/app/src/hub.rs`、`crates/app/src/hub/**`、`crates/app/src/session_dialog/**`、`crates/app/src/serial_tools.rs`、`crates/app/src/serial_tools/**`、`crates/app/src/devices.rs`、`crates/app/src/devices/**`、`crates/app/src/connect.rs`、`crates/app/src/hosts.rs`、`crates/app/src/profile_tree.rs`、`crates/app/src/profile_tree/**` | SSH 主机管理、新建会话弹窗、认证选择、串口与硬件设备工具 |
| 7 | **命令面板、快捷命令与导航切换域** | `crates/app/src/commands.rs`、`crates/app/src/commands/**`、`crates/app/src/quick.rs`、`crates/app/src/picker.rs`、`crates/app/src/view/switcher.rs`、`crates/app/src/bindings.rs`、`crates/app/src/bindings/**` | `Ctrl+K` 命令面板、`Ctrl+Shift+K` 快捷命令、标签切换器、全局快捷键表 |
| 8 | **通用弹层、查找替换与焦点路由域** | `crates/app/src/view/dialogs.rs`、`crates/app/src/view/overlays.rs`、`crates/app/src/focus.rs`、`crates/app/src/panel_keys.rs` | 模态确认框、编辑器/终端查找替换浮层、工作台输入路由与区域焦点 |
| 9 | **Git 图谱、补丁与远端改动审核域** | `crates/app/src/view/graph.rs`、`crates/app/src/view/graph/**`、`crates/app/src/view/review_panel.rs`、`crates/app/src/git.rs`、`crates/app/src/git/**`、`crates/app/src/review.rs`、`crates/app/src/transfer.rs`、`crates/app/src/transfer/**` | 提交图谱、补丁差异视图、远端文件改动审核与传输进度 |
| 10 | **设置中心、快捷键与工具链配置域** | `crates/app/src/view/gallery.rs`、`crates/app/src/view/gallery/**`、`crates/app/src/view/hotkeys.rs`、`crates/app/src/appearance.rs`、`crates/app/src/appearance/**` | 设置信息架构、主题与壁纸预览、声景与番茄钟、快捷键录制、远端工具链面板 |

### 2.1 并行协作边界约定

- **单 PR 单域原则**：功能或缺陷修复 PR 尽量只触及 1 个业务域；若必须跨越公共汇聚文件（`crates/app/src/main.rs`、`workspace_state.rs`、`workspace_actions.rs`、`view.rs`），需拆分为「前置接口小 PR + 域内实现 PR」。
- **共享构建锁礼仪**：多任务并行编辑时禁止多个会话同时执行 `cargo build` / `cargo test` 争抢 `target/` 锁，应先完成各域隔离修改，再由集成流水线统一编译与测试。
- **跨后端协作边界**：涉及远端代理协议变更时，同步审查 `crates/remote-agent/` 与 `crates/remote/`，并保持旧版本代理的优雅降级提示。

---

## 3. PR 审查准入检查表（独立 UI 审查）

合入任何 UI 变更前，提交者与审查者必须逐项核对以下条目：

### 3.1 架构与安全基线

- [ ] **文件边界干净**：未无故修改所属业务域之外的视图或状态文件。
- [ ] **生产代码零 `.unwrap()`**：所有 `crates/app/src/**` 与 `crates/ui/src/**` 生产路径禁止 `.unwrap()` / `.expect()`（受 `#![cfg_attr(not(test), deny(clippy::unwrap_used))]` 强制约束）；数据缺失时优雅降级。
- [ ] **渲染期零阻塞 IO**：`Render` / 布局闭包中不发起磁盘扫描、网络请求、重型正则编译或图像解码。
- [ ] **元素 ID 稳定**：滚动容器、列表与关键按钮使用稳定 ID（例如 `"shortcut-list"`），**禁止**把动态计数或易变文本拼进滚动容器 ID 导致每帧重建并丢失滚动位置。

### 3.2 键盘、焦点与状态隔离

- [ ] **严禁父子嵌套焦点控件**：同一个视觉行内若同时包含主触发区与次级按钮（如快捷键行 +「还原」按钮），必须拆为水平兄弟元素各自挂 `.setting_click(...)` / `.on_click(...)`，杜绝 GPUI prepaint 顺序导致的焦点反转与热区重叠。
- [ ] **全局快捷键不得劫持子输入框**：当任意子编辑器、搜索框、录制态处于活跃状态时，`Ctrl+Z` 等全局回滚必须让位，避免误将整页设置回滚。
- [ ] **`Esc` 逐级退出且防连按穿透**：必须按「录制态 → 内层色板/规则编辑 → 子编辑器 → 浮层选择器 → 搜索/筛选清空 → 关闭外层面板」顺序逐级退出，且在 `event.is_held` 重复按键帧中不得连续穿透关闭多层。
- [ ] **Tab 正反向循环与焦点态可见**：新增交互控件接入焦点序列并展示清晰 2px `accent` 焦点环（复用 `forge_ui::focus_ring` 或 `SettingClick`）。

### 3.3 视觉与验证门禁

- [ ] **宽/窄/矮窗口三态验证**：至少覆盖宽窗（≥ 1280）、窄窗临界（`width < 544` 设置纯图标栏、净宽 819/820 右栏折叠边界）及低高度窗口（`height < 510`），确认无裁切、无重叠、页脚按钮不滚出视口。
- [ ] **深浅主题双检**：至少在深色主题（如 `ModernDark` / `Obsidian`）与浅色主题（如 `ModernLight` / `Paper`）下核对对比度与边界线。
- [ ] **自动化门禁全绿**：
  ```powershell
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace
  ```
  涉及设置页或动效改动时，在 Release 构建下运行 `.github/page-timing.ps1` 验证帧预算。

---

## 4. WCAG 与桌面人体工程学红线

以下条款为**一票否决项（P0/P1）**，独立 UI 审查发现违反时必须阻塞合入：

1. **对比度红线（WCAG 2.1 AA）**
   - 正文与主要标签文字与背景对比度 **≥ 4.5:1**；大号标题（≥ 18px 或 14px 粗体）及非文本交互边界/图标 **≥ 3:1**。
   - 危险关闭按钮悬停/按下态文字与图标必须采用高对比前景色（`forge_ui::CLOSE_ICON_ON_DANGER`），确保 `#C42B1C`（5.66:1）与 `#B22A1C`（6.48:1）下清晰可辨。
   - 任何涉及背景明暗判断的逻辑一律调用 `Palette::is_light()` 或 `forge_ui::is_light_rgb()`。
2. **字号与点击热区红线**
   - 桌面可读字号下限 **≥ 11px**（`TEXT_CAPTION`），常规辅助说明 ≥ 12px（`TEXT_META`），正文 13px（`TEXT_BODY`）。
   - 标准操作按钮、步进器、芯片高度 **≥ 32px**（`HIT_CONTROL`），紧凑行内图标按钮 **≥ 26px**（`HIT_COMPACT`）；禁止用 `py(3.)` 生成 < 24px 的细条按钮。
3. **纯图标模式必配 Tooltip**
   - 当响应式窄窗口隐藏文字标签（如设置分类栏 `width < 544px` 进入纯图标模式）或长路径/版本号被省略号截断时，必须挂载 `.tooltip(...)` 展示完整名称、完整版本与完整路径。
4. **步进器与边界禁用态红线**
   - 连续数值步进（如音量 `0%..=100%`）步长应控制全程在 **20 步以内**（音量统一 `5%` 步进），避免出现需要点击 100 次的人体工程学陷阱。
   - 到达下限或上限的 `−` / `+` 按钮必须呈现明确禁用态：降低对比度（`muted` + 低透明度）、移除 `cursor_pointer` 与 `hover` 反馈，并退出键盘 Tab 焦序。
5. **高影响操作防误触与命名消歧**
   - 同一面板内禁止不同作用域的按钮使用同名文案（例如页脚全局重置命名为「恢复全部默认」，番茄钟局部重置命名为「重置时长 (25/5)」）。
   - 具有全局洗白或不可逆影响的操作必须具备清晰的语义边框/警示悬停与范围提示（或显式二次确认、可撤销指引）。
6. **动效与性能红线**
   - 所有位移动效、过渡动画必须响应 `MotionLevel::Reduced`（立即到位，不额外请求动画帧），动画停止后 CPU 空闲帧率为 0。
   - 设置页切换在 Windows Release 下的 CPU 布局与绘制耗时：**中位数 ≤ 10 ms，P95 ≤ 16.667 ms**。

---

## 5. `Workspace` 向领域 ViewModel / Controller 的演进路线

当前 `Workspace` 仍是承载全部 10 个 UI 域状态与动作方法的中心实体，虽然视图代码已按目录拆分，但多人并发扩展新功能时仍存在两类摩擦：一是共享结构文件（`workspace_state.rs`、`appearance.rs`、`main.rs`）偶发合并冲突；二是交互状态机强绑定 GPUI `Context<Workspace>`，难以编写毫秒级纯单元测试。

为平滑解耦且不破坏现有性能和稳定发布节奏，采用 **三阶段渐进演进路线**：

```mermaid
flowchart TD
    P1["Phase 1 · 域边界与设计系统就位（当前）\nforge-ui 抽离 + 10 域文件划分 + CODEOWNERS"]
    P2["Phase 2 · 纯领域状态机与 Controller Trait（中期）\n键盘/焦点/表单校验/筛选逻辑脱离 &mut Workspace"]
    P3["Phase 3 · 独立 GPUI Entity<DomainModel> 组合（长期）\n设置/主机/Git 图谱/工具台各自持有独立 Model 与订阅通道"]
    P1 --> P2 --> P3
```

### Phase 1：设计系统与文件所有权隔离（当前基线）

- 将共享度量、对比度工具与通用模态/焦点原语沉淀至 `crates/ui`（`forge-ui`）。
- 建立 10 大 UI 业务域与 `.github/CODEOWNERS` 的映射关系，新功能按域落盘，公共汇聚文件只保留薄路由层。
- 强化各子模块独立单元测试覆盖核心决策（如快捷键检索、主题过滤、版本裁剪、键盘层级退出）。

### Phase 2：纯领域 ViewModel / State Machine 抽离（中期）

- **状态与决策纯化**：参照 `appearance/keyboard.rs` 中的 `KeyContext` + `blocks_global_undo` / `resolve_escape` 模式，将各域复杂交互（设置草稿与撤销栈、快捷键冲突检测、文件树过滤、Git 图谱选中与补丁导航、连接表单校验）抽象为**不依赖 `Window` / `Context<Workspace>` 的纯 Rust 状态机**。
- **收敛事件接口**：各域视图只向对应域 Controller 发送强类型 Intent/Event（如 `SettingsIntent`、`ExplorerIntent`、`GraphIntent`），Controller 返回有限的副作用枚举（`DomainEffect::Save` / `NotifyStatus` / `OpenTab`），由根 `Workspace` 统一桥接系统 IO 与后台任务。
- **收益**：核心交互缺陷（如焦点反转、`Ctrl+Z` 劫持、`Esc` 穿透）可在 < 10ms 的纯 `cargo test --lib` 中回归锁定，大幅降低对完整桌面 smoke 的依赖。

### Phase 3：子 `Entity<DomainModel>` 组合架构（长期）

- 将低频重型面板（设置中心 `SettingsEntity`、远端开发工具台 `DevToolsEntity`、主机与会话中心 `HostsEntity`、Git 图谱与审核 `ReviewEntity`）逐步升级为独立的 GPUI `Entity<T>`，按需懒挂载并在关闭时释放瞬态缓存。
- `Workspace` 仅持有各子域的 `Entity` 句柄与窄事件订阅（`cx.subscribe(&entity, ...)`），不再直接持有数十个跨领域私有字段。
- **最终形态**：任意 UI 域团队可在隔离的 `examples/` 预览壳中启动单个 `Entity` 完成开发、截图审查与基准测试，彻底实现 ForgeTerm 前端的多人零冲突并行交付。
