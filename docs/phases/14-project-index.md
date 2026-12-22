# ForgeTerm · 远端工具与双轨索引

桌面端 0.14.1 使用第 2 版索引 RPC。请在获得部署授权后同步更新 Linux 端代理，旧协议不能处理新版请求。文末保留的是 0.14.0 预览阶段的验收记录。

## 从一个模块开始

1. 给受信任的 Linux 开发账号配置已核验的 SSH 主机密钥、公钥与 SFTP。在**获得部署授权后**按[代理说明](../../crates/remote-agent/README.md)选择远端 CPU 对应的 `forge-remote-agent`。目标是 `~/.local/bin/forge-remote-agent`。RK3566 板上通常选 aarch64，在 x86_64 编译机阅读 ARM 源码时选 x86_64。代理和本机工具均不随桌面程序自动上传。
2. 原 SSH 标签登录后按 **Ctrl+Shift+E** 确认具体项目根，或从 `ft` 提示确认项目。登录目录本身只供浏览。逻辑路径指向挂载盘时，以核对后的物理项目为准。保持原 SSH 标签在线。
3. 点击状态栏的 **○ 启用索引**，或在设置中搜索「代码索引」。点击「探测工具」并确认，查看架构、clangd、Universal Ctags、jdtls 和 JDK 的状态。在可信 AOSP 项目中按需点击「填入路径」，核对 Linux 绝对路径并确认。`JAVA_HOME` 填 JDK 根目录，其他项填程序路径。Ctrl+U 清空后恢复自动发现。重新连接后需重新指定。
4. 若工具缺失，且本机有架构匹配的合规离线包，点击「一键部署」，核对主机、版本和 SHA-256 后点击确认。部署与卸载均要求独立的鼠标确认，Enter 不会代为授权。完成后重新探测。工具版本下方可以卸载自己的受管版本。设置页的取消不会撤销已确认的远端操作。
5. **构建 / 重建模块** 会预填当前子目录或上次选择，确认前可改。只填项目内相对路径。构建时可继续操作终端，在设置页可取消。状态栏显示当前阶段和最近查询来源，没有虚构进度百分比。
6. 首次查询或点击「启用查询」时确认本 SSH 会话的项目授权。后续查询可向服务器发送当前文件全文（包括未保存内容），并使用远端语言服务。可在卡片上点「撤销查询」。切换到另一个 SSH 会话、重新绑定项目、更改工具路径或部署、卸载工具后会重新询问。此授权不包括构建、部署、卸载和写入。

| 按键 | 已绑定项目的远程编辑器 |
|---|---|
| F12 或 Ctrl+F12 | 查询光标处符号。单一结果直接跳转，多个结果显示文件、行号和签名 |
| Ctrl+Shift+O | 当前已索引文件的符号大纲 |
| Ctrl+T | 已授权时直接模糊查找光标处符号。在空白处可输入符号名片段 |
| ↑ / ↓、Enter、Esc | 选择候选、打开、取消 |
| Alt+← / Alt+→ | 沿跳转历史返回或前进 |
| Ctrl+Alt+空格 | 继续使用已有的单文档语言补全入口 |

普通终端保留 Ctrl+T。原有快捷键重映射优先。ctags 索引对应上次构建时的文件内容。编辑或切换分支后需要重建，旧行号可能偏移。

## 推荐的真机验收

- **Kernel**　从项目根选择 `drivers/gpu/drm/rockchip` 和 `arch/arm64/boot/dts/rockchip`，依次建索引。使用 `ft drivers/gpu/drm/rockchip/rockchip_drm_drv.c` 打开存在的驱动，尝试 F12、重名候选和 Alt+←。用 Ctrl+T 搜索 `rkdrm`，在 DTS 文件中检查 Ctrl+Shift+O。没有编译库时应看到 ctags 或缺库提示。若工程支持，按该内核版本的说明在已有构建产物上运行 `./scripts/clang-tools/gen_compile_commands.py`，在确认的根目录放置可信的普通 `compile_commands.json`。再次跳转并核对来源。
- **AOSP**　选择 `frameworks/base/services/core` 或 `hardware/rockchip`。验证 Java 重载、带空格路径及 Kotlin 符号。只有 `Android.bp` 的目录应显示元数据缺失并尝试 ctags。单独确认含 `pom.xml`、`build.gradle` 或 `.classpath` 的 Java 工程，核对 JDK 和 jdtls，再试 F12。Kotlin 语义取决于外部服务支持，零结果走 ctags。Native 编译可按分支要求设置 `SOONG_GEN_COMPDB=1`，确认生成的编译库位于授权根目录且路径符合限制。未自动执行任何构建命令。
- **安全回归**　尝试整根、`..`、`out` 和符号链接路径，均应拒绝。重建中取消后原索引仍能查询。切换同主机的第二个 SSH 标签，旧候选不得作用于新标签。比较建索引前后的源码树，确认不新增 `tags` 或工具缓存。任何真实部署、卸载或建索引均需单独授权。

