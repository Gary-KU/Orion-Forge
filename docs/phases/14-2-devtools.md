# ForgeTerm 0.14.2 DevTools · 中文验收报告

2026-12-23（本机）｜Windows x64 桌面端 + Linux x86_64 代理｜本地研发预览，未签名

**结论：本轮隔离验收通过。** Windows 使用正式 Release 打包，Linux 代理单独交付。没有对用户正在使用的远端主机做升级或实机验收；仅换桌面端不能修复旧代理的仓库识别，也不会自动在远端安装工具。

## 交付与校验

相对路径从包含 `ForgeTerm` 源码目录的 `outputs` 起算。交付目录：`outputs/ForgeTerm-0.14.2-DevTools/`。桌面版本沿用 0.14.2，代理包号沿用 0.10.0，请用 SHA-256 区分同号构建。较早的 GitMetadata、WindowsPerf、复核前安装包和专用调试探针均不是本次交付版。

| 文件 | 字节 | SHA-256 |
| --- | ---: | --- |
| `ForgeTerm-Setup-0.14.2-x64.exe` | 257,989,618 | `17840B139B3D5EE235508AF1B9C8EB4E3504B82C1DBB14A7ADC62F0C0D05A401` |
| `forge-remote-agent`（Linux x86_64，musl 静态 PIE） | 4,283,728 | `5A9D54A87586E1033488619C1D86B42969CA9D6366E53AC05FC6753A66FCCBCD` |
| `ForgeTerm.exe`（安装包内，不用另装） | 38,606,336 | `A96FD3495BBAC81A6C9FC13FD596CBB4697961D0803EE5284EF598D5D9B8D954` |

在 Windows 上用 `Get-FileHash -Algorithm SHA256 -LiteralPath .\ForgeTerm-Setup-0.14.2-x64.exe` 核对；Linux 上可用 `sha256sum forge-remote-agent`。摘要只证明文件一致，不替代签名或来源审核。安装包解出的桌面 EXE 与下列正式 Release 构建产物摘要一致；独立复编的 Linux 代理与实际测试和交付文件摘要一致。

## 使用要点

1. **先核对两端版本。** 若要升级，请自行选好维护时间，先保存工作、结束在途传输，再退出要升级的副本。只有有权管理目标账号的人才能在核验、备份后更换 `~/.local/bin/forge-remote-agent`。代理不是 Windows 安装器自动推送的组件。部署方法见源码 `crates/remote-agent/README.md`。
2. **Git Graph。** 在可信 SSH 标签用 `ft .` 或 `Ctrl+Shift+E` 确认具体项目，在原标签按 `Ctrl+Shift+G`。目录跟随依赖 Bash 报告物理目录。分离元数据时，工作树、私有和公共 Git 目录须全部位于同一个已确认的物理根内；已覆盖就不必扩大范围。确有必要才手动确认最小公共项目，不能以登录目录或 `/` 代替。
3. **随身工具。** 安装向导默认只装主程序；需要时勾选 Linux clangd、Java JDT LS + JDK。欢迎页第二页用 `C`、`J` 或鼠标选择，用来记住是否提示。绑定 SSH 项目后确认探测，核对目标及摘要，逐个确认缺失的包。仅登录、勾选偏好、打开菜单均不会部署。部署后复查；后台探测结束时切回原标签可重新探测。探测、安装和授权查询源码不是同一件事。
4. **代码导航。** 在已绑定项目内的远端源文件上右键。定义 `F12`，声明用菜单，引用 `Shift+F12`，预览 `Alt+F12`，单文件重命名 `F2`。先看预览再点击确认，`Esc` 可取消。只修改当前缓冲区，可一次撤销；保存仍走原来的检查流程。引用按行收敛，不等同于出现次数。跨文件重命名会被拒绝，不会只应用其中一部分。
5. **项目准备。** clangd 需要项目根 `compile_commands.json`，安装工具不会生成它。Java 需要 `pom.xml`、`build.gradle` 或 `.classpath` 等可识别元数据，托管 JDT LS 必须配同包 JDK。JDT LS 不是 Kotlin 服务。这是原生工具包，不是 VSIX，也不含 Universal Ctags。仅在信任工具和工程构建元数据时启用。

## 构建与安装器

分支 `ui-nordlys`，基线 `a897871b77aa8ac34acc318187a34d9eab0b848b` 加未提交工作树。不是仅从该提交构建。Rust + GPUI；未添加依赖，未更改锁文件。4 个只读子代理分别复核 Git、部署、导航和滚动。主流程完成修改、构建和复测。Python 仅用于一次性隔离验收，未打入产品。

```text
cargo test --locked --offline --workspace                       719 passed, 0 failed, 34 ignored
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings    PASS
cargo build --locked --offline --release -p forgeterm            exit=0
cargo build --locked --offline --release --target x86_64-unknown-linux-musl -p forge-remote-agent    exit=0
git diff --check / rustfmt --check（变动的 Rust 文件）          PASS
```

