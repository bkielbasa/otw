# DNS over HTTPS as Windows keeps and uses it (#526): the well-known
# servers' registry entries, what `netsh dns ... encryption` and the
# DnsClient cmdlets print and write (each step's registry change under
# Dnscache), the global DoH switch, and whether a lookup goes over DoH,
# fails closed or falls back to UDP. Run elevated on a throwaway runner:
# it changes the adapter's name servers. Prints to stdout.
param([string]$Round = "all")
$ErrorActionPreference = "Continue"
$roots = @("HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache",
           "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces",
           "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces")

function ValueText($k, [string]$n) {
    $kind = $k.GetValueKind($n)
    $v = $k.GetValue($n, $null, 'DoNotExpandEnvironmentNames')
    switch ($kind) {
        'Binary' { $t = ($v | ForEach-Object { $_.ToString('x2') }) -join ' ' }
        'MultiString' { $t = ($v | ForEach-Object { "<$_>" }) -join '' }
        'DWord' { $t = '0x{0:x8}' -f $v }
        'QWord' { $t = '0x{0:x16}' -f $v }
        default { $t = "<$v>" }
    }
    "[$kind] $t"
}

function Snap {
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($root in $roots) {
        $keys = @(Get-Item $root -ErrorAction SilentlyContinue) + @(Get-ChildItem $root -Recurse -ErrorAction SilentlyContinue)
        foreach ($k in $keys) {
            if ($null -eq $k) { continue }
            $name = $k.Name -replace '^HKEY_LOCAL_MACHINE', 'HKLM'
            $lines.Add("key $name")
            foreach ($n in $k.GetValueNames()) {
                $lines.Add("value $name :: '$n' = $(ValueText $k $n)")
            }
        }
    }
    , $lines
}

$script:before = Snap
function RegDiff([string]$label) {
    $after = Snap
    "---- registry change after: $label"
    $c = Compare-Object -ReferenceObject $script:before -DifferenceObject $after
    foreach ($d in $c) {
        if ($d.SideIndicator -eq '=>') { "  + $($d.InputObject)" } else { "  - $($d.InputObject)" }
    }
    if (-not $c) { "  (none)" }
    $script:before = $after
}

function Run([string]$line) {
    "==== cmd: $line"
    $out = cmd /c "$line 2>&1"
    $code = $LASTEXITCODE
    foreach ($l in $out) { "| $l" }
    "exit $code"
}

function Step([string]$line) {
    Run $line
    RegDiff $line
}

function PsStep([string]$label, [scriptblock]$block) {
    "==== ps: $label"
    try { & $block 2>&1 | Out-String -Width 200 | ForEach-Object { $_ -split "`r?`n" } | ForEach-Object { "| $_" } }
    catch { "| THROW $($_.Exception.GetType().FullName): $($_.Exception.Message) hresult=0x$('{0:x8}' -f $_.Exception.HResult)" }
    RegDiff $label
}

function Lookup([string]$name) {
  try {
    "==== lookup $name"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    try {
        $r = Resolve-DnsName $name -DnsOnly -NoHostsFile -ErrorAction Stop
        "| Resolve-DnsName ok: $(($r | ForEach-Object { "$($_.Type) $($_.IPAddress)$($_.NameHost)" }) -join ', ')"
    } catch {
        "| Resolve-DnsName error: $($_.Exception.Message) native=$($_.Exception.NativeErrorCode) hresult=0x$('{0:x8}' -f $_.Exception.HResult) fq=$($_.FullyQualifiedErrorId)"
    }
    "| after $([int]$sw.ElapsedMilliseconds / 1000) s (rounded)"
    $sw.Restart()
    try {
        $a = [System.Net.Dns]::GetHostAddresses($name)
        "| GetHostAddresses ok: $(($a | ForEach-Object { $_.AddressFamily }) -join ', ')"
    } catch {
        $e = $_.Exception.InnerException
        "| GetHostAddresses error: $($e.Message) socket=$($e.SocketErrorCode) code=$($e.ErrorCode)"
    }
    "| after $([int]$sw.ElapsedMilliseconds / 1000) s (rounded)"
    $c = Get-NetTCPConnection -RemotePort 443 -ErrorAction SilentlyContinue | Where-Object { $_.RemoteAddress -in @('1.1.1.1', '1.0.0.1', '8.8.8.8', '9.9.9.9') }
    "| tcp/443 to resolvers: $(($c | ForEach-Object { "$($_.RemoteAddress) $($_.State)" }) -join ', ')"
  } catch { "| THROW in lookup: $_" }
}

