# What reg.exe prints and how it ends (#2848): many command lines, each
# with its exit code and both outputs, byte for byte (escaped). Run elevated
# on a throwaway runner: it writes under HKCU and HKLM\SOFTWARE\OtwReg and
# removes what it wrote. Prints to stdout.
$ErrorActionPreference = "Continue"
$work = Join-Path $env:TEMP "reg2848"
New-Item -ItemType Directory -Force $work | Out-Null
Set-Location $work

function Esc([byte[]]$bytes) {
    $b = New-Object System.Text.StringBuilder
    foreach ($c in $bytes) {
        if ($c -eq 13) { [void]$b.Append('\r') }
        elseif ($c -eq 10) { [void]$b.Append("\n`n") }
        elseif ($c -eq 9) { [void]$b.Append('\t') }
        elseif ($c -eq 92) { [void]$b.Append('\\') }
        elseif ($c -ge 32 -and $c -lt 127) { [void]$b.Append([char]$c) }
        else { [void]$b.Append(('\x{0:x2}' -f $c)) }
    }
    $b.ToString()
}

function Dump([string]$tag, [byte[]]$bytes) {
    if ($bytes.Length -eq 0) { return }
    $text = Esc $bytes
    if ($text.EndsWith("`n")) { $text = $text.Substring(0, $text.Length - 1) }
    foreach ($line in $text.Split("`n")) { "$tag|$line" }
}

# One command line of reg.exe; $stdin is what it may read.
function R([string]$line, [string]$stdin = "") {
    "==== $line"
    if ($stdin -ne "") { "stdin " + (Esc ([Text.Encoding]::ASCII.GetBytes($stdin))).Replace("`n", "") }
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo.FileName = "$env:SystemRoot\System32\reg.exe"
    $p.StartInfo.Arguments = $line
    $p.StartInfo.UseShellExecute = $false
    $p.StartInfo.WorkingDirectory = $work
    $p.StartInfo.RedirectStandardInput = $true
    $p.StartInfo.RedirectStandardOutput = $true
    $p.StartInfo.RedirectStandardError = $true
    [void]$p.Start()
    $out = New-Object System.IO.MemoryStream
    $err = New-Object System.IO.MemoryStream
    $t1 = $p.StandardOutput.BaseStream.CopyToAsync($out)
    $t2 = $p.StandardError.BaseStream.CopyToAsync($err)
    $p.StandardInput.Write($stdin)
    $p.StandardInput.Close()
    if (-not $p.WaitForExit(15000)) { $p.Kill(); "TIMEOUT" }
    [void]$t1.Wait(5000)
    [void]$t2.Wait(5000)
    "exit $($p.ExitCode)"
    Dump "O" $out.ToArray()
    Dump "E" $err.ToArray()
}

function ShowFile([string]$name) {
    "---- file $name"
    if (Test-Path $name) { Dump "F" ([IO.File]::ReadAllBytes((Join-Path $work $name))) } else { "(none)" }
}

"#### help and bad command lines"
R ''
R '/?'
R 'query /?'
R 'frob HKCU\Software'
R 'query'
R 'query HKXX\Software'
R 'query HKCU\Software /bogus'
R 'add'
R 'query HKCU\Software\OtwReg\NoSuch'