另从忽略项中单独运行 4 项，均通过：SSH 图的会话和绑定身份、交互 Bash 的免上传 `ft`、SFTP 重连复查物理根、工具暂存独占与登录身份绑定。没有把这 4 项重复加到工作区通过数。其余忽略项不能据此算通过。已有依赖 `proc-macro-error2 2.0.1` 仍有未来兼容性提示。

PowerShell 7 + Inno Setup，使用 `packaging/build.ps1` 和 `packaging/verify.ps1 -SmokeTest`。只在临时目录做 `/EXTRACTONLY=1`，含中文和空格路径。每种组合均校验文件数与逐文件摘要、ConPTY 及许可、非空目录拒绝、两份安装登记与快捷方式的存在状态不变，并启动解包程序。

| 选择 | 文件数 | 解包 / 启动退出码 | 再次解包到非空目录 |
| --- | ---: | --- | --- |
| 默认主程序，含 ConPTY | 11 | 0 / 0 | 拒绝，1 |
| 主程序 + clangd | 289 | 0 / 0 | 拒绝，1 |
| 主程序 + Java | 439 | 0 / 0 | 拒绝，1 |
| 主程序 + 两包 | 717 | 0 / 0 | 拒绝，1 |

全组件另解包一份，直接运行其 `ForgeTerm.exe`。12 组隐藏窗口探针逐个检查退出码及关键输出，全部退出 0：`--smoke-appearance --kits`、`--smoke-motion --edges`、`--smoke-bridge`、`--smoke-editor`、`--smoke-settings`、`--smoke-motion`、`--smoke-appearance`、`--smoke-backdrop`、`--smoke-test`、`--smoke-hosts`、`--smoke-config`、`--smoke-grid`。

```text
verified_files=717 registry_presence_unchanged=true shortcut_presence_unchanged=true
smoke_exit=0  fresh_extract_exit=0  ui_exit=0  ship_test=PASS
```

## 功能验收与边界

### SSH Git Graph

- 按真实 `.git` 目标解析，不再按目录名拼出仓库名。隔离工程复现 `operation/alps/kernel/kernel-5.10/.git` → `../../../.allgitrepositories/alps-kernel-5.10.git`。以 `operation` 为已确认根时读取正确，窄授权拒绝。旧代理在范围足够时也可能误判；旧窗口当时实际授权不能由一条错误消息反推。
- Linux 普通用户直接对照系统 Git：普通仓库、任意名称的相对/绝对单跳目录链接、相对/绝对 gitdir 文件、标准 linked worktree。核对状态、子目录、详情、父提交及 5/5 SHA，交错双进程读取，目录退出和重新进入。过窄授权、链接链、伪造反向指针、替代对象库、危险配置、失效仓库固定位置均拒绝。无仓库、无读取权限、无 Git 和不可执行分别提示，不回退显示错误外层库。
- 修复先返回的旧 RPC 清掉旧模型后停止跟随的问题。只允许按原会话和绑定重新检查，不能继承其他标签的权限。文件历史在状态慢或失败时独立定位，丢弃仅用来确定仓库的无路径探测行。
- **最终解包 Release** + 两条 Windows OpenSSH 回环会话 + WSL 最终代理与 Git，内层 32 条提交。提示符和 SFTP 目录列表为夹具，不是用户服务器；实际走 `GitAt`。切换未确认标签清旧图，外层、内层、子目录、`ft .`、越界停止、返回和 HEAD 校验通过；比较测试仓库前后快照一致。

```text
GPUI_exit 0
live_git_unconfirmed_session=cleared
live_git=PASS sessions=2 outer=true nested=true subdir=true ft_dot=true grant_exit=true pinned_head=true
local_listener_closed connections 17 GitAt 21
fixture_cleanup=ok
GPUI_loopback=passed git_snapshot_unchanged=true
```

### 工具部署与右键导航

| 随包工具 | 清单中的载荷文件（不含清单） | 传输字节 |
| --- | ---: | ---: |
| clangd 20.1.8 及资源头 | 277 | 298,939,390 |
| Eclipse JDT LS 1.45.0 + Temurin JDK 21.0.13.1+2 | 427 | 272,511,610 |

两个包合计 571,451,000 字节。安装器解包结果、实际传输夹具与清单逐文件 SHA-256 一致。负测覆盖架构不匹配、截断、同版冲突、缺少 javac、javac 软链接、JAR 被改或多出文件、托管版本损坏时拒绝卸载。正常版本可卸载。单测覆盖托管目录伪装为外部路径和 JDK 不配套。

