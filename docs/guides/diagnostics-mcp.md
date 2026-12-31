# 开发者诊断与 MCP

ForgeTerm 提供可选的**仅本机**诊断与控制通道（Windows 命名管道 / Unix Domain Socket）。它默认关闭，且**永远不会监听 TCP 网络端口**，适合本机排障以及接入 Antigravity / Claude / Codex 等 MCP 客户端。

## 1. 开启方式

### 方式 A：在设置中开启（持久化）

打开 **设置 → 关于 → 开发者诊断与 MCP**：

1. 开启 **启用本机诊断通道**：立即创建本机命名管道或 Unix Socket，并显示当前端点路径。
2. 如需让本机 CLI/MCP 执行交互操作，再按需开启 **允许模拟点击与按键**。默认保持关闭（纯只读排查）。
3. 点击 **复制管道路径** 可获取当前端点；点击 **复制 MCP 配置** 可直接复制 JSON 配置片段。

### 方式 B：命令行临时启动

使用 `--diag` 参数启动 ForgeTerm，仅在本次进程内临时开启诊断通道（不覆盖已保存的开关状态；模拟控制仍受「允许模拟点击与按键」开关保护）：

```powershell
forgeterm.exe --diag
```

## 2. 构建与使用 CLI（`forgeterm-ctl`）

安装包**不包含** `forgeterm-ctl.exe`；如需使用 CLI 或 MCP，请先在仓库根目录自行构建：

```powershell
cargo build --locked --offline --release -p forgeterm-ctl
```

构建产物位于 `target/release/forgeterm-ctl.exe`（Linux / macOS 为 `target/release/forgeterm-ctl`）。可将其加入系统 `PATH`，或在 MCP 配置中使用完整绝对路径。

`forgeterm-ctl` 默认通过配置目录下的 `diag-active.json` 自动连接到正在运行的 ForgeTerm 诊断通道：

- 启动 MCP stdio 服务：

  ```powershell
  forgeterm-ctl.exe mcp
  ```

- 多实例或自定义端点时，使用 `--pipe` 覆盖发现文件地址（**`--pipe` 必须放在 `mcp` 或其他子命令之前**，`mcp` 后不接受额外参数）：

  ```powershell
  forgeterm-ctl.exe --pipe \\.\pipe\forgeterm-diag-12345 mcp
  ```

- 如 ForgeTerm 通过环境变量 `FORGETERM_CONFIG_DIR` 指定了自定义配置目录，调用 `forgeterm-ctl` 时也需设置相同的 `FORGETERM_CONFIG_DIR`，以便定位对应的 `diag-active.json`。

- Windows PowerShell 5.1 下查看含中文输出（如 `atlas 壁纸`）时，建议先将控制台输出编码设为 UTF-8 以避免乱码：

  ```powershell
  [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
  forgeterm-ctl.exe atlas 壁纸
  ```

- 查看完整子命令与参数说明：

  ```powershell
  forgeterm-ctl.exe --help
  ```

### 支持的方法与 MCP 工具

MCP 服务支持协议版本 `2024-11-05`、`2025-03-26`、`2025-06-18`（默认 `2024-11-05`），并为每个工具提供 MCP 2025 `annotations`（`readOnlyHint`、`idempotentHint`、`destructiveHint`），便于客户端区分只读查询与有副作用的控制操作。

| 类型 | 诊断方法（CLI / MCP 工具） | 说明 |
| --- | --- | --- |
| 只读排查 | `ping`、`state`、`terminal`、`editor`、`prefs`、`f12_trace`、`events`、`layout`、`screenshot` | 读取版本/端点、工作区状态、终端/编辑器元数据快照、偏好、F12 追踪、事件、布局与窗口截图 |
| 只读内容/检索 | `terminal_read`（`terminal-read` / `forgeterm_terminal_read`） | 读取终端最近文本行（`tab_index` 可选；`lines` 为 `1..=500`，默认 `80`；`redact` 默认 `true`；上限 64 KiB） |
| 只读内容/检索 | `editor_read`（`editor-read` / `forgeterm_editor_read`） | 读取编辑器/日志行范围（`tab_index` 可选；1-based `start_line`/`end_line`，默认 200 行、单次最多 300 行；上限 64 KiB） |
| 只读内容/检索 | `remote_list`（`remote-list` / `forgeterm_remote_list`） | 列出当前远程项目目录树已展开/加载的条目（`max_entries` 为 `1..=500`，默认 `200`；支持不区分大小写的 `filter` 子串过滤） |
| 只读内容/检索 | `atlas_lookup`（`atlas` / `forgeterm_atlas_lookup`） | 检索内置 AOSP/MTK/RK 知识图谱（`query` 可选；`limit` 为 `1..=20`，默认 `8`），返回典型路径、配置宏与安全 `grep` 模板 |
| 交互控制（需开启开关） | `select_tab`、`open_settings`、`close_settings`、`execute_command`、`set_pref`、`send_key`、`send_text`、`click`、`trigger_f12`、`toggle_follow`、`set_remote_root` | 切换标签、开关设置、执行命令、修改偏好、模拟按键/文本/点击及触发 F12 |

