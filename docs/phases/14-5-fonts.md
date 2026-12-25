# 0.14.5 · JetBrains Mono 网格与自定义字体／选区颜色

本轮在 0.14.4 基础上增加字体和选区颜色的自定义，同时保留 Diff 偏移修复、临时滚动条、SSH Git Graph 与安装器运行库自动安装。公开下载仍是 0.14.2。

## JetBrains Mono 字距修复

问题来源在 Windows 的 ASCII 固定网格路径（[ascii.rs](../../crates/app/src/view/shapes/ascii.rs)）。GPUI 0.2.2 的 `force_width` 会先保留字形自然的小数步进，当累计偏移超过 1px 后才跳到整数 cell 边界。JetBrains Mono 的 advance 为 0.6em：16px 时自然步进 9.6px、网格 cell 为 10px，前 2~3 个字符按 9.6px 排，之后突然贴到 10px 网格，词内字距不均，看起来“跳字”。字体列表中的其他窄步进字体也会在较大字号出现同一问题。

现在 ASCII 固定网格每个字符统一使用整数 `cell × 字符位置` 锚点（不再在自然偏移和网格锁点之间混用），与光标、点击命中和选区格子保持同一坐标系；字形本身仍由原字体渲染。`Face::cell()` 为 `JetBrains Mono` 明确按 0.600em 计算，字号 + 行高仍可独立调整。关闭连字和全角字符仍使用原有的 grapheme/宽字符分段落路径。

测试：`fonts::tests` 验证 JetBrains Mono 16px cell=10 与自定义字体名称保留；`--smoke-appearance` 使用真实 DirectWrite 文本系统绘制字体预览、终端和编辑器样例。

## 自定义字体

- 设置页「终端 → 字体」和「编辑器 → 字体」保留八个内置预设、字号／行高步进、紧凑与还原。
- 新增「自定义字体…」输入框：输入系统已安装字体名称并点「应用」；找不到字体时在该设置模块报错，不会静默写入不可用名称。可「清除自定义」恢复默认预设，保留字号和行高。
- `forgeterm.toml` 中 `terminal.font.family` / `editor.font.family` 也接受任意已安装字体名（最多 128 字节，不能含控制字符）；省略或使用内置名时行为不变。
- 内部用可复制的 interned 字体名，`Face` 仍保持 `Copy`；偏好版本升级到 `workbench-v5`，保存自定义字体名及选区颜色。旧 `workbench-v4` 及更早文件继续只读迁移，保存时写入 v5，旧文件保留。
- 字体仍不由程序分发；缺失时预览显示「字体缺失，已用系统字体」。

## 自定义选区背景与文字颜色

「设置 → 外观 → 框选颜色」新增独立卡片，终端与编辑器共用同一组选区颜色：

| 项 | 行为 |
| --- | --- |
| 选区背景 | 输入 `#RRGGBB`；未设置时跟随主题的 accent 淡化色 |
| 选区文字 | 输入 `#RRGGBB`；未设置时按背景自动选可读前景色（至少 4.5:1 对比） |
| 跟随主题 | 单项清除自定义，回到自动配色；没有配置时使用旧主题行为 |
| 取消 / 应用 | 输入框内 Enter 等同应用，Esc 仅取消当前输入，不关闭设置 |

`forgeterm.toml` 同步支持：

```toml
[appearance]
selection = { background = "#3A566B", foreground = "#FFFFFF" }
# 单项设为 "auto" 表示跟随主题自动配色。
```

实现细节：

- 编辑器在构建 `Frame` 时使用自定义前后景生成选中 run；`Palette::selection_colors` 集中处理默认淡化、自定义颜色和自动对比，覆盖多选、当前行/活动高亮与折行末端选区。
- 终端（Windows 保留 Glyph display list；Linux/macOS Band）仍缓存与选区无关的基础字形。自定义背景绘制在字形之前；设置自定义文字色时，基础 pass 跳过选中格子的原前景，再按 run 边界仅重绘选区内的 grapheme/ASCII 段，避免宽字和组合字符错位。缓存不因选区颜色变化失效。
- 设置改动通过既有原子 `workbench-v5` 保存，支持撤销和关闭设置后重载；TOML 覆盖项仍在图形设置中标记并由文件管理。

## 远端开发工具面板与索引流程重排

