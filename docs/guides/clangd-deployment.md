# `clangd` 部署与 AOSP 复用指南

本文档面向 ForgeTerm 运维与研发人员，说明远端 Linux `clangd` 的解析优先级、零部署复用、正清单安全发布、离线缓存与分块压缩设计（含规划模块）、`glibc` 兼容矩阵及多人共享编译机实践。

> 远程 C/C++ 语言协议、环境变量及 `compile_commands.json` 约束见 [crates/remote-agent/CLANGD.md](../../crates/remote-agent/CLANGD.md)。

## 1. 优先级与零部署复用

ForgeTerm 优先鼓励**零部署复用**（不上传、不额外占盘），按场景区分两套探测逻辑（实现见 `crates/remote/src/toolchain.rs`）：

### 推荐选择顺序（面向使用者）

| 优先级 | 来源类型 | 路径 | 适用场景 |
| --- | --- | --- | --- |
| 1 | 工程内复用（`Source::Project`） | `<root>/prebuilts/clang/host/linux-x86/<ver>/bin/clangd` | **AOSP / MTK 首选**；与工程编译链匹配，零上传、零额外占盘 |
| 2 | 托管目录（`Source::Managed`） | `~/.local/share/forgeterm/tools/clangd/<version>/bin/clangd` | 工程无自带 `clangd` 且系统版本过旧/缺失时使用 |
| 3 | 系统路径（`Source::Path`） | `PATH` 中的 `clangd`（被动盘点仅查 `/usr/local/bin`、`/usr/bin`、`/bin`） | 标准发行版单机开发 |
| 4 | 自定义路径（`Source::Custom`） | 工程设置自定义路径，或 `FORGETERM_CLANGD` | 多人共享只读目录（如 `/opt/forgeterm/tools/...`） |

### 代码实际解析顺序

- **工程主动探测**（`toolchain::candidates`）：`自定义路径`（若位于 `<root>/prebuilts/clang/host/linux-x86/<ver>/bin/clangd` 则标记为 `Source::Project`）→ `FORGETERM_CLANGD` 环境变量（仅 `clangd`，未设自定义路径时生效）→ `PATH`（最多取 64 个绝对目录）→ 已托管目录 `~/.local/share/forgeterm/tools/clangd/<version>`（最多 32 个版本，按版本号降序）。
  - 工程主动探测最多验证 3 个非托管候选（含托管候选总上限 4 个），并执行 `--version` 自检（超时 `3s`、双管道各限 `8 KiB`、清空环境仅保留 `PATH=/usr/bin:/bin` 与 `LC_ALL=C`）。
- **账号被动盘点**（`toolchain::probe_account`）：仅检查 `/usr/local/bin`、`/usr/bin`、`/bin` 与已托管目录，且**系统路径排在托管目录之前**。被动盘点不读取 `PATH`、`FORGETERM_CLANGD`、自定义路径或工程目录，也**不**执行 `--version`。
- **AOSP / MTK 自动发现提示**（`Hints::discover`）：仅读取元数据（不执行二进制），扫描 `<root>/prebuilts/clang/host/linux-x86` 下最多 `128` 项，按降序返回最多 `MAX_SUGGESTIONS = 4` 个不含符号链接的普通文件候选；版本目录名须 `≤ 96` 字节、首字符为 ASCII 字母或数字，仅允许 `[A-Za-z0-9._-]`。选定后写入自定义路径，以 `Source::Project` 最高优先级生效。
- **自定义路径约束**（`Paths::set`）：必须是合法 Linux 绝对路径（`≤ 1024` 字节、无 `\` 和 `..`、禁止 `/dev` `/proc` `/sys`），且文件名必须为 `clangd` 或 `clangd-<数字或点>`。

## 2. 安全模型（正清单 + 原子发布）

托管工具管理通道（`FTI1`，见 `crates/remote/src/bundle.rs`、`crates/remote-agent/src/install.rs`、`crates/remote-agent/src/install/linux.rs`）**不执行任何远端 `tar`、`unzip` 或 shell 安装脚本**，仅传输按清单顺序拼接的原始文件字节。

### 正清单校验（`bundle.rs`）

- 关键常量：`MANAGED = ".local/share/forgeterm/tools"`、`MARKER = ".ft-managed-v1"`、`MAX_MANIFEST = 1 MiB`、`MAX_BYTES = 512 MiB`。
- 结构限制：`#[serde(deny_unknown_fields)]`，仅支持 `x86_64` / `aarch64`；最多 `4096` 个文件，单路径 `≤ 300` 字节且 `≤ 12` 层，单段 `≤ 120` 字节（禁止 `.` 开头/结尾及 Windows 保留设备名）；版本号 `≤ 64` 字节、数字开头、仅允许 `[A-Za-z0-9._+-]` 且不含 `..`。
- `clangd` 文件白名单（其余路径一律拒绝）：
  1. `bin/clangd`：至少 `64` 字节，SHA-256 须与顶层一致；ELF64 小端头部校验通过（`EI_OSABI` 为 `0/3`，`e_type` 为 `ET_EXEC/ET_DYN`，`e_machine` 匹配 `x86_64=62` / `aarch64=183`）。
  2. `LICENSE.TXT`：非空。
  3. `lib/clang/<major>/include/**`：`<major>` 须与清单 `version` 主版本号一致，且至少包含一个非空 `.h` 文件。