function DnsEvents([string]$label) {
  try {
    "==== DNS-Client events: $label"
    Get-WinEvent -LogName Microsoft-Windows-DNS-Client/Operational -MaxEvents 400 -ErrorAction SilentlyContinue |
        Where-Object { $_.Message -match 'DoH|encrypt|HTTPS|fallback|doh526|Doh' } |
        Select-Object -First 25 | ForEach-Object { "| id $($_.Id): $(($_.Message -replace '\s+', ' ').Substring(0, [Math]::Min(300, ($_.Message -replace '\s+', ' ').Length)))" }
    wevtutil cl Microsoft-Windows-DNS-Client/Operational
  } catch { "| THROW in events: $_" }
}



# Round "netsh": more of netsh's answers, and what each writes.
if ($Round -eq "netsh") {
    "######## version"
    cmd /c ver
    foreach ($line in @(
        "netsh dnsx",
        "netsh dns foo",
        "netsh dns show",
        "netsh dns add encryption 192.0.2.70 https://doh526.example/q yes no",
        "netsh dns show encryption 192.0.2.70",
        "netsh dns add encryption server=192.0.2.70 dohtemplate=https://doh526.example/other",
        "netsh dns show encryption server=192.0.2.70",
        "netsh dns add encryption server=192.0.2.71 dohtemplate=https://doh526.example/q udpfallback=yes",
        "netsh dns add encryption server=192.0.2.72 dohtemplate=",
        "netsh dns add encryption server=192.0.2.73 dohtemplate=https://doh526.example/q autoupgrade=YES udpfallback=No",
        "netsh dns add encryption server=192.0.2.74 dohtemplate=https://doh526.example/q extra=1",
        "netsh dns add encryption server=::ffff:192.0.2.75 dohtemplate=https://doh526.example/q",
        "netsh dns set encryption server=192.0.2.99 dohtemplate=https://doh526.example/q",
        "netsh dns set encryption server=192.0.2.71 dohtemplate=https://doh526.example/q",
        "netsh dns show encryption server=192.0.2.71",
        "netsh dns delete encryption server=192.0.2.70 protocol=doh",
        "netsh dns delete encryption server=192.0.2.73 protocol=dot",
        "netsh dns delete encryption",
        "netsh dns delete encryption server=notanip",
        "netsh dns show encryption server=192.0.2.73",
        "netsh dns add global doh=maybe",
        "netsh dns add global",
        "netsh dns set global doh=no",
        "netsh dns show global",
        "netsh dns add global no",
        "netsh dns delete global",
        "netsh dns show global",
        "netsh dns add encryption server=192.0.2.80 dohtemplate=https://doh526.example/q",
        "netsh dns show encryption server=192.0.2.80",
        "netsh dns delete encryption server=192.0.2.80",
        "netsh dns add encryption server=192.0.2.80 dohtemplate=https://doh526.example/q autoupgrade=yes",
        "netsh dns show encryption server=192.0.2.80")) { Step $line }
    "######## end"
    exit 0
}

