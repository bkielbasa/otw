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
function RunReg([string]$line, [string]$stdin = "") {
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

if ($args[0] -eq "more") {
    $k = 'HKCU\Software\OtwReg'
    reg delete $k /f 2>&1 | Out-Null
    "#### more"
    $long = "0123456789abcdef" * 8
    RunReg "add $k\Deep\Er /v long /t REG_BINARY /d $long /f"
    RunReg "add $k\Deep /v longtext /d $long /f"
    RunReg "add $k\Deep /v multi /t REG_MULTI_SZ /d alpha\0beta /f"
    RunReg "export $k out.reg /y"
    ShowFile out.reg
    RunReg "query $k"
    RunReg "query $k /s"
    RunReg "query $k /ve"
    RunReg "query $k /s /f Deep"
    RunReg "query $k\Deep /f multi"
    RunReg "query $k /s /f beta /d"
    RunReg "query $k /s /f `"alpha\0beta`" /d /e"
    RunReg "query $k /s /f Default /v"
    RunReg "query $k /s /f Er /k /e"
    RunReg "query $k /s /t REG_BINARY,REG_MULTI_SZ"
    RunReg "query $k /t REG_MULTI_SZ /v multi /s"
    RunReg "copy $k ${k}Copy /s /f"
    RunReg "compare $k\Deep ${k}Copy\Deep /ve"
    RunReg "add $k\Deep /d setdefault"
    RunReg "add $k\Deep /ve"
    RunReg "delete $k\Deep\Er /v long"
    RunReg "query `"$k\Deep`" /v `"`""
    [IO.File]::WriteAllText("$work\short.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKCU\Software\OtwReg\Short]`r`n`"ok`"=`"1`"`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Long]`r`n  `"sp`" = `"1`"`r`n`"trail`"=`"2`"   `r`n;c`r`n", [Text.Encoding]::Unicode)
    RunReg "import short.reg"
    RunReg "query $k /s /f o"
    RunReg "delete $k /f"
    RunReg "delete ${k}Copy /f"
    "done"
    return
}

"#### help and bad command lines"
RunReg ''
RunReg '/?'
RunReg 'query /?'
RunReg 'frob HKCU\Software'
RunReg 'query'
RunReg 'query HKXX\Software'
RunReg 'query HKCU\Software /bogus'
RunReg 'add'
RunReg 'query HKCU\Software\OtwReg\NoSuch'

"#### add"
$k = 'HKCU\Software\OtwReg'
RunReg "add $k /f"
RunReg "add $k"
RunReg "add $k /v s /d `"hello world`" /f"
RunReg "add $k /v e /t REG_EXPAND_SZ /d %TEMP%\x /f"
RunReg "add $k /v m /t REG_MULTI_SZ /d a\0bb\0c /f"
RunReg "add $k /v m2 /t REG_MULTI_SZ /s # /d a#b /f"
RunReg "add $k /v mempty /t REG_MULTI_SZ /f"
RunReg "add $k /v mbad /t REG_MULTI_SZ /d a\0\0b /f"
RunReg "add $k /v mend /t REG_MULTI_SZ /d a\0b\0 /f"
RunReg "add $k /v dw /t REG_DWORD /d 42 /f"
RunReg "add $k /v dwx /t reg_dword /d 0x2A /f"
RunReg "add $k /v dwm /t REG_DWORD /d 4294967295 /f"
RunReg "add $k /v dwn /t REG_DWORD /d -1 /f"
RunReg "add $k /v dwbig /t REG_DWORD /d 4294967296 /f"
RunReg "add $k /v dwbad /t REG_DWORD /d 12abc /f"
RunReg "add $k /v dwempty /t REG_DWORD /f"
RunReg "add $k /v dwle /t REG_DWORD_LITTLE_ENDIAN /d 1 /f"
RunReg "add $k /v dwbe /t REG_DWORD_BIG_ENDIAN /d 1 /f"
RunReg "add $k /v q /t REG_QWORD /d 0x123456789 /f"
RunReg "add $k /v b /t REG_BINARY /d 0102ABff /f"
RunReg "add $k /v bodd /t REG_BINARY /d 012 /f"
RunReg "add $k /v bbad /t REG_BINARY /d zz /f"
RunReg "add $k /v bempty /t REG_BINARY /f"
RunReg "add $k /v n /t REG_NONE /f"
RunReg "add $k /v nd /t REG_NONE /d 0102 /f"
RunReg "add $k /v link /t REG_LINK /d x /f"
RunReg "add $k /v num /t 1 /d x /f"
RunReg "add $k /v badtype /t REG_FOO /d x /f"
RunReg "add $k /v empty /f"
RunReg "add $k /ve /d `"the default`" /f"
RunReg "add $k /v `"sp ace`" /d `"q\`"uote`" /f"
RunReg "add $k /v uni /d `"za$([char]0x17C)$([char]0xF3)$([char]0x142)$([char]0x107) $([char]0xA9) $([char]0x4E2D)`" /f"
RunReg "add $k /v nl /d a\nb /f"
RunReg "add $k /v s /ve /d x /f"
RunReg "add $k /d datawithoutname /t REG_SZ /f /v"
RunReg "add $k /v s /d changed" "n`r`n"
RunReg "add $k /v s /d changed" "y`r`n"
RunReg "add $k /v s /d changed2" "maybe`r`nYes`r`n"
RunReg "add $k /v s /d changed3" ""
RunReg "add $k /v brandnew /d 1"
RunReg "add `"$k\Sub Key\Deeper`" /v d /d deep /f"
RunReg "add $k\Empty /f"
RunReg "add $k\Sub2 /v s /d hello /f"
RunReg "add $k\ /v trail /d 1 /f"
RunReg "add HKCU /v OtwReg2848 /d 1 /f"
RunReg "delete HKCU /v OtwReg2848 /f"

"#### query"
RunReg "query $k"
RunReg "query hkcu\software\otwreg /v S"
RunReg "query $k\ /v s"
RunReg "query HKEY_CURRENT_USER\Software\OtwReg /v dw"
RunReg "query $k /ve"
RunReg "query $k\Sub2 /ve"
RunReg "query $k\Empty"
RunReg "query $k\Empty /ve"
RunReg "query $k\Empty /s"
RunReg "query `"$k\Sub Key`""
RunReg "query $k /v nosuch"
RunReg "query $k /s"
RunReg "query $k /s /v s"
RunReg "query $k /s /v d"
RunReg "query $k /s /ve"
RunReg "query $k /s /v nosuch"
RunReg "query $k /t REG_DWORD"
RunReg "query $k /t REG_SZ /s"
RunReg "query $k /v s /t REG_DWORD"
RunReg "query $k /f hello"
RunReg "query $k /f hello /s"
RunReg "query $k /f HELLO /s /c"
RunReg "query $k /f hello /s /e"
RunReg "query $k /f `"hello world`" /s /e"
RunReg "query $k /f Sub /s"
RunReg "query $k /f Sub /s /k"
RunReg "query $k /f dw /s /v"
RunReg "query $k /f hello /s /d"
RunReg "query $k /f h?llo* /s /d"
RunReg "query $k /f * /s /k"
RunReg "query $k /f zzzz /s"
RunReg "query $k /f 42 /s /d"
RunReg "query $k /f 2a /s /d"
RunReg "query $k /v m /se #"
RunReg "query $k /v m2 /se `";`""
RunReg "query $k /v s /z"
RunReg "query $k /v dw /z"
RunReg "query $k /v q /z"
RunReg "query $k /s /v s /z"
RunReg "query $k /v s /v dw"
RunReg "query $k /k"
RunReg "query $k /c"
RunReg "query $k /e"

"#### roots and views"
RunReg 'query HKCR\.txt /ve'
RunReg 'query HKU\.DEFAULT\Environment /v TEMP'
RunReg 'query HKCC\Software /v nosuch'
RunReg 'query HKCC'
RunReg 'query HKLM'
RunReg 'add HKLM\SOFTWARE\OtwReg /v where /d native /f'
RunReg 'add HKLM\SOFTWARE\OtwReg /v where /d narrow /f /reg:32'
RunReg 'query HKLM\SOFTWARE\OtwReg'
RunReg 'query HKLM\software\otwreg /reg:32'
RunReg 'query HKEY_LOCAL_MACHINE\SOFTWARE\OtwReg /reg:64'
RunReg 'query HKLM\SOFTWARE\WOW6432Node\OtwReg'
RunReg 'query HKLM\SOFTWARE\OtwReg /reg:16'
RunReg 'query HKLM\SOFTWARE\OtwReg /reg:32 /reg:64'
RunReg 'query \\localhost\HKLM\SOFTWARE\OtwReg'

"#### copy and compare"
RunReg "copy $k ${k}Copy /s /f"
RunReg "compare $k ${k}Copy"
RunReg "compare $k ${k}Copy /s"
RunReg "compare $k ${k}Copy /s /oa"
RunReg "compare $k ${k}Copy /s /os"
RunReg "compare $k ${k}Copy /s /on"
RunReg "add ${k}Copy /v s /d other /f"
RunReg "add ${k}Copy /v only2 /d 2 /f"
RunReg "delete ${k}Copy /v dw /f"
RunReg "add ${k}Copy\Only2 /v x /d 1 /f"
RunReg "delete ${k}Copy\Empty /f"
RunReg "compare $k ${k}Copy"
RunReg "compare $k ${k}Copy /s"
RunReg "compare $k ${k}Copy /s /oa"
RunReg "compare $k ${k}Copy /s /os"
RunReg "compare $k ${k}Copy /s /on"
RunReg "compare $k ${k}Copy /v s"
RunReg "compare $k ${k}Copy /ve"
RunReg "compare $k ${k}Copy /v nosuch"
RunReg "compare $k ${k}NoSuch"
RunReg "compare $k $k"
RunReg "copy $k ${k}Shallow /f"
RunReg "query ${k}Shallow /s"
RunReg "copy $k ${k}Shallow" "n`r`n"
RunReg "copy $k ${k}Shallow /s" "y`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`ny`r`n"
RunReg "copy ${k}NoSuch ${k}Copy2 /s /f"
RunReg "copy $k $k /f"

"#### export and import"
RunReg "export $k out.reg"
ShowFile out.reg
RunReg "export $k out.reg" "n`r`n"
RunReg "export $k out.reg /y"
RunReg "export ${k}NoSuch none.reg /y"
ShowFile none.reg
RunReg "export HKLM\SOFTWARE\OtwReg hklm.reg /y /reg:32"
ShowFile hklm.reg
RunReg "delete $k /f"
RunReg "import out.reg"
RunReg "query $k /s"
RunReg "import nosuch.reg"
$v5 = "Windows Registry Editor Version 5.00`r`n`r`n; a comment`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp]`r`n@=`"def`"`r`n`"s`"=`"a\\b\`"c`"`r`n`"d`"=dword:0000002a`r`n`"b`"=hex:01,02,\`r`n  03`r`n`"e`"=hex(2):25,00,41,00,25,00,00,00`r`n`"m`"=hex(7):61,00,00,00,62,00,00,00,00,00`r`n`"q`"=hex(b):01,00,00,00,00,00,00,00`r`n`"odd`"=hex(100):01`r`n`"gone`"=`"x`"`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp\Kill\Under]`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp]`r`n`"gone`"=-`r`n`r`n[-HKEY_CURRENT_USER\Software\OtwReg\Imp\Kill]`r`n[-HKEY_CURRENT_USER\Software\OtwReg\NeverThere]`r`n"
[IO.File]::WriteAllText("$work\v5.reg", $v5, [Text.Encoding]::Unicode)
RunReg "import v5.reg"
RunReg "query $k\Imp /s"
$v4 = "REGEDIT4`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Imp4]`r`n`"s`"=`"four`"`r`n`"e`"=hex(2):25,41,25,00`r`n`"m`"=hex(7):61,00,62,00,00`r`n"
[IO.File]::WriteAllText("$work\v4.reg", $v4, [Text.Encoding]::Default)
RunReg "import v4.reg"
RunReg "query $k\Imp4"
[IO.File]::WriteAllText("$work\noheader.reg", "[HKEY_CURRENT_USER\Software\OtwReg\NoHeader]`r`n", [Text.Encoding]::Default)
RunReg "import noheader.reg"
[IO.File]::WriteAllText("$work\v5ansi.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\V5Ansi]`r`n`"s`"=`"x`"`r`n", [Text.Encoding]::Default)
RunReg "import v5ansi.reg"
RunReg "query $k\V5Ansi"
[IO.File]::WriteAllText("$work\bad.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKEY_CURRENT_USER\Software\OtwReg\Bad]`r`n`"ok`"=`"1`"`r`nrubbish line`r`n`"bad`"=dword:zz`r`n`"ok2`"=`"2`"`r`n", [Text.Encoding]::Unicode)
RunReg "import bad.reg"
RunReg "query $k\Bad"
[IO.File]::WriteAllText("$work\short.reg", "Windows Registry Editor Version 5.00`r`n`r`n[HKCU\Software\OtwReg\Short]`r`n`"ok`"=`"1`"`r`n", [Text.Encoding]::Unicode)
RunReg "import short.reg"
RunReg "query $k\Short"

"#### delete"
RunReg "delete $k\Imp /v s" "n`r`n"
RunReg "delete $k\Imp /v s" "y`r`n"
RunReg "delete $k\Imp /v s /f"
RunReg "delete $k\Imp /ve /f"
RunReg "delete $k\Imp /ve /f"
RunReg "delete $k\Imp /va" "n`r`n"
RunReg "delete $k\Imp /va /f"
RunReg "query $k\Imp /s"
RunReg "delete $k\Imp" "n`r`n"
RunReg "delete $k\Imp" ""
RunReg "delete $k\Imp" "y`r`n"
RunReg "delete $k\Imp /f"
RunReg "delete HKCU /f"
RunReg "delete HKLM\SOFTWARE\OtwReg /f /reg:32"
RunReg "delete HKLM\SOFTWARE\OtwReg /f"

"#### hives"
RunReg "save $k\Sub2 hive.hiv /y"
RunReg "save $k\Sub2 hive.hiv" "n`r`n"
RunReg "restore $k\Sub2 hive.hiv"
RunReg "load HKLM\OtwHive hive.hiv"
RunReg "query HKLM\OtwHive"
RunReg "unload HKLM\OtwHive"
RunReg "unload HKLM\OtwHive"
RunReg "load HKCU\OtwHive hive.hiv"
RunReg "load HKLM\OtwHive nosuch.hiv"
RunReg "restore $k\NoSuch hive.hiv"
RunReg "restore $k nosuch.hiv"

foreach ($x in "", "Copy", "Shallow") { reg delete "$k$x" /f 2>&1 | Out-Null }
"done"