### 远端发布保证（`install/linux.rs`）

| 机制 | 实现方式 | 防护目标 |
| --- | --- | --- |
| 非 root 与登录锚定 | 拒绝 `euid == 0` 或 `euid != uid`；核验 `cwd == HOME == req.login` | 防止越权写入或跨账号投毒 |
| `openat2` 全程锁 fd | `O_CLOEXEC \| O_NONBLOCK \| O_NOFOLLOW \| O_NOCTTY` + `RESOLVE_BENEATH \| RESOLVE_NO_SYMLINKS \| RESOLVE_NO_XDEV`；本人拥有、`mode & 0o7022 == 0`、文件 `nlink == 1`（`.local` / `share` 前缀放宽为 `mode & 0o4002 == 0`） | 杜绝符号链接劫持、跨挂载点逃逸与 TOCTOU |
| `flock` 独占锁 | `FlockOperation::NonBlockingLockExclusive`（冲突返回 `Fault::Busy`） | 阻止并发安装/卸载互相破坏 |
| 暂存与核验 | `.staging-<24随机字节>`（`0700`）接收上传载荷（`Publish` 确认超时 `930s`）；校验总大小、`mode & 0o077 == 0`、逐成员 SHA-256 及无尾随字节，仅对 `bin/clangd` 赋予 `0700` | 断线或哈希不匹配绝不落入正式目录 |
| `NOREPLACE` 原子发布 | `renameat_with(..., RenameFlags::NOREPLACE)` 移入 `<version>`（已存在返回 `Fault::Conflict`） | 禁止静默覆盖已发布版本 |
| 隔离自检与回执 | 通过 `/proc/self/fd/<fd>` 在 `env_clear()`（仅 `LC_ALL=C`）下运行 `--version`（超时 `8s`、双管道各限 `16 KiB`），通过后才写入 `.ft-managed-v1` 并 `sync_all`；失败则回滚到暂存目录 | 拦截坏包、`glibc` 不兼容及主/次版本错配 |
| 安全卸载 | 复核 `.ft-managed-v1` 与全部文件 SHA-256，经 `check_exact` 确认无用户自增文件后移入隔离区删除 | 绝不误删用户文件或未知子树 |

> 客户端 `FTI1` 单次 RPC 超时为 `120s`；若回滚期间无法确认目标目录归属，代理返回 `Fault::Uncertain`，此时应重新探测而非盲目重试。

## 3. 官方 `clangd-linux-*.zip` 离线导入与本地缓存（规划）

当前桌面端已支持从以下两个固定目录自动发现已解包的离线工具包（`Bundle::find`）：

1. `<config_dir>/tools/clangd-linux-<arch>/manifest.json`
2. `<exe_dir>/tools/clangd-linux-<arch>/manifest.json`

