{ The x64 application imports VCRUNTIME140.dll. The UCRT is part of the
  supported Windows versions. Do not require the x86 runtime or VS itself. }
function RuntimeReady: Boolean;
var
  MS, LS: Cardinal;
begin
  Result := GetVersionNumbers(ExpandConstant('{sys}\vcruntime140.dll'), MS, LS) and
    ((MS shr 16) >= 14);
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo,
  MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := MemoDirInfo;
  if MemoTypeInfo <> '' then Result := Result + NewLine + NewLine + MemoTypeInfo;
  if MemoComponentsInfo <> '' then Result := Result + NewLine + NewLine + MemoComponentsInfo;
  if not RuntimeReady then Result := Result + NewLine + NewLine + CustomMessage('Runtime');
end;

function RuntimeInstaller: String;
begin
  Result := ExpandConstant('{tmp}\VC_redist.x64.exe');
end;

function VerifyRuntimeInstaller: String;
begin
  Result := CustomMessage('RuntimeInvalid');
  try
    { A retry may already have extracted this file. Re-check before every run. }
    if not FileExists(RuntimeInstaller) then ExtractTemporaryFile('VC_redist.x64.exe');
    if CompareText(GetSHA256OfFile(RuntimeInstaller), '{#VcSHA256}') <> 0 then Exit;
    Log('Verified bundled VC_redist.x64.exe SHA256={#VcSHA256}');
    Result := '';
  except
    Log(GetExceptionMessage);
  end;
end;

function InstallRuntime(var NeedsRestart: Boolean): String;
var
  Code: Integer;
  Started: Boolean;
begin
  { Do not silently accept Microsoft's terms or elevate the main installer. }
  if WizardSilent then begin
    Result := CustomMessage('RuntimeSilent');
    Exit;
  end;
  Result := VerifyRuntimeInstaller;
  if Result <> '' then Exit;
  Log('Launching bundled VC_redist.x64.exe');
  Started := Exec(RuntimeInstaller, '/install /norestart', ExpandConstant('{tmp}'),
    SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
  Log(Format('VC_redist.x64.exe result: %d', [Code]));
  { Win32 and HRESULT forms of MSI user exit and elevation cancellation. }
  if (Code = 1602) or (Code = 1223) or (Code = -2147023294) or (Code = -2147023673) then
    Result := CustomMessage('RuntimeCancelled')
  else if Started and ((Code = 3010) or (Code = 1641)) then begin
    NeedsRestart := True;
    Result := CustomMessage('RuntimeRestart');
  end else if not Started or
    { Another installer can win the race (1638 or HRESULT 0x80070666). }
    ((Code <> 0) and (Code <> 1638) and (Code <> -2147023258)) or
    not RuntimeReady then
    Result := FmtMessage(CustomMessage('RuntimeFailed'), [IntToStr(Code)]);
end;
