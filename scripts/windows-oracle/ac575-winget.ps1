# What winget leaves for a portable package and what an upgrade changes
# (#575): the uninstall entry's values, the package and Links folders,
# before and after `winget upgrade`, for a single-exe portable (jq) and a
# zip with a nested portable (ripgrep). Output: one text file per package
# under $Out.
param([string]$Out = "out", [string]$Round = "upgrade")
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Out | Out-Null
$common = @("--exact", "--source", "winget", "--accept-source-agreements",
            "--disable-interactivity")
$agree = @("--accept-package-agreements")

function Dump([string]$id, [string]$file, [string]$label) {
    "==== $label" | Add-Content $file
    foreach ($root in @("HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
                        "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall")) {
        Get-ChildItem $root -ErrorAction SilentlyContinue |
            Where-Object { $_.PSChildName -like "*$id*" } | ForEach-Object {
                "key $($_.Name)" | Add-Content $file
                $k = $_
                foreach ($n in $k.GetValueNames()) {
                    "  value $n [$($k.GetValueKind($n))] = $($k.GetValue($n, $null, 'DoNotExpandEnvironmentNames'))" | Add-Content $file
                }
            }
    }
    $pk = "$env:LOCALAPPDATA\Microsoft\WinGet\Packages"
    Get-ChildItem $pk -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like "*$id*" } | ForEach-Object {
            "packagedir $($_.FullName)" | Add-Content $file
            Get-ChildItem $_.FullName -Recurse -Force | ForEach-Object {
                $h = if ($_.PSIsContainer) { "dir" } else { "$($_.Length) $((Get-FileHash $_.FullName).Hash)" }
                "  file $($_.FullName.Substring($pk.Length)) attrs=$($_.Attributes) $h" | Add-Content $file
            }
        }
    $links = "$env:LOCALAPPDATA\Microsoft\WinGet\Links"
    Get-ChildItem $links -Force -ErrorAction SilentlyContinue | ForEach-Object {
        "  link $($_.Name) type=$($_.LinkType) target=$($_.Target) attrs=$($_.Attributes)" | Add-Content $file
    }
    Get-ChildItem $links -Force -ErrorAction SilentlyContinue | ForEach-Object {
        "  run $($_.Name): $((& $_.FullName --version 2>&1) -join ' / ')" | Add-Content $file
    }
    "  userpath $([Environment]::GetEnvironmentVariable('Path', 'User'))" | Add-Content $file
}

if ($Round -eq "upgrade") {
foreach ($id in @("jqlang.jq", "BurntSushi.ripgrep.MSVC")) {
    $file = "$Out/$id.txt"
    winget --version *>> $file
    winget show --id $id @common --versions *>> $file
    $versions = winget show --id $id @common --versions | Where-Object { $_ -match '^\d+(\.\d+)+$' }
    "versions: $($versions -join ' ')" | Add-Content $file
    $old = $versions[1]
    winget show --id $id @common --version $old *>> $file
    winget install --id $id @common @agree --version $old --scope user *>> $file
    "install exit $LASTEXITCODE" | Add-Content $file
    Dump $id $file "after install $old"
    winget list --id $id @common *>> $file
    winget upgrade --id $id @common @agree *>> $file
    "upgrade exit $LASTEXITCODE" | Add-Content $file
    Dump $id $file "after upgrade"
    winget uninstall --id $id @common *>> $file
    "uninstall exit $LASTEXITCODE" | Add-Content $file
    Dump $id $file "after uninstall"
}
}

function Versions([string]$id) {
    winget show --id $id @common --versions | Where-Object { $_ -match '^\d+(\.\d+)+$' }
}
$links = "$env:LOCALAPPDATA\Microsoft\WinGet\Links"

