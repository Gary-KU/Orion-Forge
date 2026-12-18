; Input paths and version are passed by build.ps1.
[Setup]
AppId={{90047B01-4CBC-412C-B064-5C50DD711708}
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
DefaultDirName={localappdata}\Programs\ForgeTerm
DisableDirPage=auto
AllowNetworkDrive=no
AllowRootDirectory=no
DirExistsWarning=no
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
CloseApplications=no
RestartApplications=no
UninstallDisplayIcon={app}\ForgeTerm.exe
Uninstallable=not ExtractOnly
CreateUninstallRegKey=not ExtractOnly
WizardStyle=modern dynamic
WizardImageFile=wizard.png
WizardImageFileDynamicDark=wizard.png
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
english.WelcomeLabel1=Welcome to ForgeTerm
english.WelcomeLabel2=Install ForgeTerm {#AppVersion} Preview for the current user. Open local terminals, connect over SSH and edit files in one workspace.%n%nSetup adds a Start menu shortcut. It leaves your desktop and startup apps unchanged.%n%nClose any running copies of ForgeTerm before upgrading.
zhcn.WelcomeLabel1=欢迎安装 ForgeTerm
zhcn.WelcomeLabel2=ForgeTerm {#AppVersion} 预览版%n%n在同一个工作区打开本地终端、连接 SSH 和编辑文件。%n%n仅为当前用户安装，可从开始菜单打开。%n不会创建桌面图标或设置开机自启。%n%n如需升级，请先退出正在运行的 ForgeTerm。
english.FinishedLabel=Open ForgeTerm from the Start menu. Your first launch includes a quick introduction to the workspace.
zhcn.FinishedLabel=从开始菜单打开 ForgeTerm。首次启动会显示欢迎页，带你熟悉工作区。

[CustomMessages]
english.Launch=Launch ForgeTerm
zhcn.Launch=启动 ForgeTerm
english.EmptyDir=Choose an empty local folder or upgrade in the original ForgeTerm folder. To move an installation, uninstall it first.
zhcn.EmptyDir=请选用空的本地文件夹，或在原目录升级。如需更换安装位置，请先卸载旧版。
english.Runtime=The Microsoft Visual C++ x64 runtime is required. Install the runtime from Microsoft and try again.
zhcn.Runtime=缺少 Microsoft Visual C++ x64 运行库。请从微软官网安装后重试。

[Files]
Source: "{#Payload}"; DestDir: "{app}"; DestName: "ForgeTerm.exe"; Flags: ignoreversion
Source: "..\docs\licenses\notices.zip"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\packages.csv"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\files.csv"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion
Source: "..\docs\licenses\README.md"; DestDir: "{app}\docs\licenses"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\ForgeTerm"; Filename: "{app}\ForgeTerm.exe"; WorkingDir: "{%USERPROFILE}"; Check: not ExtractOnly

[Run]
Filename: "{app}\ForgeTerm.exe"; WorkingDir: "{%USERPROFILE}"; Description: "{cm:Launch}"; Flags: postinstall nowait skipifsilent; Check: not ExtractOnly

[Code]
function ExtractOnly: Boolean;
begin
  Result := ExpandConstant('{param:EXTRACTONLY|0}') = '1';
end;

function InitializeSetup: Boolean;
begin
  { Never fall back to the real installation directory when testing. }
  Result := not ExtractOnly or (WizardSilent and (ExpandConstant('{param:DIR|}') <> ''));
end;

function HasEntries(const Dir: String): Boolean;
var
  Data: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Dir) + '*', Data) then
    try
      repeat
        if (Data.Name <> '.') and (Data.Name <> '..') then begin
          Result := True;
          Break;
        end;
      until not FindNext(Data);
    finally
      FindClose(Data);
    end;
end;

function CanUseDirectory(const Dir: String): Boolean;
var
  Previous: String;
begin
  Previous := GetPreviousData('InstallFolder', '');
  if not ExtractOnly and (Previous <> '') then
    Result := CompareText(Previous, Dir) = 0
  else
    Result := not HasEntries(Dir);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if CurPageID = wpSelectDir then begin
    Result := CanUseDirectory(WizardDirValue);
    if not Result then
      SuppressibleMsgBox(CustomMessage('EmptyDir'), mbError, MB_OK, IDOK);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not CanUseDirectory(ExpandConstant('{app}')) then
    Result := CustomMessage('EmptyDir')
  else if not ExtractOnly and not FileExists(ExpandConstant('{sys}\vcruntime140.dll')) then
    Result := CustomMessage('Runtime');
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  if not ExtractOnly then
    SetPreviousData(PreviousDataKey, 'InstallFolder', ExpandConstant('{app}'));
end;
