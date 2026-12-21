# ForgeTerm 0.14.0 Preview · 编译与日志

## 一次内核开发流程

1. 在新版窗口新建 SSH 会话。执行 `type -t ft` 确认已加载 Bash 集成。在内核树的根执行 `ft .`，首次使用时核对主机和物理路径。打开 `ft init/main.c:120`，用 Esc 回终端。
2. 运行项目原有编译命令。若需同时显示并记录输出，可在子 Shell 中运行 `( set -o pipefail; make -j8 2>&1 | tee -a build.log )`。请按工程要求指定工具链和输出目录。Bash 反馈整条前台输入最后的退出状态，后台作业 `&` 只报告提交。状态栏显示耗时和退出码。10 秒及以上请求 Windows 原生完成通知，点击耗时可切换本会话静音。通知不携带命令正文、主机名或目录。
3. 在远程树按住 Shift 单击 `build.log`，或在 SFTP 文件列表选中文件后按 L。F4 切换追踪，F8 / Shift+F8 双向定位错误，Ctrl+F 查找，F3 / Shift+F3 跳转匹配。Ctrl+Home / End 直达首尾，Ctrl+PgUp / PgDn 翻页。可用同一入口查看已导出的 dmesg。不会自动运行远端命令或申请提权。
4. 在 Ctrl+Shift+K 面板或右栏启用本会话历史。空提示符按 Ctrl+R，输入多个片段，方向键选择，Enter 仅填入，Esc 取消。再次主动按 Enter 才执行。已有前缀时只补全后缀。仅保留本会话最近 60 条去重记录，默认关闭。默认关闭时 Ctrl+R 继续交给 Shell。历史提取依赖可识别的回显和提示符，疑似凭证、包含等号或 ` -p` 等命令会跳过。过滤可能漏判。停止并清空不会删除 Shell 自有历史或另行开启的日志。
5. 拖放一个本地普通文件到已打开项目的 SSH 终端，核对目标。挂载目录用 Ctrl+Enter 预检，确认实际主机和物理路径后用 Ctrl+Shift+Enter 或「仅本次上传」。对同名目标、路径变化或缺少硬链接支持的服务器拒绝发布。此次授权仅用于新建指定文件。不会因为读取过 `/mnt` 项目就自动扩大写入权限。

## 技术边界

