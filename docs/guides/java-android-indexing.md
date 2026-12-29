# Android 全栈 Java / Kotlin / AIDL / JNI 索引指南

本文档面向 ForgeTerm 研发与维护人员，说明 Android 工程下 Java、Kotlin、AIDL/HIDL 与 JNI 跨层代码导航的**三层分层架构**、适用场景矩阵及常见诊断排查方式。

> C/C++ `clangd` 部署、离线包与 `glibc` 兼容说明见 [clangd-deployment.md](clangd-deployment.md)；LSP 功能矩阵见 [clangd-lsp-features.md](clangd-lsp-features.md)。

---

## 1. 三层分层设计总览

ForgeTerm 将 Android 全栈索引拆分为由轻到重的三层能力，优先保证无构建环境与老内核下**立即可用**，再按需叠加跨层穿透与完整语义分析：

```mermaid
flowchart LR
    Req["跳转或补全请求 (Java / Kotlin / AIDL / C++)"] --> L1["第一层：零构建快速跳转 (import / package 语法扫描，毫秒级)"]
    L1 -->|"JNI / AIDL / HIDL 跨层符号"| L2["第二层：安卓跨层穿透 (Java <-> C/C++ 双向，优先源码而非 out/)"]
    L1 -->|"需完整类型语义且环境就绪"| L3["第三层：完整语义 JDT LS (JDK 21+ / Soong 合成 / Landlock 隔离)"]
    L2 -->|"需重载消歧或跨模块类型推导"| L3
    L3 -->|"缺少 JDK / Landlock ABI < 3 / 超时"| L1
```

> **模块现状说明**：当前仓库已落地 `crates/remote/src/bundle/java.rs`（托管 JDK + JDT LS 正清单校验）、`crates/remote/src/toolchain.rs`（`prebuilts/jdk` 探测与 `Tool::Jdtls`/`Tool::Java` 路径管理）、`crates/remote-agent/src/intel/pool/launch.rs`（JDT LS 私有临时目录与 Linux Landlock ABI ≥ 3 写隔离）及 `crates/remote-agent/src/intel/fallback.rs`（零构建快速回退范式）。下文标注的 `intel/java/*`、`toolchain_jdk.rs`、`landlock_probe.rs` 与 `language/{jdtls_kit,jdtls_download,java_hints,android_bp}.rs` 为配套模块设计归属，未合入分支的部分以架构目标为准。

### 1.1 第一层：零构建快速跳转

- **目标**：在没有 `out/` 编译产物、没有 JDK 21+ 或老内核不支持 Landlock 的环境中，提供毫秒级定义跳转。
- **核心机制**（规划模块：`crates/remote-agent/src/intel/java/*`，复用 `crates/remote-agent/src/intel/fallback.rs` 的安全边界）：
  - 基于当前文件的 `package` 与 `import` 声明解析包路径，按目录约定定位工程内 `.java` / `.kt` 源码。
  - 轻量语法扫描类、接口、方法与字段定义，严格过滤注释、字符串与控制/bidi 字符。
  - 全程受时间预算与文件大小上限约束，**不跟随符号链接**，默认跳过 `out/`、`out_*/`、`prebuilts/`、`build/` 等产物目录。
- **依赖**：无。不依赖 JDK、`javac`、`jdtls` 或 Linux Landlock。

### 1.2 第二层：安卓跨层穿透

- **目标**：打通 Android 常见跨语言边界，避免跳转落入难以阅读的生成桩代码。
- **核心机制**（规划模块：`crates/remote-agent/src/intel/java/*`、`crates/app/src/language/android_bp.rs`）：
  - **JNI 双向跳转（Java ↔ C/C++）**：
    - 从 Java/Kotlin `native` 方法推导标准 JNI 符号名（`Java_<pkg>_<Class>_<method>`）及 `JNINativeMethod` 静态注册表项，直达 `.c` / `.cpp` 实现。
    - 反向从 `Java_*` 或 `JNINativeMethod` 数组条目跳回对应的 Java/Kotlin `native` 声明。
  - **AIDL / HIDL 源码优先**：
    - 解析接口导入与 `Stub` / `Proxy` 调用点，优先跳转到 `.aidl` / `.hal` **接口源码**，而不是 `out/soong/.intermediates/...` 下的自动生成代码；若存在 `Android.bp` 模块元数据，辅助缩小搜索范围（`android_bp.rs`）。
    - 当找不到源码时再回退到常规符号结果，绝不因 `out/` 缺失而中断导航。