原来的「远端开发工具」把所有状态混在八行里，用户不知道先点「检查环境」「部署代理」「启用查询」还是「构建模块索引」。本轮把它改为按步骤分组的操作面板（设置中的远端索引卡片共用同一内容）：

1. **推荐下一步横幅**：根据当前状态只强调一个下一步：检查环境 → 部署配套代理 → 绑定项目 → 允许查询 → 部署 clangd；处理中显示阶段并提供取消，不把已安装状态和待处理操作混在一起。
2. **① 账号与配套代理**：区分 SSH 账号/架构、代理未部署/可并排安装/已校验；明确只影响当前 Linux 登录账号，不替换 `~/.local/bin` 代理或其他账号。
3. **② 项目与查询权限**：显示已绑定物理路径和是否允许本次会话查询；明确工具部署不等于源码授权，撤销查询单独操作。
4. **③ 语言工具**：C/C++ clangd、Java JDT LS + JDK、Universal Ctags 各自成卡，显示可用/未安装状态、版本、来源、部署大小、路径与卸载。JDK 状态收拢在 Java 卡片里，不再作为独立模糊行。
5. **④ 跳转与符号索引**：明确分成两条路径——**语义跳转**（F12/声明/引用/预览/重命名，按需查询，**无需先建全库**）和**模块符号索引**（Ctags，仅扫描所选子模块，用于 Ctrl+T 符号与 Ctrl+Shift+O 大纲）。底部单独复用「选择模块并构建…」按钮，避免误以为它就是 clangd 跳转前置步骤。

同时修正了配套代理缺失时的误导提示：若当前账号尚未部署新代理，点击跳转或模块索引不再只提示旧的 `~/.local/bin/forge-remote-agent`，而是明确要求按 **Ctrl+Shift+I** 打开面板，点击「部署代理…」并重新检查。

## 内核子目录 compile_commands.json

授权项目根可能是 `operation/alps`，内核实际在 `kernel-5.10/`。原先仅检查项目根是否有 `compile_commands.json`，导致已有内核编译库也显示缺库。现在远端语言服务会从当前文件所在目录向上查找最近的有效 `compile_commands.json`（必须位于已授权项目内、普通文件、无链接、≤256 MiB）；最近条目目录必须在项目授权根内，include 路径仍只能指向授权项目内且经过真实路径验证。clangd 的私有工作数据库仍为单文件重建，不把原始数据库直接交给 clangd。桌面端不再以项目根 hints 的缺库状态直接禁用 F12/语义菜单，由实际查询给出当前文件是否有可用条目的明确错误。

本轮同步重建了 Linux `forge-remote-agent`（含嵌套数据库查找），因此 0.14.5 桌面端内置代理与新交付的 `forge-remote-agent` 摘要一致；旧 0.14.3/0.14.4 侧载代理仍可继续使用旧逻辑，但需要新代理才支持内核子目录编译库。

## 验证

- `cargo test --locked --offline --workspace --no-fail-fast`：748 通过、0 失败、34 忽略（新增 v4→v5 迁移、自定义字体/选区 v5 往返、TOML 解析/恢复、自动对比、选区 run 颜色、终端缓存不复建、子目录 compile_commands 查找测试）。
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`、`cargo fmt --all -- --check`、`git diff --check`：通过。
- 正式 Release 11 组 GUI 冒烟通过：`kits`、`edges`、`editor`、`settings`、`motion`、`appearance`、`backdrop`、`test`、`hosts`、`config`、`grid`。其中 `--smoke-appearance` 验证自定义字体保存重载（Windows 使用 Consolas 自定义槽）、选区背景/前景保存及单项恢复、默认值恢复与撤销；`--smoke-grid` 验证 DirectWrite ASCII 固定网格与自定义选区颜色绘制。
- 安装器 8 种组件组合 EXTRACTONLY 全部通过（文件数 11/289/15/293/439/717/443/721），逐文件 SHA-256、内嵌 VC++ 运行库摘要、非空目录拒绝、注册表/快捷方式存在状态不变和解包程序冒烟均通过；具体数值见交付说明 `0.14.5-使用与实测.md`。
- 本地 `--smoke-bridge` 的 Git Bash/SFTP 夹具因 MSYS `/c/...` 路径与夹具预期不一致未通过，仅列为测试夹具限制，不影响正式安装包。
