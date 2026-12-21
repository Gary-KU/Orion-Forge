# ForgeTerm 0.13.1 · 安装位置与 SSH 启动

## 使用

- Windows 安装包首次安装和升级均显示「选择安装位置」。可以输入路径、浏览文件夹、恢复默认路径或回到已登记的目录。确认页再次显示最终路径。选择原位置会更新原有安装。另选空目录会保留原安装，并增加一份具有独立卸载项和快捷方式的副本。两份程序共享个人设置。最多两份。
- 首次使用时右键左栏可信的 SSH 主机，点「记住 ft 并连接」。之后正常连接即可。已有标签可在「工具 → ft · 连接时自动加载」切换下一次登录的设置。更改不会向当前 PTY 注入命令。
- 在 SFTP 登录目录下进入实际项目子目录，输入 `ft .` 或 `ft init/main.c:120:5`。核对原主机、目录和文件，按 **Ctrl+Enter** 或点「授权并打开」。单按回车不会授权。按 **Esc** 取消。仍可使用 **Ctrl+Shift+E** 手动核对目录。
- 如需原来的登录环境，选择「关闭 ft 自动加载」后重连。旧「会话启用」入口仍向当前空闲 Bash 发送一条可见命令。详见 [ft 手册](../guides/ft.md) 和 [集成说明](../../integrations/README.md)。

## 设计边界

自动加载只影响选择过的 OpenSSH 目标。在独立的 `ft-auto-v1` 中保存目标字符串的 SHA-256 摘要，按精确目标（包括别名、显式用户名和端口）匹配。摘要不等同于主机密钥。沿用原 OpenSSH 主机验证策略。使用配置文件锁、大小限制和原子写入，遇到损坏文件停止自动加载并保留原件。断线重连从原始 SSH 参数重新生成启动请求，SFTP 不添加初始化命令。

启动命令作为 SSH 远程命令参数传递，保留 PTY。使用非登录的交互式 Bash，读取用户的 `~/.bashrc`，不写远程启动文件。要求兼容 POSIX 的登录 shell、Bash、进程替换、base64 与 gzip。主机强制命令和自定义登录流程可能不兼容。项目授权不随偏好持久化。请求中的路径只用于提示，用户确认前后重新验证会话归属和路径。保持登录根范围、软链接拒绝和 SFTP 公钥要求。不能通过此版本打开登录目录外的挂载项目。

## 验证

- `cargo fmt --all --check`、`cargo clippy --workspace --locked --offline --all-targets -- -D warnings` 通过。
- `cargo test --locked --offline --workspace --all-targets` 通过 395 项、失败 0 项、忽略 19 项。
- `cargo test --locked --offline -p forgeterm ft_bootstrap -- --include-ignored --nocapture` 通过 4 项，含上述默认忽略的 2 个本地 Bash 用例。覆盖加载 .bashrc、原有提示符、无载荷回显和解码失败回退。
- `cargo build --locked --offline --release -p forgeterm -p forge-remote-agent` 通过。12 个本地窗口冒烟场景均通过，包括项目核对、取消、越界拒绝、授权后继续打开及定位。外部依赖 proc-macro-error2 2.0.1 存在将来版本兼容警告。
- 安装器使用 Inno Setup 6.7.3。解包比对全部 7 个文件，拒绝非空目录，通过隔离启动测试。目录页用隔离测试构建验证首次安装和已登记目录的默认值、可编辑性、浏览按钮启用、中文自定义目录、冲突拦截、改址与恢复。测试构建在实际写入前停止。主目录原地升级已在 Windows 上执行并校验开始菜单快捷方式、版本和 7 个文件，安装后冒烟通过。
- 未测试真实 SSH 服务器和串口，未实装第二份或进行卸载，不包含人工点击原生文件夹选择对话框测试。安装包未签名，许可清单仍有 27 个不完整条目。

## 主要变更

安装器位于 `packaging/{installer.iss,destination.iss,build.ps1,verify.ps1,README.md}`。启动、菜单与授权位于 `crates/app/src/{ft_bootstrap.rs,ft_hosts.rs,main.rs,board.rs,hub.rs,hub/menu.rs,hub/guide.rs,input.rs,view.rs,bridge.rs,bridge/open.rs,smoke/bridge_smoke.rs}`。版本与清单见 `crates/app/Cargo.toml`、`Cargo.lock`、`docs/licenses`。更新了 README 与两份使用指南，调整快捷命令测试模块位置与串口日志代码格式。