# Round "lookups": which way a lookup goes for each setting, through the
# adapter that has the default route (every up adapter's name servers set).
function Events([string]$name) {
  try {
    Get-WinEvent -LogName Microsoft-Windows-DNS-Client/Operational -MaxEvents 2000 -ErrorAction SilentlyContinue |
        Where-Object { $_.Message -match [regex]::Escape($name) } | Sort-Object TimeCreated, RecordId |
        Select-Object -First 30 | ForEach-Object {
            $m = ($_.Message -replace '\s+', ' ') -replace ', client PID \d+', '' -replace ' (query|send) blob 0x[0-9a-f]+', '' -replace ' context 0x[0-9a-f]+', ''
            "|   ev $($_.Id): $($m.Substring(0, [Math]::Min(260, $m.Length)))" }
  } catch { "| THROW in events: $_" }
}
function Probe([string]$label) {
  try {
    $name = "doh526-$label-$(Get-Random -Maximum 99999999).example.com"
    Clear-DnsClientCache
    wevtutil cl Microsoft-Windows-DNS-Client/Operational
    "==== $label ($name)"
    "| EnableAutoDoh $((Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters -Name EnableAutoDoh -ErrorAction SilentlyContinue).EnableAutoDoh)"
    $e = Get-Item HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DohWellKnownServers\1.1.1.1 -ErrorAction SilentlyContinue
    if ($e) { "| 1.1.1.1 entry: Template=$($e.GetValue('Template')) Flags=$($e.GetValue('Flags'))" }
    foreach ($g in $script:guids) {
        $k = Get-Item "HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\InterfaceSpecificParameters\$g\DohInterfaceSettings\Doh\1.1.1.1" -ErrorAction SilentlyContinue
        if ($k) { "| interface entry: DohFlags=$($k.GetValue('DohFlags')) DohTemplate=$($k.GetValue('DohTemplate'))"; break }
    }
    $sw = [Diagnostics.Stopwatch]::StartNew()
    try {
        $r = Resolve-DnsName $name -Type A -DnsOnly -NoHostsFile -ErrorAction Stop
        "| Resolve-DnsName ok: $(($r | ForEach-Object { "$($_.Type)" }) -join ', ')"
    } catch {
        "| Resolve-DnsName error: native=$($_.Exception.NativeErrorCode) $($_.Exception.Message)"
    }
    "| after $([Math]::Round($sw.Elapsed.TotalSeconds)) s"
    $sw.Restart()
    try {
        $a = [System.Net.Dns]::GetHostAddresses("www.$label-$(Get-Random -Maximum 99999).doh526.wikipedia.org")
        "| GetHostAddresses ok: $($a.Count)"
    } catch {
        $x = $_.Exception.InnerException
        "| GetHostAddresses error: socket=$($x.SocketErrorCode) code=$($x.ErrorCode)"
    }
    "| after $([Math]::Round($sw.Elapsed.TotalSeconds)) s"
    Start-Sleep -Seconds 2
    $c = Get-NetTCPConnection -RemotePort 443 -ErrorAction SilentlyContinue | Where-Object { $_.RemoteAddress -eq '1.1.1.1' }
    "| tcp/443 to 1.1.1.1: $(($c | ForEach-Object { "$($_.State)" }) -join ', ')"
    Events $name
  } catch { "| THROW in probe $label`: $_" }
}
function Entry([string]$template, [int]$flags) {
    $k = "HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DohWellKnownServers\1.1.1.1"
    New-Item -Force $k | Out-Null
    New-ItemProperty -Force -Path $k -Name Template -PropertyType String -Value $template | Out-Null
    if ($flags -ge 0) { New-ItemProperty -Force -Path $k -Name Flags -PropertyType QWord -Value $flags | Out-Null }
    else { Remove-ItemProperty -Path $k -Name Flags -ErrorAction SilentlyContinue }
}
function Iface([int]$flags, [string]$template) {
    foreach ($g in $script:guids) {
        $k = "HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\InterfaceSpecificParameters\$g\DohInterfaceSettings\Doh\1.1.1.1"
        if ($flags -lt 0) { Remove-Item -Force $k -ErrorAction SilentlyContinue; continue }
        New-Item -Force $k | Out-Null
        New-ItemProperty -Force -Path $k -Name DohFlags -PropertyType QWord -Value $flags | Out-Null
        if ($template) { New-ItemProperty -Force -Path $k -Name DohTemplate -PropertyType String -Value $template | Out-Null }
    }
}
if ($Round -eq "lookups" -or $Round -eq "cards") {
    "######## version"
    cmd /c ver
    wevtutil sl Microsoft-Windows-DNS-Client/Operational /e:true
    $clients = @(Get-DnsClientServerAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceAlias -notlike 'Loopback*' })
    $script:guids = @()
    foreach ($c in $clients) {
        $a = Get-NetAdapter -InterfaceIndex $c.InterfaceIndex -ErrorAction SilentlyContinue
        if ($a) { $script:guids += $a.InterfaceGuid }
        "interface $($c.InterfaceIndex) $($c.InterfaceAlias) $($a.InterfaceGuid) was {$($c.ServerAddresses -join ',')}"
        try { Set-DnsClientServerAddress -InterfaceIndex $c.InterfaceIndex -ServerAddresses 1.1.1.1 -ErrorAction Stop } catch { "| THROW $_" }
    }
    $route = Get-NetRoute -DestinationPrefix 0.0.0.0/0 -ErrorAction SilentlyContinue | Sort-Object RouteMetric | Select-Object -First 1
    "default route on interface $($route.ifIndex)"
    Get-DnsClientServerAddress -AddressFamily IPv4 | Format-Table -AutoSize InterfaceIndex, InterfaceAlias, ServerAddresses | Out-String
    function Enc([string]$t, [string]$up, [string]$fb) { netsh dns set encryption server=1.1.1.1 dohtemplate=$t autoupgrade=$up udpfallback=$fb | Out-Null; Start-Sleep -Seconds 1 }
    function Glob([string]$v) { netsh dns add global doh=$v | Out-Null; Start-Sleep -Seconds 1 }
    function Card([string]$flags, [string]$template) {
        foreach ($g in $script:guids) { if ($template) { & .\doh526.exe "$g" 1.1.1.1 $flags $template } else { & .\doh526.exe "$g" 1.1.1.1 $flags } }
        Start-Sleep -Seconds 1
    }
    $good = "https://cloudflare-dns.com/dns-query"; $wrong = "https://dns.google/dns-query"; $nothing = "https://cloudflare-dns.com/doh526-nothing"
    Glob yes
    if ($Round -eq "lookups") {
    Enc $good no no;  Probe "wk-plain"
    Enc $good yes no; Probe "auto-right"
    Enc $wrong yes no; Probe "auto-wrongcert"
    Enc $wrong yes yes; Probe "auto-wrongcert-fallback"
    Enc $nothing yes no; Probe "auto-404"
    Enc $nothing yes yes; Probe "auto-404-fallback"
    Enc "$good{?dns}" yes no; Probe "auto-get"
    Enc $good no yes; Probe "fallback-only"
    Glob auto
    Enc $good no no; Probe "global-auto"
    Enc $wrong no no; Probe "global-auto-wrongcert"
    Enc $wrong no yes; Probe "global-auto-wrongcert-fallback"
    Glob no
    Enc $good yes no; Probe "global-no-auto"
    Glob yes
    }
    if (Test-Path .\doh526.exe) {
        Enc $good no no
        foreach ($f in @(1, 2, 3, 4, 5, 6, 7)) {
            "######## card flags $f"
            $before = Snap
            if ($f -band 2) { Card $f $good } else { Card $f "" }
            $script:before = $before; RegDiff "card flags $f"
            Probe "card-$f"
        }
        Enc $wrong no no
        foreach ($f in @(1, 5)) { Card $f ""; Probe "card-$f-wrongcert" }
        foreach ($f in @(2, 6)) { Card $f $wrong; Probe "card-$f-manual-wrongcert" }
        $script:before = Snap
        Card -1 ""
        RegDiff "card without DoH"
        Probe "card-none"
    }
    Enc $good no no
    foreach ($c in $clients) { Set-DnsClientServerAddress -InterfaceIndex $c.InterfaceIndex -ResetServerAddresses -ErrorAction SilentlyContinue }
    netsh dns add global doh=yes | Out-Null
    "######## end"
    exit 0
}