### 1.3 第三层：完整语义 JDT LS

- **目标**：在满足 JDK 21+ 与内核安全隔离条件时，提供 Eclipse JDT LS 完整语义分析（重载消歧、跨文件继承与精确引用）。
- **核心组件与约束**：

| 环节 | 关键行为 | 对应模块（现有 / 规划） |
| --- | --- | --- |
| JDK 探测 | 优先扫描 `<root>/prebuilts/jdk/*/linux-x86`（仅接受非符号链接且含 `bin/javac` 的目录）；`Tool::Jdtls` 与 `Tool::Java` 支持自定义路径与 `Source::{Custom, Project, Path, Managed}` | 现有：`crates/remote/src/toolchain.rs`；规划：`crates/remote/src/toolchain_jdk.rs` |
| 私有工程合成 | 解析 `out/soong/.intermediates` 等 Soong 产物，在工程外私有临时目录（`forge-lsp-*`，`0700`）合成 `.project` / `.classpath`，**严禁**向源码树写入元数据（`generatesMetadataFilesAtProjectRoot=false`） | 规划：`crates/remote-agent/src/intel/java/*`、`crates/app/src/language/android_bp.rs` |
| JVM 启动与内存计划 | 当前默认固定 `-Xms128m -Xmx1024m -XX:ActiveProcessorCount=2`，并强制离线 Gradle/Maven 与 `-data`/`-configuration` 私有化；规划按宿主可用内存与模块规模动态计算 `-Xmx` | 现有：`crates/remote-agent/src/intel/pool/launch.rs` |
| 离线包校验 | 托管套件为**不可拆分的 JDK + JDT LS 一体包**：强制校验 `JAVA_VERSION` ∈ `{21, 25}`、`OS_NAME=Linux`、`OS_ARCH` 匹配 `x86_64`/`amd64` 或 `aarch64`，必填 `jdk/bin/java`、`jdk/bin/javac`、`jdk/lib/jspawnhelper`、`jdk/lib/server/libjvm.so`、`jdk/release`、`jdtls/config_linux/config.ini` 与 `launcher` / `core` / `osgi` 三枚核心 JAR，拒绝 `.sh`/`.py`/`.cmd` 等脚本扩展名；启动前执行全量文件树与 SHA-256 复核 | 现有：`crates/remote/src/bundle/java.rs`；规划：`crates/app/src/language/{jdtls_kit,jdtls_download}.rs` |
| Landlock 写隔离 | Linux 下在 `exec` 前对子进程施加 Landlock 写限制，仅允许写入私有 `tmp` 与 `/dev/null`；因需拦截 `TRUNCATE` 位，**最低要求内核 Landlock ABI ≥ 3**（通常 Linux ≥ 6.2），失败时直接拒绝启动而不降级权限 | 现有：`crates/remote-agent/src/intel/pool/launch.rs`、`crates/remote-agent/src/git/command/landlock.rs`；规划：`crates/remote/src/landlock_probe.rs`、`crates/app/src/language/java_hints.rs` |

---

## 2. 适用场景对照表

