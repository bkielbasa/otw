# resuse2483's files, for one width:
#   resuse2483-build.ps1 x86 X86
# In bin\res2483\: an icon, a cursor, a bitmap and a message table per
# language (en, pl, de, nn), written here: the icon 32 by 32 of one
# colour (en red, pl green, de blue, nn white), the cursor with its hot
# spot at 1, 2, 3, 4, the bitmap 1, 2, 3, 4 pixels wide, the message 1
# the language's two letters (the US English table has a message 2,
# "two", as well).
# In bin\: seta2483-ARCH.dll, setb2483-ARCH.dll, setc2483-ARCH.dll
# (resenum2450dll.c with resuse2483.rc's sets of languages), and
# sata2483-ARCH.dll, satb2483-ARCH.dll and satc2483-ARCH.dll, each the
# DLL with the language-neutral half of the US English resources and
# with en-US\ and pl-PL\NAME.dll.mui (split by resuse2483a.rcconfig,
# resuse2483b.rcconfig and resuse2483c.rcconfig; satc's main file is
# sata's, so its version is in the main file and in the satellites). What
# the tools print is the caller's to keep; a
# step that fails leaves its file out and the probe says which files
# there are.
param([string]$arch, [string]$machine)

$parts = "bin\parts2483-$arch"
New-Item -ItemType Directory -Force $parts, bin\res2483, bin\en-US, bin\pl-PL | Out-Null

function Put([byte[]]$bytes, [int]$at, [int]$value, [int]$count) {
    for ($i = 0; $i -lt $count; $i++) { $bytes[$at + $i] = [byte](($value -shr (8 * $i)) -band 0xFF) }
}

function Save([string]$file, [byte[]]$bytes) {
    [IO.File]::WriteAllBytes((Join-Path (Get-Location).Path $file), $bytes)
}

# An .ico ($kind 1) or a .cur ($kind 2, hot spot $hot, $hot) with one
# image, 32 by 32, 32 bits a pixel, every pixel $blue, $green, $red.
function Pointer([string]$file, [int]$kind, [int]$hot, [int]$blue, [int]$green, [int]$red) {
    $size = 22 + 40 + 32 * 32 * 4 + 32 * 4
    $bytes = New-Object byte[] $size
    Put $bytes 2 $kind 2
    Put $bytes 4 1 2
    $bytes[6] = 32
    $bytes[7] = 32
    if ($kind -eq 2) { Put $bytes 10 $hot 2; Put $bytes 12 $hot 2 } else { Put $bytes 10 1 2; Put $bytes 12 32 2 }
    Put $bytes 14 ($size - 22) 4
    Put $bytes 18 22 4
    Put $bytes 22 40 4
    Put $bytes 26 32 4
    Put $bytes 30 64 4
    Put $bytes 34 1 2
    Put $bytes 36 32 2
    for ($i = 0; $i -lt 1024; $i++) {
        $at = 62 + $i * 4
        $bytes[$at] = $blue
        $bytes[$at + 1] = $green
        $bytes[$at + 2] = $red
        $bytes[$at + 3] = 255
    }
    Save $file $bytes
}

# A .bmp of one row of $width pixels, 24 bits a pixel.
function Bitmap([string]$file, [int]$width) {
    $row = [int]([math]::Floor(($width * 3 + 3) / 4)) * 4
    $bytes = New-Object byte[] (54 + $row)
    $bytes[0] = 0x42
    $bytes[1] = 0x4D
    Put $bytes 2 (54 + $row) 4
    Put $bytes 10 54 4
    Put $bytes 14 40 4
    Put $bytes 18 $width 4
    Put $bytes 22 1 4
    Put $bytes 26 1 2
    Put $bytes 28 24 2
    Put $bytes 34 $row 4
    Save $file $bytes
}

# A message table with the message 1, "$text" and a line break, and with
# $count 2 the message 2, "two" and a line break: one block (ids 1 to
# $count, its entries 16 bytes in), each entry 16 bytes, Unicode.
function Message([string]$file, [string]$text, [int]$count) {
    $bytes = New-Object byte[] (16 + 16 * $count)
    Put $bytes 0 1 4
    Put $bytes 4 1 4
    Put $bytes 8 $count 4
    Put $bytes 12 16 4
    Put $bytes 16 16 2
    Put $bytes 18 1 2
    $bytes[20] = [byte][char]$text[0]
    $bytes[22] = [byte][char]$text[1]
    $bytes[24] = 13
    $bytes[26] = 10
    if ($count -eq 2) {
        Put $bytes 32 16 2
        Put $bytes 34 1 2
        $bytes[36] = [byte][char]'t'
        $bytes[38] = [byte][char]'w'
        $bytes[40] = [byte][char]'o'
        $bytes[42] = 13
        $bytes[44] = 10
    }
    Save $file $bytes
}

