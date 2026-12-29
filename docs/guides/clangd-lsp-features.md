# `clangd` LSP 功能与架构速查

本文档面向 ForgeTerm 研发与运维人员，说明升级后的 `clangd` LSP 能力清单、安全边界与模块分层，明确区分**已上线（live）**与**模块已就绪、待完成 `mod` 注册及 UI/快捷键接线**的部分。

> 远端 `clangd` 解析优先级、离线部署、`FTI1` 安全发布及共享编译机规范见 [clangd-deployment.md](clangd-deployment.md)；单文档远程 C/C++ 协议见 [crates/remote-agent/CLANGD.md](../../crates/remote-agent/CLANGD.md)。

---

## 1. 能力总览（已上线 vs 待接线）

| 能力 | 状态 | 默认快捷键 / 入口 | 核心模块 |
| --- | --- | --- | --- |
| 定义跳转 `definition` | **已上线** | `F12` / `Ctrl+F12` / `Ctrl+单击` | `crates/app/src/language/index/{requests,run}.rs`、`crates/remote-agent/src/intel/pool.rs` |
| 声明跳转 `declaration` | **已上线** | 命令菜单 / 右键 `Op::Declaration` | `crates/tools/src/lsp.rs`（`SymbolRequest::Declaration`）、`index/navigation.rs` |
| 查找引用 `references` | **已上线** | 命令菜单 / 右键 `Op::References` | `crates/tools/src/lsp.rs`（`SymbolRequest::References`）、`index/navigation.rs` |
| 重命名 `rename` | **已上线** | 命令菜单 `Op::Rename`（先预览后应用） | `crates/remote-agent/src/index/navigation.rs`（`RenamePlan`） |
| 标识符补全 `completion` | **已上线** | `Ctrl+Alt+空格`（单文档） | `crates/remote-agent/src/intel/clang.rs` |
| LSP 客户端协议协商 & 请求 | **已上线**（传输层） | 内部 `LspClient` | `crates/tools/src/lsp.rs` |
| 后台索引非合成库门控 | **已上线**（默认关） | `clangd_index_args` | `crates/remote-agent/src/intel/pool/launch.rs` |
| `FTCZ1` 帧协议与 `glibc` 解析 | **已上线**（底层库） | 内部 crate API | `crates/remote/src/bundle/compress.rs`、`crates/remote/src/toolchain_glibc.rs` |
| 悬停卡片 `hover` | **模块就绪，待接线** | 待绑定鼠标停驻 / 快捷键 | `crates/tools/src/lsp_hover.rs` + `crates/app/src/language/hover.rs` |
| 实现跳转 `implementation` + 回退 | **模块就绪，待接线** | 待接入命令 / 菜单 | `LspClient::implementation_while` + `crates/remote-agent/src/intel/impl_fallback.rs` |
| 实时诊断 `publishDiagnostics` | **模块就绪，待接线** | `F8` / `Shift+F8`（现仅覆盖构建报错） | `crates/tools/src/lsp_diagnostics.rs` + `crates/app/src/language/diagnostics.rs` |
| 调用层级 `CallHierarchy` | **模块就绪，待接线** | 待接入侧栏 / 面板与快捷键 | `crates/tools/src/lsp_calls.rs` + `crates/app/src/language/call_hierarchy.rs` |
| 跨主机/本地 `JumpHistory` | **模块就绪，待接线** | `Alt+←` / `Alt+→`（现已有基础历史） | `crates/app/src/language/jump_history.rs` |
| 模块级磁盘索引缓存 | **模块就绪，待接线** | 待接入 `launch.rs` 缓存策略 | `crates/remote-agent/src/intel/clang/cache.rs` |
| `FTCZ1` Deflate 编解码器 | **模块就绪，待接线** | 待接入 `FTI1` 上传链路 | `crates/app/src/language/ftcz_deflate.rs` |
| 部署前 `glibc` 预检 | **模块就绪，待接线** | 待接入远端开发工具部署向导 | `crates/app/src/language/glibc_check.rs` |
| Nordlys/Carbon LSP UI 组件 | **模块就绪，待接线** | 供上述视图复用 | `crates/app/src/view/lsp_widgets.rs` |

