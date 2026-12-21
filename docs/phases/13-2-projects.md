# ForgeTerm 0.13.2 · 挂载工程与 SSH 编辑

## 复现与定位

旧窗口标题为 0.13.0，早于磁盘上的 0.13.1。窗口不热替换二进制。复测使用隔离配置和独立的 GPUI 窗口，保留正在工作的 SSH 会话。

在实际 Linux 主机上，登录目录中的工作盘链接指向 /mnt 下的工程。目录存在且有读取权限。直接在物理目录下重试，旧的提示符处理仍未弹出确认。当前 Bash 的 ft 是函数，工作目录能从 pwd -P 得到。单独换成简单 PS1 后，同一路径两次请求都能列出文件并打开 Makefile。恢复 Ubuntu 提示符，在当前 Bash 内只去除开头的标准不可见 OSC 标题片段后，同一组检查通过。窗口标题与打开请求竞争是这台主机上复现出的第二个问题。命令返回 0 只代表脚本已发出请求。

## 使用

用 0.13.2 新开 SSH 标签。进入内核根目录运行 `ft .`，或进入 `drivers/gpu/drm` 直接运行 `ft msm`。核对提示里的主机和实际项目路径，按 Ctrl+Enter 或点「授权并打开」。后一种做法授权 drm 子树，前一种覆盖整棵内核源码树。可用 `ft msm/Makefile:8:1` 打开具体行，用 Ctrl+Shift+J 返回原终端。工具菜单的「撤销此主机的项目授权」清除本机记录。测试没有替用户在正式配置中授权。

## 关键决定与边界

- Bash 通过内置脚本报告物理 cwd 与目标。ConPTY v2 同帧绑定两个路径和一个交替位，防止连续相同请求被合并。常见 Ubuntu 提示符中的可见内容保留，不改远程启动文件。自定义提示符、多路复用器仍可能覆盖或过滤标题，超长标题回退 v1。可以按 Ctrl+Shift+E 手动校对目录。
- 仅普通 OpenSSH 交互连接启用集成。没有配置时默认尝试加载，v1 保留旧名单，v2 记住退出名单。关闭开关后下次连接走普通 SSH。需要可信的 Bash、base64、gzip 和 /dev/fd。特殊登录环境和 RemoteCommand 可按主机关闭。Zsh、Fish 不自动注入 Bash 函数。
- 终端只提供路径。主机与归属必须来自原 SSH 标签，SFTP 另需已核验主机与公钥。远端通过 REALPATH 核对登录根和实际项目根，读取前复查并拒绝子树内的软链接、受保护路径和越界。授权绑定目标摘要、登录根和工程路径，带版本、校验、锁与原子替换。授权文件不保存密码或私钥。别的主机不能借用本机授权。
- 读取授权不等于写入授权。草稿恢复要求已打开同一文件、当前授权和原始基线。保存沿用独立校验、差异审核、备份和冲突检测。此次未在真实服务器写入源码、部署代理或测试实际原位替换。挂载工程批量传输和代理全文搜索暂未开放。
- 仍为 Rust + GPUI 单进程客户端。ft 是 Bash 与原生终端之间的窄接口，未新增 MCP 服务或通用控制 CLI。

## 验证范围

1. `cargo fmt --all --check`、`cargo clippy --workspace --locked --offline --all-targets -- -D warnings`、`cargo test --locked --offline --workspace --all-targets`。409 通过，0 失败，21 默认忽略。额外显式执行其中 2 个 Bash 测试、1 个本地 SFTP 项目测试和 1 个保存握手测试。详见 verification 目录的原始日志。
2. Git Bash 的两份 integrations/tests 脚本通过，MSYS 跳过 POSIX 专属文件名和符号链接用例。Windows 本地 SFTP 测试覆盖 NTFS 联接、改指及登录根变化。保存协议仅在本地隔离环境验证。
3. `cargo build --locked --offline --release -p forgeterm -p forge-remote-agent`。独立程序的 `--smoke-bridge` 以本地 Bash 代替 SSH，用真实 ConPTY 和 SFTP 子系统。临时配置显式关闭这个模拟目标的自动 SSH 启动，以便测试手动加载路径。其他发布版回归见 verification/release-*.log。
4. 真实 SSH 检查单独显式运行 `--smoke-bridge --live-read-only`，仅用已知主机、公钥、严格校验和临时配置。需设置 FORGETERM_LIVE_HOST、FORGETERM_LIVE_CD（绝对逻辑路径或物理路径）、FORGETERM_LIVE_PHYSICAL（物理 cwd）、FORGETERM_LIVE_DIRECTORY（单层目录名）及 FORGETERM_LIVE_MAKEFILE_SHA256（独立读取的 SHA-256）。本次分别走逻辑与物理路径。测试对 GPUI 窗口驱动真实终端输入、键盘处理、列表行处理及绘制，检查远程树可见、路径与 41 个条目、第二个独立 SFTP 列表对象、编辑器分屏、3607 字节 Makefile 摘要、返回原 SSH 以及新登录免二次授权。安装后另外进入 alps 运行 `ft kernel-6.1`，列表 83 项，74491 字节的 Makefile 与远端摘要相同，重连恢复通过。带尾斜杠的 `ft kernel-6.1/` 在隔离本地回归中验证。没有模拟物理鼠标或目测显示器像素。非测试配置未写入任何项目授权。
5. 安装包提取校验 7 项，通过安装后比对与启动自检。12 项 release 窗口回归通过。旧实例未重启。离线依赖材料汇总 501 个包、841 个文件，27 项材料未完整，属于内部预览构建，安装包未签名。保留原有 proc-macro-error2 2.0.1 的编译器未来兼容性警告。
6. 动效对照见 [性能记录](../performance/0.13.2-motion.md)。实验仅在独立基准入口启用。
