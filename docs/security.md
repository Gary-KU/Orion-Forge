# ForgeTerm 依赖安全公告核查

## 0.4 根工作区和 fuzz 工作区核对

**2026-12-18 15:13（UTC+8）核对结果**　与 0.3 归档相比，两份锁文件合并去重后新增 13 个 crates.io 包版本，没有命中未修补的 RustSec 公告。完整复查根锁文件时仍有 11 条停止维护公告，涉及 14 个包版本。Windows x64 默认应用构建涉及其中 7 个版本，与下文 0.1 表格一致。独立 fuzz 锁文件未命中公告。两份锁文件均未命中漏洞或 `unsound` 公告。

逐项比较 `ForgeTerm-0.3-windows-x64.zip` 内的锁文件和 0.4 工程，按包名、版本、来源和校验和识别条目。两份锁文件均未移除或替换原有 crates.io 版本。`forge-editor` 新增对 Tree-sitter 及 Rust、CSS 语法包的直接依赖。

| 锁文件 | crates.io 条目变化 | 0.3 SHA-256 | 0.4 SHA-256 |
|---|---:|---|---|
| [根工作区](../Cargo.lock) | 727 → 732 | `652A22019BE8C4534311F2D6C108FD07C6063DF99F9E8B448A97829D8AACA530` | `AC7660D8A8551CE42A53109EFD63578744D075519AAA73E2A6F3E2F8C399F904` |
| [fuzz 工作区](../fuzz/Cargo.lock) | 16 → 29 | `3492D7C3440113FCB264A1318DF9E736246224B75B12DBC6173649591B072FF5` | `C3349D6C77BBF54B1A6E747802733F1FDA491152CF0A98ED82CF73E5828060A3` |

