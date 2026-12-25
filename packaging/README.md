# ForgeTerm Windows x64 安装包

使用 [Inno Setup](https://jrsoftware.org/isdl.php) 构建按用户安装的离线 EXE。程序和安装器都不需要 Python、Qt 或 PowerShell 运行。PowerShell 用于构建和验证。从开始菜单打开 ForgeTerm 直接进入工作台，工作目录默认为用户主目录。点击左下角「启动设置」可以选择默认终端。

## 安装与卸载

- 双击安装包，按系统界面语言显示中文或英文向导。命令行参数 `/LANG=zhcn` 和 `/LANG=english` 可指定语言。
- 首次安装预选 `%LOCALAPPDATA%\Programs\ForgeTerm`。已有安装时仍会显示「选择安装位置」，预选已登记的主安装目录。可直接编辑路径，点「浏览」选目录，或点「默认位置」「主安装位置」「副安装位置」切换。只显示已登记版本对应的按钮。继续前核对路径下方的说明和「准备安装」页中的最终位置。
- 安装器检查 64 位系统目录中 `vcruntime140.dll` 的主版本，须为 14 或更高。新安装或升级前如缺少合适的运行库，会从安装包释放随附的微软官方 VC++ x64 离线安装程序并交互运行；安装成功后会重新检查目录、登记和所选工具的目标目录，取消、失败或要求重启时不会继续写入 ForgeTerm。静默模式无法展示微软安装界面，缺少时会提示改用交互安装；`/EXTRACTONLY=1` 只校验内嵌安装程序摘要，不执行它。当前已在有更新版运行库的机器验证打包、摘要和证书，尚未在真实缺少运行库的干净 Windows 上完成安装验收。
- 不需要管理员权限。安装器添加开始菜单快捷方式和系统卸载项，不创建桌面图标，不设置开机自启。最后一步可以取消勾选「启动 ForgeTerm」。
- 安装目录的 `integrations` 文件夹附带 `forgeterm.bash` 和 `README.md`。如需从 SSH 提示符获取当前目录，可按[可选 Bash 集成说明](../integrations/README.md)在远端交互式 Bash 中自行加载。安装器只在本机放置文件，不连接远端，不执行脚本，也不修改 shell 配置。
- 升级前请保存工作，等待文件传输和录制结束，再退出对应程序。安装器不会主动关闭或重启现有会话。卸载保留个人配置和工作区数据。
- 此预览包未签名。所附 [第三方许可清单](../docs/licenses/README.md) 尚有待复核项目。

### 在原位置升级或保留两份

| 选择 | 结果 |
| --- | --- |
| 已登记的安装位置，包括 0.6.0 的原目录 | 在该位置升级，沿用对应的卸载记录与快捷方式 |
| 只有一份安装时选择另一个本地空目录或新目录 | 原版本继续保留。新副本拥有独立的安装目录、开始菜单项和卸载项 |
| 两份都已登记时选择第三个位置 | 安装器会阻止写入。可返回选择其中一份升级，或先从 Windows「已安装的应用」卸载不再需要的一份 |

主安装的开始菜单项为 **ForgeTerm**，副安装为 **ForgeTerm 2**。两者默认共享 `%APPDATA%\ForgeTerm` 中的用户设置。不要同时用两个版本编辑同一工作区或配置。只剩副安装时会预选其目录，副安装的标识和快捷方式保持不变。两个目录不能互相嵌套。请避开磁盘根目录、网络盘、符号链接和目录联接。

命令行原位升级时可明确指定已登记的路径。例如 `ForgeTerm-Setup-0.13.1-x64.exe /VERYSILENT /NORESTART /DIR="D:\Apps\ForgeTerm"`。请先确认该路径与原安装目录一致，传入新的空目录可能会安装第二份。

### 安装登记和主程序校验

[目录策略](destination.iss) 根据当前用户的两项 Inno 安装登记匹配目录。在进入下一步和写入前重新检查。主安装保留旧版 AppId `{90047B01-4CBC-412C-B064-5C50DD711708}`，副安装使用 `{28D8448F-FB11-4E2A-A13D-A78C2D7E88BD}`。同一目录的升级沿用原 [AppId](https://jrsoftware.org/inno-setup/documentation/topic_setup_appid.htm) 和[卸载日志](https://jrsoftware.org/inno-setup/documentation/topic_appendnotes.htm)。卸载日志用于移除已安装文件，不能恢复升级前的程序版本。

构建脚本以 `/DPayloadSHA256` 传入主程序文件的 SHA-256。只在已登记目录原位升级且现有 `ForgeTerm.exe` 摘要完全一致时跳过该文件的替换，仍更新配套文件和登记。全新安装与隔离解包总是释放主程序。此比较不能验证安装包发布者的身份。

## 构建

在 Windows 上使用 PowerShell 和已编译的 Rust x64 程序。本次使用 [Tools.InnoSetup 6.7.3](https://www.nuget.org/packages/Tools.InnoSetup/6.7.3) 的 `tools` 目录及 [同版简体中文语言文件](https://github.com/jrsoftware/issrc/blob/is-6_7_3/Files/Languages/Unofficial/ChineseSimplified.isl)。本机通过 Authenticode 检查确认 ISCC、ISCmplr 和 ISPP 的签名发布者为 Pyrsys B.V.。使用本版本时可复核以下 SHA-256。

| 文件 | SHA-256 |
| --- | --- |
| tools.innosetup.6.7.3.nupkg | `F780898E402FF80612CC8D9FCB8C6E02932BD1CB4C900FFDAA31F9341CFB49F4` |
| tools/ISCC.exe | `0A8757031B33777E4C9CBFFEE40F11A5062B36D25CBE144C1DB73B6102B80AD7` |
| ChineseSimplified.isl | `7D544B9BB1D142CFA11F2E5D3CC8ABE2E55F8E066C5124E3772675AA236E1278` |

以下示例假定已将 NuGet 包解压到工作目录中的 `iscc`，把语言文件放在工作目录根，并将 `$project` 改为工程的绝对路径。准备空的输出目录，打包脚本使用 `crates/app/Cargo.toml` 中的版本号。传入的可执行文件应来自同一版本的构建。

0.14.4 起（含当前 0.14.5）必须用 `-VcRedist` 指定微软 [Visual C++ v14 Redistributable (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe) 的完整离线安装程序。本次使用版本 `14.51.36247.0`，SHA-256 为 `843068991DAAA1F73AD9F6239BCE4D0F6A07A51F18C37EA2A867E9BECA71295C`。`build.ps1` 在打包前核对固定摘要及 `Microsoft Corporation` 的 Authenticode 签名；文件不匹配或签名不可信会停止。该程序以 `dontcopy` 和 `nocompression` 存入安装器，只在目标机器缺少运行库时释放到临时目录并再次核对摘要。

~~~powershell
Set-Location -LiteralPath (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp\eda_work')
$work = (Get-Location).Path
$project = 'D:\src\ForgeTerm'
$exe = "$project\ForgeTerm.exe"
$vc = 'C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Redist\MSVC\14.51.36231\vc_redist.x64.exe'
$release = "$work\release"
New-Item -ItemType Directory -Path $release
& "$project\packaging\build.ps1" -Executable $exe -Iscc "$work\iscc\tools\ISCC.exe" -ChineseFile "$work\ChineseSimplified.isl" -OutputDir $release -VcRedist $vc
$setup = Get-ChildItem -LiteralPath $release -Filter 'ForgeTerm-Setup-*-x64.exe' -File
& "$project\packaging\verify.ps1" -Setup $setup.FullName -Executable $exe -WorkDir $work -SmokeTest
~~~

安装器使用仓库内的 `ForgeTerm.ico`、`ForgeTerm.png` 和 `wizard.png`。如需重新生成图标和插图，请用 `rustc --edition=2024 -O` 编译 [icon.rs](icon.rs)，将目标目录传给生成的程序。浅色与深色模式使用同一套安装向导图片。

## 可选的 Windows x64 ConPTY

单独运行 `ForgeTerm.exe` 时使用系统 ConPTY。需要随包宿主时，先从 [NuGet.org](https://www.nuget.org/packages/Microsoft.Windows.Console.ConPTY/1.24.261001001) 取得微软的 x64 组件。准备脚本仅读取本地包，按白名单提取两个文件，验证四份材料的哈希，拒绝覆盖不匹配的已有文件。只需下载一次，随后的构建和验证可离线完成。

~~~powershell
$package = "$work\microsoft.windows.console.conpty.1.24.261001001.nupkg"
Invoke-WebRequest -Uri 'https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/1.24.261001001/microsoft.windows.console.conpty.1.24.261001001.nupkg' -OutFile $package
$conpty = "$work\conpty-x64"
& "$project\packaging\prepare-conpty.ps1" -Package $package -OutputDir $conpty
& "$project\packaging\build.ps1" -Executable $exe -Iscc "$work\iscc\tools\ISCC.exe" -ChineseFile "$work\ChineseSimplified.isl" -OutputDir $release -VcRedist $vc -ConPtyDir $conpty
$setup = Get-ChildItem -LiteralPath $release -Filter 'ForgeTerm-Setup-*-x64.exe' -File
& "$project\packaging\verify.ps1" -Setup $setup.FullName -Executable $exe -WorkDir $work -SmokeTest -ConPtyDir $conpty
~~~

| 来源 / 随包路径 | SHA-256 |
| --- | --- |
| NuGet.org 1.24.261001001 包 | `4D6AADDC1D2385C9F5897DF28F33879F699F8F2783315D5204CF3D8C3616AC5F` |
| `runtimes/win-x64/native/conpty.dll` → `conpty.dll` | `5AFEA6C9480E2C7DFD195376DD10996B0AE25CDC6F014E6247FD8AEDC8C34852` |
| `build/native/runtimes/x64/OpenConsole.exe` → `OpenConsole.exe` | `6F8E68DEC4E8E5E15A54ECC8AFA127B0E62139EDC004FFBB4892125FF01D5737` |

许可取自微软[同次发布](https://github.com/microsoft/terminal/releases/tag/v1.24.12741.0)的 [MIT LICENSE](https://github.com/microsoft/terminal/blob/7ff11ee107c984e236960ec948b450ccbc10187b/LICENSE) 和 [NOTICE.md](https://github.com/microsoft/terminal/blob/7ff11ee107c984e236960ec948b450ccbc10187b/NOTICE.md)，换行统一为 LF，在 `docs/licenses/conpty` 下分发。四个文件的校验值见 [conpty.ps1](conpty.ps1)。随包版验证通过时输出 `verified_files=11`。省略 `-ConPtyDir` 时只打包基础文件，不会清理已有安装目录中的辅助程序。

开发时可把 `-OutputDir` 指向 EXE 所在目录。比较系统和随包宿主时，请分别使用独立的干净目录。[基准脚本](../benchmarks/terminal-compare.ps1) 仅读取待测 EXE 同级的双文件，缺一个或哈希不符都会停止，并检查实际启动的宿主路径。

## 选择附带的 Linux 工具

0.14.3 的 SSH Git Graph 直接使用远端系统 Git，基础程序即可使用。可选的工具管理如需支持首次安装代理，在编译桌面程序前把 `FORGETERM_LINUX_AGENT` 设为已核验的 Linux x86_64 ELF 文件绝对路径。未设置时保留不含代理载荷的构建。此选项不向服务器写入任何内容。

构建时可独立传入 `-ClangdBundleDir`、`-CtagsBundleDir` 和 `-JdtlsBundleDir`。安装向导默认不勾选任何工具，勾选仅将文件放进本机 `{app}\tools`。安装器不发起 SSH 连接。已存在同名非空目录时，请取消该组件或先移走旧包。

也可以直接放置便携目录。按远端架构选择 `x86_64` 或 `aarch64`，与 Windows 本机架构无关。ForgeTerm 先找配置目录下的 `tools`，再找 EXE 同级的 `tools`。同名覆盖包损坏时会提示错误，避免静默换包。

~~~text
tools/
  clangd-linux-x86_64/
    manifest.json
    LICENSE.TXT
    bin/clangd
    lib/clang/20/include/…       与 clangd 主版本匹配的内置资源头
  ctags-linux-aarch64/
    manifest.json
    COPYING
    SOURCES.tar                 可选，非可执行的对应源码包，程序不解压
    bin/ctags
  jdtls-linux-x86_64/
    manifest.json
    SOURCES.txt                 两份上游原包的版本、下载地址、摘要和源码出处
    jdtls/LICENSE
    jdtls/NOTICE
    jdtls/config_linux/config.ini
    jdtls/plugins/*.jar         包含唯一的 equinox.launcher、jdt.ls.core、osgi
    jdk/release
    jdk/bin/java
    jdk/bin/javac
    jdk/conf/…
    jdk/lib/…                    含 modules、libjvm.so、libjli.so、jspawnhelper
    jdk/legal/…
~~~

使用发布者的可信 Linux ELF64 构建并先核验来源与上游签名。建议在目标服务器支持的最旧 glibc 环境构建，Universal Ctags 可选静态构建。核查依赖和 [再分发要求](../docs/licenses/README.md#可选的远程开发工具)，保留许可证和对应源码。clangd 要保留完整可用的配套资源头，先将包中的链接展开为可信普通文件。脚本只能验证目录、文件和 ELF 头，不能证明头文件集完整、运行库兼容或许可条件已履行。

Java 示例使用 Eclipse JDT LS 1.45.0 和 Temurin Linux x64 JDK 21.0.13.1+2。保留原始 JAR 内的组件声明和 JDK 各模块许可。清单支持 Linux JDK 21 或 25，目标 CPU 要与清单和原生库一致。代理直接使用包内 `java -jar` 启动 Eclipse，配置和工作区写入私有临时目录。启动时要求 Linux Landlock ABI ≥ 3，Java 项目需要 `pom.xml`、`build.gradle` 或 `.classpath`。版本探测通过后仍应在目标环境测试真实的定义查询和引用查找。

用 PowerShell 7.4+ 在可信、独占的本地目录中生成清单。以下示例沿用上文构建变量。命令不会下载工具，也不会覆盖现有清单。

~~~powershell
. "$project\packaging\bundle.ps1"
$clang = Join-Path $work 'tools\clangd-linux-x86_64'
$ctags = Join-Path $work 'tools\ctags-linux-aarch64'
$jdtls = Join-Path $work 'tools\jdtls-linux-x86_64'
New-ForgeToolManifest -Directory $clang -Name clangd -Version 20.1.8 -Arch x86_64
New-ForgeToolManifest -Directory $ctags -Name ctags -Version 6.2.0 -Arch aarch64
New-ForgeToolManifest -Directory $jdtls -Name jdtls -Version 1.45.0 -Arch x86_64
$build = @{
    Executable = $exe
    Iscc = "$work\iscc\tools\ISCC.exe"
    ChineseFile = "$work\ChineseSimplified.isl"
    OutputDir = $release
    VcRedist = $vc
}
& "$project\packaging\build.ps1" @build -ClangdBundleDir $clang -CtagsBundleDir $ctags -JdtlsBundleDir $jdtls
~~~

`manifest.json` 使用 UTF-8 无 BOM，顶层字段为 `name`、`version`、`arch`、`entry`、`sha256`、`files`。每个 `files` 成员都含正斜杠相对路径 `path`、字节数 `size` 和原始文件的 `sha256`，覆盖执行文件、许可和头文件，不包含清单本身。最多 4096 个文件、合计 512 MiB、清单 1 MiB。构建验证会拒绝多余文件、链接、非法路径和摘要不符。SHA-256 可检测文件变化，无法替代对来源的认证。

clangd 和 ctags 的顶层 SHA-256 对应 `bin/<name>` 原始内容。Java 合包的入口为 `jdk/bin/java`。顶层摘要覆盖 `版本 架构` 首行和按相对路径 ASCII 升序排列的每行 `路径 字节数 SHA256`，使用单个空格分隔，所有行以 LF 结束。旧版 `bin/jdtls` 空清单可读，不能部署。

远端须为非 root Linux 账号，具备匹配的 `forge-remote-agent --install-stdio`、SFTP、`/proc`、`openat2` 和禁止覆盖的原子改名能力。登录目录须与 SSH、SFTP 的物理登录路径及 HOME 一致。确认后本地重新校验并固定文件快照，上传到 `~/.local/share/forgeterm/tools/.staging-…`。请为暂存与发布预留约两倍包大小的磁盘空间。远端逐文件复核，入口权限为 0700，原子发布到 `<工具>/<版本>` 后执行限时自检。仅自检成功才写入托管记录。普通失败会清理暂存，异常断电或网络中断导致结果未知时先重新检查。卸载限于清单和内容均未变化的托管版本，不移除系统工具或工程文件。

旧版代理可能把无法识别的 Java 包报告为架构错误。先核对探测结果和清单的 CPU 架构。0.14.3 可按 Ctrl+Shift+I 检查环境，另行确认后把当前构建的配套代理装入 `~/.local/share/forgeterm/agents/<SHA256>`，不替换原代理。卸载托管 JDT LS 时，配套 JDK 一同移除。删除 Windows 端安装不会自动删除服务器上的工具。

可用上文的解包模式验证选择行为。在独立空目录中省略 `/COMPONENTS` 时，基础版应有七个文件，附带 ConPTY 时为十一个。验证可选工具时，向 `verify.ps1` 传入与构建时相同的工具目录参数。脚本会选择对应组件，复核解包后的清单和所有文件，逐项输出 `verified_tool_manifest`。

## 验证边界

[verify.ps1](verify.ps1) 要求 `-WorkDir` 是 `%LOCALAPPDATA%\Temp\eda_work` 或其子目录，路径中不能包含重解析点。脚本在独立的临时子目录内调用实际安装包的 `/VERYSILENT /EXTRACTONLY=1 /DIR="完整目标路径"`，按字节核对主程序、两份集成资源和四份许可文件的 SHA-256。全部通过时输出 `verified_files=7`。脚本还检查中文路径、非空目录拒绝策略、卸载项和快捷方式的存在状态。

指定 `-SmokeTest` 时还会用隔离的配置目录运行解包后的 `ForgeTerm.exe --smoke-test`，需要 Windows 图形会话。测试结束后脚本核对清理路径及目录树，确认无重解析点才删除本次创建的临时子目录。

解包模式要求静默执行并明确指定本地空目录，跳过运行库检测、安装登记、快捷方式、卸载器和自动启动。`verify.ps1` 附加 `/VERIFYRUNTIME=1`，只由安装器重新校验内嵌的微软离线安装程序并在日志记录 `Verified bundled VC_redist.x64.exe`，不运行它。请在独立 Windows 测试环境另行核对真实缺少运行库时的自动安装、取消、失败、重启提示，以及旧版升级时的目录页、原位静默升级、双版本并存、第三目录拒绝，以及卸载一份后另一份仍可启动和升级。
