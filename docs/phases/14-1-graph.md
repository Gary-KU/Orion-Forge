# ForgeTerm 0.14.1 · 代码导航、Git Graph 和快捷键速查

## 从工作台进入

按 **Ctrl+K** 打开操作菜单，选择「快捷键速查」。宽窗口可以点底部「快捷键」，已有右栏时可以点「会话」旁的「快捷键」。右栏默认收起，打开后根据当前终端、本地代码、远端代码、日志和提交图切换内容。分屏时另列窗格操作。窄窗口改为临时浮层。底部的「自定义快捷键」直达已有设置。

速查读取当前绑定。已取消的组合会隐藏，重映射后的组合按实际设置显示。原先传给 Shell 的默认 Ctrl+K 现在打开操作菜单，已自定义占用此键的操作优先。Ctrl+Shift+K 仍是已保存的快捷命令。

| 位置 | 操作 | 效果 |
| --- | --- | --- |
| 本地与绑定的远端代码 | Ctrl+单击，macOS 为 Cmd+单击 | 鼠标命中标识符时显示下划线，单击复用 F12 |
| 阅读跳转 | Alt+← / Alt+→，或鼠标侧键 | 返回 / 前进 |
| 远端代码 | F12 / Ctrl+Shift+O / Ctrl+T | 定义、大纲、符号查询。空白处 Ctrl+T 仍需要输入 |
| 工作台 | 左轨 Git / Ctrl+Shift+G | 展开工作区变更 / 打开完整提交图 |
| 编辑器右键或 Ctrl+K | 查看当前文件提交历史 | 使用当前文件相对路径过滤 |
| 提交图 | Ctrl+F / F5 / ↑↓ | 搜完整提交消息、作者或 SHA，刷新，选择相邻提交 |
| 变更文件 | 单击文件 / F7 / Shift+F7 / Esc | 查看只读差异，下一块，上一块，返回 |

## 远端索引

先在原 SSH 标签使用 Ctrl+Shift+E 绑定 Linux 项目。点击底部索引状态进入设置。选择探测、部署已验证工具包或构建当前子目录的 ctags 模块索引。缺少编译库时按提示在项目根生成 compile_commands.json。发现的 AOSP clangd 和 JDK 仅供选择，填入后需确认才会采用。工具部署、路径修改和建库有各自的确认步骤。

首次索引查询确认后，授权只存于原 SSH 会话和当前目录绑定。也可以在设置显式开启或撤销。切到另一 SSH 会话、重绑同一路径、变更工具都需要重新确认。远端 CSS 等仍保留独立的单次文档发送确认。点击跳转前重新检查归属，悬停只查可见文本。详见[索引与安装](14-project-index.md)。

本次扩展了 `--index-stdio`，协议版本为 **2**。请同步构建并更新 Linux 端 `~/.local/bin/forge-remote-agent`。桌面安装包不会上传代理、工具或执行仓库中的候选程序。

## Git Graph 的读取范围

- 本地使用已打开的工作区根，远端使用绑定的 ProjectRoot 及其物理目录。只在用户进入 Git 时读取。切到其他主机不会沿用上一台的标签标题、路径或连接。重新绑定使旧页面失效。
- 两端共用经校验的 Git 参数和解析器，远端使用独立受管 RPC 通道。系统 Git 通过固定参数启动，禁用可选锁、外部差异驱动、textconv、自动拉取与交互式凭据提示。无 SFTP 拉取对象库。
- 仓库根须有普通 .git 目录。链接、外部 worktree、共享对象库、外部过滤或 include 配置会被拒绝。部分 Android repo 管理的子仓库因此需要独立普通检出。路径框接受仓库内相对路径。SHA 仅接受 7 至 40 位十六进制。当前面向 SHA-1 仓库。
- 活动终端发起后可在详情中选择「填入 git show · 不执行」。只有原终端仍然有效、项目相同且提示符为空时才填入固定参数和完整 SHA，不加回车。点击短 SHA 可复制完整值。
- 主列表用 GPUI 虚拟滚动。每页 200 条，RPC 单页上限 300，扫描上限偏移 1000 万。搜索按实际扫描条数翻页，一轮最多自动查 5 页，可继续加载。完整历史跨页保持拓扑，绘制 10 条完整轨道和溢出标记。文本搜索省略中间提交，命中行独立显示。达到 1 万条可手动继续并释放上一批列表。
- 详情显示 UTC 时间、完整消息、父提交、文件及增删行数。合并按第一父提交比较。工作区对照 HEAD，含已暂存与未跟踪文件。单次差异限制 400 KiB，消息 128 KiB，变更列表 4096 项，拒绝不可打印数据和越界输出。

## 主要文件