为免除手工整理正清单，规划新增以下三个桌面端模块（**注：当前仓库尚未合入，仅作架构说明**）：

| 规划模块 | 职责 | 安全与离线策略 |
| --- | --- | --- |
| `clangd_zip.rs` | 在桌面端解析官方 `clangd-linux-<ver>.zip`，提取并生成合规 `manifest.json` | 仅提取 `bin/clangd`、`LICENSE.TXT` 与 `lib/clang/<major>/include/**`，丢弃其余文件与符号链接；远端永不接触 `.zip` 也不跑 `unzip` |
| `clangd_cache.rs` | 管理本地离线包缓存（按 `arch` + `version` + SHA-256 索引） | 同一版本跨主机部署直接复用缓存，避免重复解压/下载；支持手动清理过期或冗余版本 |
| `clangd_download.rs` | 按需从官方源拉取 `clangd-linux-*.zip` 并校验摘要 | 受限内网或无公网环境可跳过下载，直接通过离线导入入口加载本地 `.zip` |

## 4. `FTCZ1` 分块压缩传输设计（规划）

当前 `FTI1` 通道上传的是未压缩的原始文件字节拼接载荷：典型官方 `clangd`（主二进制 + `lib/clang/<major>/include/`）约 **50–70 MB**，跨 VPN 或高延迟跳板机传输耗时较高。

规划中的 `FTCZ1` 分块压缩传输（**注：当前未合入**）用于降低传输体积，同时**保持零外部解压工具依赖**：

- **体积收益**：二进制代码段与内置头文件可压缩性良好，`50–70 MB` 载荷可压至约 **18–25 MB**，显著缩短部署时间。
- **零外部依赖**：由远端 `forge-remote-agent` 进程内纯 Rust 流式解压，依然不调用 `tar`、`gzip`、`zstd` 或 `unzip`。
- **安全边界不变**：
  - 独立帧魔数 `FTCZ1`，每块带明确压缩/原始长度上限，限制内存峰值与膨胀比以防压缩炸弹。
  - 解压结果仅写入受 `openat2` 约束的 `.staging-*` 暂存 fd，不解释任何压缩内路径。
  - 解压完成后仍执行与 `FTI1` 完全一致的总字节数、ELF64 头、逐成员 SHA-256、无尾随数据、`NOREPLACE` 原子发布和 `--version` 自检。

## 5. `glibc` 兼容矩阵与排障

远端发布自检与工程探测均在**清空大部分环境变量**的条件下执行，因此 `clangd` 必须能脱离终端的 `LD_LIBRARY_PATH` 独立运行。

| 发行版 / 环境 | 典型 `glibc` | 兼容性说明 | 建议方案 |
| --- | --- | --- | --- |
| CentOS 7 | `2.17` | 较新的官方 `clangd` 二进制通常会报 `GLIBC_2.xx not found` | 优先复用工程自带 `prebuilts`、系统包，或使用低 `glibc` / 静态构建 |
| Ubuntu 18.04 | `2.27` | 中老版本 `clangd` 可用，最新发行包可能触发 `GLIBC_` 不兼容 | 部署前核对目标构建的最低 `glibc` 要求，必要时降级或复用工程构建 |
| Ubuntu 20.04 | `2.31` | 主流官方 `clangd` 版本多数兼容，仍需留意最新大版本 | 直接复用或部署对应架构包，以代理自检结果为准 |
| Ubuntu 22.04 | `2.35` | 兼容性良好 | 推荐直接托管或复用系统 `clangd` |
| Ubuntu 24.04 | `2.39` | 兼容性良好 | 推荐直接托管或复用系统 `clangd` |
| Alpine Linux | `musl`（无 glibc） | 动态链接 glibc 的官方包无法运行 | 使用 Alpine 官方包（`musl` 构建）或静态构建，并通过自定义路径/`PATH` 使用 |

### 快速排查命令（在远端 Linux 执行）