- 两份锁文件共同新增 `tree-sitter 0.27.3`、`tree-sitter-rust 0.24.2`、`tree-sitter-css 0.25.0`、`tree-sitter-language 0.1.9` 和 `streaming-iterator 0.1.9`。五项均出现在 Windows 默认应用的普通或构建依赖图中。
- fuzz 另新增 `aho-corasick 1.1.5`、`cc 1.14.0`、`find-msvc-tools 0.1.18`、`memchr 2.8.4`、`regex 1.13.2`、`regex-automata 0.4.19`、`regex-syntax 0.8.12` 和 `shlex 2.0.1`。这些版本已在 0.3 根锁文件中。
- 13 个包名仅匹配两条有效公告。`regex 1.13.2` 满足 [RUSTSEC-2022-0013](https://rustsec.org/advisories/RUSTSEC-2022-0013.html) 的修补范围 `>= 1.5.5`。`shlex 2.0.1` 满足 [RUSTSEC-2024-0006](https://rustsec.org/advisories/RUSTSEC-2024-0006.html) 的修补范围 `>= 1.3.0`。后者仍提醒调用方避免把带控制字符的引号转义结果写入交互式 shell。

重新获取 [RustSec 官方公告库](https://rustsec.org/) 时，主分支仍指向 [79da0be5](https://github.com/RustSec/advisory-db/tree/79da0be5562ad9d0ef2455b2ec0144c376375db4)，提交于 2026-12-17 13:23:43 UTC。[本次 tar.gz](https://codeload.github.com/RustSec/advisory-db/tar.gz/79da0be5562ad9d0ef2455b2ec0144c376375db4) 的 SHA-256 为 `2DFDD4CEF55D6E3CE4EE101E72984700FD10A3A4BFF9781DE4D1C329120A7466`。从 1,639 份 crate 公告排除 27 份撤回记录，按包名筛选后使用本地 `semver 1.0.28` 的 `VersionReq` 比较 `versions.patched` 与 `versions.unaffected`。命中任一范围即排除。根锁文件进行 152 次比较，fuzz 进行 9 次。Windows 依赖图按下文 `cargo tree` 命令复查。

本次未运行 cargo-audit。版本核对不能判断运行时可达性，也未审计 Tree-sitter 的原生解析器、生成的语法代码、构建脚本或本地源码。应另行测试畸形输入和资源上限。后续历史段落中的统计及范围限制均对应各自的核对时间。

## 0.3 锁文件与新增写路径

0.3 的根锁文件 SHA-256 为 `652A22019BE8C4534311F2D6C108FD07C6063DF99F9E8B448A97829D8AACA530`。与保留的 0.2 归档逐行比较，仅 forgeterm 版本号改为 0.3.0。727 条 registry 记录不变。许可清单已重新生成并离线校验。未刷新下方的 RustSec 数据库。

新增写路径依赖本地临时盘、可信服务器和用户独占修改的工作目录。上传正文会短时保存在临时盘上。共享目录中的路径替换、连接中断后的远端暂存残留及最后一次核对后的并发修改仍需考虑。传输记录不含正文，停留在当前进程。文件内容只在主动调用补全或 F12 时发送至本机配置的语言服务。详见[写入前提与失败处理](phases/04-sessions.md)和[架构决策](adr/0003-remote-revisions.md)。

## 0.2 锁文件差异核对

0.2 锁文件 SHA-256 为 `1569D6A2B7519B815DBE03310DA07801C5DACAA70184A15D082070E52FFEC136`。逐项比较 0.1 归档和 0.2 的 Cargo.lock，727 个 registry 条目全部相同。变化为桌面应用版本号和新增对工作区内 forge-tools 的引用。下文保留 0.1 的公告数据库时间点，不代表新一轮在线审计。0.2 启用了本机语言服务器和批处理 SFTP，额外暴露面包括外部进程、用户指定的工具路径和远端文件名。不要向环境变量提供来源不明的工具路径。

## 0.1 公告快照

**2026-12-18 14:20（UTC+8）核对根目录 Cargo.lock**。版本范围比对中，漏洞公告命中 0 条，标记为 `unsound` 的公告命中 0 条。`unmaintained` 停止维护公告命中 **11 条，覆盖 14 个包版本**。默认 Windows 应用构建依赖图含其中 7 个版本，均经 GPUI 引入。停止维护会提高后续缺陷无人修补的风险。这批公告本身未指明当前产品存在可利用漏洞。

## 证据与口径

- 锁文件 SHA-256 为 `113003b1b4a0bd4b4194c296aa22d0081b57e17c62fc0eed8995b973c7160634`。733 个包条目中，6 个为工作区本地包。对 727 个 crates.io 条目、635 个不同包名进行了核查。
- 公告来源为 [RustSec 官方数据库](https://rustsec.org/) 及其 [固定提交 79da0be5](https://github.com/RustSec/advisory-db/tree/79da0be5562ad9d0ef2455b2ec0144c376375db4)，提交时间为 2026-12-17 13:23:43 UTC。下载的仓库 ZIP 通过 CRC 检查，SHA-256 为 `3808cf47d9c958f805f46887e5ac2228aecd75fb29e70609cea2fb5d5eeca5e2`。仅下载公开数据库，项目和锁文件均在本机处理。
- 读取数据库 crates 目录的 1,639 份公告，排除已撤回的 27 份，余 1,612 份。按包名匹配到 134 份候选公告，对不同锁定版本共作 152 次版本范围核对。逐项解析 `versions.patched` 和 `versions.unaffected`，任一范围匹配即排除，剩余结果按公告类别统计。下表命中项全部没有列出已修补版本。
- 环境未安装 cargo-audit。此次使用临时本地核对程序和 Rust `semver 1.0.28` 的 VersionReq 比较版本，随后用 Cargo 核对依赖路径。没有安装全局工具或更新产品依赖。该方法只核查锁文件与公告的名称、版本关系，不能证明实际运行时可达性。

## Windows 默认构建涉及的条目

依赖路径从 `forgeterm → gpui 0.2.2` 后开始列举，每项选一条路径。构建宏和普通依赖都计入。链接指向同一固定提交下的公告原文。

| 包与版本 | RustSec 公告 | 经 GPUI 引入的路径 |
|---|---|---|
| async-std 1.13.2 | [2025-0052](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/async-std/RUSTSEC-2025-0052.md) | gpui_http_client → zed-async-tar → async-std |
| pin-utils 0.1.1 | [2026-0441](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/pin-utils/RUSTSEC-2026-0441.md) | gpui_http_client → zed-async-tar → async-std → pin-utils |
| rustls-pemfile 2.2.0 | [2025-0134](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/rustls-pemfile/RUSTSEC-2025-0134.md) | gpui_http_client → zed-reqwest → rustls-pemfile |
| rustybuzz 0.20.1 | [2026-0206](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/rustybuzz/RUSTSEC-2026-0206.md) | usvg → rustybuzz |
| ttf-parser 0.25.1 | [2026-0192](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/ttf-parser/RUSTSEC-2026-0192.md) | usvg → fontdb → ttf-parser |
| paste 1.0.15 | [2024-0436](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/paste/RUSTSEC-2024-0436.md) | image → ravif → rav1e → paste |
| proc-macro-error2 2.0.1 | [2026-0173](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/proc-macro-error2/RUSTSEC-2026-0173.md) | stacksafe → stacksafe-macro → proc-macro-error2 |

## 锁文件中的其他命中

以下版本未在本次 Windows 应用依赖图中看到。变更目标平台、包或功能开关后要重新核对。rustybuzz 和 ttf-parser 与上表共用公告，合计时不重复计算公告编号。

| 包与版本 | RustSec 公告 |
|---|---|
| instant 0.1.13 | [2024-0384](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/instant/RUSTSEC-2024-0384.md) |
| rustybuzz 0.14.1 | [2026-0206](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/rustybuzz/RUSTSEC-2026-0206.md) |
| ttf-parser 0.20.0、0.21.1 | [2026-0192](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/ttf-parser/RUSTSEC-2026-0192.md) |
| zbus_names 4.3.5 | [2026-0371](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/zbus_names/RUSTSEC-2026-0371.md) |
| zvariant 5.15.1 | [2026-0370](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/zvariant/RUSTSEC-2026-0370.md) |
| zvariant_derive 5.15.1 | [2026-0372](https://github.com/RustSec/advisory-db/blob/79da0be5562ad9d0ef2455b2ec0144c376375db4/crates/zvariant_derive/RUSTSEC-2026-0372.md) |

## 复核与处置顺序

在工程根目录使用下列命令检查锁文件摘要与依赖图。应用包为 `forgeterm`，使用默认特性，不含开发依赖。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\Cargo.lock
cargo tree --locked --offline -p forgeterm -e normal,build --target x86_64-pc-windows-msvc
```

1. 优先核对外部输入经过的链路。引入用户提供的字体、SVG、证书或归档前，确认实际调用点并限制输入体积和来源。依赖树出现相应库只能说明存在构建关系。
2. 跟踪 GPUI、usvg、gpui_http_client 等直接上游的替换进度。更新时验证字体回退、资源解析、网络与构建宏兼容性，再以新的锁文件和公告库复查。停维条目缺少已修补范围，单独修改补丁号不能证明风险消除。
3. 发版时再用当时的 [RustSec 官方工具](https://rustsec.org/) 复核。若锁文件摘要、平台或启用的特性变化，应更新这份记录。

## 范围限制

本次未检查独立 fuzz 工作区、编译器和系统库、本机 OpenSSH、Git、ADB 或调试适配器，也未审计本地源码、原生依赖内部捆绑的组件、发布二进制、撤包记录或供应链完整性。未知问题、尚未进入 RustSec 的通告和提交之后的新增公告均不在本次范围内。