> 上述“待接线”新文件均已完成单元逻辑与单测编写，但尚未在各自 `lib.rs` / `mod.rs` 注册 `mod` 并接入桌面 UI 或 RPC 调度。

---

## 2. 已上线能力（Live）

- **`definition` / `declaration` / `references`**：
  - 项目会话通过 `forge-remote-agent` 的 `Pool` 复用最多 1 个 `clangd`（及 1 个 `jdtls`），空闲 `930s` 回收，单次导航超时上限 `34s`。
  - `LspClient` 统一协商 `positionEncodings: ["utf-16"]`；若服务端拒绝 UTF-16 直接报错。
  - 无 `compile_commands.json` 时会自动回退到受限临时合成库（`ProjectMeta::Synthetic`），跨模块符号仍建议生成真实编译库（内核 `gen_compile_commands.py` / AOSP `SOONG_GEN_COMPDB=1`）。
- **`rename`（安全预览）**：
  - 禁用 `prepareSupport`，客户端仅接收 `RenamePlan { old, new, offsets }`（`1..=512` 处字节偏移）。
  - 严禁接受服务端返回的文件路径或任意替换文本；每处偏移均须精确匹配当前快照中的 `old` 标识符边界且包含光标位置，先预览再由用户确认应用（`Op::ApplyRename`）。
- **`completion`（单文档）**：
  - `Ctrl+Alt+空格` 经确认发送当前快照（上限 `1 MiB`），返回最多 **12** 个纯标识符；不执行服务端命令，不应用 snippet、额外编辑或自动 `#include`。
- **传输层新增能力（`crates/tools/src/lsp.rs`）**：
  - `initialize` 已声明 `hover`、`implementation`（`linkSupport: true`）、`callHierarchy`、`publishDiagnostics`。
  - 已提供 `hover_while`、`implementation_while`、`prepare_call_hierarchy_while`、`incoming_calls_while`、`outgoing_calls_while`。
  - 通知循环自动缓存 `textDocument/publishDiagnostics`（每 URI 最多 `128` 条，最多保留 `64` 个 URI，FIFO 淘汰），通过 `diagnostics_for` / `take_diagnostics` 读取。

---

## 3. 模块化能力（待注册 `mod` 与 UI/快捷键接线）

### 3.1 `hover` 悬停提示

| 模块 | 关键类型 / 函数 | 设计要点与限制 |
| --- | --- | --- |
| `crates/tools/src/lsp_hover.rs` | `HoverInfo`、`parse_hover` | 兼容 `MarkupContent`、`MarkedString`（字符串/对象/数组）及可选 `range`；提取 C/C++ 代码块签名与 `#define` / `// In expansion of` 宏展开；剥离控制字符与 bidi 控制符；`raw_markdown ≤ 8 KiB`、`doc ≤ 2 KiB`（UTF-8 边界截断） |
| `crates/app/src/language/hover.rs` | `HoverCard`、`HoverState` | `begin_request` 单调非零请求 ID（防乱序覆盖）；`anchor_stamp` 检测文档/光标过期；支持 `toggle_pin` / `dismiss_if_unpinned` / `clear`；`compact_doc(max_lines)` 裁剪并清理尾部空行 |

### 3.2 `implementation` 与 AOSP / HIDL / AIDL 回退

- **协议入口**：`LspClient::implementation_while`（`textDocument/implementation`）。
- **纯 Rust 回退**（`crates/remote-agent/src/intel/impl_fallback.rs`）：当 `clangd` 落在头文件纯虚声明（`= 0;`）或接口方法上时用于定位具体实现：
  - `derive_impl_class_names`：`IPower` → `["Power", "BnPower", "PowerImpl", "PowerService"]`；无 `I` 前缀 `Foo` → `["FooImpl", "FooService", "BnFoo"]`。
  - `is_pure_virtual_decl`：识别 `virtual ... = 0;`，忽略注释与字符串。
  - `find_override_lines`：扫描类外定义（基础分 `50`）、内联 `override`（`45`）、`override` 声明（`35`）并叠加类名亲和度（最高 `+50`，总分 `0..=100`），跳过注释、日志/控制关键字与纯虚声明；按分数降序、1-based 行号升序返回。

