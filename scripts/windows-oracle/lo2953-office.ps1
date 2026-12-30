# LibreOffice itself on Windows in the dark app mode (#2953): how an open
# menu's name in the menu bar looks, what a name typed with another type's
# extension saves, and what Save As over the document's own file does.
# Offline but for the installer, which comes from its maker's site: updates
# are declined in the profile. Pictures and a listing go to $Out.
param([string]$Out = "out", [string]$Version = "26.8.3")
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Out | Out-Null
New-Item -ItemType Directory -Force C:\lo | Out-Null
$log = Join-Path $Out "office.txt"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, System.IO.Compression.FileSystem

$theme = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
New-Item -Force $theme | Out-Null
Set-ItemProperty $theme AppsUseLightTheme 0 -Type DWord
Set-ItemProperty $theme SystemUsesLightTheme 0 -Type DWord

$msi = "LibreOffice_${Version}_Win_x86-64.msi"
curl.exe -sSfL -o "C:\lo\$msi" "https://download.documentfoundation.org/libreoffice/stable/$Version/win/x86_64/$msi"
"download $LASTEXITCODE" | Add-Content $log
$p = Start-Process msiexec -ArgumentList "/i C:\lo\$msi /qn /norestart ISCHECKFORPRODUCTUPDATES=0" -Wait -PassThru
"msiexec $($p.ExitCode)" | Add-Content $log

$script:shot = 0
function Shot([string]$name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path (Resolve-Path $Out) ("{0:d2}-{1}.png" -f $script:shot++, $name)))
    $g.Dispose(); $bmp.Dispose()
}
function Keys([string]$keys, [int]$seconds) {
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep $seconds
}
function Files([string]$when) {
    "== $when" | Add-Content $log
    Get-ChildItem C:\lo -File | Where-Object Extension -ne ".msi" | ForEach-Object {
        $kind = "not a zip"
        try {
            $zip = [System.IO.Compression.ZipFile]::OpenRead($_.FullName)
            $kind = ($zip.Entries | ForEach-Object FullName | Select-Object -First 3) -join " "
            $zip.Dispose()
        } catch { $kind = "not read: $($_.Exception.GetType().Name)" }
        "$($_.Name) $($_.Length) [$kind]" | Add-Content $log
    }
}

Start-Process "C:\Program Files\LibreOffice\program\soffice.exe" -ArgumentList "--writer --norestore"
Start-Sleep 45
Shot start
Keys "{ESC}" 3
Keys "{ESC}" 3
Shot ready
Keys "%i" 3
Shot insertmenu
Keys "{ESC}" 1
Keys "{ESC}" 1
Keys "Some words" 2
Keys "^s" 6
Shot savedlg
Keys "C:\lo\letter.odt{ENTER}" 6
Shot saved
Keys " and more" 2
Keys "^+s" 6
Keys "C:\lo\letter{ENTER}" 6
Shot samename
Keys "%y" 6
Shot samename2
Files "after Save As over the open document"
Keys "^+s" 6
Keys "C:\lo\word{TAB}w" 2
Shot typew
Keys "ord 2010" 2
Shot typeword2010
Keys "{ENTER}" 6
Shot wordsaved
Keys "{ENTER}" 6
Shot wordsaved2
Files "after the Word type"
Keys "^+s" 6
Shot saveas3
Keys "C:\lo\typed.odt{ENTER}" 6
Shot typedodt
Keys "{ENTER}" 6
Shot typedodt2
Files "after typing typed.odt with the Word type"
exit 0
