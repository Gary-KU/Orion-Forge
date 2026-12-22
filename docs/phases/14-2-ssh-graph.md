# ForgeTerm 0.14.2 · SSH 工作目录、Git Graph 与原生窗口

## 用当前 SSH 终端打开 Git Graph

1. 启用 Bash 集成。在容纳项目和元数据的最小公共目录执行 `ft .`，按提示确认只读范围。例如 Android 工程的 `operation` 同时包含 `alps/kernel-5.10` 和 `.allgitrepositories`，就在 `operation` 确认。普通仓库可以直接确认仓库根。
2. 在同一 SSH 标签按 `Ctrl+Shift+G`。也可以在 Git 侧栏点「读取当前项目」。后台连接需要已经核验的主机密钥、公钥认证以及支持 `GitAt` 的 [Linux 代理](../../crates/remote-agent/README.md)。终端密码不会转交给后台。
3. 切回 SSH，执行 `cd alps/kernel-5.10`，再执行 `cd drivers/gpu`。同一张跟随图应显示内核仓库的标题和提交。用 `git rev-parse --show-toplevel` 与 `git rev-parse HEAD` 交叉核对。执行 `ft .` 可以继续浏览当前子目录。
4. 切换 SSH 标签时，只有已在新会话上启用的项目可自动刷新。未确认、新绑定、断开或越界时清空失效的提交并显示原因。本地仓库和从文件打开的历史页保持独立。

### 两个独立问题

旧版直接使用已绑定项目根，终端进子仓库后仍能看到外层历史。另一个问题是外层工作树枚举未跟踪文件很慢，完整状态查询能耗尽 14 秒预算。下面是同一台远端主机上的单次诊断值，受缓存和系统负载影响，未计客户端渲染与 SSH 握手。

| 工作树 | 最近 30 条提交 | 只读已跟踪状态 | 含全部未跟踪文件的状态 |
| --- | ---: | ---: | ---: |
| 外层 Android 项目 | 约 7 ms | 约 105 ms | 16 s 截止，退出码 124 |
| 内层 Linux 内核 | 约 13 ms | 约 92 ms | 约 309 ms |

复测时在已确认的仓库中分别运行以下命令。最后一条可能产生大量只读磁盘查询。

```bash
time git --no-optional-locks --no-pager log --topo-order --all -n 30 --oneline >/dev/null
time git --no-optional-locks status --porcelain=v2 --branch --no-ahead-behind --ignore-submodules=all -uno >/dev/null
time timeout 16s git --no-optional-locks status --porcelain=v2 --branch --no-ahead-behind --ignore-submodules=all -uall >/dev/null
```

### 数据流与边界

- 桌面端按 SSH 标签、项目绑定代次和终端报告的物理工作目录匹配请求。短时间的目录变化合并 100 ms。旧请求失效时，迟到响应不能覆盖新仓库。终端输出没有指定主机和授予权限的能力。
- 代理在 `--index-stdio` v2 中增加 `GitAt`。从已校验的相对路径向上找最近仓库，以物理授权根为上界。非法的近层仓库会中止查找。后续请求带上已经确认的仓库相对位置。旧的 `Git` 消息仍可用，旧代理需要升级才能跟随目录。
- 只为一种分离元数据布局做匹配。例如 `alps/kernel-5.10/.git` 的链接文本必须恰好等于 `../../.allgitrepositories/alps-kernel-5.10.git`。代理从授权内的已知祖先构造目标，逐段检查普通目录，固定 Git 元数据与工作树。越界、额外链接、重定向配置和外部对象库会被拒绝。这条规则不改变 SFTP 浏览、编辑及原位保存的路径限制。
- 状态与历史各用独立后台通道。SSH 跟随图首批请求 30 条，后续按 200 条分页。默认只查已跟踪文件，点侧栏「加载未跟踪」再枚举新文件。大目录的完整枚举仍可能超时，历史可以继续读取。

## 桌面交互

标准宽窗口默认显示右侧「快捷键」。点击「收起」释放终端列，点右边缘「快捷键」或 `Ctrl+K` →「快捷键速查」重开。窄窗口自动折叠，手动展开时必要时暂收左栏。原三栏用户的会话工具仍可用。提示随终端、SSH、串口、编辑器、日志与 Git 等上下文变化，支持自定义和取消绑定。

Linux 请求客户端标题栏。WSLg 的 X11 后端缺少 GPUI 用来判断装饰支持的能力时，应用只对 PID 和临时窗口类名都匹配的唯一窗口设置无外框提示。无法确认时保留系统管理的按钮，隐藏应用内重复按钮。中文和等宽字体分别选择，WSLg 可按需从本机 Windows 字体目录加载，未打包字体。详见 [Linux 构建说明](../architecture/linux-run.md)。

终端把可见区域分成每组六行的绘制单元。没有变化的分组复用 GPUI 场景，变化分组按行复用字形位置，分别提交背景和字形。DPI、主题、字体等变动会触发失效。GPUI 继续管理字形图集与 GPU 实例缓冲。24 行测试中，重复绘制新增排版 0 行，修改一行后复用 23 行，跨组选择重建 2 行，切换主题重建 24 行。这些计数不能换算成帧率。[四款 Windows 终端实测基线](../performance/terminal-comparison.md) 使用上一个 Craft 构建。