"#### add"
$k = 'HKCU\Software\OtwReg'
R "add $k /f"
R "add $k"
R "add $k /v s /d `"hello world`" /f"
R "add $k /v e /t REG_EXPAND_SZ /d %TEMP%\x /f"
R "add $k /v m /t REG_MULTI_SZ /d a\0bb\0c /f"
R "add $k /v m2 /t REG_MULTI_SZ /s # /d a#b /f"
R "add $k /v mempty /t REG_MULTI_SZ /f"
R "add $k /v mbad /t REG_MULTI_SZ /d a\0\0b /f"
R "add $k /v mend /t REG_MULTI_SZ /d a\0b\0 /f"
R "add $k /v dw /t REG_DWORD /d 42 /f"
R "add $k /v dwx /t reg_dword /d 0x2A /f"
R "add $k /v dwm /t REG_DWORD /d 4294967295 /f"
R "add $k /v dwn /t REG_DWORD /d -1 /f"
R "add $k /v dwbig /t REG_DWORD /d 4294967296 /f"
R "add $k /v dwbad /t REG_DWORD /d 12abc /f"
R "add $k /v dwempty /t REG_DWORD /f"
R "add $k /v dwle /t REG_DWORD_LITTLE_ENDIAN /d 1 /f"
R "add $k /v dwbe /t REG_DWORD_BIG_ENDIAN /d 1 /f"
R "add $k /v q /t REG_QWORD /d 0x123456789 /f"
R "add $k /v b /t REG_BINARY /d 0102ABff /f"
R "add $k /v bodd /t REG_BINARY /d 012 /f"
R "add $k /v bbad /t REG_BINARY /d zz /f"
R "add $k /v bempty /t REG_BINARY /f"
R "add $k /v n /t REG_NONE /f"
R "add $k /v nd /t REG_NONE /d 0102 /f"
R "add $k /v link /t REG_LINK /d x /f"
R "add $k /v num /t 1 /d x /f"
R "add $k /v badtype /t REG_FOO /d x /f"
R "add $k /v empty /f"
R "add $k /ve /d `"the default`" /f"
R "add $k /v `"sp ace`" /d `"q\`"uote`" /f"
R "add $k /v uni /d `"za$([char]0x17C)$([char]0xF3)$([char]0x142)$([char]0x107) $([char]0xA9) $([char]0x4E2D)`" /f"
R "add $k /v nl /d a\nb /f"
R "add $k /v s /ve /d x /f"
R "add $k /d datawithoutname /t REG_SZ /f /v"
R "add $k /v s /d changed" "n`r`n"
R "add $k /v s /d changed" "y`r`n"
R "add $k /v s /d changed2" "maybe`r`nYes`r`n"
R "add $k /v s /d changed3" ""
R "add $k /v brandnew /d 1"
R "add `"$k\Sub Key\Deeper`" /v d /d deep /f"
R "add $k\Empty /f"
R "add $k\Sub2 /v s /d hello /f"
R "add $k\ /v trail /d 1 /f"
R "add HKCU /v OtwReg2848 /d 1 /f"
R "delete HKCU /v OtwReg2848 /f"

"#### query"
R "query $k"
R "query hkcu\software\otwreg /v S"
R "query $k\ /v s"
R "query HKEY_CURRENT_USER\Software\OtwReg /v dw"
R "query $k /ve"
R "query $k\Sub2 /ve"
R "query $k\Empty"
R "query $k\Empty /ve"
R "query $k\Empty /s"
R "query `"$k\Sub Key`""
R "query $k /v nosuch"
R "query $k /s"
R "query $k /s /v s"
R "query $k /s /v d"
R "query $k /s /ve"
R "query $k /s /v nosuch"
R "query $k /t REG_DWORD"
R "query $k /t REG_SZ /s"
R "query $k /v s /t REG_DWORD"
R "query $k /f hello"
R "query $k /f hello /s"
R "query $k /f HELLO /s /c"
R "query $k /f hello /s /e"
R "query $k /f `"hello world`" /s /e"
R "query $k /f Sub /s"
R "query $k /f Sub /s /k"
R "query $k /f dw /s /v"
R "query $k /f hello /s /d"
R "query $k /f h?llo* /s /d"
R "query $k /f * /s /k"
R "query $k /f zzzz /s"
R "query $k /f 42 /s /d"
R "query $k /f 2a /s /d"
R "query $k /v m /se #"
R "query $k /v m2 /se `";`""
R "query $k /v s /z"
R "query $k /v dw /z"
R "query $k /v q /z"
R "query $k /s /v s /z"
R "query $k /v s /v dw"
R "query $k /k"
R "query $k /c"
R "query $k /e"

"#### roots and views"
R 'query HKCR\.txt /ve'
R 'query HKU\.DEFAULT\Environment /v TEMP'
R 'query HKCC\Software /v nosuch'
R 'query HKCC'
R 'query HKLM'
R 'add HKLM\SOFTWARE\OtwReg /v where /d native /f'
R 'add HKLM\SOFTWARE\OtwReg /v where /d narrow /f /reg:32'
R 'query HKLM\SOFTWARE\OtwReg'
R 'query HKLM\software\otwreg /reg:32'
R 'query HKEY_LOCAL_MACHINE\SOFTWARE\OtwReg /reg:64'
R 'query HKLM\SOFTWARE\WOW6432Node\OtwReg'
R 'query HKLM\SOFTWARE\OtwReg /reg:16'
R 'query HKLM\SOFTWARE\OtwReg /reg:32 /reg:64'
R 'query \\localhost\HKLM\SOFTWARE\OtwReg'

"#### copy and compare"
R "copy $k ${k}Copy /s /f"
R "compare $k ${k}Copy"
R "compare $k ${k}Copy /s"
R "compare $k ${k}Copy /s /oa"
R "compare $k ${k}Copy /s /os"
R "compare $k ${k}Copy /s /on"
R "add ${k}Copy /v s /d other /f"
R "add ${k}Copy /v only2 /d 2 /f"
R "delete ${k}Copy /v dw /f"
R "add ${k}Copy\Only2 /v x /d 1 /f"
R "delete ${k}Copy\Empty /f"
R "compare $k ${k}Copy"
R "compare $k ${k}Copy /s"
R "compare $k ${k}Copy /s /oa"
R "compare $k ${k}Copy /s /os"
R "compare $k ${k}Copy /s /on"
R "compare $k ${k}Copy /v s"
R "compare $k ${k}Copy /ve"
R "compare $k ${k}Copy /v nosuch"
R "compare $k ${k}NoSuch"
R "compare $k $k"
R "copy $k ${k}Shallow /f"
R "query ${k}Shallow /s"
R "copy $k ${k}Shallow" "n`r`n"
R "copy $k ${k}Shallow /s" "y`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`n"
R "copy ${k}NoSuch ${k}Copy2 /s /f"
R "copy $k $k /f"

