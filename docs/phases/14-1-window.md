# ForgeTerm 0.14.1 · Windows 交互回归

## 范围与证据

用户探索的是 Windows x86_64 上的 0.14.0。已比对安装目录中的 ForgeTerm.exe 与上次索引预览产物，二者 SHA-256 同为 `3d291292a797fa9ffc2fcc3a0149b983bb64e7e4662e7d259f60c8f86ece5763`。本次分支为 `ui-nordlys`，新包单独输出。测试使用独立配置、临时文件和新建的测试进程。原 CMD、README、SSH 信任和远程测试目录均不参与测试。

| 用户在 0.14.0 的观察 | 源码复核和本轮处理 |
| --- | --- |
| 安装后拖不动应用 | GPUI 0.2.2 的焦点祖先可能吞掉原生标题栏默认动作。对拖动区和原生按钮截断祖先命中，保留菜单、设置和实际标签的输入。可拖顶栏空白、左上品牌区和标签尾部空白。 |
| 从本地 CMD 打开 SSH，原位连击后误连另一台主机，观察一次 | 已打开区域和项目入口能令下方列表移动约 59 或 64 个逻辑像素。首击立即处理，拦截系统连击及 650 ms 内距上次点击不超过 8 个逻辑像素的重复点击。主动换行与键盘激活可用。未在真实主机上重复尝试误连。 |
| SSH 地址端口 99999 被拒后弹窗关闭、原文丢失，观察一次 | 解析器原本就拒绝非法端口。提交失败后恢复原始值，在输入框旁显示原因，继续编辑清除错误。未向该地址提交连接。 |
| 全文搜索 11 个命中，行号和路径容易截断 | 结果保留独立行号、文件名和高亮摘录。悬停可读完整路径及摘录。拖动左侧栏与内容的分界调整宽度，双击恢复 238。宽度保留在当前窗口，重启后使用默认宽度。 |
| 项目搜索 file:// 跳到 19 行第 1 列 | 将匹配字节位置和行指纹随打开请求传入，校验后按 Unicode 字符坐标选中。复用标签和新开文件共用同一定位流程。行内容已变则提示重搜，不猜测新位置。实测样本 README 首个起点为 19 行第 77 列，选中后光标在第 84 列。 |
| Ctrl+F 在 19、31 行之间前进或后退，选中内容在左侧不可见 | 旧逻辑只保证末端光标在视口内。现按制表位和宽字符占用的列计算可见范围，容纳得下时显示整个选区。 |
| 第 5 行 TARGET 和小窗口 Bash 命中被遮挡 | 同一类问题。查找和替换浮窗依据当前窗格的选区纵向范围避让。高度不足时允许滚动。超长选区覆盖整个视口时不能保证全段可见。 |
| A👍🏽B 从末尾左移再退格只删除肤色修饰符 | 方向键、Shift 选取和删除使用扩展字素边界，覆盖组合音标、旗帜、连接符、跨 Rope 分块和多处编辑。保留协议使用的文档坐标。 |
| 115 列复制 142 字符的逻辑行多出换行，CMD 两次和 SSH printf 均观察到 | 旧复制按屏幕行拼接。现在从当前渲染快照读 Alacritty 的 WRAPLINE 标志，软折行直连，硬换行保留 CRLF，处理跨行宽字占位。 |
| 确认两行粘贴后首行立即执行，SSH Bash 两次。0.14.0 确有警告及预览 | 旧代码确认后直接写剪贴板字节。仅当 PTY 实际收到 DECSET 2004 时，整段以 ESC[200~ 与 ESC[201~ 包裹，一次入队，CRLF 和 CR 归一到 LF，不追加回车。未协商时多行与制表符仍预览，普通 Enter 不发送，Ctrl+Enter 或明确点击才会按原文发送，可能执行命令。目标或模式变化则中止。拒绝嵌入的 ESC、C1、双向控制符等。未改变按键、串口原始数据或命令宏。 |
| SSH 新修订连续两次实际生成，原文件不变，目录数量仍旧 | 发布成功回调原先更新了编辑标签的指向，侧栏仍持有旧目录快照。仅在新修订确认成功后更新绑定的主机、会话和项目目录。原位保存、失败和结果未知不插入条目。 |

## 三个产品行为决定

- 外部修改后重获窗口焦点时，后台检查活动的完整本地文档并轻提示。保留当前文本，需要时按 `Ctrl+Shift+R` 或选择「文件 → 从磁盘重新加载」。不持续轮询，不静默替换。小文件在 1 MiB 范围内核对基线，较大文件比较失焦前后的大小和修改时间，可能漏掉保持两项元数据不变的修改。远端、分页文档和网络盘不参与。
- 旧版保存时已正确拒绝基线冲突。保留该保护并在提示中提供重载和另存副本的入口。存在修改时普通回车不会放弃内容，`Esc` 保留，`Ctrl+Enter` 确认放弃本地修改并重载，原撤销记录随之清除。要保留编辑，可先用「文件 → 另存副本」。读取期间校对标签身份、版本、路径和保存状态。
- 连续单字符输入的间隔小于 750 ms 且位置连续时合并撤销。粘贴、换行、替换、移动或保存分开记录。每次编辑仍递增版本，避免旧的后台结果误用。

## 未扩大结论的事项

用户在普通 SSH 服务器上验证了单次登录、中英文 printf、Ctrl+C 中断、分屏尺寸变化、退出再连接。端口 1 被拒与系统 ssh 一致。CMD 中英文 echo、分屏焦点以及单个 ANSI 选区的可辨性仅按样本记录。0.14.0 的 `ft msm` 已出现项目只读授权，未授予，最终打开未测，不能沿用 0.13.0 静默失败结论。

本轮没有连真实服务器或 RK3566，没有测试真实 SSH 密码、公钥、主机密钥确认、断网恢复或长期稳定性。Bash 配置为 on 不足以证明某次 SSH 链路将模式完整传给本机。未实测最终用户的 WindTerm 换行策略或真实剪贴板粘入记事本。

## 验收记录

- `cargo test --locked --offline` 汇总 503 通过、0 失败、27 默认忽略。另行执行了其中的 Bash 括号粘贴与 Windows 窗口测试，均通过。其余忽略项未执行。
- `cargo clippy --locked --offline -p forgeterm -p forge-editor -p forge-project -p forge-terminal -p forge-remote -p forge-remote-agent --tests --no-deps --message-format short` 退出 0。编译过程有 MSVC 链接输出提示和 proc-macro-error2 2.0.1 的未来兼容性提示。
- `cargo build --release --locked --offline -p forgeterm` 成功，最终一次构建用时 1m 11s。Inno Setup 构建了 10,893,219 字节的未签名 x64 安装包。用 packaging/verify.ps1 的解压模式和 -SmokeTest 核对了 7 个文件、非空目录拒绝、注册项与快捷方式状态不变。未实际覆盖安装。
- 发布版运行 `--smoke-editor`、`--smoke-settings`、`--smoke-hosts`、`--smoke-bridge` 均退出 0。首次调试版 bridge 在从已保存授权重开 timer.c 时超时，调试版重跑和发布版均通过，偶发原因未定位。修订场景在隔离目录模拟写入回执，再由真实本机 SFTP 服务读取目录，未执行真实 SSH 发布。
- 实际发布版独立窗口测过标题栏命中、双击最大化还原和左栏拖宽。合成窗口消息未能证明标题栏拖动，故用共用同一段标题栏代码的独立 GPUI 程序 `caption_probe` 做鼠标对照。相同拖动手势，旧控件位移为 (0, 0)，新控件为 (+78, +55)。用户安装后的整窗手拖、各 DPI 下浮层的视觉效果和重获焦点提醒仍需实机复核。完善临时目录清理后再次使用发布版复跑窗口测试和 Clippy，两者均通过。

### 关键输出节选

```text
conpty cols=115 wrap=115 copied=142 lines=1
readline: mode=2004 before_enter=0 after_enter=2
unnegotiated_paste: plain_enter_blocked=true cancel=true
welcome=true double_click_max=true restored=true
welcome=false double_click_max=true restored=true
sidebar_drag=238->362 menu_relocated=true
ssh port=99999 rejected=true retained=true error_cleared_on_edit=true
grapheme_backspace=true find_line_5_selected=true
disk_conflict=protected reload_cancel=true reload_confirm=true
project_hit=19:77 reused_tab=true selected=file:// find_forward_backward=31:16
revision_refresh: simulated_ack=true local_sftp=true owner_only=true failed_unchanged=true same_tab=true original_kept=true
extract_exit=0
nonempty_dir_rejected=true exit=1
verified_files=7 registry_presence_unchanged=true shortcut_presence_unchanged=true
smoke_exit=0
```

### 主要文件

- 窗口和会话相关改动在 crates/app/src 下的 view.rs、view/caption.rs、view/rail.rs、view/chrome.rs、motion.rs、hub.rs、hub/menu.rs、hub/rows.rs、profile_tree/panel.rs。
- 查找和本地编辑使用 project.rs、project/hits.rs、view/chrome/search.rs、hub/panel.rs、input/editor.rs、view/code.rs、reload.rs、crates/project/src/lib.rs 及 crates/editor/src 下的 lib.rs、edit.rs、edit/tests.rs、graphemes.rs、search/occurrences.rs。
- 终端与远程更新涉及 crates/terminal/src 下的 lib.rs、render.rs、paste.rs、tests.rs，crates/app/src 下的 main.rs、input.rs、board.rs、transfer.rs、bridge.rs、bridge/revisions.rs，以及 crates/remote/src/browser/session/project.rs。
- 其他改动包括 Cargo.lock、app/editor/terminal 的 Cargo.toml、crates/app 下的 examples/caption_probe.rs、tests/window_caption.rs、src/smoke.rs、src/smoke/editor_smoke.rs、src/smoke/bridge_smoke.rs、src/smoke/bridge_smoke/revisions.rs、README 和阶段索引。

安装包 SHA-256 为 `42f16a794d5ce2bc787c7d90ec42799ddf77a6c4447fd00be6cc5f2495e17d2e`。
