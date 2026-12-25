{ Slot identities never change when another copy is removed. The program
  directory, uninstall log and Start menu shortcut all belong to the same slot. }
const
  MainId = '{90047B01-4CBC-412C-B064-5C50DD711708}';
  OtherId = '{28D8448F-FB11-4E2A-A13D-A78C2D7E88BD}';
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\';
  MainSlot = 1;
  OtherSlot = 2;
var
  MainDir, OtherDir: String;
  DirectoryHint: TNewStaticText;
  WizardReady, RegisteredUpgrade: Boolean;

function DriveType(Root: String): Cardinal;
  external 'GetDriveTypeW@kernel32.dll stdcall setuponly';
function Attributes(Path: String): Integer;
  external 'GetFileAttributesW@kernel32.dll stdcall setuponly';

function ExtractOnly: Boolean;
begin
  Result := ExpandConstant('{param:EXTRACTONLY|0}') = '1';
end;

function Clean(const Dir: String): String;
begin
  Result := RemoveBackslashUnlessRoot(Trim(Dir));
end;

function Same(const A, B: String): Boolean;
begin
  Result := (A <> '') and (CompareText(A, B) = 0);
end;

function Nested(const A, B: String): Boolean;
begin
  Result := (A <> '') and (B <> '') and not Same(A, B) and
    ((CompareText(Copy(A, 1, Length(B) + 1), AddBackslash(B)) = 0) or
     (CompareText(Copy(B, 1, Length(A) + 1), AddBackslash(A)) = 0));
end;

