# Windows x64 第三方许可清单

工作区共 7 个成员。按目标平台解析后，清单列出 **591 个第三方包版本**，收集 1005 份顶层文件。**32 项需要补查**，详见下表。文件已收集也不代表已完成法律审查。

- [包清单](packages.csv)保留原始许可表达式、版本、来源、包校验值、直接依赖标识和复核标记。
- [文件索引](files.csv)记录每个归档条目的路径、原始字节数及 SHA-256。
- [许可原文归档](notices.zip)按包名和版本分目录，保留原始文件名、内容及换行符。

## GPUI 与 Zed

本次解析到的 GPUI 包为 gpui 0.2.2（Apache-2.0）。参照 [gpui 0.2.2 发布清单](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml)以及[同仓库的 GPUI 包](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/crates/gpui/Cargo.toml#L1-L10)，该版本声明 Apache-2.0。对应提交的 [Zed 编辑器包](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/crates/zed/Cargo.toml#L1-L8) 声明 GPL-3.0-or-later。不能将 GPUI 的声明套用于编辑器源码，也不能只根据包名含 zed 判断许可。涉及 Apache-2.0 时，复核许可证副本、修改标记、适用署名和 NOTICE 的处理，参见 [Apache License 2.0 第 4 节](https://www.apache.org/licenses/LICENSE-2.0#redistribution)。

## 需要补查的包

`missing` 表示 crate 根目录没有匹配文件。`pointer-only` 表示仅发现路径占位或空文件。这些状态只说明这次收集的覆盖范围。应结合归档校验值和对应上游发布版本补查原始许可及署名。未使用其他版本或通用文本填补空缺。

| 包和版本 | 许可声明 | 状态 |
|---|---|---|
| [blade-graphics 0.7.1](https://docs.rs/crate/blade-graphics/0.7.1/source/) | MIT | missing |
| [blade-macros 0.3.0](https://docs.rs/crate/blade-macros/0.3.0/source/) | MIT | missing |
| [blade-util 0.3.0](https://docs.rs/crate/blade-util/0.3.0/source/) | MIT | missing |
| [convert_case 0.4.0](https://docs.rs/crate/convert_case/0.4.0/source/) | MIT | missing |
| [delegate 0.13.5](https://docs.rs/crate/delegate/0.13.5/source/) | MIT OR Apache-2.0 | missing |
| [dtor 0.0.6](https://docs.rs/crate/dtor/0.0.6/source/) | Apache-2.0 OR MIT | missing |
| [dtor-proc-macro 0.0.5](https://docs.rs/crate/dtor-proc-macro/0.0.5/source/) | Apache-2.0 OR MIT | missing |
| [gpu-alloc 0.6.2](https://docs.rs/crate/gpu-alloc/0.6.2/source/) | MIT OR Apache-2.0 | missing |
| [gpu-alloc-ash 0.7.1](https://docs.rs/crate/gpu-alloc-ash/0.7.1/source/) | MIT OR Apache-2.0 | missing |
| [gpu-alloc-types 0.3.1](https://docs.rs/crate/gpu-alloc-types/0.3.1/source/) | MIT OR Apache-2.0 | missing |
| [hexf-parse 0.2.1](https://docs.rs/crate/hexf-parse/0.2.1/source/) | CC0-1.0 | missing |
| [lyon 1.0.19](https://docs.rs/crate/lyon/1.0.19/source/) | MIT OR Apache-2.0 | missing |
| [lyon_algorithms 1.0.22](https://docs.rs/crate/lyon_algorithms/1.0.22/source/) | MIT OR Apache-2.0 | missing |
| [lyon_geom 1.0.20](https://docs.rs/crate/lyon_geom/1.0.20/source/) | MIT OR Apache-2.0 | missing |
| [lyon_path 1.0.19](https://docs.rs/crate/lyon_path/1.0.19/source/) | MIT OR Apache-2.0 | missing |
| [lyon_tessellation 1.0.23](https://docs.rs/crate/lyon_tessellation/1.0.23/source/) | MIT OR Apache-2.0 | missing |
| [mac 0.1.1](https://docs.rs/crate/mac/0.1.1/source/) | MIT/Apache-2.0 | missing |
| [naga 25.0.1](https://docs.rs/crate/naga/25.0.1/source/) | MIT OR Apache-2.0 | missing |
| [pageant 0.2.5](https://docs.rs/crate/pageant/0.2.5/source/) | Apache-2.0 | missing |
| [profiling 1.0.18](https://docs.rs/crate/profiling/1.0.18/source/) | MIT OR Apache-2.0 | missing |
| [profiling-procmacros 1.0.18](https://docs.rs/crate/profiling-procmacros/1.0.18/source/) | MIT OR Apache-2.0 | missing |
| [russh 0.66.2](https://docs.rs/crate/russh/0.66.2/source/) | Apache-2.0 | missing |
| [russh-cryptovec 0.66.2](https://docs.rs/crate/russh-cryptovec/0.66.2/source/) | Apache-2.0 | missing |
| [russh-util 0.66.0](https://docs.rs/crate/russh-util/0.66.0/source/) | Apache-2.0 | missing |
| [seahash 4.1.0](https://docs.rs/crate/seahash/4.1.0/source/) | MIT | missing |
| [spirv 0.3.0+sdk-1.3.268.0](https://docs.rs/crate/spirv/0.3.0+sdk-1.3.268.0/source/) | Apache-2.0 | missing |
| [stacksafe 0.1.4](https://docs.rs/crate/stacksafe/0.1.4/source/) | Apache-2.0 | missing |
| [stacksafe-macro 0.1.4](https://docs.rs/crate/stacksafe-macro/0.1.4/source/) | Apache-2.0 | missing |
| [sval_nested 2.22.0](https://docs.rs/crate/sval_nested/2.22.0/source/) | Apache-2.0 OR MIT | pointer-only |
| [svg_fmt 0.4.5](https://docs.rs/crate/svg_fmt/0.4.5/source/) | MIT/Apache-2.0 | missing |
| [taffy 0.9.0](https://docs.rs/crate/taffy/0.9.0/source/) | MIT | missing |
| [windows-capture 1.5.0](https://docs.rs/crate/windows-capture/1.5.0/source/) | MIT | missing |

## 复核标记

下表标出组合许可、例外条款、NOTICE 和其他需核对的情形。对于 AND，逐项核对各部分。对于 OR，记录所选分支。WITH 需结合具体例外阅读。清单原样保留旧式斜线写法，未自动决定许可路径。

| 包和版本 | 许可声明 | 标记 |
|---|---|---|
| ar_archive_writer 0.5.5 | Apache-2.0 WITH LLVM-exception | WITH |
| cfg_aliases 0.1.1 | MIT | NOTICE |
| cfg_aliases 0.2.2 | MIT | NOTICE |
| encoding_rs 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | AND |
| ring 0.17.14 | Apache-2.0 AND ISC | AND |
| rustix 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | WITH |
| unicode-ident 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | AND |
| unicode-properties 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | AND |

## 随安装包附带的运行库安装程序

0.14.4 起，Windows 安装包内含未修改的微软官方 Visual C++ v14 Redistributable (x64) 离线安装程序，版本 `14.51.36247.0`，SHA-256 为 `843068991DAAA1F73AD9F6239BCE4D0F6A07A51F18C37EA2A867E9BECA71295C`，发布者签名为 `Microsoft Corporation`。构建时核对摘要和 Authenticode，运行前再次核对摘要。目标机器已有合适运行库时不提取，缺少时仅以微软自己的交互安装程序安装；不随产品目录释放该 EXE，也不作为 Cargo 依赖列入下表。其许可和再分发条件以微软发布包及适用条款为准，公开再分发前应复核，未将其视为已通过法律审查。

## 可选的远程开发工具

这些工具作为独立的外部程序运行，默认安装包不包含其二进制。下列核对项独立于 Cargo 清单。分发附带工具的安装包前，应核实所用版本、构建依赖及二进制来源，保留对应的源代码、版权和许可证记录。

| 外部工具 | 随附与复核要求 |
|---|---|
| [clangd 与配套头文件](https://www.llvm.org/docs/DeveloperPolicy.html#licensing) | Apache-2.0 WITH LLVM-exception。随包保留 `LICENSE.TXT`，核对修改声明、NOTICE 和其他适用的第三方许可。 |
| [Universal Ctags](https://github.com/universal-ctags/ctags/blob/master/COPYING) | GPL-2.0。独立可执行文件，不静态链接到 ForgeTerm。保留 `COPYING`，按 GPL 第 3 节提供该构建的完整对应源码或满足适用条件的书面要约。单独提供许可证文件无法履行源码义务。 |
| [Eclipse JDT Language Server](https://github.com/eclipse-jdtls/eclipse.jdt.ls/blob/v1.45.0/LICENSE) | EPL-2.0。可选 Linux 工具包保留 LICENSE、NOTICE 和插件 JAR 内声明。发布前核实各组件版权、版本和对应源代码。 |
| [Eclipse Temurin JDK 21](https://github.com/adoptium/temurin21-binaries) | Java 工具包配套运行时。保留 GPL-2.0、Classpath Exception、`jdk/legal` 及 `SOURCES.txt`。公开再分发前须提供构建对应的完整源码或适用的书面要约，并复核其他组件许可。 |

## 复现与覆盖范围

在工作区根目录使用 PowerShell 7.4 或更新版本并准备好 Cargo 离线缓存。运行 `pwsh -NoProfile -File ./docs/licenses/collect.ps1` 重新生成文件，或加 `-Check` 只比较现有内容。归档固定时间戳和文件顺序，压缩字节可能随 .NET 版本变化。

脚本调用 `cargo metadata --locked --filter-platform x86_64-pc-windows-msvc --format-version 1 --offline`，使用默认功能，排除工作区成员，纳入依赖图中的构建、开发和传递依赖。按包名、版本和来源去重，不保证所有清单项都进入最终 EXE。只匹配 crate 顶层普通文件 LICENSE*、COPYING* 和 NOTICE*，忽略大小写。未递归扫描内嵌第三方源码、资源、字体、工具链和外部程序。若随包分发这些内容，应另做清点。

- Cargo.lock SHA-256 为 `1ccfa4afe20c295896fb1b77cb0eb7b6da874970e56b45af2d468d695c4dbfdb`。
- notices.zip SHA-256 为 `a09ecf41e086dec222d406d6a06a52b455fd255b5f0d3666a745b19cb718bb1b`。
