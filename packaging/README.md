# ForgeTerm Windows x64 安装包

使用 [Inno Setup](https://jrsoftware.org/isdl.php) 构建按用户安装的离线 EXE。程序和安装器都不需要 Python、Qt 或 PowerShell 运行。PowerShell 用于构建和验证。用户从开始菜单打开 ForgeTerm，工作目录默认为用户主目录。首次使用的引导由应用内的 GPUI 窗口显示。

## 安装与卸载

- 双击安装包，按系统界面语言显示中文或英文向导。命令行参数 `/LANG=zhcn` 和 `/LANG=english` 可指定语言。
- 预设路径为 `%LOCALAPPDATA%\Programs\ForgeTerm`，可以另选空的本地目录。安装器会检查系统中的 `vcruntime140.dll`。缺少时请安装 [Microsoft Visual C++ x64 运行库](https://aka.ms/vs/17/release/vc_redist.x64.exe)。这项检查不能替代完整的设备兼容性测试。
- 不需要管理员权限。安装器添加开始菜单快捷方式和系统卸载项，不创建桌面图标，不设置开机自启。最后一步可以取消勾选「启动 ForgeTerm」。
- 升级前请退出 ForgeTerm。升级沿用已登记的安装目录。如需更改安装位置，请先通过 Windows 设置中的「已安装的应用」卸载。卸载只移除安装器写入的程序、许可文件和快捷方式，保留用户配置和工作区数据。
- 此预览包未签名。所附 [第三方许可清单](../docs/licenses/README.md) 尚有待复核项目。

## 构建

在 Windows 上使用 PowerShell 和已编译的 Rust x64 程序。本次使用 [Tools.InnoSetup 6.7.3](https://www.nuget.org/packages/Tools.InnoSetup/6.7.3) 的 `tools` 目录及 [同版简体中文语言文件](https://github.com/jrsoftware/issrc/blob/is-6_7_3/Files/Languages/Unofficial/ChineseSimplified.isl)。本机通过 Authenticode 检查确认 ISCC、ISCmplr 和 ISPP 的签名发布者为 Pyrsys B.V.。使用本版本时可复核以下 SHA-256。

| 文件 | SHA-256 |
| --- | --- |
| tools.innosetup.6.7.3.nupkg | `F780898E402FF80612CC8D9FCB8C6E02932BD1CB4C900FFDAA31F9341CFB49F4` |
| tools/ISCC.exe | `0A8757031B33777E4C9CBFFEE40F11A5062B36D25CBE144C1DB73B6102B80AD7` |
| ChineseSimplified.isl | `7D544B9BB1D142CFA11F2E5D3CC8ABE2E55F8E066C5124E3772675AA236E1278` |

以下示例假定已将 NuGet 包解压到工作目录中的 `iscc`，把语言文件放在工作目录根，并将 `$project` 改为工程的绝对路径。准备空的输出目录，打包脚本使用 `crates/app/Cargo.toml` 中的版本号。传入的可执行文件应来自同一版本的构建。

~~~powershell
Set-Location -LiteralPath (Join-Path $env:TEMP 'eda_work')
$work = (Get-Location).Path
$project = 'D:\src\ForgeTerm'
$exe = "$project\ForgeTerm.exe"
$release = "$work\release"
New-Item -ItemType Directory -Path $release
& "$project\packaging\build.ps1" -Executable $exe -Iscc "$work\iscc\tools\ISCC.exe" -ChineseFile "$work\ChineseSimplified.isl" -OutputDir $release
& "$project\packaging\verify.ps1" -Setup "$release\ForgeTerm-Setup-0.7.0-x64.exe" -Executable $exe -WorkDir $work -SmokeTest
~~~

安装器使用仓库内的 `ForgeTerm.ico`、`ForgeTerm.png` 和 `wizard.png`。如需重新生成图标和插图，请用 `rustc --edition=2024 -O` 编译 [icon.rs](icon.rs)，将目标目录传给生成的程序。浅色与深色模式分别指定安装向导图片。

## 验证边界

[verify.ps1](verify.ps1) 在临时工作目录内调用实际安装包的 `/VERYSILENT /EXTRACTONLY=1 /DIR="完整目标路径"`，逐项比较程序及四份许可文件的 SHA-256，检查中文路径、非空目录拒绝策略、卸载项和快捷方式的存在状态。指定 `-SmokeTest` 时还会运行解包后的 `ForgeTerm.exe --smoke-test`，需要 Windows 图形会话。测试结束后清理本次创建的临时子目录。

解包模式跳过运行库检测、安装登记、快捷方式、卸载器和自动启动。还需在独立 Windows 测试环境验证真实安装、原地升级、系统卸载项和注销后的启动。
