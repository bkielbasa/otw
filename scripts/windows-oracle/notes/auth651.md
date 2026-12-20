---
program: auth651.c auth651i.c
issues: [651]
prints: "WinHTTP's and WinINet's NTLM, Negotiate and Digest against a server on its own thread that prints every ..."
kept_as:
  - crates/otw-win32-net/src/win32/inet/testdata/ntlm-windows.txt
---

# auth651: `auth651.c`, `auth651i.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `auth651.c` with `auth651i.c` (`cl auth651.c auth651i.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib`; run plain and as `auth651.exe second`) | WinHTTP's and WinINet's NTLM, Negotiate and Digest against a server on its own thread that prints every request (#651): WinHttpQueryAuthSchemes of challenges in one header and in several; the messages of NTLM with WinHttpSetCredentials, with the USERNAME/PASSWORD options and with default credentials under each WINHTTP_OPTION_AUTOLOGON_POLICY to localhost, 127.0.0.1, the runner's address and its dotted name; Negotiate with no Kerberos; Digest of MD5, MD5-sess, SHA-256, `auth-int` and no `qop`; the scheme chosen among several; names without a domain and user principal names; a challenge without a timestamp; a proxy's 407 for http and CONNECT; WinINet's InternetConnect credentials and INTERNET_OPTION_USERNAME. Runs 50504222517 and 50504752242 (Server 2025, build 26100) | two rounds' messages in `crates/otw-win32-net/src/win32/inet/testdata/ntlm-windows.txt` (replayed by `inet/ntlm_tests.rs`); the Digest headers, the schemes and the policy's answers inline in `inet/digest.rs`, `inet/handshake_tests.rs` and `nt6/winhttp_requests/tests.rs` |
