# Programs with unsaved text at the end of a session (#3038): each is
# started by endq3038.exe, typed into here, then asked and told what the end
# of a session asks and tells. Nothing is shut down. The programs come from
# their makers' GitHub releases (LibreOffice from its own site) and are only
# started. Pictures and what files each left go to $Out, not kept.
# -Only devcpp: Dev-C++ alone (the second run).
param([string]$Out = "out", [string]$Probe = "bin\endq3038.exe", [string]$Only = "")
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Out, C:\q, C:\q\dl | Out-Null
$Out = (Resolve-Path $Out).Path
$Probe = (Resolve-Path $Probe).Path
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, Microsoft.VisualBasic
$log = Join-Path $Out "driver.txt"
$gh = "https://github.com"

function Get-File([string]$name, [string]$url) {
    curl.exe -sSfL --retry 2 --max-time 600 -o "C:\q\dl\$name" $url
    "download $name $LASTEXITCODE" | Add-Content $log
}
function Expand([string]$name, [string]$to) {
    7z x -y "-oC:\q\$to" "C:\q\dl\$name" | Out-Null
    "unpack $name $LASTEXITCODE" | Add-Content $log
}
function Shot([string]$name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try { $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $bmp.Save((Join-Path $Out "$name.png")) } catch { "shot $name failed" | Add-Content $log }
    $g.Dispose(); $bmp.Dispose()
}
# Start $command under the probe, wait $settle seconds, send $keys (each
# with a second after it), and take pictures until the probe is done.
function Ask([string]$name, [string]$images, [string]$command, [int]$settle, [string[]]$keys) {
    $seconds = $settle + 4 * $keys.Count + 12
    $before = Get-Date
    $p = Start-Process $Probe -ArgumentList "$seconds $images $command" -RedirectStandardOutput (Join-Path $Out "$name.txt") -WindowStyle Hidden -PassThru
    Start-Sleep $settle
    $main = Get-Process -Name ($images -replace "\.exe", "" -split ",") -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1
    if ($main) { try { [Microsoft.VisualBasic.Interaction]::AppActivate($main.Id) } catch { "$name not activated" | Add-Content $log } }
    Shot "$name-0"
    $i = 1
    foreach ($k in $keys) {
        [System.Windows.Forms.SendKeys]::SendWait($k)
        Start-Sleep 2
        Shot "$name-$i"
        $i++
    }
    for ($n = 0; $n -lt 40 -and -not $p.HasExited; $n++) {
        Start-Sleep 2
        Shot ("$name-ask{0:d2}" -f $n)
    }
    if (-not $p.HasExited) { "$name probe not done" | Add-Content $log; Stop-Process $p }
    "== $name" | Add-Content (Join-Path $Out "files.txt")
    Get-ChildItem C:\q, $env:APPDATA, $env:LOCALAPPDATA -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTime -gt $before -and $_.FullName -notmatch "\\(Microsoft|Packages|Temp\\__PS)" } |
        Select-Object -First 40 | ForEach-Object { "$($_.Length) $($_.FullName)" } | Add-Content (Join-Path $Out "files.txt")
}

Get-File dev.7z "$gh/Embarcadero/Dev-Cpp/releases/download/v6.3/Embarcadero_Dev-Cpp_6.3_No_Compiler_Portable.7z"
Expand dev.7z dev
# Its first-run questions first (language, theme, done: Enter), then a new file.
Ask devcpp "devcpp.exe" "C:\q\dev\devcpp.exe" 15 @("{ENTER}", "{ENTER}", "{ENTER}", "^n", "int main", " ")
if ($Only -eq "devcpp") { return }

Get-File inno.exe "$gh/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x86.exe"
Get-File ts.zip "$gh/aardappel/treesheets/releases/download/v2.27.6/TreeSheets-2.27.6-winx64.zip"
Get-File npp.zip "$gh/notepad-plus-plus/notepad-plus-plus/releases/download/v8.9.9.1/npp.8.9.9.1.portable.x64.zip"
Get-File nn.zip "$gh/dail8859/NotepadNext/releases/download/v0.14/NotepadNext-v0.14-win64.zip"
Get-File naps2.zip "$gh/cyanfish/naps2/releases/download/v8.6.1/naps2-8.6.1-win-x64.zip"
Get-File lo.msi "https://download.documentfoundation.org/libreoffice/stable/26.8.3/win/x86_64/LibreOffice_26.8.3_Win_x86-64.msi"
foreach ($n in "ts.zip", "npp.zip", "nn.zip", "naps2.zip") { Expand $n ($n -replace "\..*", "") }
$p = Start-Process "C:\q\dl\inno.exe" -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /PORTABLE=1 /DIR=C:\q\inno" -PassThru
if (-not $p.WaitForExit(120000)) { "inno setup not done" | Add-Content $log }
$p = Start-Process msiexec -ArgumentList "/i C:\q\dl\lo.msi /qn /norestart ISCHECKFORPRODUCTUPDATES=0" -PassThru
if (-not $p.WaitForExit(600000)) { "libreoffice not done" | Add-Content $log }

# A picture for NAPS2, which has no text of its own.
$bmp = New-Object System.Drawing.Bitmap 200, 280
$bmp.Save("C:\q\pic.png"); $bmp.Dispose()
Get-ChildItem C:\q -Recurse -Depth 3 -Filter *.exe | ForEach-Object FullName | Add-Content $log

Ask inno "ISIDE.exe" "C:\q\inno\ISIDE.exe" 10 @("{ESC}", "some text")
$exe = Get-ChildItem C:\q\ts -Recurse -Filter treesheets*.exe | Select-Object -First 1
if ($exe) { Ask treesheets $exe.Name $exe.FullName 10 @("some text", "{ENTER}") }
Ask npp "notepad++.exe" "C:\q\npp\notepad++.exe" 10 @("^n", "some text")
$exe = Get-ChildItem C:\q\nn -Recurse -Filter NotepadNext.exe | Select-Object -First 1
if ($exe) { Ask notepadnext "NotepadNext.exe" $exe.FullName 10 @("^n", "some text") }
$exe = Get-ChildItem C:\q\naps2 -Recurse -Filter NAPS2.exe | Select-Object -First 1
if ($exe) { Ask naps2 "NAPS2.exe" $exe.FullName 15 @("^o", "C:\q\pic.png", "{ENTER}") }
Ask libreoffice "soffice.exe,soffice.bin" """C:\Program Files\LibreOffice\program\soffice.exe"" --writer --norestore --nologo" 45 @("{ESC}", "some text")
