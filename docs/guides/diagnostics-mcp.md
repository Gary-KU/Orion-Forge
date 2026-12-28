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

## 2. 使用 CLI（`forgeterm-ctl`）

配套命令行工具 `forgeterm-ctl` 会通过本机发现文件自动连接到正在运行的 ForgeTerm 诊断通道。

- 启动 MCP stdio 服务：

  ```powershell
  forgeterm-ctl.exe mcp
  ```

- 查看完整子命令与参数说明：

  ```powershell
  forgeterm-ctl.exe --help
  ```

当前诊断通道支持的方法分为两类：

| 类型 | 方法名 | 说明 |
| --- | --- | --- |
| 只读排查 | `ping`, `state`, `terminal`, `editor`, `prefs`, `f12_trace`, `events`, `layout`, `screenshot` | 读取版本/端点、工作区状态、终端/编辑器快照、偏好、F12 追踪、事件、布局与窗口截图 |
| 交互控制（需开启开关） | `select_tab`, `open_settings`, `close_settings`, `execute_command`, `set_pref`, `send_key`, `send_text`, `click`, `trigger_f12`, `toggle_follow`, `set_remote_root` | 切换标签、开关设置、执行命令、修改偏好、模拟按键/文本/点击及触发 F12 |

> 未开启 **允许模拟点击与按键** 时，调用任何交互控制方法都会返回拒绝错误提示。

## 3. 配置 MCP 客户端

可在设置页点击 **复制 MCP 配置** 直接粘贴以下 JSON。若 `forgeterm-ctl.exe` 不在系统 `PATH` 中，请将 `command` 替换为完整绝对路径；Linux / macOS 请使用 `forgeterm-ctl`。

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

## 4. 隐私与安全

- 仅使用本机命名管道（Windows）或 Unix Domain Socket（Unix），不开网络端口。
- 诊断通道默认关闭，交互控制默认关闭，需显式开启。
- 诊断快照默认脱敏，不包含密码、私钥、剪贴板或完整文档内容。