### 3.3 `publishDiagnostics` 与 `F8` / `Shift+F8`

| 模块 | 关键类型 / 函数 | 设计要点与限制 |
| --- | --- | --- |
| `crates/tools/src/lsp_diagnostics.rs` | `Severity`、`DiagnosticItem`、`DiagnosticBatch`、`parse_publish_diagnostics`、`summarize_counts` | 单批上限 `128` 条、消息 `≤ 512 B`、URI `≤ 4096 B`、元数据 `≤ 128 B`；清洗 ANSI 转义、控制字符与 bidi 字符；纠正反向区间；按 `(start_line, start_char, severity)` 排序 |
| `crates/app/src/language/diagnostics.rs` | `DiagSeverity`、`DiagEntry`、`BufferDiagnostics` | 版本守卫：`replace(doc_version, items)` 丢弃严格旧版本更新；`clear()` 保留 `doc_version`；`counts()` 仅统计 `Error`/`Warning`；`next_after`（`F8`）与 `prev_before`（`Shift+F8`）支持首尾环绕及同位置优先落到最严重项 |

### 3.4 `CallHierarchy` 调用层级

| 模块 | 关键类型 / 函数 | 设计要点与限制 |
| --- | --- | --- |
| `crates/tools/src/lsp_calls.rs` | `CallDirection`、`CallItem`、`parse_prepare_call_hierarchy`、`parse_call_hierarchy_calls`、`file_basename` | 上限 `MAX_CALL_ITEMS = 64`、单节点 `MAX_CALL_SITES = 256`、文本 `≤ 240` 字符、URI `≤ 4096 B`；`Incoming` 取 `from`，`Outgoing` 取 `to`；保留 `raw_item` 供下钻查询并清洗控制/bidi 字符 |
| `crates/app/src/language/call_hierarchy.rs` | `CallDir`、`CallNode`、`FlatCallRow`、`CallHierarchyModel` | `MAX_VISIBLE_ROWS = 512`、`MAX_DEPTH = 16`；切换方向清空旧子树并重置选中到根节点；沿当前祖先链按 `(path, line, name)` 检测递归环（标记 `is_cycle` 并禁止展开，不影响正常菱形调用图） |

> 接线提示：`crates/app/src/language/call_hierarchy.rs` 中 `attach_children` 循环内递归传入 `children` 时存在所有权移动待修正，注册 `mod call_hierarchy;` 前需一并修复。

### 3.5 `JumpHistory`（`Alt+←` / `Alt+→`）

- 模块：`crates/app/src/language/jump_history.rs`（`JumpTarget`、`JumpPoint`、`JumpHistory`）。
- 目标隔离：`JumpTarget::Remote { host, path }` 与 `JumpTarget::Local { path }` 严格区分，跨主机同名路径互不混淆。
- 容量与去重：回退/前进栈各上限 `MAX_JUMP_HISTORY = 64`；同一目标相邻 `≤ 3` 行（`DEDUPE_LINE_WINDOW = 3`）合并去重；新 `push` 立即清空前进栈；`go_back` 跳过与当前位置完全相同的项，`go_forward` 通过 `anchor` 对称重建回退栈。

---

## 4. 索引缓存、压缩传输与兼容性

### 4.1 模块级磁盘索引缓存与非合成库门控