[可同步的文本配置](../architecture/forgeterm-toml.md) 仅覆盖指定偏好。文件变化由后台线程检查，无效配置保留上一次有效设置，GUI 不回写该文件。直接使用锁文件中已有的 `toml` 和 Linux 专用 `x11rb`，锁文件的包集合未增加。

## 复测入口

```powershell
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo build --locked --offline --release -p forgeterm
```

本地桌面测试使用独立配置和工作目录。Windows 通过 `--smoke-test`、`--smoke-grid`、`--smoke-appearance`、`--smoke-config`、`--smoke-editor`、`--smoke-bridge`、`--smoke-hosts`、`--smoke-settings`、`--smoke-backdrop`、`--smoke-motion`。窗口默认隐藏。安装包由 `packaging/build.ps1` 生成，`packaging/verify.ps1 -SmokeTest` 验证空目录解包、拒绝非空目录、文件摘要、注册表与快捷方式存在状态、启动退出码。未覆盖安装用户现有程序。

### 可选的双 SSH 只读验证

这项测试会新建两条到同一已知主机的 SSH 会话，在临时客户端配置中确认指定项目。请使用允许测试的主机与授权范围。要求 Bash 正常报告物理目录、外层与内层的 HEAD 不同、内层 HEAD 位于最近 30 条提交中、登录目录位于授权范围外。指定路径只使用 ASCII 字母、数字、点、下划线、短横线和斜线。下列示例中的路径和两个完整 SHA 需替换成测试工程实值。

```powershell
$env:FORGETERM_LIVE_HOST = 'build-host'
$env:FORGETERM_LIVE_CD = '/home/dev/src/operation'
$env:FORGETERM_LIVE_PHYSICAL = '/mnt/work/dev/operation'
$env:FORGETERM_LIVE_GIT_REPO = 'alps/kernel-5.10'
$env:FORGETERM_LIVE_GIT_SUBDIR = 'drivers/gpu'
$env:FORGETERM_LIVE_GIT_OUTER = '<外层 HEAD 的 40 位 SHA>'
$env:FORGETERM_LIVE_GIT_HEAD = '<内层 HEAD 的 40 位 SHA>'
.\ForgeTerm.exe --smoke-bridge --live-read-only --git-cwd
```

Windows 发布构建在真实 Linux 主机的两条独立会话上读回不同仓库的 HEAD，经过内核子目录、`ft .`、退出授权范围、返回与切换会话，输出如下。

```text
live_git=PASS sessions=2 outer=true nested=true subdir=true ft_dot=true grant_exit=true pinned_head=true
```

该测试不做提交、拉取、保存或部署。没有验证跨主机切换、真实 WSLg 外框最终显示、硬件呈现延迟或长时间压力负载。

## 本地验收记录

| 平台 | 工作区测试 | Clippy（拒绝项目警告） | 实际窗口检查 |
| --- | --- | --- | --- |
| Windows x64 | 653 通过，0 失败，31 忽略 | 通过 | 上列 10 组以及另行开启的双 SSH 回归通过 |
| Ubuntu 24.04 x86_64 | 650 通过，0 失败，23 忽略 | 通过 | 隔离 Xvfb 的 test、grid、config、appearance 通过 |

两端 Cargo 均报告依赖 `proc-macro-error2 2.0.1` 的未来兼容性提示。Windows 发布链接器输出了创建导入库的信息。忽略用例保留原有条件，未计入通过数。

Windows 隐藏窗口单次执行 `--smoke-motion`，客户区 1424×744、缩放 1、100 个标签，每项预热 32 次再采集 640 次。P95 统计从分派到 GPUI 手动绘制返回，单位为毫秒。

| 背景 | 切换标签 | 侧栏滚动 |
| --- | ---: | ---: |
| 纯色 | 3.403 | 2.198 |
| 雾林 | 3.370 | 2.395 |

本次 509 ms 的静置窗口内记录到 0 次工作区渲染。这个短样本未测 CPU 占用，未覆盖显示器呈现、DWM、物理输入或 GPU 耗时。不能与另一组前台终端的桌面色标延迟混用。

### 构建标识

| 本次产物 | SHA-256 |
| --- | --- |
| Windows x64 `ForgeTerm.exe` | `E9B73AD8E1C69B886D2F1D7AB2D76CC6F61FD58535839B25C783DFD45381367A` |
| `ForgeTerm-Setup-0.14.2-x64.exe` | `535AC91FCB708146E4C47E17DE4DC36249F5EDF6FA21B44EDEFE8AE5BE34541D` |
| Linux x86_64 musl `forge-remote-agent` | `B5F395C06171410E9CC1FEBCB86DA34E9F3016D9A1ED2B036ACB815AC0E1B3CE` |

安装包在独立目录验证了 7 个文件，模拟解包退出码为 0，非空目录按预期被拒绝，解包后的启动检查退出码为 0。版本号与上一构建相同，分发或复测时请按摘要区分。

Linux 验证包解压后用隔离 Xvfb 运行 `./run.sh --smoke-test` 退出 0。未优化构建在 WSL 软件渲染环境的 `--smoke-motion` 遇到外部 300 秒超时。已完成的 640 个纯色样本中，切换标签的绘制 P50 为 318.132 ms，滚动为 24.447 ms。其余组未完成，不将该项计为通过。