$variant = 0
foreach ($language in @(@('en', 0, 0, 255), @('pl', 0, 255, 0), @('de', 255, 0, 0), @('nn', 255, 255, 255))) {
    $variant++
    $short = $language[0]
    # (The US English table alone has the message 2.)
    Message "bin\res2483\$short.bin" $short $(if ($variant -eq 1) { 2 } else { 1 })
    Pointer "bin\res2483\$short.ico" 1 0 $language[1] $language[2] $language[3]
    Pointer "bin\res2483\$short.cur" 2 $variant $language[1] $language[2] $language[3]
    Bitmap "bin\res2483\$short.bmp" $variant
}
Get-ChildItem bin\res2483 | ForEach-Object { "$($_.Name) $($_.Length)" }

$muirct = (Get-Command muirct.exe -ErrorAction SilentlyContinue).Source
if (-not $muirct) {
    $muirct = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\muirct.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1).FullName
}
"muirct: $muirct"

# The files with several languages.
foreach ($set in @('A', 'B', 'C')) {
    $low = $set.ToLower()
    rc /nologo /d SET_$set /fo $parts\set$low.res resuse2483.rc
    "rc set ${set}: $LASTEXITCODE"
    if ($LASTEXITCODE) {
        rc /nologo /d SET_$set /d NOMSG /fo $parts\set$low.res resuse2483.rc
        "rc set ${set} without the message table: $LASTEXITCODE"
    }
    cl /nologo /W3 /LD resenum2450dll.c $parts\set$low.res /Fo$parts\ /Febin/set${low}2483-$arch.dll /link /MANIFEST:NO
    "set ${set}: $LASTEXITCODE"
}

# The files with satellites.
foreach ($pair in @('a', 'b', 'c')) {
    foreach ($language in @(@('en', 'ENGLISH'), @('pl', 'POLISH'))) {
        $short = $language[0]
        rc /nologo /d $language[1] /fm $parts\$pair-$short.mui.res /q resuse2483$pair.rcconfig /fo $parts\$pair-$short.ln.res resuse2483.rc
        "rc ${pair} ${short}: $LASTEXITCODE"
        if ($LASTEXITCODE) {
            rc /nologo /d $language[1] /d NOMSG /fm $parts\$pair-$short.mui.res /q resuse2483$pair.rcconfig /fo $parts\$pair-$short.ln.res resuse2483.rc
            "rc ${pair} ${short} without the message table: $LASTEXITCODE"
        }
    }
    $name = "sat${pair}2483-$arch.dll"
    # (Pair c's main file is pair a's: the version in the main file and
    # in the satellites.)
    $main = if ($pair -eq 'c') { 'a' } else { $pair }
    cl /nologo /W3 /LD resenum2450dll.c $parts\$main-en.ln.res /Fo$parts\ /Febin/$name /link /MANIFEST:NO
    "main ${pair}: $LASTEXITCODE"
    link /nologo /DLL /NOENTRY /MACHINE:$machine /OUT:bin\en-US\$name.mui $parts\$pair-en.mui.res
    "en-US satellite ${pair}: $LASTEXITCODE"
    link /nologo /DLL /NOENTRY /MACHINE:$machine /OUT:bin\pl-PL\$name.mui $parts\$pair-pl.mui.res
    "pl-PL satellite ${pair}: $LASTEXITCODE"
    if ($muirct) {
        # The satellites carry the main file's checksum.
        & $muirct -c bin\$name -e bin\en-US\$name.mui
        "checksum en-US ${pair}: $LASTEXITCODE"
        & $muirct -c bin\$name -e bin\pl-PL\$name.mui
        "checksum pl-PL ${pair}: $LASTEXITCODE"
    }
}
Get-ChildItem bin -Recurse -Include *2483*.dll, *2483*.mui | ForEach-Object { "$($_.FullName.Substring((Get-Location).Path.Length)) $($_.Length)" }
exit 0