| 功能 | 路径 |
| --- | --- |
| 快捷键、菜单、工作台入口 | `crates/app/src/commands/reference.rs`、`commands.rs`、`hub.rs`、`hub/menu.rs`、`main.rs`、`view.rs`、`view/chrome.rs` |
| 索引和跳转 | `crates/app/src/input.rs`、`input/symbol.rs`、`language/index.rs`、`language/index/run.rs`、`language/remote_intel.rs`、`view/gallery/index.rs`、`bridge.rs`、`bridge/open.rs`、`crates/remote/src/toolchain.rs` |
| 只读查询与 RPC | `crates/remote-agent/src/git.rs`、`git/command.rs`、`git/parse.rs`、`index.rs`、`lib.rs` |
| 泳道、分页与原生视图 | `crates/project/src/lanes.rs`、`crates/app/src/git.rs`、`git/actions.rs`、`view/lanes.rs`、`view/graph.rs`、`view/graph/list.rs`、`view/graph/patch.rs` |
| 集成检查 | `crates/app/src/smoke/editor_smoke/graph.rs`、`smoke/bridge_smoke/grants.rs`、`language/index/run/smoke.rs`、`crates/remote-agent/tests/index.rs` |

## Windows x64 验收

本阶段使用 ui-nordlys 工作树及原有离线缓存。以下为本轮 Windows 实测。

```powershell
$env:TEMP = 'C:\Users\11238\AppData\Local\Temp\eda_work'
$env:TMP = $env:TEMP
$env:CARGO_TARGET_DIR = "$env:TEMP\ft-work\target"
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo build --release --locked --offline -p forgeterm
```

| 检查 | 结果 |
| --- | --- |
| 工作区默认测试 | 574 通过，0 失败，28 默认忽略 |
| 严格 Clippy | 退出码 0，工作区无 Clippy 诊断 |
| 单独补跑默认忽略的测试 | 14 项 Bash、本地 SFTP 与物理路径保护，2 项 Windows OpenSSH，1 项真实窗口标题栏，共 17 项通过 |
| 发布构建 | 优化构建用时 1 分 13 秒。MSVC 有生成导入库的信息，Cargo 提示依赖 proc-macro-error2 v2.0.1 存在未来兼容性问题 |
| 原生窗口 | 欢迎界面、工作界面双击最大化与还原，侧栏拖动 300 → 410，折叠再打开，主机拖动分组均通过 |
| 发布版 smoke | bridge、appearance、settings、hosts、editor、backdrop、motion、workspace 全部退出码 0 |
| 调试版专项 | editor 和 bridge 通过。右侧速查栏打开、绘制、关闭后原 SSH 测试标签不变。模拟 AOSP 候选填入与取消、授权与撤销、索引导航检查通过 |

本地 Git 测试使用独立临时仓库，进入 GPUI 窗口后通过键盘路由打开菜单和提交图，检查两次提交、提交正文检索、分支和路径过滤、变更块定位、未跟踪文件差异和关闭标签。发布版输出摘录如下。

```text
git_graph=PASS commits=2 hunks=2 menu=true shortcut_rail=true message_search=true filters=true worktree_diff=true
sidebar_drag=300->410 drawer_and_tab_relocated=true collapse_reopen=true
motion: idle_ms=510 callbacks=0 pending=false
```

动效输出只是本次短时观测。未在大型 AOSP 或 Linux 内核仓库测量 Git Graph 帧率和首屏时间。其余 11 个默认忽略用例涉及外部语言服务、Ctags、隔离 SSH、rclone、音频、稀疏文件、百会话压力与磁盘计时。未运行 Linux 专用 stdio 用例、真实 SSH Git 端到端联测及 macOS 鼠标实测。没有改动用户安装或重启已有会话。

### 产物

```powershell
$out = (Resolve-Path '../ForgeTerm-0.14.1-Graph').Path
$exe = Join-Path $out 'ForgeTerm.exe'
$tools = Join-Path $env:TEMP 'forge-pack-041'
Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR/release/forgeterm.exe" -Destination $exe
& ./packaging/build.ps1 -Executable $exe -Iscc "$tools/iscc/tools/ISCC.exe" -ChineseFile "$tools/ChineseSimplified.isl" -OutputDir $out
& ./packaging/verify.ps1 -Setup "$out/ForgeTerm-Setup-0.14.1-x64.exe" -Executable $exe -WorkDir $env:TEMP -SmokeTest
```

| 文件 | 字节 | SHA-256 |
| --- | ---: | --- |
| ForgeTerm-Setup-0.14.1-x64.exe | 11,182,987 | `F1E7EEA75816822B2AB142ADC5B84C7390438E49B3D44E43BCC362DDF42B2DF1` |
| ForgeTerm.exe | 32,486,400 | `08FBF6445EC50BCB1E9CB4D3E7DEF889FB66F0727B4198401EFB67075ABCA9ED` |

隔离解包退出码 0。核对 7 个文件，拒绝非空目录。快捷方式及注册信息的存在状态未改变，解包后的启动检查退出码 0。
