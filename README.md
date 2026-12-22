# ForgeTerm

**Windows x64 · 0.14.2 预览版**

在同一个工作区里连接 SSH、打开远端源码、跟踪编译错误和查看开发板串口。ForgeTerm 使用 Rust、GPUI 和 Alacritty 终端内核，安装后无需 Python、Qt 或 Rust 环境。

**[下载安装包 · 10.80 MiB](https://github.com/Gary-KU/Orion-Forge/releases/download/v0.14.2/ForgeTerm-Setup-0.14.2-x64.exe)**　[SHA-256 校验文件](https://github.com/Gary-KU/Orion-Forge/releases/download/v0.14.2/ForgeTerm-0.14.2-SHA256SUMS.txt)　[发布说明](https://github.com/Gary-KU/Orion-Forge/releases/tag/v0.14.2)

本次只提供 Windows x64 安装版。**安装包未签名，需手动安装或升级。** 第三方许可与署名仍有待复核项，详见[许可清单](docs/licenses/README.md)。

<details>
<summary>校验下载、选择安装目录与升级注意事项</summary>

在下载目录打开 PowerShell，运行以下命令。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\ForgeTerm-Setup-0.14.2-x64.exe'
```

预期 SHA-256 为 `674ad49ff6d9ed251f40cddb1f7896239f86529abc848511b6420496815bf330`。若结果不一致，请勿运行。摘要用于核对文件完整性，无法代替发布者数字签名。

1. 升级前先保存编辑内容，等传输和录制结束，再退出要升级的实例。关闭终端会结束其中的进程。
2. 双击安装包，在「选择安装位置」确认目标目录。默认安装到当前用户的 `%LOCALAPPDATA%\Programs\ForgeTerm`，安装后从开始菜单启动。
3. 系统需支持 ConPTY、Direct3D 11 和 DirectWrite。若提示缺少 `VCRUNTIME140.dll`，请安装 [Microsoft Visual C++ x64 运行库](https://aka.ms/vs/17/release/vc_redist.x64.exe)。

[安装与卸载说明](packaging/README.md)

</details>

## 从终端打开远端源码

在「会话 → 新建会话」选择 **SSH**，输入 OpenSSH 别名或 `user@host:port`。先核验主机密钥。远程文件浏览另开 SFTP 通道，需要该账号能用公钥认证。只在终端中输入登录密码无法授权后台通道。

新配置默认在受支持的 SSH Bash 会话中加载 `ft`。进入 Linux 内核源码根目录后，依次尝试以下命令。

```bash
pwd -P
ft .
ft init/main.c:120:5
```

1. **确认项目。** `ft .` 打开当前目录。首次使用时，核对主机和 `pwd -P` 显示的物理路径，按 **Ctrl+Enter** 记住读取授权。可从家目录的软链接进入 `/mnt` 下的工程。建议在源码根目录授权，方便随后打开不同子目录。
2. **编辑代码。** `ft init/main.c:120:5` 在右侧打开文件并定位到第 120 行、第 5 列。再次打开同一文件会复用当前会话的缓冲区。按 **Esc** 回到原终端，未保存的修改仍保留。
3. **定位报错。** 编译后按 **F8** 或 **Shift+F8** 在近期诊断间跳转，也可以按住 **Ctrl** 单击终端里的 `文件:行:列`。

**准备重新编译时，请先确认实际写入的路径。** 默认按 **Ctrl+S** 查看差异，在审核窗口按 **Enter** 发布新修订，原文件保持不变。要修改编译使用的原文件，需配置[可选 Linux 代理](crates/remote-agent/README.md)，按 **Ctrl+R** 核对远端原文，再按 **Ctrl+Enter** 并输入 `SAVE` 确认。原位保存保留同目录备份，遇到冲突会停止。

<details>
<summary>遇到 ft: command not found 或需要手动打开项目</summary>

在远端交互式 Bash 中运行 `type ft`。如果没有找到函数，请检查「工具 → ft · 连接时自动加载」，设置对后续连接生效。当前会话可以按 **Ctrl+Shift+E** 手动打开项目，也可以按 [Bash 集成说明](integrations/README.md)加载脚本。安装程序不会改写远端的 `~/.bashrc`。

如果 `ft` 已是函数，仍需查看工作区的授权提示、远程侧栏或文件标签。命令返回成功仅表示 Bash 已发出请求。详见 [ft 实战手册](docs/guides/ft.md)。

</details>

## 连接开发板与管理会话

按 **Ctrl+Tab** 切换会话类型，**Tab** 移到下一项。勾选「保存为常用会话」可填写名称、分组和描述。**Ctrl+S** 只保存。通过「收藏 SSH」或右键编辑已有 SSH 收藏时，**Enter** 也只保存，点击「保存并连接」才会发起连接。

| 会话 | 可以直接设置的项目 |
| --- | --- |
| **串口** | Windows 端口、波特率、数据位、校验位、停止位和流控。高级选项包括 DTR、RTS、本地回显和行尾格式。 |
| **SSH** | 从已有主机筛选，单独填写用户和端口，还能选终端类型、连接超时和保活间隔。 |
| **Shell** | 选择本机可用程序、终端类型和启动目录。留空使用工作区目录。 |
| **Telnet** | 主机、端口、连接超时，以及服务器请求时应答的终端类型。Telnet 使用明文传输。 |

Windows 串口列表在打开期间自动刷新，在线端口靠前。历史设备标为「未连接」，可提前选中并保存。枚举不会占用串口，在线设备也可能被其他程序占用。部分 Rockchip 板卡使用 **1500000** 波特率，请按实际板卡选择。串口标签支持 HEX 发送、毫秒时间戳、日志录制和重连。

在设置中搜索「极光」，点「预览极光」或「预览遮云」后会暂时隐藏设置。单击画面、按 **Esc** 或等待预览结束即可返回。想听到木头敲击后水花散开的声音，可在「声音与氛围」中选「松木溪石」试听成功提示音。连续流水在声景「溪流」中单独试听。

[新版连接与声音指南](docs/phases/14-2-connections.md) · [编译耗时、会话历史与大日志](docs/phases/14-kernel.md)

## 工作区与快捷键

标准布局在宽窗口默认显示右侧快捷键。点击「收起」可把空间还给终端，点击右边缘的「快捷键」或按 **Ctrl+K → 快捷键速查** 重新展开。窄窗口自动收起，原先选用会话栏的用户仍会先看到会话。面板随当前标签和自定义键位更新。下表列出默认键位。

| 场景 | 操作 |
| --- | --- |
| 终端 | **Ctrl+Shift+T** 新建本地终端，**Ctrl+Shift+K** 打开快捷命令，**Ctrl+Shift+C / V** 复制或粘贴 |
| 多标签与分屏 | **Ctrl+Shift+P** 按名称、主机或路径筛选标签，输入 `#12` 定位第 12 项。**Ctrl+Shift+J** 切换窗格焦点 |
| 编辑 | **Ctrl+P** 快开文件，**Ctrl+F** 查找，**Ctrl+H** 替换，**Ctrl+G** 跳行，**Ctrl+Shift+F** 搜索项目 |
| 代码导航 | **Ctrl+单击** 或 **F12** 跳定义，**Alt+← / →** 后退或前进。索引能力取决于项目与语言工具 |
| Git Graph | **Ctrl+Shift+G** 打开只读提交图，**Ctrl+F** 查提交消息、作者或 SHA。编辑器右键可查看当前文件历史 |
| 设置 | **Ctrl+,** 打开设置，**Ctrl+F** 搜索主题、背景、字体、缩进、动效或快捷键。偏好自动保存，**Esc** 关闭，**Ctrl+Z** 在面板内撤销修改 |

拖动顶栏空白处或抽屉标题移动窗口。拖动左侧栏边界调整宽度，双击恢复默认宽度。通过「窗口」菜单选择分屏布局。

**从 SSH 终端看当前仓库**。在项目根运行 `ft .` 确认只读范围，然后按 **Ctrl+Shift+G**。此后同一 SSH 会话中执行 `cd`，图形页会跟随授权范围内最近的 Git 仓库。大型工程默认先显示已跟踪的变更和最近 30 条提交。需要查看新文件时，在 Git 侧栏点「加载未跟踪」。[代理要求与复测步骤](docs/phases/14-2-ssh-graph.md)

**用文本管理偏好**。在设置中打开配置目录，复制 [forgeterm.toml 示例](examples/forgeterm.toml)，按需保留主题、字体、光标和缩进等字段。保存后自动重载。[配置说明](docs/architecture/forgeterm-toml.md) · [Linux 构建](docs/architecture/linux-run.md) · [Windows 终端基线](docs/performance/terminal-comparison.md)

[进阶操作](docs/guides/productivity.md) · [工作台与设置](docs/phases/14-1-ergonomic.md) · [代码导航和 Git Graph](docs/phases/14-1-graph.md) · [远端 clangd 配置](crates/remote-agent/CLANGD.md)

## 权限与数据

- SSH 登录通过系统 OpenSSH，密钥由 OpenSSH 管理。会话收藏不保存密码或私钥。Telnet 明文传输，只适合可信环境。
- `ft` 读取授权限于相同 SSH 目标、SFTP 登录目录和物理工程。项目内的链接不能自动扩大范围。基本浏览和发布新修订无需代理。远端 Git Graph 和索引需要支持 v2 协议的配套 Linux 代理及独立 SSH 公钥通道，仅在可信项目中启用工具探测和语义服务。
- 远端可编辑文件限 1 MiB 以内的 UTF-8 文本。快速原位保存须为当前 SSH 会话单独开启，仍会核对基线并备份。连接中断、写入结果未知时，先检查目标和备份，再决定是否重试。
- 上传前核对主机和路径。仅向自己独占写入的目录及父目录上传，远端需支持 OpenSSH 硬链接扩展。遇到同名文件会停止。挂载工程的单文件上传需要单独授权。
- 多行粘贴请先阅读预览。未启用括号粘贴时，发送换行可能立即执行命令。按 **Esc** 可取消。布局文件可含明文路径，录制日志前请留意终端中的敏感信息。

## 从源码构建

在 Windows x64 上准备 PowerShell 7、Rust 1.97.1 MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。在仓库根目录运行以下命令。离线构建需要本机已缓存 `Cargo.lock` 对应的依赖。

```powershell
cargo build --locked --offline --release -p forgeterm
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
```

默认产物为 `target/release/forgeterm.exe`。指定 `CARGO_TARGET_DIR` 时请改用对应目录。运行 `forgeterm.exe --smoke-test` 可在本机检查启动和终端工作流。安装包构建另需 Inno Setup。

[阶段文档](docs/phases/README.md) · [工作区回归记录](docs/phases/14-1-checks.md) · [终端基准](docs/terminal-bench.md) · [差分测试](fuzz/README.md) · [依赖与安全记录](docs/security.md)
