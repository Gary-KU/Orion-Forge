#requires -Version 7.4
# Send only to the smoke process created here. Never move the system cursor.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference='Stop'
$root=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp/eda_work'
$case=Join-Path $root ('ft-host-test-'+[guid]::NewGuid())
$old=$env:TEMP,$env:TMP,$env:FORGETERM_CONFIG_DIR
if (!('ForgeHostProbe' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class ForgeHostProbe {
 [DllImport("user32.dll")] public static extern bool EnumWindows(Callback cb, IntPtr l);
 public delegate bool Callback(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,System.Text.StringBuilder text,int len);
 public static IntPtr Locate(int pid) {
   IntPtr result=IntPtr.Zero;
   EnumWindows((h,l)=>{
     uint id;GetWindowThreadProcessId(h,out id);
     if (id==pid) {
        var title=new System.Text.StringBuilder(250);
        GetWindowText(h,title,250);
        if(title.ToString().StartsWith("ForgeTerm")) result=h;
     }
     return true;
   },IntPtr.Zero);
   return result;
 }
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int msg, IntPtr key, IntPtr data);
}
'@
}
[void](New-Item -ItemType Directory -Path $case)
try{
 $env:TEMP=$env:TMP=$case
 $env:FORGETERM_CONFIG_DIR=Join-Path $case ("hosts-probe-"+[guid]::NewGuid())
 $log=Join-Path $case "probe.log"
 $p=Start-Process -FilePath (Get-Item -LiteralPath $Exe).FullName -ArgumentList '--smoke-hosts --drag' -WorkingDirectory $case -RedirectStandardError $log -WindowStyle Hidden -PassThru
 $sent=$false
 for($i=0;$i -lt 400 -and !$p.HasExited;$i++){
  $line=Get-Content -LiteralPath $log -Tail 1
  if($line -match '^drag: x=(\d+) from=(\d+) to=(\d+)$'){
   $x=[int]$Matches[1];$from=[int]$Matches[2];$to=[int]$Matches[3]
   $handle=[ForgeHostProbe]::Locate($p.Id)
   if(!$handle){Start-Sleep -Milliseconds 30;continue}
   function Send-HostProbeMouse([int]$eventId,[int]$buttons,[int]$row) {
    [uint32]$processId=0
    [void][ForgeHostProbe]::GetWindowThreadProcessId($handle,[ref]$processId)
    if($processId -ne $p.Id -or $p.HasExited){throw "lost test window"}
    if(![ForgeHostProbe]::PostMessage($handle,$eventId,$buttons,($row*65536+$x))){throw 'mouse rejected'}
    Start-Sleep -Milliseconds 65
   }
   Send-HostProbeMouse 512 0 $from
   Send-HostProbeMouse 513 1 $from
   foreach($y in ($from-8),($from-15),[int](($from+$to)/2),($to+5),$to){Send-HostProbeMouse 512 1 $y}
   Send-HostProbeMouse 514 0 $to
   $sent=$true;break
  }
  Start-Sleep -Milliseconds 45
 }
 if(!$p.WaitForExit(25000)){throw 'host probe timeout'}
 $lines=Get-Content -LiteralPath $log
 $lines
 if(!$sent -or $p.ExitCode -ne 0 -or !($lines -match '^drag: reordered=true connected=false')){throw "host probe failed exit=$($p.ExitCode)"}
 'exit=0'
}finally{
 $env:TEMP,$env:TMP,$env:FORGETERM_CONFIG_DIR=$old
 $folder=Get-Item -LiteralPath $case
 if($folder.Parent.FullName -ne [IO.Path]::GetFullPath($root) -or $folder.LinkType -or $folder.Name -notmatch '^ft-host-test-[0-9a-f-]{36}$'){throw 'unexpected scratch path'}
 if(!$p -or $p.HasExited){Remove-Item -LiteralPath $folder.FullName -Recurse -Force}
}
