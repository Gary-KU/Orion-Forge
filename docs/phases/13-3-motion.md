# ForgeTerm 0.13.3 Preview · 从代码返回 SSH

## 怎样使用

在已启用 Bash 集成的 SSH 会话输入 `ft msm`，在远程树点击 `Makefile`，或用 `ft msm/Makefile:10` 直接进入代码。按 **Esc** 回到发起会话。自动打开的并排视图收起，编辑器标签、未保存内容和光标保留。手动布局保持原样。**Ctrl+Shift+J** 可双向切换。

搜索、弹窗、输入法组字、选区等操作优先处理 Esc。松开后再按一次可返回。只浏览目录时，如果焦点仍在终端，Esc 保持原有终端行为，避免影响 Vim 等程序。

**Ctrl+, → 工作区 → 动态效果** 提供三档。标准沿用原有默认，减少会立即完成切换。细腻将侧栏入场缩短至 5 px，普通切换标签时正文保持原位，选中反馈 96 ms，悬停 68 ms，树箭头旋转 100 ms，轻量弹层入场 3 px、88 ms。关闭立即完成。动效只改变显示，输入、焦点和选中即时生效。可预览，取消回滚。应用后写入 workbench-v4，读取兼容旧版偏好。详见[性能记录](../performance/0.13.3-motion.md)。

## 常用功能现状

| 功能 | 本版范围 |
|---|---|
| SSH 别名 | 自动读取本机 `~/.ssh/config` 直接列出的具体 Host 名。不会在列表中递归解析 Include 或展开通配模式。|
| 命令耗时、退出码、完成通知 | 尚未提供逐条命令统计和通知。Bash 钩子保护原有退出状态，不能据此判断编译是否成功。 |
| 大日志 | 本地文件超过 16 MiB 后按 64 KiB 只读分页。Ctrl+PgUp / PgDn 翻页，Ctrl+Home / End 首尾。可打开已导出到本机的 dmesg 文本，尚无专用远端日志查看器。 |
| 命令历史 | 本地与 SSH 各会话手动开启，从已回显且可识别的提示符行提取，最多 60 条，按前缀提示，↑ / ↓ 选择、Tab 填入。启发式过滤敏感输入，仍有漏识别风险。关闭并清空可移除会话记录。未实现模糊搜索和跨会话持久化。 |
| 拖放上传 | 一个本机普通文件拖入在线 SSH 标签或窗格。核对路径和主机后按 Ctrl+Enter。不会覆盖同名目标。仅在 SFTP 登录目录范围内上传，依赖公钥、已核验的主机和 SFTP 硬链接扩展。`ft` 的外部挂载读取授权不扩展写入范围。|
| 高亮与日志 | 设置 → 终端 → 高亮与日志。SSH 和串口分别开关，保留显式 ANSI，内置错误、警告、IPv4 和源码位置，可添 8 条纯文本。Ctrl+Alt+L 打开会话日志。串口可选自动记录。 |

## 验证记录

在 Windows x64 上执行，随包 verification 目录内的日志保留输出。

```text
cargo fmt --all --check
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --workspace --all-targets
cargo test --locked --offline -p forgeterm ft_bootstrap -- --include-ignored --nocapture --test-threads=1
cargo test --locked --offline -p forge-remote local_revision_conflict_and_exclusive_upload -- --ignored --nocapture
cargo test --locked --offline -p forge-editor --test large -- --ignored --nocapture
cargo test --locked --offline -p forge-remote project_roots_reconnect_and_revalidate_realpath_in_local_fixture -- --ignored --nocapture
cargo test --locked --offline -p forge-remote-agent project_launcher -- --ignored --nocapture
cargo build --locked --offline --release -p forgeterm -p forge-remote-agent
```

- fmt、Clippy、Release 构建通过。工作区 416 通过、0 失败、21 默认跳过。补跑的 4 项 Bash 测试中有 2 项属于原跳过项，另有 4 个原跳过项分别验证本机 SFTP 互斥上传及冲突、10 GiB 稀疏文件、项目路径和远端启动器。本次共补验 6 项，余 15 项未跑。Git Bash 脚本跳过 MSYS 不适用的文件名和软链接检查。
- 本机 NTFS 稀疏文件首尾两页共用 8.163 ms，163841 个逻辑块。未测试同等大小的稠密日志、全量扫描或远端传输。见 final-large.log。
- Release 的 12 项应用冒烟测试通过。release-bridge.log 覆盖上传归属、路径编辑、取消与同名拦截，未向真实服务器上传，未操作资源管理器的物理拖放。final-upload.log 使用本机 OpenSSH 子系统。release-settings.log 验证三档预览、取消和保存重载。
- 两组独立 GPUI 窗口用真实 SSH 分别从逻辑链接和物理路径进入 drm 目录。每组两次请求 msm，列出 41 项，点击 Makefile 显示 3607 字节，SHA-256 与独立读取一致。Esc 返回原会话，再建会话复用已授予的读取权限。见 live-rel-logical.log 和 live-rel-physical.log。界面交互由测试驱动，未改远端源码。选区、输入法前置处理、长按防重复、脏文档光标及三窗格归属另见 release-bridge.log。没有实测系统中文输入法候选窗。
- 安装器提取与本机安装各核验 7 文件并通过启动冒烟。未重启原窗口。第三方清单包含 501 个包版本，其中 27 项仍需补查，详见[许可清单](../licenses/README.md)。

## 实现位置

- crates/app/src 下的 bridge.rs、bridge/open.rs、tiles.rs、input.rs 处理终端归属、Esc 路由和布局。
- motion.rs、motion/details.rs、view.rs、view/chrome.rs、hub/rows.rs、profile_tree/panel.rs 和 project.rs 管理短过渡与帧请求。
- appearance.rs、appearance/storage.rs、view/gallery.rs 和 view/gallery/typography.rs 处理偏好与预览。smoke 目录覆盖交互、真实 SSH 和性能采样。
- 版本记录在 crates/app/Cargo.toml 和 Cargo.lock。使用说明见 [ft](../guides/ft.md) 和[进阶指南](../guides/productivity.md)。
