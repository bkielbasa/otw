---
title: "A WinINet for OTW: HTTPS inside a kernel that has no SSE, and a stub installer that finally downloads"
date: 2026-12-05
issue: [75]
tags: [installer, firefox, nsis, kernel, testing]
description: "OTW's WININET.dll answered every call with an error, so Firefox's installers could neither ping nor download. Giving it HTTPS meant TLS inside the kernel: rustls without std, RustCrypto's primitives, and five --cfg flags because the x86_64 UEFI target has no SSE."
---

Firefox ships two installers for Windows, and both talk to the network
through **WinINet** (`WININET.dll`), the HTTP client Internet Explorer
was built on:

* the full installer, `Firefox Setup.exe` (NSIS with the nsJSON plug-in),
  sends an *install ping*: `InternetOpenW`, `InternetConnectW`,
  `HttpOpenRequestW("POST", ...)`, `HttpAddRequestHeadersW`,
  `HttpSendRequestW`, `HttpQueryInfoW`, `InternetReadFile`;
* the stub installer, `Firefox Installer.exe` (what mozilla.org's
  download button gives you), *is* a download: its InetBgDL plug-in calls
  `InternetOpenUrlW("https://download.mozilla.org/?os=win64&lang=en-US&product=firefox-latest",
  "Range: bytes=0-\r\n", ...)`, asks for the length with
  `HttpQueryInfoW(HTTP_QUERY_CONTENT_LENGTH | HTTP_QUERY_FLAG_NUMBER)` and
  reads the body with `InternetReadFile` in a loop.

## The symptom

On OTW `InternetOpenW` returned NULL with `ERROR_NOT_SUPPORTED`, and every
other WinINet call failed with `ERROR_INVALID_HANDLE`. The full installer
shrugged and went on without its ping. The stub could not shrug: InetBgDL
reported HTTP status 418 (its "I couldn't even start" code), the stub
retried nine times and then showed *"It looks like Firefox couldn't be
installed"*.

Nothing was wrong in the stub; OTW simply had no HTTP client in its
Win32 layer. And the URL is `https://`. So the real question was: where
does TLS come from on an OS whose kernel is a UEFI program?

## Where TLS could come from

OTW already speaks HTTPS in one place: the App Center and the updater
(`otw-update.exe`) are *Windows* programs that link rustls with *ring*
and Mozilla's root certificates, and run on OTW like any other program.
WinINet is different: it is part of OTW's Win32 layer, Rust code that
runs in the kernel on bare metal (and in the host process under the
Linux test runner) when a program calls into `WININET.dll`. Whatever
TLS it uses has to build for `x86_64-unknown-uefi` and
`aarch64-unknown-uefi`, without `std`.

* **ring** builds C and assembly with the target's C compiler: not
  something the UEFI targets have.
* **rustls** itself works without `std` since 0.23, if it is given a
  `CryptoProvider`, a clock (`TimeProvider`) and uses the
  *unbuffered* connection API (`UnbufferedClientConnection`; the
  familiar `ClientConnection` wants `std::io`).
* **rustls-rustcrypto** is a provider made of RustCrypto's pure-Rust
  crates: AES-GCM, ChaCha20-Poly1305, X25519, P-256/P-384, RSA, SHA-2.

So the first experiment was a ten-line crate that builds a
`ClientConfig` from those parts, compiled for both UEFI targets on the
build machine. It did not build, three times, each for an instructive
reason.

## Three build failures

**1. `getrandom`: "target is not supported".** RustCrypto's key
generation goes through `rand_core::OsRng`, which is `getrandom` 0.2, and
UEFI is not one of its operating systems. Its `custom` feature lets a
program register its own source; OTW already has one (`nt::fill_random`,
used for `BCryptGenRandom`: RDRAND where the CPU has it, mixed with the
time-stamp counter), so on UEFI the kernel registers that.

**2. `rustc-LLVM ERROR: Do not know how to split the result of this
operator!`** — in `polyval` and `poly1305`. Then, after those were dealt
with, **rustc itself died with SIGILL** compiling `curve25519-dalek`.

