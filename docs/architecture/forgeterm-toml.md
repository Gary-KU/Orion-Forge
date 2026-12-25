# 用 forgeterm.toml 同步常用设置

只把 [forgeterm.toml 示例](../../examples/forgeterm.toml) 复制到自己的 dotfiles 仓库。ForgeTerm 只读取这一份文件。配置目录里的会话、授权、历史和其他本机数据不需要加入 Git。

## 先试一次热重载

在「设置」中打开配置目录，新建 UTF-8 编码的 `forgeterm.toml`。写入以下内容并保存。关闭设置后，将 `"Modern Dark"` 改为 `"Modern Light"` 再保存，观察已打开窗口的主题变化。

```toml
version = 1

[appearance]
theme = "Modern Dark"
```

省略的字段仍由图形设置管理。删除某个字段，会恢复它被文件接管前的值。删除整个文件，会撤销全部文件覆盖。只保留 `version = 1` 也可清空覆盖。

| 系统 | 默认文件位置 |
| --- | --- |
| Windows | `%APPDATA%\ForgeTerm\forgeterm.toml` |
| Linux | `$XDG_CONFIG_HOME/forgeterm/forgeterm.toml`，未指定时为 `~/.config/forgeterm/forgeterm.toml` |
| macOS | `~/Library/Application Support/ForgeTerm/forgeterm.toml` |

## 让不同机器直接读取同一份 Git 文件

用环境变量 `FORGETERM_CONFIG_FILE` 指向本机仓库中的绝对路径。文件名须为 `forgeterm.toml`。程序启动时选择路径，改环境变量后需要重新启动。以后改文件只需保存，Git 更新替换文件也会被检测到。

Windows PowerShell，假设仓库位于用户目录下，且 ForgeTerm 已加入 PATH。

```powershell
$env:FORGETERM_CONFIG_FILE = Join-Path $HOME 'dotfiles\forge\forgeterm.toml'
forgeterm.exe
```

Linux 和 macOS 终端，假设可执行文件已加入 PATH。

```sh
FORGETERM_CONFIG_FILE="$HOME/dotfiles/forge/forgeterm.toml" forgeterm
```

未设置这个变量时，程序在 ForgeTerm 配置目录下查找该文件。原有 `FORGETERM_CONFIG_DIR` 仍控制本机配置目录。选择外部文件不会改变其他设置的存放位置。程序不从当前项目或远端目录自动加载配置。

## 可用字段

首行声明 `version = 1`。其他字段均可省略。键名和枚举值区分大小写。

| 字段 | 可用值与效果 |
| --- | --- |
| `appearance.theme` | 内置主题英文存储名，例如 `"Modern Dark"`、`"Nordlys Night"` 或 `"Archival Paper"` |
| `appearance.motion` | `"reduced"`、`"standard"` 或 `"rich"` |
| `appearance.dense` | `true` 启用紧凑侧栏 |
| `appearance.show_status_bar` | `false` 隐藏常驻状态栏，重要消息和传输进度仍可出现 |
| `appearance.selection` | 可选 `{ background = "#RRGGBB", foreground = "#RRGGBB" }`，自定义终端和编辑器的选区背景及文字颜色；单项设为 `"auto"` 会跟随主题自动对比 |
| `terminal.cursor` | `"bar"`、`"block"` 或 `"underline"` |
| `terminal.line_numbers` | 布尔值，是否在终端左侧显示随滚动缓冲变化的行号栏；快捷键 `Ctrl+Shift+N` |
| `terminal.font`、`editor.font` | 各自完整指定 `family`、`size`、`line_height`，单位为逻辑像素。字号 10–30，行高至少为字号加 2，最多 48 |
| `editor.line_numbers` | 布尔值，是否显示行号 |
| `editor.word_wrap` | 布尔值，是否自动换行 |
| `editor.indent` | 例如 `{ tab_width = 8, spaces = false }`。宽度可设为 2、4、8。必须同时给出两项，保存后使用固定缩进。希望按语言自动设置时删除该项，并在图形设置中开启自动缩进 |

内置预设为 `Consolas`、`Cascadia Mono`、`JetBrains Mono`、`Courier New`、`Lucida Console`、`Source Code Pro`、`Menlo` 或 `DejaVu Sans Mono`。`family` 也可填写任意已安装的系统字体名称（最多 128 字节），设置面板里的「自定义字体…」提供同样的输入；未安装的字体在预览中会提示并回退。配置不分发字体，不同机器若需相同字形，应各自安装同一字体。

## 生效与错误处理

- 文件托管的选项在图形设置中会提示由 TOML 管理。修改其他选项仍可正常保存。恢复默认值保留文件覆盖，程序不会重写 TOML，也不会把覆盖值抄进本机偏好文件。
- 设置面板打开或正在保存时，新的有效配置会等到面板关闭且写入完成后应用。设置关闭后通常约一秒生效。
- 后台每 800 毫秒按文件名读取，发现变化后间隔 160 毫秒复读，内容一致才解析。空闲时不请求绘制。文件按内容比较，可识别同长度替换。逐次保存或 Git 切换分支时，建议用原子替换避免中间状态。
- 只接受不超过 16 KiB 的普通文件，拒绝路径穿越和符号链接。可直接指定 Git 工作树中的文件。不要把凭证写入该文件。启动命令、复制粘贴策略、授权、历史、主机、路径及其他未列字段均不接受。
- 遇到格式错误、未知字段、非法值或不可读文件，保留最近一次有效设置并提示。首次启动遇到错误时沿用本机偏好。空文件不是有效配置。

## 验证

在仓库根目录运行单元测试和独立的 GPUI 窗口检查。窗口检查使用隔离的临时目录，覆盖启动加载、原子替换、错误恢复、图形界面保存、删除和重建。

```sh
cargo test --locked --offline -p forgeterm config_file::
cargo run --locked --offline -p forgeterm --bin forgeterm -- --smoke-config
```