"######## version"
cmd /c ver
[Environment]::OSVersion.VersionString
"ImageVersion $env:ImageVersion ImageOS $env:ImageOS"

"######## help texts"
foreach ($h in @("netsh dns /?", "netsh dns add /?", "netsh dns add encryption /?", "netsh dns set /?",
                 "netsh dns add interface /?", "netsh dns set interface /?", "netsh dns delete interface /?",
                 "netsh dns show state /?", "netsh dns show state", "netsh dns dump", "netsh dns set global /?",
                 "netsh dns set encryption /?", "netsh dns show /?", "netsh dns show encryption /?",
                 "netsh dns delete /?", "netsh dns delete encryption /?", "netsh dns add global /?",
                 "netsh dns show global /?")) { Run $h }

"######## the well-known servers as shipped"
$wk = "HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DohWellKnownServers"
Get-ChildItem $wk -ErrorAction SilentlyContinue | ForEach-Object {
    $k = $_
    "key $($k.PSChildName)"
    foreach ($n in $k.GetValueNames()) { "  '$n' = $(ValueText $k $n)" }
}
Get-Item $wk -ErrorAction SilentlyContinue | ForEach-Object { foreach ($n in $_.GetValueNames()) { "  root '$n' = $(ValueText $_ $n)" } }
Run "netsh dns show encryption"
Run "netsh dns show encryption server=1.1.1.1"
Run "netsh dns show encryption server=2606:4700:4700::1111"
Run "netsh dns show encryption server=192.0.2.1"
Run "netsh dns show encryption server=notanaddress"
Run "netsh dns show global"
PsStep "Get-DnsClientDohServerAddress" { Get-DnsClientDohServerAddress | Format-Table -AutoSize ServerAddress, DohTemplate, AllowFallbackToUdp, AutoUpgrade }
PsStep "Get-DnsClientDohServerAddress 1.1.1.1 list" { Get-DnsClientDohServerAddress -ServerAddress 1.1.1.1 | Format-List * }

