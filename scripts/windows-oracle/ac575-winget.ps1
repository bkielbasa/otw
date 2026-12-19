# What winget leaves for a portable package and what an upgrade changes
# (#575): the uninstall entry's values, the package and Links folders,
# before and after `winget upgrade`, for a single-exe portable (jq) and a
# zip with a nested portable (ripgrep). Output: one text file per package
# under $Out.
param([string]$Out = "out")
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