| 场景 | 推荐层级 | 关键前提 | 说明 |
| --- | --- | --- | --- |
| **AOSP Framework**（`frameworks/base`、`services`） | 第一层 + 第二层（可选第三层） | 无需构建即可用第一/二层；第三层建议复用 `prebuilts/jdk` + 已编 `out/soong/.intermediates` + 内核 Landlock ABI ≥ 3 | 全仓体量大，第三层必须限定模块范围并关闭工程根元数据生成 |
| **vendor Java / 系统应用** | 第一层 + 第二层，大模块可开第三层 | 同上；若依赖厂商定制 `Android.bp` 或 JAR，需保证对应 `.intermediates` 已产出 | 无 `out/` 时仍可依靠 `import` 扫描、JNI 双向穿透与 `.aidl`/`.hal` 源码跳转 |
| **独立 Gradle App** | 第三层（环境不满足时自动退回第一层） | 本机/远端具备 JDK 21+、可校验的 JDT LS 套件及 Landlock ABI ≥ 3 | 启动参数默认 `--offline --no-daemon` 与禁用 Gradle Wrapper，避免误触发联网构建 |
| **老内核（CentOS 7 / Ubuntu 20.04）** | 第一层 + 第二层（或 `ctags`） | 无 Landlock ABI ≥ 3 要求 | CentOS 7（3.10）与 Ubuntu 20.04（5.4/5.15）均低于 Landlock ABI 3，**无法启动**受隔离的 `jdtls`；自动依赖第一/二层快速跳转 |

---

## 3. 常见提示与排查

| 提示信息 | 常见原因 | 排查与处置 |
| --- | --- | --- |
| `缺少 JDK (javac)` | 仅安装了 JRE，或所选 `JAVA_HOME` 下缺少普通文件 `bin/javac`（或该路径为符号链接） | 检查 `<JAVA_HOME>/bin/javac` 是否存在且非符号链接；AOSP 工程优先指向 `prebuilts/jdk/<ver>/linux-x86` |
| `需要 JDK 21+`（代码提示：`JDT LS 需要 JDK 21 或更高版本，请选择兼容的 JAVA_HOME` / `需要架构匹配的 Linux JDK 21 或 25`） | 系统默认 JDK 为 8/11/17，或托管包 `jdk/release` 的 `JAVA_VERSION`、`OS_NAME`、`OS_ARCH` 与目标机不匹配 | 运行 `<JAVA_HOME>/bin/java -version` 与 `cat <JAVA_HOME>/release`；托管 `jdtls` 套件必须使用其配套 JDK，勿混用自定义 `JAVA_HOME` |
| `Landlock ABI < 3`（代码提示：`jdtls 需要 Linux Landlock ABI ≥3 以保护工程文件，请使用 ctags`） | 远端 Linux 内核过旧或未启用 Landlock LSM，无法覆盖 `TRUNCATE` 写保护位 | 查看 `uname -r` 与 `/sys/kernel/security/lsm`；老内核环境不会静默放宽沙箱，建议直接使用第一/二层零构建跳转或 `ctags` |
| **大模块内存不足**（JDT LS 启动慢、`OOM` 或 `24s` 初始化超时） | 默认堆上限 `-Xmx1024m` 不足以加载超大 Framework/多模块类路径 | 缩小当前索引范围至子模块目录（避免以整个 AOSP 根作为 Eclipse 工程），等待动态 JVM 内存计划模块接入，或先使用第一/二层快速跳转 |

### 远端快速自检命令

```sh
uname -r                                  # 核对内核版本（Landlock ABI 3 通常需 ≥ 6.2）
cat /sys/kernel/security/lsm              # 确认是否包含 landlock
uname -m                                  # 确认架构：x86_64 或 aarch64
ls -l /path/to/jdk/bin/javac              # 确认存在非符号链接的 javac
cat /path/to/jdk/release                  # 核对 JAVA_VERSION / OS_NAME / OS_ARCH
```

---

## 4. 安全与维护原则

- **零污染源码树**：JDT LS 工作区、OSGi 配置、Gradle 缓存与合成的 `.project` / `.classpath` 必须落入工程外私有 `0700` 临时目录。
- **不降级隔离**：托管包任意文件哈希/权限异常，或 Linux 缺少 Landlock ABI ≥ 3 时，拒绝执行 `jdtls` 并回退到第一/二层只读扫描。
- **离线优先**：默认启用 Gradle/Maven 离线模式并禁用自动下载源码与 Wrapper 执行，防止索引过程引入隐式网络请求或任意脚本执行。
