# 阶段 08 · 发布检查与未完成项

0.8.0 提供 Windows 安装包、便携源码包和独立 Linux x86-64 代理。代理只在用户自行部署的账号下按请求启动。见[验收记录](../performance/0.8-windows.md)、[运行输出](../performance/0.8-results.txt)及[代理说明](../../crates/remote-agent/README.md)。172 项测试通过。签名、许可材料和长稳测试仍待完成。

0.7.0 的 [Windows 验收](../performance/0.7-windows.md) 与 [原始输出](../performance/0.7-results.txt) 覆盖构建、158 项测试、SSH 回环、真实 LLDB 和 clangd、安装包解包验证。程序未签名，许可材料缺口仍有 27 项，仅供私有预览。[0.6 修订版 CI](https://github.com/Gary-KU/Orion-Forge/actions/runs/50261458885) 的三平台任务和审计均已通过。0.7 的跨平台结论以其独立工作流为准。

[阶段索引](README.md) · [0.4 验收记录](../performance/0.4-windows.md) · [0.3 验收记录](../performance/0.3-windows.md) · [历史交付状态](../architecture/status.md) · [工作区说明](../../README.md)

**交付级别为 Windows x64 研发预览。** 本阶段可重复执行本机构建、测试、许可清点和启动检查。公开分发仍需补齐依赖审查、签名、兼容性及稳定性证据。

## 构建与启动检查

0.6.0 的 [验收记录](../performance/0.6-windows.md) 和 [原始输出](../performance/0.6-results.txt) 覆盖文件树、项目授权、TypeScript 定义和引用、CSS 引用，以及安装包解包后启动。上一轮修订的[跨平台构建](https://github.com/Gary-KU/Orion-Forge/actions/runs/50255037842)已通过。各版本的新工作流以对应提交为准。

0.4.1 增加了 [Windows 安装包](../../packaging/README.md)与[实测记录](../performance/0.4.1-windows.md)。安装器与应用均未签名。构建工具的启动信息见[打包日志](../performance/0.4.1-installer.txt)。如需对外分发，另行核对 [Inno Setup 的许可原文](https://jrsoftware.org/files/is/license.txt)及实际采用版本的附加条款。

在工作区根目录使用 PowerShell 7.4 或更新版本、Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。下列命令使用[根锁文件](../../Cargo.lock)及[工作区清单](../../Cargo.toml)。若指定了 CARGO_TARGET_DIR，启动检查需使用该目录下的程序。

~~~powershell
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
cargo build --locked --release --workspace --bins --examples
cargo run --manifest-path fuzz/Cargo.toml --locked --release
pwsh -NoProfile -File ./docs/licenses/collect.ps1 -Check
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { './target' }
$exe = Join-Path $target 'release/forgeterm.exe'
Get-FileHash -LiteralPath $exe -Algorithm SHA256
$probe = Start-Process -FilePath $exe -ArgumentList '--smoke-test' -WindowStyle Hidden -Wait -PassThru
if ($probe.ExitCode -ne 0) { throw "启动检查失败，退出码 $($probe.ExitCode)" }
~~~

[启动检查](../../crates/app/src/smoke.rs)使用本地会话。手动复测时，还要确认发布目录实际运行的 EXE 与记录摘要一致。常规测试会跳过需要外部程序、设备或大量资源的用例，参见[阶段 06](06-remote-debug.md)和[阶段 07](07-performance.md)。

[差分测试](../../fuzz/README.md)在独立工作区中对照编辑器与参考模型。0.1 记录包含两轮共 137,184 次状态比对。此数只适用于当时列出的种子与步数，未覆盖输入法、并发磁盘写入或覆盖率引导测试。

## 第三方依赖

- [许可清单](../licenses/README.md)针对 Windows x64。0.4 的锁文件摘要以 `AC7660D8A855` 开头，清单有 501 个第三方包版本和 841 份顶层文件。26 项缺文件，另 1 项只有路径占位。应以最终锁文件重新生成的清单为准，逐项补查缺口。
- [归档脚本](../licenses/collect.ps1)默认重新生成包表、文件索引和原文压缩包。`-Check` 仅核验，要求已具备离线缓存。清单包含构建和开发依赖，未递归核查内嵌资源及外部工具。
- [依赖公告核查](../security.md)记录了当时锁文件对应的 11 条停止维护公告，涉及 14 个版本，Windows 默认应用依赖图涉及其中 7 个版本。变更锁文件、功能或目标平台后，应再次核对实际可达路径。
- [托管 CI 配置](../../.github/workflows/check.yml)列出 Windows、Linux 和 macOS 构建与测试。配置存在不能证明托管作业已执行或三个平台均通过。

## 发版前验收

1. 按候选版本归档源码、最终 EXE 哈希、依赖版本、测试日志和资源测量。0.1 的[导入表](../performance/imports.txt)与历史性能记录只作对照。
2. 在干净 Windows 环境检查运行库提示、字体回退和中文输入法，完成真实 SSH、SFTP、串口及调试器回归，并记录异常退出后的进程和临时文件清理。
3. 补齐签名与分发流程、崩溃诊断、升级回滚和长时间稳定性记录。现阶段保留旧版目录和配置，验证新程序时避免覆盖原有数据。
