# MuseScore Studio 4.7.8 told that the session ends, its first start's box
# open (#3054). The portable release comes from MuseScore's GitHub releases,
# is unpacked, never installed, kept off the network by the firewall and
# given a fresh settings folder for each start. Nothing is clicked or typed,
# nobody signs in, nothing is shut down. Pictures go to $Out, not kept.
param([string]$Out = "out", [string]$Probe = "bin\muse3054.exe")
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Out, C:\m | Out-Null
$Out = (Resolve-Path $Out).Path
$Probe = (Resolve-Path $Probe).Path
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$log = Join-Path $Out "driver.txt"

$url = "https://github.com/musescore/MuseScore/releases/download/v4.7.8/MuseScore-Studio-4.7.8.261202124-x86_64.paf.exe"
curl.exe -sSfL --retry 2 --max-time 600 -o C:\m\muse.paf.exe $url
"download $LASTEXITCODE $((Get-FileHash C:\m\muse.paf.exe).Hash)" | Add-Content $log
7z x -y "-oC:\m\app" C:\m\muse.paf.exe | Out-Null
"unpack $LASTEXITCODE" | Add-Content $log
$exe = Get-ChildItem C:\m\app -Recurse -Filter MuseScore4.exe | Select-Object -First 1
if (-not $exe) { "no MuseScore4.exe" | Add-Content $log; exit 1 }
"$($exe.FullName) $($exe.Length) $((Get-FileHash $exe.FullName).Hash)" | Add-Content $log
# (No crash reports: the handler is deleted from the unpacked copy.)
Get-ChildItem C:\m\app -Recurse -Filter "*crashpad*" | ForEach-Object { $_.FullName | Add-Content $log; Remove-Item $_.FullName }
Get-ChildItem C:\m\app -Recurse -Filter *.exe | ForEach-Object {
    New-NetFirewallRule -DisplayName "m $($_.Name)" -Direction Outbound -Action Block -Program $_.FullName | Out-Null
    "blocked $($_.FullName)" | Add-Content $log
}

function Shot([string]$name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try { $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $bmp.Save((Join-Path $Out "$name.png")) } catch { "shot $name failed" | Add-Content $log }
    $g.Dispose(); $bmp.Dispose()
}

function Ask([string]$name, [string]$how, [int]$windows) {
    Remove-Item -Recurse -Force "$env:LOCALAPPDATA\MuseScore", "$env:APPDATA\MuseScore", "HKCU:\Software\MuseScore" -ErrorAction SilentlyContinue
    $p = Start-Process $Probe -ArgumentList "$how $windows `"$($exe.FullName)`"" -RedirectStandardOutput (Join-Path $Out "$name.txt") -WindowStyle Hidden -PassThru
    for ($n = 0; $n -lt 50 -and -not $p.HasExited; $n++) {
        Start-Sleep 3
        if ($n % 2) { Shot ("$name-{0:d2}" -f $n) }
    }
    if (-not $p.HasExited) { "$name not done" | Add-Content $log; Stop-Process $p }
    Get-Process MuseScore4 -ErrorAction SilentlyContinue | Stop-Process -Force
}

# Which windows Windows itself asks and tells (RmShutdown), and in which order.
foreach ($round in 1, 2) {
    $told = Join-Path $Out "kinds-$round.txt"
    $p = Start-Process $Probe -ArgumentList "rm 1 `"$($Probe -replace 'muse3054.exe', 'muse3054w.exe') windows $told`"" -RedirectStandardOutput (Join-Path $Out "kinds-$round-rm.txt") -WindowStyle Hidden -PassThru
    if (-not $p.WaitForExit(120000)) { "kinds not done" | Add-Content $log; Stop-Process $p }
}
$rounds = if ($env:ROUND -eq "1") {
    , @("seq", "back", "once", "ask", "rm", "none")
} else {
    # (Message-only windows too: Windows leaves them out.)
    , @("once", "back+m", "once+m", "seq+m", "ask+m", "once+t")
}
foreach ($round in 1, 2) {
    foreach ($how in $rounds) { Ask "box-$how-$round" $how 2 }
}
Get-WinEvent -FilterHashtable @{ LogName = "Application"; Id = 1000 } -ErrorAction SilentlyContinue |
    Where-Object { $_.Message -match "MuseScore" } | ForEach-Object { $_.TimeCreated.ToString("s"); ($_.Properties | ForEach-Object Value) -join " | " } |
    Set-Content (Join-Path $Out "events.txt")
exit 0
