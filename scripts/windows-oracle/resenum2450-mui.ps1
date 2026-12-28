# resenum2450's files with a `.mui` satellite, for one width:
#   resenum2450-mui.ps1 x86 X86
# In bin\: mui2450-ARCH.dll (resenum2450dll.c with the language-neutral
# half of resenum2450.rc) with en-US\ and pl-PL\mui2450-ARCH.dll.mui; a
# copy of it, muib2450-ARCH.dll, with de-DE\muib2450-ARCH.dll.mui only; a
# copy in alone2450\ with no satellite; nomui2450-ARCH.dll, the DLL with no
# resources, with a copy of the en-US satellite beside it. What the tools
# print is the caller's to keep; a step that fails leaves its file out and
# the probe says which files there are.
param([string]$arch, [string]$machine)

$parts = "bin\mui-$arch"
New-Item -ItemType Directory -Force $parts, bin\en-US, bin\pl-PL, bin\de-DE, bin\alone2450 | Out-Null

$muirct = (Get-Command muirct.exe -ErrorAction SilentlyContinue).Source
if (-not $muirct) {
    $muirct = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\muirct.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1).FullName
}
"muirct: $muirct"

# With the configuration (the strings, type 300 and "PICT" to the
# satellite); if the compiler refuses it, with its own split.
foreach ($language in @(@('en', 'ENGLISH'), @('pl', 'POLISH'), @('de', 'GERMAN'))) {
    $short = $language[0]
    rc /nologo /d $language[1] /fm $parts\$short.mui.res /q resenum2450.rcconfig /fo $parts\$short.ln.res resenum2450.rc
    "rc ${short} with the configuration: $LASTEXITCODE"
    if ($LASTEXITCODE) {
        rc /nologo /d $language[1] /fm $parts\$short.mui.res /fo $parts\$short.ln.res resenum2450.rc
        "rc ${short} without: $LASTEXITCODE"
    }
}

cl /nologo /W3 /LD resenum2450dll.c $parts\en.ln.res /Fo$parts\ /Febin/mui2450-$arch.dll /link /MANIFEST:NO
"main: $LASTEXITCODE"
link /nologo /DLL /NOENTRY /MACHINE:$machine /OUT:bin\en-US\mui2450-$arch.dll.mui $parts\en.mui.res
"en-US satellite: $LASTEXITCODE"
link /nologo /DLL /NOENTRY /MACHINE:$machine /OUT:bin\pl-PL\mui2450-$arch.dll.mui $parts\pl.mui.res
"pl-PL satellite: $LASTEXITCODE"
link /nologo /DLL /NOENTRY /MACHINE:$machine /OUT:bin\de-DE\muib2450-$arch.dll.mui $parts\de.mui.res
"de-DE satellite: $LASTEXITCODE"

if (Test-Path bin\mui2450-$arch.dll) {
    Copy-Item bin\mui2450-$arch.dll bin\muib2450-$arch.dll
    Copy-Item bin\mui2450-$arch.dll bin\alone2450\mui2450-$arch.dll
}
Copy-Item bin\base2450-$arch.dll bin\nomui2450-$arch.dll
if (Test-Path bin\en-US\mui2450-$arch.dll.mui) {
    Copy-Item bin\en-US\mui2450-$arch.dll.mui bin\en-US\nomui2450-$arch.dll.mui
}

if ($muirct) {
    # The satellites of the other languages carry the main file's checksum.
    & $muirct -c bin\mui2450-$arch.dll -e bin\en-US\mui2450-$arch.dll.mui
    "checksum en-US: $LASTEXITCODE"
    & $muirct -c bin\mui2450-$arch.dll -e bin\pl-PL\mui2450-$arch.dll.mui
    "checksum pl-PL: $LASTEXITCODE"
    & $muirct -c bin\muib2450-$arch.dll -e bin\de-DE\muib2450-$arch.dll.mui
    "checksum de-DE: $LASTEXITCODE"
}
Get-ChildItem bin -Recurse -Include *.dll, *.mui | ForEach-Object { "$($_.FullName.Substring((Get-Location).Path.Length)) $($_.Length)" }
exit 0