Both have the same cause. The `x86_64-unknown-uefi` target is a
*soft-float* target: its features are `-mmx,-sse,+soft-float`. The
RustCrypto crates detect the CPU at run time (`cpufeatures`) and carry
SIMD code paths compiled with `#[target_feature(enable = "avx2")]` or
`"pclmulqdq"`; on a target where the vector registers do not exist as far
as the code generator is concerned, LLVM cannot lower those intrinsics.

**3. The ones that did build would have mixed worlds.** `sha2` and `aes`
compiled, but only because their SHA-NI and AES-NI functions are
separate `#[target_feature]` islands chosen by CPUID at run time: vector
code called from a kernel whose own code, by its target's definition,
never uses vector registers. OTW's interrupt entry does save the
program's x87/SSE/AVX state (XSAVE or FXSAVE) before the kernel runs, so
this would probably have worked; but "probably" is the wrong word for
cryptography in a kernel, and the portable code is fast enough for a
download.

Every one of those crates has a switch for its portable code, and the
kernel's build sets them all (`baremetal/.cargo/config.toml`):

```toml
[target.x86_64-unknown-uefi]
rustflags = [
    "--cfg", "aes_force_soft",
    "--cfg", "polyval_force_soft",
    "--cfg", "poly1305_force_soft",
    "--cfg", "chacha20_force_soft",
    "--cfg", 'curve25519_dalek_backend="serial"',
]
```

plus `sha2`'s `force-soft` feature in OTW's own `Cargo.toml`. The ARM64
build needs none of the flags: its UEFI target has NEON.

```mermaid
flowchart TD
    P["program (32- or 64-bit):<br/>InternetOpenUrlW / HttpSendRequestW"] --> A["nt6::inet<br/>HINTERNET handles, options,<br/>HttpQueryInfo, InternetCrackUrl"]
    A -->|"slow::blocking:<br/>without the process lock"| C["inet::client<br/>proxy? CONNECT tunnel?<br/>request, head, redirects, body framing"]
    C --> T["inet::tls<br/>rustls (no std, unbuffered)<br/>+ RustCrypto, portable code on x86_64<br/>+ Mozilla roots + C:\ProgramData\OTW\ca-certificates.crt"]
    C --> W["platform::net TcpStream"]
    T --> W
    W -->|Linux runner| H["host sockets"]
    W -->|bare metal| K["kernel TCP/IP (smoltcp)<br/>over the network card"]
```

## The client

With TLS settled, the rest is a small HTTP/1.1 client in `src/win32/inet`:

* `url`: `InternetCrackUrl` (each part either pointed at inside the
  caller's string or copied into its buffer, with the different
  `URL_COMPONENTS` layouts of 32- and 64-bit programs) and joining
  redirect `Location`s;
* `http`: the request's headers as `HttpAddRequestHeaders` edits them
  (`ADD`, `ADD_IF_NEW`, `REPLACE`, `COALESCE`), the response head, and the
  body's framing — `Content-Length`, chunked (decoded as bytes trickle
  in), or until the connection closes;
* `client`: the connection — directly, or through the user's proxy
  (`Internet Settings\ProxyServer`, per-scheme lists and the bypass list
  with `<local>`): http requests go to the proxy with the whole URL in
  the request line, https ones through a `CONNECT` tunnel with TLS inside;
  redirects followed (a POST answered with 303 becomes a GET);
* `tls`: the rustls wrapper. The certificate checks a program turns off
  (`SECURITY_FLAG_IGNORE_UNKNOWN_CA`, `INTERNET_FLAG_IGNORE_CERT_CN_INVALID`,
  `..._DATE_INVALID`) are turned off one at a time by a verifier that
  wraps webpki's and forgives only those errors; TLS errors become
  WinINet's (`ERROR_INTERNET_INVALID_CA` 12045, `SEC_CERT_CN_INVALID`
  12038, ...).