"#### export and import"
R "export $k out.reg"
ShowFile out.reg
R "export $k out.reg" "n`r`n"
R "export $k out.reg /y"
R "export ${k}NoSuch none.reg /y"
ShowFile none.reg
R "export HKLM\SOFTWARE\OtwReg hklm.reg /y /reg:32"
ShowFile hklm.reg
R "delete $k /f"
R "import out.reg"
R "query $k /s"
R "import nosuch.reg"
$v5 = "Windows Registry Editor Version 5.00`r`n`r`n; a comment`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp]`r`n@=`"def`"`r`n`"s`"=`"a\\b\`"c`"`r`n`"d`"=dword:0000002a`r`n`"b`"=hex:01,02,\`r`n  03`r`n`"e`"=hex(2):25,00,41,00,25,00,00,00`r`n`"m`"=hex(7):61,00,00,00,62,00,00,00,00,00`r`n`"q`"=hex(b):01,00,00,00,00,00,00,00`r`n`"odd`"=hex(100):01`r`n`"gone`"=`"x`"`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp\Kill\Under]`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp]`r`n`"gone`"=-`r`n`r`n[-HKEY_CURRENT_USER\Software\OtwReg\Imp\Kill]`r`n[-HKEY_CURRENT_USER\Software\OtwReg\NeverThere]`r`n"
[IO.File]::WriteAllText("$work\v5.reg", $v5, [Text.Encoding]::Unicode)
R "import v5.reg"
R "query $k\Imp /s"
$v4 = "REGEDIT4`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp4]`r`n`"s`"=`"four`"`r`n`"e`"=hex(2):25,41,25,00`r`n`"m`"=hex(7):61,00,62,00,00`r`n"
[IO.File]::WriteAllText("$work\v4.reg", $v4, [Text.Encoding]::Default)
R "import v4.reg"
R "query $k\Imp4"
[IO.File]::WriteAllText("$work\noheader.reg", "[HKEY_CURRENT_USER\Software\OtwReg\NoHeader]`r`n", [Text.Encoding]::Default)
R "import noheader.reg"
[IO.File]::WriteAllText("$work\v5ansi.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\V5Ansi]`r`n`"s`"=`"x`"`r`n", [Text.Encoding]::Default)
R "import v5ansi.reg"
R "query $k\V5Ansi"
[IO.File]::WriteAllText("$work\bad.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Bad]`r`n`"ok`"=`"1`"`r`nrubbish line`r`n`"bad`"=dword:zz`r`n`"ok2`"=`"2`"`r`n", [Text.Encoding]::Unicode)
R "import bad.reg"
R "query $k\Bad"
[IO.File]::WriteAllText("$work\short.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKCU\Software\OtwReg\Short]`r`n`"ok`"=`"1`"`r`n", [Text.Encoding]::Unicode)
R "import short.reg"
R "query $k\Short"

"#### delete"
R "delete $k\Imp /v s" "n`r`n"
R "delete $k\Imp /v s" "y`r`n"
R "delete $k\Imp /v s /f"
R "delete $k\Imp /ve /f"
R "delete $k\Imp /ve /f"
R "delete $k\Imp /va" "n`r`n"
R "delete $k\Imp /va /f"
R "query $k\Imp /s"
R "delete $k\Imp" "n`r`n"
R "delete $k\Imp" ""
R "delete $k\Imp" "y`r`n"
R "delete $k\Imp /f"
R "delete HKCU /f"
R "delete HKLM\SOFTWARE\OtwReg /f /reg:32"
R "delete HKLM\SOFTWARE\OtwReg /f"

"#### hives"
R "save $k\Sub2 hive.hiv /y"
R "save $k\Sub2 hive.hiv" "n`r`n"
R "restore $k\Sub2 hive.hiv"
R "load HKLM\OtwHive hive.hiv"
R "query HKLM\OtwHive"
R "unload HKLM\OtwHive"
R "unload HKLM\OtwHive"
R "load HKCU\OtwHive hive.hiv"
R "load HKLM\OtwHive nosuch.hiv"
R "restore $k\NoSuch hive.hiv"
R "restore $k nosuch.hiv"

foreach ($x in "", "Copy", "Shallow") { reg delete "$k$x" /f 2>&1 | Out-Null }
"done"