- **正式 EXE** 走本地 Bash、SFTP 子系统和 14 条真实代理录制响应的 GPUI 菜单回放，包含无声明的诊断，不是 14 次联网查询。修复选中 C 表达式 `foo-bar` 后右键 `bar` 误查 `foo`，保留选区并使用命中位置；仅 DTS/DTSI 允许连字符。后台探测不抢弹窗、不消耗待提示项。取消重命名、重复确认、未授权、过期操作、写冲突和脏草稿保护通过。
- **专用隔离调试驱动** 以临时密钥连接 `127.0.0.1`，模拟 shell 和菜单操作，真实传输两份完整载荷到 WSL 临时命名空间，用交付代理发布、再探测、启动真实语言服务、预览、应用及撤销。交接前两轮与修复后复测均有 `live_kit=PASS`；修复后驱动退出 0、项目哈希不变。仅测试副本含自动点选逻辑，未作为正式 EXE 或安装包交付。
- **真实服务**：C 和 C++ 定义到第 2 行、声明到第 1 行、预览 1 项、引用 3 行、重命名 4 处。Java `Hello.java` 定义及预览成功、引用 2 行，方法和局部变量重命名均返回 2 处；跨文件定义、预览、引用成功，跨文件重命名拒绝。缺少编译库和 Java 元数据分别返回明确信息。
- **Java 声明区别**：`Hello.java` 静态方法样例返回「jdtls 未找到项目内的声明」，没有用定义假冒声明。再用最终安装包内的 Java 组件建立真实接口与实现，在外部调用、实现方法和内部调用 3 个位置分别请求：3 次声明都指向 `Port.java:2`，预览都指向 `Board.java:3`，工程哈希不变。

```text
welcome_kits=PASS default=off persisted=clangd,jdtls ssh_form=unsubmitted
deferred_kits=PASS background_prompt=false retry=clangd,jdtls cancel_no_grant=true
right_click_selection=preserved symbol=bar rename_cancelled=true
SFTP bytes in private WSL stage 298939390   / RPC result install Complete
SFTP bytes in private WSL stage 272511610   / RPC result install Complete
GPUI live_kit=PASS
loopback shutdown 9 sessions
WSL cleanup project_hash_unchanged
all ephemeral files removed
java_declaration_hits=3/3 project_hash_unchanged=true
```

### 滚动边界与性能

修正可滚方向、抵达边界后的残余动画、折行重排和侧栏、标签栏多余刷新。未在用户原窗口重现其历史瞬态。最终版在独立 HWND 发送 `WM_MOUSEWHEEL`，交替驱动像素滚动处理函数；两种窗口尺寸和字号，终端、普通编辑器、折行编辑器、侧栏各检查上下边界，每个边界连续 16 次绘制，共 256 次。检查边界锚点、残余位移及反向响应，不是录像主观判断。

```text
1040×640 scale=1 zoom=+0 terminal/editor/wrap/sidebar top+bottom 16 draws per edge reverse=OK
800×520  scale=1 zoom=+4 terminal/editor/wrap/sidebar top+bottom 16 draws per edge reverse=OK
grid=PASS rows=24 idle_layouts=0 edit=1 reused=23 selection_layouts=0 scroll_reused=23 theme=24 ascii=95 mixed=true
motion_idle: elapsed_ms=506 notifications=0 workspace_renders=0
```

全组件解包版另行单独测量，1424×744、比例 1、100 标签、每组 640 样本。从分派到 GPUI 手动绘制返回的 P95：纯色切标签 2.727 ms、滚侧栏 1.984 ms；雾林切标签 2.693 ms、滚侧栏 2.120 ms。不能折算为物理帧率，也不是 GPU、DWM 或显示器输入延迟。

## 失败记录与未覆盖项

- 首次设置冒烟缺少独立的 `FORGETERM_CONFIG_DIR`，在 `hosts_smoke.rs` 主动中止。改为临时目录下不存在的 `hosts-probe-<唯一后缀>`，最终 `settings exit=0`。
- 早期 Release 的 `--smoke-bridge` 在 `ft drivers` 处间歇返回「远端文件或目录不存在」。增加断言诊断后，对照本地 SFTP `REALPATH`：Git Bash 报 `/tmp/eda_work/…/home/kernel`，子系统却把同一登录目录映射到 `/tmp/bridge-probe-…/home`，查询返回状态 2。只换临时用户配置仍能触发。改用独立 MSYS 根，复制并核对相同 Bash 和 sftp-server 二进制，取消**测试副本**随进程变化的 `/tmp usertemp` 映射，不改系统环境和产品授权检查。相同摘要的 Release 连续 8 次通过，其中后 4 次直接使用最终安装器解包文件。自行复测须确保 PTY 与 SFTP 看到同一物理路径；不要放宽路径校验来绕过夹具问题。
- 回环测试在短连接关闭时有 `10054` 和 `Connection to 127.0.0.1 closed by remote host`。结合两次完整字节数、两次发布 `Complete`、后续探测与语义结果、退出码和快照核验判定本次通过；不据此推断广域网可靠性。
- Linux 实测仅 WSL Ubuntu x86_64 普通账号。工具要求兼容 glibc、可执行的 HOME、可用 SFTP、`/proc` 及受支持的 `openat2`、`renameat2`；Java 写保护要求 Landlock ABI ≥ 3。代理是 musl 静态程序，不代表工具也静态。未测 ARM、其他系统、真实生产大仓库、跨主机、长时间断网恢复、多屏高 DPI 和实体触控板。未做用户机器的真实升级或卸载，也未修改真实远端项目、配置、现有安装或 SSH 会话。
- 交付仅供本地测试。保留包内许可及来源说明，公开分发前仍需复核第三方许可证、GPL 对应源码等义务及签名。报告仅摘录验收日志，不分发测试密钥、自动确认驱动或临时工程。
