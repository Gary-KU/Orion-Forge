# ForgeTerm 0.8 · 原生工作台预览

本地设计验证版本，基于 f6bf52ac86140a75ec93e374de6fabf0d1546a39。2026-12-18 在 Windows x64 上编译并实际运行。没有覆盖 0.8 的安装目录、源码、安装包或远程仓库。

## 开始使用

运行 ForgeTerm-Preview.exe。无参数启动直接进入空白工作台，点「新建终端」才创建 PTY。左下角「启动设置」或 `--welcome` 可以打开引导。预览仍使用 ForgeTerm 用户配置目录，可用 FORGETERM_CONFIG_DIR 单独指定。主题名存入独立的 theme-v1 文件。手动保存启动设置、收藏或布局会写入当前配置目录。测试使用隔离目录。

| 操作 | 入口 |
| --- | --- |
| 新建默认终端 | Ctrl+Shift+T |
| 切换打开的标签 | 点标签、点「会话」里的同编号条目、Ctrl+1 到 Ctrl+9 或 Ctrl+Tab |
| 管理空间 | Ctrl+Shift+B 折叠侧栏。点「分屏」并排显示两个标签，点右窗可交换位置 |
| 三种主题 | 点左下主题名或按 Ctrl+Shift+L，在 Matte Obsidian、Pine Ink 和 Archival Paper 间轮换 |
| 项目与调试 | 「项目」区打开目录、搜索或查看 Git。「工具」区管理调试、设备和布局 |
| 远程文件 | 在 SSH 或交互式 SFTP 标签按 Ctrl+Shift+E。核对预填的目标后确认。图形 SFTP 要求已信任的主机和公钥认证 |
| 远程编辑 | 方向键选中，Enter 进入目录，E 打开 1 MiB 以内的 UTF-8 文件。Ctrl+Shift+S 可另存本地副本 |

**保存前请留意**　远程 Ctrl+S 经确认后在同目录创建新修订，原路径不变。编译原路径读到的依然是旧代码。远端原文变化会阻止发布。图形 SFTP 与终端分别建立连接，预填只取首次连接的目标参数，不捕获交互式 shell 的当前目录、嵌套跳转或密码。没有自动跟随 cd，也没有完整的远程 LSP 和调试工作区。

## 设计与工程决策

- `crates/app/src/view/home.rs` 使用两栏行动索引和内嵌轴测线稿。窄窗收成单栏。进入会话或弹层后隐藏起始页。
- `view/chrome.rs` 用同一组序号标识顶部标签和侧栏。常态下只构建可见的顶部标签，超出时可用滚轮和触控板横移。侧栏收起时同时修正终端网格、选区和输入位置。
- `motion.rs` 使用临界阻尼的解析解，以经过时间推进，快速反转不保留反向速度。滚动平移、分区切换和工作内容切换按需请求动画帧。界面停稳后停止额外的动画请求。未给 PTY 字节流、输入、命令输出或光标移动添加等待。
- `theme.rs` 和 `crates/terminal/src/render.rs` 在解析默认调色板索引时映射 ANSI 16 色。保留显式 24 位真彩色、扩展 256 色和程序动态覆盖。非激活窗格的字色向画布混合 1/8。选区与当前会话使用低透明度强调底色。
- `main.rs`、`picker.rs`、`input.rs` 保留 SSH / SFTP 启动目标供手动确认。弹层以整个工作区计算宽度，输入法位置跟随排版后的插入点。
- `icons.rs`、`welcome.rs` 和 `packaging/icon.rs` 提供单色矢量图标、欢迎页和 Windows 程序图标。没有新增第三方依赖。GPUI 负责窗口和 GPU 绘制，Alacritty 核心处理终端，系统 OpenSSH 用于远程连接。延续 0.8 的 Windows 系统运行库要求。没有使用 Python、Qt 或 WebView。
- 许可证清单沿用 [0.8 的记录](../licenses/README.md)。其中有 27 项待复核。本次没有重新制作安装程序或对外发布。

## 验证

在源码根目录运行以下命令。离线构建要求本地已有 Cargo.lock 对应的依赖缓存和 Windows 编译工具。

```text
cargo fmt --all -- --check
cargo clippy --locked --offline -p forgeterm -p forge-terminal --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo build --release --locked --offline -p forgeterm
```

- 格式、Clippy 和 Release 构建均返回 0。工作区 164 项通过、0 项失败、15 项默认忽略。另设置 FORGETERM_TEST_SFTP_SERVER 指向本机 OpenSSH sftp-server，单独执行了其中 5 项，均通过。共 169 项通过，余下 10 项未执行。构建工具报告 proc-macro-error2 2.0.1 的后续 Rust 兼容性提示。
- `--smoke-test`、`--smoke-navigation`、`--smoke-sftp` 和 `benchmarks/workspace.ps1` 都返回 0。预填测试使用临时本地终端与测试地址，提交前取消。SFTP 测试使用本地子系统，没有访问用户服务器。
- 实窗在 1190 × 760 下打开 6 个标签，再增加到 11 个，验证横移、列表滚动和 671 × 441 窄窗选中状态。另验证 1680 × 880 分屏、三种主题切换与重新读取。截图中的 ANSI 色块来自本地测试数据，源码来自本次预览。
- 从本地终端切到第 6 个标签，用 PrintWindow 采样首行琥珀色行号的横坐标，23、107、141、174 毫秒分别为 309、294、293、292 像素，之后至 355 毫秒保持在 292。只用于确认位移与收敛。60 / 120 / 144 / 240 Hz 是时间步长单测，未实测对应屏幕的帧率。未验证真实触控板、Linux、macOS、远端部署或长期压力负载。

交付目录的 verification 保存实际输出和 motion.csv。screens 下有分屏、启动页、配色、滚动和窄窗截图。