function LocalName(const Dir: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  if Length(Dir) < 4 then Exit;
  if (Copy(Dir, 2, 2) <> ':\') or
     (Pos(Uppercase(Copy(Dir, 1, 1)), 'ABCDEFGHIJKLMNOPQRSTUVWXYZ') = 0) then Exit;
  for I := 3 to Length(Dir) do begin
    if (Dir[I] < ' ') or (Pos(Dir[I], ':/<>*?"|') > 0) then Exit;
    if (Dir[I] = '\') and (I > 3) and (Pos(Dir[I - 1], '\. ') > 0) then Exit;
  end;
  Result := Pos(Dir[Length(Dir)], '\. ') = 0;
end;

function ReadSlot(const Id: String; var Dir: String): Boolean;
var
  Key, A, B: String;
begin
  Dir := '';
  Key := UninstallKey + Id + '_is1';
  Result := not RegKeyExists(HKCU, Key);
  if Result then Exit;
  A := '';
  B := '';
  RegQueryStringValue(HKCU, Key, 'Inno Setup: App Path', A);
  RegQueryStringValue(HKCU, Key, 'InstallLocation', B);
  A := Clean(A);
  B := Clean(B);
  if A = '' then A := B;
  Result := LocalName(A) and ((B = '') or Same(A, B));
  if Result then Dir := A;
end;

function Registration(var A, B: String): Boolean;
begin
  Result := ReadSlot(MainId, A) and ReadSlot(OtherId, B) and
    not Same(A, B) and not Nested(A, B);
end;

function InitializeSetup: Boolean;
begin
  if ExtractOnly then begin
    Result := WizardSilent and LocalName(Clean(ExpandConstant('{param:DIR|}')));
    Exit;
  end;
  Result := Registration(MainDir, OtherDir);
  if not Result then
    SuppressibleMsgBox(CustomMessage('Conflict'), mbError, MB_OK, IDOK);
end;

function StandardDirectory: String;
begin
  Result := ExpandConstant('{localappdata}\Programs\ForgeTerm');
end;

function InitialDirectory(Param: String): String;
begin
  if ExtractOnly then Result := ExpandConstant('{param:DIR|}')
  else if MainDir <> '' then Result := MainDir
  else if OtherDir <> '' then Result := OtherDir
  else Result := StandardDirectory;
end;

function Slot(const Dir: String): Integer;
begin
  if Same(MainDir, Dir) then Result := MainSlot
  else if Same(OtherDir, Dir) then Result := OtherSlot
  else if MainDir = '' then Result := MainSlot
  else if OtherDir = '' then Result := OtherSlot
  else Result := 0;
end;

function InstallId(Param: String): String;
begin
  { Before the wizard exists no old settings should influence either slot. }
  if not WizardReady then Result := ''
  else if Slot(Clean(WizardDirValue)) = OtherSlot then Result := OtherId
  else Result := MainId;
end;

function ShortcutName(Param: String): String;
begin
  if InstallId('') = OtherId then Result := 'ForgeTerm 2'
  else Result := 'ForgeTerm';
end;

function InstalledName(Param: String): String;
begin
  Result := ShortcutName('') + ' ({#AppVersion} Preview)';
end;

function Hint(const Dir: String): String;
var
  Name: String;
begin
  if Slot(Dir) = OtherSlot then Name := 'ForgeTerm 2' else Name := 'ForgeTerm';
  if not LocalName(Dir) or Nested(Dir, MainDir) or Nested(Dir, OtherDir) then
    Result := CustomMessage('Unsafe')
  else if Slot(Dir) = 0 then Result := CustomMessage('BothFull')
  else if Same(MainDir, Dir) or Same(OtherDir, Dir) then
    Result := FmtMessage(CustomMessage('UpgradeFolder'), [Name])
  else if (MainDir <> '') or (OtherDir <> '') then
    Result := FmtMessage(CustomMessage('ParallelFolder'), [Name])
  else Result := CustomMessage('NewFolder');
end;

procedure DirectoryChanged(Sender: TObject);
begin
  DirectoryHint.Caption := Hint(Clean(WizardForm.DirEdit.Text));
end;

procedure ChooseDirectory(Sender: TObject);
begin
  case TNewButton(Sender).Tag of
    MainSlot: WizardForm.DirEdit.Text := MainDir;
    OtherSlot: WizardForm.DirEdit.Text := OtherDir;
  else
    WizardForm.DirEdit.Text := StandardDirectory;
  end;
  WizardForm.ActiveControl := WizardForm.DirEdit;
  WizardForm.DirEdit.SelectAll;
end;

procedure AddButton(const Text: String; Id, Index, Width, Top: Integer);
var
  Button: TNewButton;
begin
  Button := TNewButton.Create(WizardForm);
  Button.Parent := WizardForm.SelectDirPage;
  Button.Tag := Id;
  Button.Caption := Text;
  Button.SetBounds(WizardForm.DirEdit.Left + Index * (Width + ScaleX(6)), Top,
    Width, WizardForm.DirBrowseButton.Height);
  Button.OnClick := @ChooseDirectory;
end;

procedure InitializeWizard;
var
  Width, Top, Index: Integer;
begin
  WizardReady := True;
  if WizardSilent then Exit;
  Width := WizardForm.DirBrowseButton.Left + WizardForm.DirBrowseButton.Width -
    WizardForm.DirEdit.Left;
  Top := WizardForm.DirEdit.Top + WizardForm.DirEdit.Height + ScaleY(10);
  DirectoryHint := TNewStaticText.Create(WizardForm);
  DirectoryHint.Parent := WizardForm.SelectDirPage;
  DirectoryHint.AutoSize := False;
  DirectoryHint.WordWrap := True;
  DirectoryHint.SetBounds(WizardForm.DirEdit.Left,
    Top + WizardForm.DirBrowseButton.Height + ScaleY(9), Width, ScaleY(58));
  DirectoryHint.Anchors := [akLeft, akTop, akRight];
  Width := (Width - ScaleX(12)) div 3;
  AddButton(CustomMessage('Standard'), 0, 0, Width, Top);
  Index := 1;
  if MainDir <> '' then begin
    AddButton(CustomMessage('MainFolder'), MainSlot, Index, Width, Top);
    Index := Index + 1;
  end;
  if OtherDir <> '' then
    AddButton(CustomMessage('OtherFolder'), OtherSlot, Index, Width, Top);
  WizardForm.DirEdit.OnChange := @DirectoryChanged;
  DirectoryHint.Caption := Hint(Clean(WizardDirValue));
end;

{ A missing component is fine, but neither permission errors nor links
  are proof of a safe, empty destination. Inspect parents before children. }
function Ordinary(const Path: String; Directory: Boolean): Boolean;
var
  Attr, Error: Integer;
begin
  Attr := Attributes(Path);
  if Attr = -1 then begin
    Error := DLLGetLastError;
    Result := (Error = 2) or (Error = 3);
  end else
    Result := ((Attr and $400) = 0) and (((Attr and $10) <> 0) = Directory);
end;

function SafeDirectory(const Dir: String): Boolean;
var
  I: Integer;
  Drive: Cardinal;
begin
  Result := False;
  if not LocalName(Dir) then Exit;
  Drive := DriveType(Copy(Dir, 1, 3));
  if (Drive <> 2) and (Drive <> 3) and (Drive <> 6) then Exit;
  for I := 4 to Length(Dir) do
    if (Dir[I] = '\') and not Ordinary(Copy(Dir, 1, I - 1), True) then Exit;
  Result := Ordinary(Dir, True);
end;

function SafeContents(const Dir: String): Boolean;
var
  Root: String;
begin
  Root := AddBackslash(Dir);
  Result := Ordinary(Root + 'ForgeTerm.exe', False) and
    Ordinary(Root + 'integrations', True) and
    Ordinary(Root + 'integrations\forgeterm.bash', False) and
    Ordinary(Root + 'integrations\README.md', False) and
    Ordinary(Root + 'docs', True) and Ordinary(Root + 'docs\licenses', True) and
    Ordinary(Root + 'docs\licenses\notices.zip', False) and
    Ordinary(Root + 'docs\licenses\packages.csv', False) and
    Ordinary(Root + 'docs\licenses\files.csv', False) and
    Ordinary(Root + 'docs\licenses\README.md', False);
#ifdef ConPtyDir
  Result := Result and Ordinary(Root + 'conpty.dll', False) and
    Ordinary(Root + 'OpenConsole.exe', False) and
    Ordinary(Root + 'docs\licenses\conpty', True) and
    Ordinary(Root + 'docs\licenses\conpty\LICENSE.txt', False) and
    Ordinary(Root + 'docs\licenses\conpty\ThirdPartyNotices.md', False);
#endif
end;

function EmptyDirectory(const Dir: String): Boolean;
var
  Data: TFindRec;
begin
  Result := not DirExists(Dir);
  if Result then Exit;
  if not FindFirst(AddBackslash(Dir) + '*', Data) then Exit;
  try
    repeat
      if (Data.Name <> '.') and (Data.Name <> '..') then Exit;
    until not FindNext(Data);
    Result := True;
  finally
    FindClose(Data);
  end;
end;

function Problem(const Dir: String): String;
var
  A, B: String;
begin
  Result := '';
  if ExtractOnly then begin
    if not Same(Dir, Clean(ExpandConstant('{param:DIR|}'))) or not SafeDirectory(Dir) then
      Result := CustomMessage('Unsafe')
    else if not EmptyDirectory(Dir) then Result := CustomMessage('EmptyDir');
    Exit;
  end;
  if not Registration(A, B) or (A <> MainDir) or (B <> OtherDir) then
    Result := CustomMessage('Conflict')
  else if not SafeDirectory(Dir) or Nested(Dir, A) or Nested(Dir, B) then
    Result := CustomMessage('Unsafe')
  else if Slot(Dir) = 0 then Result := CustomMessage('BothFull')
  else if Same(Dir, A) or Same(Dir, B) then begin
    if not SafeContents(Dir) then Result := CustomMessage('Unsafe');
  end else if not EmptyDirectory(Dir) then Result := CustomMessage('EmptyDir');
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Reason: String;
begin
  Result := True;
  if CurPageID = wpSelectDir then begin
    Reason := Problem(Clean(WizardDirValue));
    Result := Reason = '';
    if not Result then SuppressibleMsgBox(Reason, mbError, MB_OK, IDOK);
  end;
end;

function InstallProblem(const Dir: String): String;
begin
  Result := Problem(Dir);
  if (Result <> '') or ExtractOnly then Exit;
#ifdef ClangdBundle
  if WizardIsComponentSelected('clangd') and
     (not SafeDirectory(Dir + '\tools\clangd-linux-{#ClangdArch}') or
      not EmptyDirectory(Dir + '\tools\clangd-linux-{#ClangdArch}')) then begin
    Result := CustomMessage('ToolExists');
    Exit;
  end;
#endif
#ifdef CtagsBundle
  if WizardIsComponentSelected('ctags') and
     (not SafeDirectory(Dir + '\tools\ctags-linux-{#CtagsArch}') or
      not EmptyDirectory(Dir + '\tools\ctags-linux-{#CtagsArch}')) then begin
    Result := CustomMessage('ToolExists');
    Exit;
  end;
#endif
#ifdef JdtlsBundle
  if WizardIsComponentSelected('jdtls') and
     (not SafeDirectory(Dir + '\tools\jdtls-linux-{#JdtlsArch}') or
      not EmptyDirectory(Dir + '\tools\jdtls-linux-{#JdtlsArch}')) then begin
    Result := CustomMessage('ToolExists');
    Exit;
  end;
#endif
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Dir: String;
begin
  RegisteredUpgrade := False;
  Dir := Clean(ExpandConstant('{app}'));
  Result := InstallProblem(Dir);
  if Result <> '' then Exit;
  if ExtractOnly then begin
    { Integrity only. Never run a prerequisite during isolated verification. }
    if ExpandConstant('{param:VERIFYRUNTIME|0}') = '1' then
      Result := VerifyRuntimeInstaller;
    Exit;
  end;
  if not RuntimeReady then begin
    Result := InstallRuntime(NeedsRestart);
    if Result <> '' then Exit;
    { Re-check registration, the folder and all selected tool destinations
      after the user has spent time in the separate Microsoft installer. }
    Result := InstallProblem(Dir);
    if Result <> '' then Exit;
  end;
  RegisteredUpgrade := Same(Dir, MainDir) or Same(Dir, OtherDir);
end;

function NeedPayload: Boolean;
var
  Exe: String;
begin
  Result := True;
  if not RegisteredUpgrade or ExtractOnly then Exit;
  Exe := ExpandConstant('{app}\ForgeTerm.exe');
  if not FileExists(Exe) then Exit;
  Result := CompareText(GetSHA256OfFile(Exe), '{#PayloadSHA256}') <> 0;
  if not Result then Log('Registered copy already has the same ForgeTerm.exe SHA-256. Skipping payload replacement.');
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  if not ExtractOnly then
    SetPreviousData(PreviousDataKey, 'InstallFolder', ExpandConstant('{app}'));
end;