## 范围、资源与边界

- 工具按已确认的自定义路径、绝对 PATH 条目、当前用户托管版本依次探测。仅检查项目内 `prebuilts/clang/host/linux-x86/*/bin/clangd` 和 `prebuilts/jdk/jdk*/linux-x86` 候选的文件元数据，每种最多列出 4 个。用户确认路径后才可在后续探测或查询中执行。自定义与受管路径拒绝链接，系统 PATH 的链接先解析到真实文件并复查。校验所有者、写权限、版本、架构和 Universal Ctags 身份。jdtls 探测只确认可信启动器，实际启动结果以查询为准。版本自检无法证明第三方程序可信。
- 管理通道使用独立 SSH exec，部署前校验清单与所有文件，固定快照。SFTP 暂存时绑定确认的登录目录和令牌，独占创建 payload。Linux 端使用 `openat2`、目录句柄、禁止覆盖的原子改名及版本自检。部署和卸载均拒绝 root。系统和 AOSP 工具不会进入卸载列表。连接中断导致结果未知时，先核对托管状态。详见[打包说明](../../packaging/README.md)。
- 索引缓存位于 `~/.local/share/forgeterm/index/<项目物理路径 SHA-256>/tags`。在私有目录生成有界快照，跳过隐藏目录、`.repo`、`.git`、`out`、`build`、`prebuilts`、`.cache`、`node_modules`、软链接及不适用的源码。每模块最多 10 万个目录项、512 MiB 源码、单文件 1 MiB，构建预算 120 秒，索引最大 128 MiB。更新单模块时保留其他模块，失败时保留旧快照。单次查询预算 10 秒，最多返回 100 个位置。查询使用有界顺序读取，大仓库的真实延迟尚未测量。
- 每个活跃 SSH 标签只持有当前项目的一个索引通道，控制请求与终端字节流分离。clangd 和 jdtls 各一个槽位，约 90 秒空闲回收。切换项目、程序或元数据变化、异常及超时会重建相应状态。远端反馈必须经过协议版本、请求标识、字符和相对路径检查，打开时使用原会话和项目权限。
- clangd 采用 `--background-index --clang-tidy=false --header-insertion=never --limit-results=50 --pch-storage=disk -j=2`。对照 [clangd 索引机制](https://clangd.llvm.org/design/indexing)，将编译库和缓存放在私有目录。输入编译库上限 256 MiB，单条 256 KiB。仅提取受限编译参数，按请求保留至多 32 份文件编译配置，避免整库启动及执行任意编译器参数。跨单元覆盖度受限，自动尝试 ctags。
- jdtls 使用已有 JDK 和可用的外部启动器，临时工作区独立，限制自动构建、在线导入、写入路径、JVM 堆和并发。Linux 需要 Landlock ABI ≥3。旧内核、服务不可用或元数据缺失会回退 ctags。Landlock 主要限制写入，不能保证第三方工程或启动器完全隔离。部分 [JDT LS 启动器](https://github.com/eclipse-jdtls/eclipse.jdt.ls/tree/main/org.eclipse.jdt.ls.product/scripts)有自己的解释器依赖。ForgeTerm 和代理自身保持纯 Rust，不捆绑 JDK 或 Python。
- 通用工具包格式、三种许可证和源码提供义务见[许可清单](../licenses/README.md)。jdtls 仅预留外置描述插槽。Windows 许可清单中仍有 27 项待人工复核，正式分发前需完成核对。

## 构建与验收记录

以下命令从工程根目录执行。使用对应目标的 Rust 标准库和链接器。测试机把临时目录和 Cargo 产物放在指定的 eda_work，两个 Linux 目标使用与本机工具链清单 SHA-256 一致的临时标准库及 rust-lld。

~~~powershell
cargo test --locked --offline
cargo clippy --locked --offline -p forgeterm -p forge-terminal -p forge-remote -p forge-remote-agent --tests --no-deps
cargo build --release --locked --offline -p forgeterm
cargo build --release --locked --offline -p forge-remote-agent --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
# 复用 packaging/README.md 的四个必填变量，下面两项分别可省略
& .\packaging\build.ps1 -Executable $exe -Iscc $iscc -ChineseFile $zh -OutputDir $release -ClangdBundleDir $clang -CtagsBundleDir $ctags
~~~

| 检查 | 本次结果 |
|---|---|
| Windows 工作区 | `475 passed, 0 failed, 25 ignored`，另外独立运行的 clangd / jdtls stdio 模拟服务通过。跳过项含依赖外部环境的用例，下面的专项复测不叠加到总数 |
| 构建与静态检查 | Windows x64 Release 成功，两个 Linux Release 目标均为静态 ELF。Clippy、变更 Rust 文件格式及 `git diff --check` 通过。Windows 链接器有信息性输出，Cargo 提醒 proc-macro-error2 2.0.1 的未来兼容性 |
| Windows GPUI | Release `--smoke-settings`、`--smoke-hosts`、`--smoke-bridge` 均 exit=0。Debug 桥接附加验证项目绑定、设置取消、拒绝越界建索引、Ctrl+Shift+O、Ctrl+T、F12、模拟重名候选、Enter 与 Alt+←。初次 Git SFTP 缺少运行库搜索路径，给测试进程补上 Git usr/bin 后通过。中间一次 `ft timer.rs:8` 超时，后续 Debug 和 Release 均通过，未证明根因 |
| 真实本地 SFTP 子系统 | 设置 `FORGETERM_TEST_SFTP_SERVER` 指向 Git for Windows 的 sftp-server 后，`cargo test --locked --offline -p forge-remote --lib tool_stage_is_exclusive -- --ignored` 通过。验证多块上传、登录目录绑定、令牌和拒绝覆盖 |
| WSL Ubuntu 非特权用户 | DrvFS 无法设置 0700，验证权限拒绝后，在进程私有 tmpfs 复测。Linux agent 单元测试 30 通过、2 忽略。另跑真实 Linux Universal Ctags 5.9.0 模块测试通过。`tests/index.rs` 两项在 Debug 与 x86_64 Release 代理上通过，包含长连接内三类语言回退、私有索引查询、真实 Ctags 发布自检、登录不匹配拒绝和受限卸载。测试仅用一次性目录，payload 在本地写入 |
| 真实 Ctags | [Windows 版 6.2.0](https://github.com/universal-ctags/ctags-win32/releases/tag/p6.2.20261011.0) 在隔离样例上运行 `cargo test --locked --offline -p forge-remote-agent --lib tags:: -- --include-ignored` 全 9 项通过，覆盖 C/C++、Java、Kotlin、DTS、Kconfig、Makefile、Python 和 Shell。真实 Java 重载、带空格路径及自定义映射已验证 |
| 安装器 | 实际新 Release 默认包 `10,857,558` 字节，解包校验 7 个文件，无工具、JDK 或远端代理。拒绝非空目标目录，注册表、快捷方式状态未变。用合成 ELF 头和前一预览 EXE 另测选项，未选 7、仅 ctags 10、双选 14。工具负载为零，功能代码仍有体积成本，新 EXE 为 31,105,024 字节 |
| 未实测 | 未向真实服务器上传、卸载或启动索引。未在 RK3566 真机执行 ARM 代理，未在客户内核或 AOSP 全库测性能。没有用完整 Linux clangd 头文件包及真实 JDT LS + JDK 完成 SSH 端到端验收。未验证签名发行和覆盖升级 |

## 本轮修改文件

以下以工程根目录为基准，花括号列出同目录文件。保持已有工作区改动，未改动主题、天气、风景、主页或顶部视觉文件。

- `Cargo.lock`、`crates/{remote,remote-agent,tools}/Cargo.toml`
- `crates/app/src/{appearance,board,bridge,input,language,main,picker,view}.rs`
- `crates/app/src/language/{remote_intel,index}.rs`、`crates/app/src/language/index/run.rs`、`crates/app/src/language/index/run/smoke.rs`
- `crates/app/src/view/gallery.rs`、`crates/app/src/view/gallery/{index,preferences}.rs`、`crates/app/src/smoke/bridge_smoke/grants.rs`
- `crates/remote/src/{lib,bundle,toolchain}.rs`、`crates/remote/src/bundle/{managed,tests}.rs`、`crates/remote/src/browser/session/project/{upload,tests}.rs`
- `crates/remote-agent/src/{lib,main,index,install,intel,tags}.rs`、`crates/remote-agent/src/index/tests.rs`、`crates/remote-agent/src/install/linux.rs`、`crates/remote-agent/src/install/linux/tests.rs`
- `crates/remote-agent/src/intel/{clang,pool}.rs`、`crates/remote-agent/src/intel/clang/database.rs`、`crates/remote-agent/src/intel/pool/{launch,target}.rs`、`crates/remote-agent/src/tags/{cache,generate,tests}.rs`
- `crates/remote-agent/tests/{index,intel_clang}.rs`、`crates/remote-agent/tests/intel_clang/pooled.rs`、`crates/remote-agent/README.md`、`crates/tools/src/{lsp,transport}.rs`
- `packaging/{build.ps1,bundle.ps1,installer.iss,destination.iss,README.md}`、`docs/licenses/{README.md,collect.ps1,packages.csv}`、本文件