"######## netsh adds, sets, deletes"
Step "netsh dns add encryption server=192.0.2.53 dohtemplate=https://doh526.example/dns-query"
Run "netsh dns show encryption server=192.0.2.53"
Step "netsh dns add encryption server=192.0.2.53 dohtemplate=https://doh526.example/dns-query"
Step "netsh dns set encryption server=192.0.2.53 autoupgrade=yes udpfallback=no"
Run "netsh dns show encryption server=192.0.2.53"
Step "netsh dns set encryption server=192.0.2.53 dohtemplate=https://doh526.example/other autoupgrade=no udpfallback=yes"
Run "netsh dns show encryption server=192.0.2.53"
Step "netsh dns add encryption server=192.0.2.54 dohtemplate=https://doh526.example/dns-query{?dns} autoupgrade=yes udpfallback=yes"
Step "netsh dns add encryption server=2001:db8::53 dohtemplate=https://doh526.example/dns-query autoupgrade=yes udpfallback=no"
Step "netsh dns add encryption server=192.0.2.56 dohtemplate=http://doh526.example/dns-query"
Step "netsh dns add encryption server=192.0.2.57 dohtemplate=notaurl"
Step "netsh dns add encryption server=notanip dohtemplate=https://doh526.example/dns-query"
Step "netsh dns add encryption server=192.0.2.58"
Step "netsh dns add encryption server=192.0.2.59 dohtemplate=https://doh526.example/dns-query autoupgrade=maybe"
Step "netsh dns add encryption server=192.0.2.60 dohtemplate=https://DOH526.Example:8443/Dns-Query?x=1"
Run "netsh dns show encryption"
PsStep "Add-DnsClientDohServerAddress 192.0.2.55" { Add-DnsClientDohServerAddress -ServerAddress 192.0.2.55 -DohTemplate https://doh526.example/q -AllowFallbackToUdp $true -AutoUpgrade $false }
PsStep "Add-DnsClientDohServerAddress 192.0.2.61 defaults" { Add-DnsClientDohServerAddress -ServerAddress 192.0.2.61 -DohTemplate https://doh526.example/q }
PsStep "Get-DnsClientDohServerAddress 192.0.2.53" { Get-DnsClientDohServerAddress -ServerAddress 192.0.2.53 | Format-List * }
Step "netsh dns delete encryption server=192.0.2.53"
Step "netsh dns delete encryption server=192.0.2.53"
Step "netsh dns delete encryption server=9.9.9.9"
Run "netsh dns show encryption server=9.9.9.9"

"######## the global switch"
Step "netsh dns add global doh=yes"
Run "netsh dns show global"
Step "netsh dns add global doh=no"
Step "netsh dns add global doh=auto"
Run "netsh dns show global"

"######## per-interface netsh"
$ad = Get-NetAdapter | Where-Object Status -eq 'Up' | Select-Object -First 1
"adapter $($ad.Name) $($ad.InterfaceGuid) index $($ad.ifIndex)"
Step "netsh dns add encryption server=192.0.2.53 dohtemplate=https://doh526.example/dns-query autoupgrade=yes udpfallback=no"
Step "netsh dns show state"
Step "netsh dns dump"
Step "netsh dns add interface name=`"$($ad.Name)`" doh=yes"
Step "netsh dns set interface name=`"$($ad.Name)`" doh=yes"
Step "netsh dns show state"
Step "netsh dns delete interface name=`"$($ad.Name)`""
Step "netsh dns delete encryption server=192.0.2.53"
Step "netsh dns add global doh=yes"

"######## lookups"
wevtutil sl Microsoft-Windows-DNS-Client/Operational /e:true
try { Get-DnsClientServerAddress -InterfaceIndex $ad.ifIndex | Format-Table -AutoSize | Out-String } catch { "THROW $_" }
$orig = (Get-DnsClientServerAddress -InterfaceIndex $ad.ifIndex -AddressFamily IPv4).ServerAddresses
Lookup "www.example.com"

PsStep "adapter DNS 1.1.1.1 (doh=auto)" { Set-DnsClientServerAddress -InterfaceIndex $ad.ifIndex -ServerAddresses 1.1.1.1; Clear-DnsClientCache }
Lookup "www.example.com"
Lookup "doh526-missing-name-zz.example.com"
DnsEvents "1.1.1.1, doh=auto"

Step "netsh dns add global doh=yes"
PsStep "flush" { Clear-DnsClientCache }
Lookup "www.wikipedia.org"
DnsEvents "1.1.1.1, doh=yes"

"######## a wrong certificate (1.1.1.1 with dns.google's template), no fallback"
Step "netsh dns set encryption server=1.1.1.1 dohtemplate=https://dns.google/dns-query autoupgrade=yes udpfallback=no"
PsStep "flush" { Clear-DnsClientCache }
Lookup "www.mozilla.org"
DnsEvents "wrong cert, no fallback"

"######## the same with fallback"
Step "netsh dns set encryption server=1.1.1.1 dohtemplate=https://dns.google/dns-query autoupgrade=yes udpfallback=yes"
PsStep "flush" { Clear-DnsClientCache }
Lookup "www.python.org"
DnsEvents "wrong cert, fallback"

"######## a path that is not DoH (HTTP 404), no fallback"
Step "netsh dns set encryption server=1.1.1.1 dohtemplate=https://cloudflare-dns.com/doh526-nothing autoupgrade=yes udpfallback=no"
PsStep "flush" { Clear-DnsClientCache }
Lookup "www.rust-lang.org"
DnsEvents "404, no fallback"

"######## a server that does not answer at all, no fallback"
Step "netsh dns add encryption server=192.0.2.53 dohtemplate=https://doh526.example/dns-query autoupgrade=yes udpfallback=no"
PsStep "adapter DNS 192.0.2.53" { Set-DnsClientServerAddress -InterfaceIndex $ad.ifIndex -ServerAddresses 192.0.2.53; Clear-DnsClientCache }
Lookup "www.github.com"
DnsEvents "silent, no fallback"

"######## per-interface settings"
PsStep "adapter DNS 8.8.8.8 and 9.9.9.9" { Set-DnsClientServerAddress -InterfaceIndex $ad.ifIndex -ServerAddresses 8.8.8.8, 9.9.9.9 }
$ip = "HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\InterfaceSpecificParameters\$($ad.InterfaceGuid)\DohInterfaceSettings\Doh\8.8.8.8"
PsStep "DohFlags 1 for 8.8.8.8 on the adapter (as Settings writes it)" { New-Item -Force $ip | Out-Null; New-ItemProperty -Force -Path $ip -Name DohFlags -PropertyType QWord -Value 1 | Out-Null }
Run "netsh dns show encryption"
PsStep "Get-DnsClientDohServerAddress" { Get-DnsClientDohServerAddress | Format-Table -AutoSize ServerAddress, DohTemplate, AllowFallbackToUdp, AutoUpgrade }
PsStep "flush" { Clear-DnsClientCache }
Lookup "www.debian.org"
DnsEvents "per-interface 8.8.8.8"

PsStep "restore adapter DNS" { Set-DnsClientServerAddress -InterfaceIndex $ad.ifIndex -ServerAddresses $orig }
"######## end"