```sh
uname -m                  # 确认架构：x86_64 或 aarch64
ldd --version             # 查看 glibc（或 musl）版本
file /path/to/clangd      # 检查 ELF64 架构与动态/静态链接方式
readelf -V /path/to/clangd | grep GLIBC_ | sort -Vu | tail -n 5
env -i LC_ALL=C /path/to/clangd --version
```

### 常见错误与处置

| 提示 / `Fault` | 原因 | 处置建议 |
| --- | --- | --- |
| `Fault::Glibc` / `GLIBC 不兼容` | 目标机器 `glibc` 低于 `clangd` 依赖 | 换用低 `glibc` / 静态构建，或复用工程 `prebuilts` |
| `Fault::Arch` / `Exec format error` | CPU 架构不匹配（如 `x86_64` 包传到 `aarch64`） | 核对 `uname -m` 与离线包 `arch` 字段 |
| `Fault::Version` / `工具版本自检未通过` | `--version` 退出非零、缺动态库或实际主/次版本与清单不符 | 用上方 `env -i` 命令复现，核对 `manifest.json` 版本 |
| `Fault::Conflict` | `~/.local/share/forgeterm/tools/clangd/<version>` 已存在 | 不会覆盖；确认现有版本或先卸载/换版本号 |
| `Fault::Busy` | 同一账号正在执行工具管理操作（`flock` 占用） | 等待上一操作结束后重试 |
| `Fault::Restricted` | 使用了 `root`、目录含符号链接或权限过宽（组/全局可写） | 改用非 root 账号，修复祖先目录属主与权限（去 `g+w`/`o+w`） |
| `Fault::Changed` | 目录、回执 `.ft-managed-v1` 或文件被手动改动/增删 | 人工检查后修复；勿往托管版本目录放额外文件 |
| `Fault::Timeout` | 自检超过 `8s`（工程探测为 `3s`） | 检查远端 I/O 负载、网络存储延迟或异常卡死的二进制 |
| `Fault::Uncertain` | 原子发布或回滚后状态无法确认 | 重新执行账号/工程探测核实状态，切勿盲目重试 |

## 6. 多人共享编译机最佳实践

对于多人共用的编译机，建议由管理员集中维护一份**只读共享工具目录**（如 `/opt/forgeterm/tools`），避免每名开发者在 `$HOME` 重复上传和占用空间：

1. **目录布局（含配套内置头文件）**：
   ```text
   /opt/forgeterm/tools/clangd/19.1.7/
     ├── bin/clangd
     └── lib/clang/19/include/...
   ```
2. **权限必须满足 `toolchain::trusted()` 校验**：
   - 从 `/` 到 `bin/clangd` 的**每一级路径**都必须是真实目录/普通文件，**不能包含任何符号链接**（包括 `/opt` 软链到数据盘的场景，须填物理真实路径）。
   - 属主须为 `root`（或开发者本人）；目录与可执行文件权限推荐 `0755`（不可组写 `0o020`、不可全局写 `0o002`、不可带 setuid/setgid 位 `0o6000`）。
   - 开发者账号只需读和执行权限，无需写权限。
3. **接入方式**：
   - 在 ForgeTerm 工程设置中将自定义 `clangd` 路径指向 `/opt/forgeterm/tools/clangd/<version>/bin/clangd`；或在启动代理的非交互式 SSH exec 环境中导出 `FORGETERM_CLANGD`。
   - 注意被动账号盘点（`probe_account`）不会读取自定义路径或 `FORGETERM_CLANGD`，进入工程主动探测后才会显示为 `Source::Custom`。
4. **版本升级与回退**：
   - 新增版本时创建独立目录（如 `20.1.0`），**不要原地覆盖**正在使用的 `clangd` 二进制。
   - 通过切换自定义路径或 `FORGETERM_CLANGD` 灰度升级，保留旧版本目录便于快速回退。
5. **信任边界**：
   - 仅将 `clangd` 指向可信只读目录与可信源码工程；若在 AOSP/MTK 工程中已有匹配的 `prebuilts/clang/host/linux-x86/*/bin/clangd`，仍优先直接复用工程内置版本。