> - 未开启 **允许模拟点击与按键** 时，调用任何交互控制方法都会返回拒绝错误提示。
> - `forgeterm_terminal` 与 `forgeterm_editor` 仅返回元数据快照；需要读取文本内容时请调用 `forgeterm_terminal_read` 或 `forgeterm_editor_read`。
> - `forgeterm_send_text` 已升级支持最多 **4096 UTF-8 字节**（禁止 `\0` 与控制字符），并新增可选布尔参数 `append_enter`（默认 `false`），可在发送文本后自动补发一次回车。
> - 交互控制工具中，`execute_command`、`send_key`、`send_text`、`click` 的 `annotations.destructiveHint` 为 `true`。

## 3. 快速定位 AOSP / MTK / RK 文件（避开 `files.db`）

在大型 Android 源码树根目录直接裸跑 `grep -r` 容易卡在或刷出 `out/.module_paths/files.db` 等巨型文件。可先用 Atlas 查询典型路径与安全搜索前缀：

- CLI（PowerShell 5.1 先执行 UTF-8 编码设置）：

  ```powershell
  [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
  forgeterm-ctl.exe atlas 壁纸
  ```

- MCP 工具调用（`forgeterm_atlas_lookup`）：

  ```json
  { "query": "壁纸", "limit": 8 }
  ```

返回结果会给出对应的 `mtk_paths`、`rk_paths`、`aosp_paths`、`config_keys`、`search_hint` 以及通用的 `safe_grep_prefix`：

```text
grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts
```

先按返回路径和 `search_hint` 缩小目录范围再执行搜索，可避免扫入 `out/`、`out_sys/`、`.git/`、`prebuilts/` 与 `out/.module_paths/files.db`。

## 4. 配置 MCP 客户端

可在设置页点击 **复制 MCP 配置** 直接粘贴以下 JSON。若 `forgeterm-ctl.exe` 不在系统 `PATH` 中，请将 `command` 替换为完整绝对路径（如 `C:\\path\\to\\target\\release\\forgeterm-ctl.exe`）；Linux / macOS 请使用 `forgeterm-ctl`。如需覆盖发现文件或指定配置目录，可在 `args` 中把 `["--pipe", "<endpoint>", "mcp"]` 放在前面，或在客户端配置中设置 `env.FORGETERM_CONFIG_DIR`。

### Antigravity

在 Antigravity 的 MCP 配置文件（`mcp_config.json`）中添加：

```json
{
  "mcpServers": {
    "forgeterm": {
      "command": "forgeterm-ctl.exe",
      "args": ["mcp"]
    }
  }
}
```

### Cursor

在项目级 `.cursor/mcp.json` 或用户级 `~/.cursor/mcp.json` 中添加：

```json
{
  "mcpServers": {
    "forgeterm": {
      "command": "forgeterm-ctl.exe",
      "args": ["mcp"]
    }
  }
}
```

### Claude（Claude Desktop / Claude Code）

在 `claude_desktop_config.json`（或 Claude Code 的 MCP 配置）中添加：

```json
{
  "mcpServers": {
    "forgeterm": {
      "command": "forgeterm-ctl.exe",
      "args": ["mcp"]
    }
  }
}
```

### Codex

在 `~/.codex/config.toml` 中添加：

```toml
[mcp_servers.forgeterm]
command = "forgeterm-ctl.exe"
args = ["mcp"]
```

## 5. 隐私与安全

- 仅使用本机命名管道（Windows）或 Unix Domain Socket（Unix），不开网络端口。
- 诊断通道默认关闭，交互控制默认关闭，需显式开启。
- 元数据快照（`state`、`terminal`、`editor`）做路径裁剪与脱敏，不包含密码、私钥或剪贴板内容。
- 内容读取均为**有界读取**：
  - `terminal_read` 限制 `1..=500` 行 / 64 KiB，且**默认启用敏感信息脱敏**（`redact: true`，遮蔽 `Authorization: Bearer/Basic`、`sk-*`、`ghp_/gho_/ghu_/ghs_/ghr_*`、`password=`/`passwd=`/`secret=` 等）。
  - `editor_read` 限制单次最多 `300` 行 / 64 KiB，仅返回末尾最多 3 级 `path_tail`（不输出完整本机/远程主目录路径）；注意其**不会**对文件内容执行终端式正则脱敏，调用时请避免主动读取密钥文件。
  - `remote_list` 限制最多 `500` 条目录项。