# Round "inuse": winget upgrade while the old version runs, and whether a
# running program's exe can be renamed.
if ($Round -eq "inuse") {
    foreach ($pair in @(@("jqlang.jq", "jq.exe", "-R ."), @("BurntSushi.ripgrep.MSVC", "rg.exe", "x"))) {
        $id = $pair[0]; $exe = $pair[1]; $arg = $pair[2]
        $file = "$Out/inuse-$id.txt"
        $old = (Versions $id)[1]
        winget install --id $id @common @agree --version $old --scope user *>> $file
        "install $old exit $LASTEXITCODE" | Add-Content $file
        $target = (Get-Item "$links\$exe").Target
        "target $target" | Add-Content $file
        $p = Start-Process cmd -ArgumentList "/c", "ping -n 120 127.0.0.1 | `"$target`" $arg > NUL" -PassThru -WindowStyle Hidden
        Start-Sleep 5
        "running: $((Get-Process | Where-Object { $_.Path -eq $target }).Id)" | Add-Content $file
        winget upgrade --id $id @common @agree *>> $file
        "upgrade while running exit $LASTEXITCODE" | Add-Content $file
        Dump $id $file "after upgrade while running"
        $t2 = (Get-Item "$links\$exe").Target
        if (Test-Path $target) {
            try { Rename-Item $target "$target.renamed" -ErrorAction Stop; "rename running exe: ok" | Add-Content $file; Rename-Item "$target.renamed" $target }
            catch { "rename running exe: $($_.Exception.Message)" | Add-Content $file }
            try { Remove-Item $target -ErrorAction Stop; "delete running exe: ok" | Add-Content $file }
            catch { "delete running exe: $($_.Exception.Message)" | Add-Content $file }
            $d = Split-Path $target
            try { Rename-Item $d "$d.renamed" -ErrorAction Stop; "rename running exe's folder: ok" | Add-Content $file; Rename-Item "$d.renamed" $d }
            catch { "rename running exe's folder: $($_.Exception.Message)" | Add-Content $file }
        }
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        Get-Process | Where-Object { $_.Path -like "*WinGet*" } | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep 2
        winget upgrade --id $id @common @agree *>> $file
        "upgrade after exit $LASTEXITCODE" | Add-Content $file
        Dump $id $file "after upgrade after exit"
        winget uninstall --id $id @common *>> $file
    }
}

# Round "byhand": an older ripgrep updated without winget, as the App
# Center would (the new archive unpacked over the package folder, winget's
# hidden .db left as it was, the link repointed, DisplayVersion set):
# what winget then lists, offers and uninstalls.
if ($Round -eq "byhand") {
    $id = "BurntSushi.ripgrep.MSVC"
    $file = "$Out/byhand-$id.txt"
    $all = Versions $id
    $old = $all[1]; $new = $all[0]
    winget install --id $id @common @agree --version $old --scope user *>> $file
    "install $old exit $LASTEXITCODE" | Add-Content $file
    $key = Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall" | Where-Object { $_.PSChildName -like "$id*" }
    $loc = $key.GetValue("InstallLocation")
    $url = (winget show --id $id @common --version $new | Select-String "Installer Url:").ToString().Split(" ", [StringSplitOptions]::RemoveEmptyEntries)[-1]
    $zip = "$env:TEMP\ac575.zip"
    Invoke-WebRequest $url -OutFile $zip
    Expand-Archive $zip -DestinationPath $loc -Force
    $newexe = Get-ChildItem $loc -Recurse -Filter rg.exe | Where-Object { $_.FullName -like "*$new*" } | Select-Object -First 1
    Remove-Item "$links\rg.exe"
    New-Item -ItemType SymbolicLink -Path "$links\rg.exe" -Target $newexe.FullName | Out-Null
    Set-ItemProperty -Path $key.PSPath -Name DisplayVersion -Value $new
    Dump $id $file "after the update by hand to $new"
    winget list --id $id @common *>> $file
    winget upgrade --id $id @common @agree *>> $file
    "upgrade exit $LASTEXITCODE" | Add-Content $file
    Dump $id $file "after winget upgrade"
    winget uninstall --id $id @common *>> $file
    "uninstall exit $LASTEXITCODE" | Add-Content $file
    Dump $id $file "after uninstall"
    "package folder left: $(Test-Path $loc)" | Add-Content $file
    if (Test-Path $loc) { Get-ChildItem $loc -Recurse -Force | ForEach-Object { "  left $($_.FullName)" } | Add-Content $file }
}