- **缓存目录工具**（`crates/remote-agent/src/intel/clang/cache.rs`）：
  - 布局：`<base_cache>/clangd-index/<16位小写hex>`，键由 `SHA-256(len(root) || root || len(compdb) || compdb)` 前 8 字节生成（长度前缀防边界碰撞）。
  - 安全约束：所有路径必须为绝对且无 `..`；拒绝符号链接与 Windows 重解析点；`compdb_path` 必须严格位于 `root` 内，`base_cache` 与 `root` 必须互不包含；Unix 目录权限强制 `0o700`。
  - 配额与淘汰：`MAX_CACHE_BYTES = 256 MiB`、`MAX_CACHE_REPOS = 16`；`prune_cache_root` 按 mtime 从旧到新安全删除，绝不跟随符号链接越界删除。
- **严格非合成库门控**（`crates/remote-agent/src/intel/pool/launch.rs`）：
  - `clangd_index_args(is_synthetic, allow_bg_index)`：
    - `ProjectMeta::Synthetic`（无真实编译库）：**无论开关如何均强制** `--background-index=false`。
    - `ProjectMeta::File`（真实 `compile_commands.json`）：默认 `--background-index=false`；仅在显式开启时附加 `--background-index=true --background-index-priority=low`。

### 4.2 `FTCZ1` 分块 Deflate 传输

| 层级 | 模块 | 关键常量 / 行为 |
| --- | --- | --- |
| 帧协议（纯 `std`） | `crates/remote/src/bundle/compress.rs` | `18 B` 文件头（`FTCZ1` + `codec u8` + `chunk_max_raw u32 LE` + `expected_total_raw u64 LE`）；每帧 `9 B` 头（`chunk_codec` + `raw_len` + `wire_len`）；`9 B` 结束哨兵 `(Raw, 0, 0)`，严禁尾随字节；默认块 `256 KiB`（上限 `16 MiB`）、总原始上限 `512 MiB`、单块开销上限 `1024 B`；不可压缩块自动回退 `Codec::Raw` |
| Deflate 后端 | `crates/app/src/language/ftcz_deflate.rs` | `DeflateChunkCodec`（`flate2` RFC 1951 raw DEFLATE）；默认级别 `3`（夹紧至 `0..=9`）；解压输出初始容量上限 `64 KiB` 并用 `.take(expected_raw_len + 1)` 拦截解压炸弹 |

### 4.3 `glibc` 部署前预检

| 层级 | 模块 | 关键逻辑 |
| --- | --- | --- |
| 解析与基线 | `crates/remote/src/toolchain_glibc.rs` | 解析 `ldd --version`（识别并拒绝 `musl`）与 stderr 中最高 `GLIBC_X.Y` 缺失符号；提供 `check_clangd_glibc_compat` 与基线建议 |
| 预检策略 | `crates/app/src/language/glibc_check.rs` | `preflight_clangd_deploy(server_glibc_raw, target_arch, bundle_min_glibc)` 输出 `PreflightLevel::{Ok, Warn, Block}`：`server < required`（如 CentOS 7 `2.17 < 2.18`）直接 `Block` 并提示复用 `prebuilts/clang` 或静态包；Alpine/`musl`、缺失 `ldd` 或 `aarch64`（官方无独立 Linux ARM64 zip 包）返回 `Warn` |

---

## 5. Nordlys / Carbon 复用组件（`crates/app/src/view/lsp_widgets.rs`）

纯样式辅助函数，保持与工作台一致的低对比度层级与等宽指标排版（待各面板接线后调用）：

| 辅助函数 | 用途 | 关键规格 |
| --- | --- | --- |
| `hover_card(p, sig, macro_val, doc, pinned)` | 悬浮类型签名/文档卡片 | `max_w = 520px`，`p.elevated` 底色，可选 `宏展开` 徽章与 `已固定` 指示 |
| `diagnostic_pill(p, errors, warnings)` | 状态栏诊断摘要胶囊 | 双零返回 `None`；`20px` 高，圆点 + 等宽计数 |
| `format_diag_counts(errors, warnings)` | 诊断纯文本摘要 | 如 `2 错误 · 1 警告`，双零返回空串 |
| `call_hierarchy_row(...)` | 调用层级树行组件 | `24px` 高，每层缩进 `14px`（最多 `12` 层），含加载/展开图标、`循环` 警告徽章与右对齐 `file:line` |