Every call that waits for the network — `HttpSendRequest`,
`InternetOpenUrl`, `InternetReadFile`, `InternetQueryDataAvailable` —
takes the request's state *out* of the process's handle table, does the
waiting in `slow::blocking` (without the process lock, so the program's
other threads, its UI thread included, keep running), and puts it back.
A handle closed meanwhile is simply not there any more when the call
comes back, and the call reports `ERROR_INTERNET_OPERATION_CANCELLED`.

## Testing it without the internet

The unit tests start servers on `127.0.0.1` in the test process: plain
HTTP ones for the ping (from a 32-bit program through the 32-bit system
call path, and from a 64-bit one), chunked and connection-close bodies,
redirects and proxies; and an HTTPS one (rustls server side, with a
certificate from a test authority committed for the purpose) for TLS —
refused while the authority is unknown, accepted when the program says
it does not mind, accepted when the drive's
`C:\ProgramData\OTW\ca-certificates.crt` trusts it.

For the real stub installer the trick is the proxy. A test cannot listen
on port 443 or change download.mozilla.org's address, but it can be the
user's proxy:

```mermaid
sequenceDiagram
    participant S as stub (InetBgDL, 32-bit)
    participant W as OTW WinINet
    participant P as test proxy (127.0.0.1)
    S->>W: InternetOpenW(PRECONFIG)
    S->>W: InternetOpenUrlW(https://download.mozilla.org/?os=win64..., "Range: bytes=0-")
    W->>P: CONNECT download.mozilla.org:443
    P-->>W: 200 Connection established
    W->>P: TLS handshake (test CA's certificate for download.mozilla.org)
    W->>P: GET /?os=win64&lang=en-US&product=firefox-latest
    P-->>W: 302 Location: https://download-installer.cdn.mozilla.net/...
    W->>P: CONNECT download-installer.cdn.mozilla.net:443, TLS, GET /pub/...
    P-->>W: 200, Content-Length: 96488024, the full installer
    W-->>S: request handle
    S->>W: HttpQueryInfoW(CONTENT_LENGTH | FLAG_NUMBER)
    loop until 0 bytes
        S->>W: InternetReadFile
    end
```

## What it does now

In the headless runner, the stub installer
(`tests/firefox_stub_download.rs`) asks for
`GET /?os=win&lang=en-US&product=firefox-latest`, follows the 302 to the
CDN, and reads the whole `Firefox Setup.exe`: 96,488,024 bytes through
the test proxy and TLS, in about three seconds on the loopback.

On bare metal (a QEMU VM on the test machine, user-mode network, with a
packet capture) the stub, started from the Run dialog and elevated
through the UAC prompt, reaches the real internet:

| TLS connection (SNI)                    | sent    | received          | time   |
|-----------------------------------------|---------|-------------------|--------|
| `download.mozilla.org`                  | 493 B   | 5,680 B           | <1 s   |
| `download-installer.cdn.mozilla.net`    | —       | 85,116,133 B      | 18.5 s |

That is the whole Firefox installer, decrypted by rustls inside OTW's
kernel at about 4.6 MB/s, with portable AES-GCM and no SIMD.

It is not the end of the story. Next the stub checks the downloaded file's
Authenticode signature with `WinVerifyTrust`. OTW's answers
`TRUST_E_NOSIGNATURE`, so the stub says "It looks like Firefox couldn't
be installed" (#141). After that box the stub hangs in the headless
runner, on master as well (#142). Until both are fixed, the real-program
test ends when the proxy has served the whole file, not when the stub
exits.

## What it teaches

* **A soft-float kernel target is a contract, not a detail.** Crates that
  pick SIMD at run time will either refuse to compile for it or compile
  vector islands into code that, by its target's definition, never uses
  vector registers. Look for each
  crate's "force soft" switch before putting cryptography in a kernel.
* **rustls runs without `std`.** The unbuffered API is more work than
  `ClientConnection` (you drive the state machine: encode, transmit,
  read more, decrypt), but it fits a kernel's own sockets exactly.
* **Be the proxy.** To test a program that insists on talking to a fixed
  `https://` host, configure the system's proxy to a local one that opens
  the `CONNECT` tunnels itself; with a test authority trusted on the test
  drive, the program cannot tell.