- 计时使用交互式 Bash 5+ 的 PS0、EPOCHREALTIME 与 PROMPT_COMMAND，需开启 promptvars。脚本在会话内运行，未修改启动文件。两个时间戳来自同一台主机，系统时钟调整可能影响时长。ConPTY 用单条标题捆绑目录与结果，成功的 ft 导航优先保留打开请求。集成失效、其他程序覆盖标题、终端复用器截留 OSC 时可能缺少报告。CMD、PowerShell、Zsh 和 Fish 未提供相同计时。详见 [Bash 集成](../../integrations/README.md)。
- 会话读取有界结果队列，校验纯数字、时长、退出码和路径。状态提示只供人查看。不会根据远端报告执行命令、升级权限或自动上传。Windows 安装器在开始菜单快捷方式设置 [AppUserModelID](https://learn.microsoft.com/en-us/windows/win32/shell/enable-desktop-toast-with-appusermodelid)，通知由 WinRT 投递。便携版没有相应快捷方式时以状态栏为准。专注模式、系统权限和通知策略影响实际展示。
- 远程树中超过 1 MiB、本地超过 16 MiB 的文本自动只读分页。单页 64 KiB，保留边界前瞻。远程 FSTAT 和区间读取绑定同一文件句柄。检索逐块向选定方向扫描，Esc 可取消。F4 每隔 1.5 秒检查活跃页文件末尾，切换标签、翻页、查找或断线时停止。较慢的 SFTP 连接上跨多个块的检索需要更多往返。没有常驻远程索引。
- 挂载上传复核登录目录、物理根、目录链、目标与本次授权。私有暂存后使用 OpenSSH 硬链接扩展独占发布。SFTP v3 不能像 openat 那样固定父目录 inode。不要在由其他不受信用户控制的父目录中上传。传输结果未知时先核查远端，避免直接重试。

## 验证记录

在 Windows x64 上运行。归档中的 verification 目录保留命令与真实输出。

```text
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo test --locked --offline -p forgeterm ft_bootstrap -- --include-ignored --nocapture --test-threads=1
cargo test --locked --offline -p forge-remote log_window -- --include-ignored --nocapture
cargo test --locked --offline -p forge-remote project_roots_reconnect_and_revalidate_realpath_in_local_fixture -- --ignored --nocapture
cargo test --locked --offline -p forge-remote local_revision_conflict_and_exclusive_upload -- --ignored --nocapture
cargo test --locked --offline -p forge-editor --test large -- --ignored --nocapture
cargo test --locked --offline -p forge-remote-agent project_launcher -- --ignored --nocapture
cargo build --locked --offline --release -p forgeterm -p forge-remote-agent
```

- 工作区 427 通过、0 失败、22 默认跳过。其中 7 项另行补验通过，仍有 15 项未跑。独立 Git Bash 测试覆盖 OSC 7、ConPTY、旧提示符、退出状态和重复装载，MSYS 跳过部分 POSIX 文件名及原生软链接。编译器报告 proc-macro-error2 2.0.1 后续 Rust 兼容性提醒。许可清单中 501 个包有 27 项仍需复核。见[许可记录](../licenses/README.md)。
- 本机 OpenSSH 子系统向挂载项目夹具发布 131145 字节，验证同名阻止、登录目录变化阻止及暂存清理。未向实际服务器上传测试文件。GPUI 验证对话框与授权，未进行资源管理器的手工拖放。NTFS 10 GiB 稀疏文件首尾两页读取 7.4129 ms。此测量不包含密集日志扫描、远端传输和 UI 呈现。
- 初次 Release 冒烟中，自动关闭编辑器后立即执行 `ft ..` 曾等待提示超时一次。原构建重试及额外三轮通过，未稳定复现。测试已在关闭后提交恢复布局的一帧，保留原有安全断言和超时限制。首次通知自检遇到 Windows 首次查询设置返回 0x80070490。单独复现发现首次 Show 能成功提交，修正为仅对此查询错误继续投递，其余禁用或拒绝仍生效。
- 最终 Release 构建耗时 1 分 22 秒。12 组应用冒烟均通过。背景测试曾因临时配置目录前缀不符合隔离规则而拒绝运行，更正测试路径后重跑通过。正式安装前后核验 7 个文件、快捷方式应用标识和启动冒烟。测试用本地 Bash 实际验证 Ctrl+R 组合模糊搜索、取消、填入、长按 Enter 防误触和历史清空。17 页 SFTP 日志检验跨边界搜索、F3/F8 双向跳转、追踪追加与停止。
- 用安装版新建独立 SSH 测试会话，分别通过逻辑软链接与物理路径进入工程。两次短命令均为 156 ms，退出码 37，原始状态保留。每种路径连续两次打开 msm，列出 41 项，点击 Makefile、核对 3607 字节文件摘要、Esc 返回以及重连授权复用均通过。另在后台执行受控计时命令 `sleep 10.1; (exit 23)`，耗时 10106 ms，编辑器焦点保持。已在 Windows 通知中心读到对应自检条目并清除该条目。测试时显式抑制横幅，未确认实际弹出外观。未在服务器运行完整内核编译。
- 关键原始记录为 verification/live-rel-physical.log、live-rel-logical.log、release-bridge.log、release-sftp.log、project-root.log、project-log.log、final-test.log 和 final-integration.log。初次失败和复测摘录单列于 verification/diagnostics.txt。

## 文件索引

- 计时与通知涉及 integrations/forgeterm.bash、integrations/tests/timing.bash、crates/terminal/src/{cwd,lib}.rs、crates/app/src/{ft_bootstrap,completion,main,view}.rs、crates/app/Cargo.toml、Cargo.lock 和 packaging/installer.iss。
- 历史搜索涉及 crates/app/src 下的 commands.rs、input.rs、hub.rs 与 hub/{field,panel,history,shortcuts}.rs。
- 日志阅读涉及 crates/editor/src 下的 pages.rs、pages/log.rs 和 search.rs，crates/remote/src/browser/session/project/log.rs，以及应用内的 log_view.rs、bridge.rs、picker.rs、project.rs、syntax.rs、view、transfer 和输入处理。
- 上传涉及 crates/remote/src/browser 下的 revision.rs、session 和 session/project/upload.rs，以及应用内的 transfer.rs、transfer/drop_upload.rs、input.rs、view.rs。测试在 smoke、各模块单元测试与 integrations/tests 中。此工作区同时存在标题栏改动，构建包含当时工作区的实现。
