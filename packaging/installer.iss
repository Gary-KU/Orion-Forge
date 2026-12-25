; Input paths and version are passed by build.ps1.
[Setup]
AppId={code:InstallId}
SetupMutex=ForgeTerm-User-Setup-90047B01
AppName=ForgeTerm
AppVersion={#AppVersion}
AppVerName=ForgeTerm {#AppVersion} Preview
AppPublisher=ForgeTerm
VersionInfoVersion={#AppVersion}.0
VersionInfoDescription=ForgeTerm Preview
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
PrivilegesRequired=lowest
DefaultDirName={code:InitialDirectory}
DisableDirPage=no
DisableReadyPage=no
AlwaysShowDirOnReadyPage=yes
AppendDefaultDirName=no
AllowNetworkDrive=no
AllowRootDirectory=no
DirExistsWarning=no
DisableProgramGroupPage=yes
UsePreviousAppDir=no
UsePreviousLanguage=no
#ifdef WithTools
UsePreviousSetupType=no
#endif
CloseApplications=no
RestartApplications=no
UninstallDisplayName={code:InstalledName}
UninstallDisplayIcon={app}\ForgeTerm.exe
Uninstallable=not ExtractOnly
CreateUninstallRegKey=not ExtractOnly
WizardStyle=modern dynamic
WizardImageFile=wizard.png
WizardImageFileDynamicDark=wizard-dark.png
WizardSmallImageFile=ForgeTerm.png
WizardSmallImageFileDynamicDark=ForgeTerm.png
SetupIconFile=ForgeTerm.ico
DisableWelcomePage=no
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
Compression=lzma2
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=ForgeTerm-Setup-{#AppVersion}-x64

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "zhcn"; MessagesFile: "{#ChineseFile}"

[Messages]
english.WizardSelectDir=Choose a folder
english.SelectDirDesc=Where would you like to install ForgeTerm?
english.SelectDirLabel3=Installation folder
english.SelectDirBrowseLabel=Edit the path or click Browse to select a local folder.
zhcn.WizardSelectDir=选择安装位置
zhcn.SelectDirDesc=要将 ForgeTerm 安装到哪里？
zhcn.SelectDirLabel3=安装目录
zhcn.SelectDirBrowseLabel=直接编辑路径，或点「浏览」选择本地文件夹。
english.WelcomeLabel1=Welcome to ForgeTerm
english.WelcomeLabel2=ForgeTerm {#AppVersion} Preview%n%nLocal terminals, SSH sessions and code editing share one workspace.%n%nSetup installs for your account and adds a Start menu shortcut. Your desktop and startup apps stay unchanged.%n%nBefore upgrading, close ForgeTerm.
zhcn.WelcomeLabel1=欢迎安装 ForgeTerm
zhcn.WelcomeLabel2=ForgeTerm {#AppVersion} 预览版%n%n在同一个工作区使用本地终端、连接 SSH 和编辑代码。%n%n仅为当前用户安装，并添加开始菜单快捷方式。不会创建桌面图标或设置开机自启。%n%n升级前请先退出 ForgeTerm。
english.FinishedLabel=Open ForgeTerm from the Start menu. On first launch, choose your default shell and where to start. You can change this later in Startup settings (启动设置).
zhcn.FinishedLabel=从开始菜单打开 ForgeTerm。首次启动时可选择默认终端和要打开的内容，之后可在「启动设置」中更改。

[CustomMessages]
english.Launch=Launch ForgeTerm
zhcn.Launch=启动 ForgeTerm
english.EmptyDir=Choose an empty local folder or select a registered ForgeTerm folder to upgrade.
zhcn.EmptyDir=请选用空的本地文件夹，或选择已登记的 ForgeTerm 目录升级。
english.Standard=Default folder
zhcn.Standard=默认位置
english.MainFolder=ForgeTerm folder
zhcn.MainFolder=主安装位置
english.OtherFolder=ForgeTerm 2 folder
zhcn.OtherFolder=副安装位置
english.NewFolder=New installation. Choose an empty local folder or enter a new folder name.
zhcn.NewFolder=首次安装。请选择本地空目录，或输入要新建的目录。
english.UpgradeFolder=Upgrade %1 here. The shortcut and uninstall entry stay with this folder. Close this copy before upgrading.
zhcn.UpgradeFolder=在此处升级 %1，沿用原快捷方式和卸载项。升级前请退出此目录中的程序。
english.ParallelFolder=Install %1 in another empty folder. Both copies share settings and have separate shortcuts and uninstall entries.
zhcn.ParallelFolder=将在另一个空目录安装 %1。保留原版，两份程序共享个人设置，各有开始菜单快捷方式和卸载项。
english.BothFull=Two copies are installed. Choose either folder to upgrade or uninstall one copy first.
zhcn.BothFull=已安装两份。请选择主安装位置或副安装位置升级，如需换目录请先卸载其中一份。
english.Conflict=The registered locations are invalid or have changed. Check Installed apps and reopen Setup.
zhcn.Conflict=安装登记不完整、冲突或已变动。请核对系统中的已安装应用并重新运行安装包。
english.Unsafe=Use a separate local folder. Drive roots, network drives, links and nested installations are not supported.
zhcn.Unsafe=请选择独立的本地目录。不支持磁盘根目录、网络盘、链接或嵌套安装。
english.Runtime=Microsoft Visual C++ x64 is missing. Setup will open the bundled Microsoft installer first. Windows may ask for administrator approval.
zhcn.Runtime=缺少 Microsoft Visual C++ x64 运行库。将先打开随包附带的微软安装程序，Windows 可能会请求管理员确认。
english.RuntimeSilent=Microsoft Visual C++ x64 is missing. Run ForgeTerm Setup interactively to install it offline.
zhcn.RuntimeSilent=缺少 Microsoft Visual C++ x64 运行库。请双击本安装包进行离线安装。
english.RuntimeInvalid=The bundled Microsoft Visual C++ x64 installer failed verification. Obtain a fresh copy of ForgeTerm Setup.
zhcn.RuntimeInvalid=随包附带的 Microsoft Visual C++ x64 安装程序校验失败，请重新获取 ForgeTerm 安装包。
english.RuntimeCancelled=Runtime installation was cancelled. ForgeTerm has not been installed. Retry to continue.
zhcn.RuntimeCancelled=已取消安装运行库，尚未安装 ForgeTerm。可重试继续安装。
english.RuntimeFailed=Microsoft Visual C++ x64 is not ready (code %1). Check the Microsoft installer or repair the runtime, then retry.
zhcn.RuntimeFailed=Microsoft Visual C++ x64 运行库尚未就绪（代码 %1）。请检查微软安装提示或修复运行库后重试。
english.RuntimeRestart=Restart Windows to finish installing Microsoft Visual C++ x64, then run ForgeTerm Setup again.
zhcn.RuntimeRestart=请先重启 Windows 以完成运行库安装，然后重新运行 ForgeTerm 安装包。
#ifdef WithTools
english.StandardType=ForgeTerm only
zhcn.StandardType=仅 ForgeTerm
english.CustomType=Choose optional offline tools
zhcn.CustomType=自选离线工具
english.ClangdBundle=Include Linux clangd bundle (C/C++/Kernel/AOSP Native)
zhcn.ClangdBundle=附带远程 Linux clangd 离线包（C/C++/Kernel/AOSP Native）
english.CtagsBundle=Include Linux universal-ctags bundle (AOSP Java/Kotlin/DTS)
zhcn.CtagsBundle=附带远程 Linux universal-ctags 离线包（AOSP Java/Kotlin/DTS 免编译索引）
english.JdtlsBundle=Include Linux Java language server (Eclipse JDT LS + JDK)
zhcn.JdtlsBundle=附带远程 Linux Java 语言服务（Eclipse JDT LS 与配套 JDK）
english.ToolExists=An offline tool directory already exists or is unsafe. Deselect the component or move the old directory first.
zhcn.ToolExists=离线工具目录已存在或路径不安全。请取消勾选相应组件，或先移走原目录。

[Types]
Name: "standard"; Description: "{cm:StandardType}"
Name: "custom"; Description: "{cm:CustomType}"; Flags: iscustom

[Components]
Name: "main"; Description: "ForgeTerm"; Types: standard custom; Flags: fixed
#ifdef ClangdBundle
Name: "clangd"; Description: "{cm:ClangdBundle}"
#endif
#ifdef CtagsBundle
Name: "ctags"; Description: "{cm:CtagsBundle}"
#endif
#ifdef JdtlsBundle
Name: "jdtls"; Description: "{cm:JdtlsBundle}"
#endif
#endif

[Files]
; Keep first in the solid stream. Only ExtractTemporaryFile may release it.
Source: "{#VcRedist}"; DestName: "VC_redist.x64.exe"; Flags: dontcopy nocompression; Hash: "{#VcSHA256}"
Source: "{#Payload}"; DestDir: "{app}"; DestName: "ForgeTerm.exe"; Flags: ignoreversion; Check: NeedPayload
Source: "..\integrations\forgeterm.bash"; DestDir: "{app}\integrations"; Flags: ignoreversion
Source: "..\integrations\README.md"; DestDir: "{app}\integrations"; Flags: ignoreversion
Source: "..\docs\licenses\notices.zip"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\packages.csv"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\files.csv"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\README.md"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
#ifdef ConPtyDir
Source: "{#ConPtyDir}\conpty.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ConPtyDir}\OpenConsole.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ConPtyDir}\docs\licenses\conpty\LICENSE.txt"; DestDir: "{app}\docs\licenses\conpty"; Flags: ignoreversion
Source: "{#ConPtyDir}\docs\licenses\conpty\ThirdPartyNotices.md"; DestDir: "{app}\docs\licenses\conpty"; Flags: ignoreversion
#endif
#ifdef ClangdBundle
Source: "{#ClangdBundle}\*"; DestDir: "{app}\tools\clangd-linux-{#ClangdArch}"; Components: clangd; Flags: ignoreversion recursesubdirs
#endif
#ifdef CtagsBundle
Source: "{#CtagsBundle}\*"; DestDir: "{app}\tools\ctags-linux-{#CtagsArch}"; Components: ctags; Flags: ignoreversion recursesubdirs
#endif
#ifdef JdtlsBundle
Source: "{#JdtlsBundle}\*"; DestDir: "{app}\tools\jdtls-linux-{#JdtlsArch}"; Components: jdtls; Flags: ignoreversion recursesubdirs
#endif

[Icons]
Name: "{userprograms}\{code:ShortcutName}"; Filename: "{app}\ForgeTerm.exe"; AppUserModelID: "OrionForge.ForgeTerm"; WorkingDir: "{%USERPROFILE}"; Check: not ExtractOnly

[Run]
Filename: "{app}\ForgeTerm.exe"; WorkingDir: "{%USERPROFILE}"; Description: "{cm:Launch}"; Flags: postinstall nowait skipifsilent; Check: not ExtractOnly

[Code]
#include "runtime.iss"
#include "destination.iss"
