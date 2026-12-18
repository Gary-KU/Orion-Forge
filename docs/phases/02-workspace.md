# 阶段 02 · 建立可构建的 Rust 工作区

[阶段索引](README.md) · [上一阶段](01-research.md) · [下一阶段](03-terminal.md)

**0.1 已在 Windows x64 构建并通过本机验证。** [根清单](../../Cargo.toml)通过 crates 目录收集六个包，Release 使用 Thin LTO 和符号剥离。[锁文件](../../Cargo.lock)固定依赖。独立[差分测试](../../fuzz/README.md)使用自己的工作区和锁文件。

## 已交付

0.4.1 新增[首启引导与默认终端选择](../adr/0005-onboarding.md)。在欢迎页确认前不启动终端。完成后通过原有工作区命令打开终端、SSH 输入框、项目目录或文件。参见[实测结果](../performance/0.4.1-windows.md)。

| 包 | 责任边界 |
|---|---|
| [forgeterm](../../crates/app/src/main.rs) | GPUI 窗口、标签、视图和用户动作 |
| [forge-terminal](../../crates/terminal/src/lib.rs) | 终端状态、输入输出、滚动和进程生命周期 |
| [forge-remote](../../crates/remote/src/lib.rs) | 外部命令及远程目标校验 |
| [forge-editor](../../crates/editor/src/lib.rs) | 文档、光标、历史与安全保存 |
| [forge-project](../../crates/project/src/lib.rs) | 受限文件扫描和项目搜索 |
| [forge-tools](../../crates/tools/src/lib.rs) | 语言服务与调试协议。0.1 的验证入口为独立示例和测试 |

[0.1 验证记录](../performance/verification.txt)对应 44 项常规测试，另有独立进程测试和两项默认忽略的资源测试。[窗口自测](../../crates/app/src/smoke.rs)检查本地算术结果、分栏、焦点切换及 SSH 输入提示。该版本在仅含 Windows 系统目录的 PATH 下连续三次返回 0。

## 如何重验

0.1 记录使用 Windows x64、Rust 1.97.1 MSVC、C++ 生成工具和 Windows SDK。执行窗口自测还需 ConPTY、Direct3D 11、DirectWrite 和可用的图形会话。首次构建可能需要下载锁定依赖。

~~~powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --all-targets --locked
cargo build --workspace --bins --examples --release --locked
$target = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).target_directory
$process = Start-Process -FilePath (Join-Path $target 'release/forgeterm.exe') -ArgumentList '--smoke-test' -Wait -PassThru -WindowStyle Hidden
$process.ExitCode
~~~

应使用本次编译的程序，记录锁文件和 EXE 摘要、测试计数、忽略项、警告及自测退出码。后续版本以新日志为准，不沿用 0.1 的计数和性能数据。

## 剩余验收条件

[CI 工作流](../../.github/workflows/check.yml)配置了 Windows、Ubuntu 和 macOS，并单列安全审计。0.1 阶段尚未取得托管执行记录。上线前需要保留各平台构建与图形冒烟测试证据，复查 [RustSec 核查范围](../security.md)及上游 proc-macro-error2 兼容性告警。
## 0.4 · 手动保存与恢复工作区布局

在侧栏点「保存布局」，记录项目目录、最多 64 个普通本地文件的路径、光标位置、活动标签和分屏索引。只打开项目目录也能保存。布局不含正文、分页文件、远端会话、终端、命令或凭据。未保存的编辑仍需手动保存到原文件。

点「恢复布局」并确认后，程序将文件合并到已有标签。已修改标签的正文和光标保持原样。不可用、路径冲突或超预算的项目会跳过。单次恢复新打开的文件最多合计 64 MiB，单文件最多 16 MiB。

[布局模块](../../crates/app/src/layout.rs)默认写入 `%APPDATA%\ForgeTerm\workspace.layout`，可用 `FORGETERM_CONFIG_DIR` 指定独立目录。路径以明文存储。布局上限 512 KiB，保存时加互斥锁，校验旧文件后同步并原子替换。发现版本、格式或 CRC-32 异常会保留旧文件。校验和只用于发现意外损坏。

Windows 恢复前逐级检查路径，拒绝 UNC、设备路径、备用数据流、路径穿越和重解析点。本机已验证目录联接及其下文件均被拒绝。盘符映射到网络共享的情况无法由这套检查识别，也无法防止外部进程在检查后替换父目录。请使用可信的本机磁盘和配置目录。

### 0.4 布局读写复测

Windows x64 临时目录中使用两个本地文件，预热后分别测量 25 次。保存耗时中位数 7.493 ms，P95 为 10.442 ms。加载耗时中位数 0.922 ms，P95 为 1.743 ms。加载仅计读取和解析布局，不含打开编辑器文件或窗口渲染。独立运行共通过 7 项测试，含默认忽略的计时测试。可在工程根目录用 PowerShell 复测。

~~~powershell
$dir = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    rustc -O --edition 2024 --test crates/app/src/layout.rs --out-dir $dir.FullName
    if ($LASTEXITCODE -eq 0) { & (Join-Path $dir.FullName 'layout.exe') --include-ignored --nocapture --test-threads=1 }
} finally {
    Remove-Item -LiteralPath (Join-Path $dir.FullName 'layout.exe'),(Join-Path $dir.FullName 'layout.pdb') -ErrorAction SilentlyContinue
    [System.IO.Directory]::Delete($dir.FullName, $false)
}
~~~
