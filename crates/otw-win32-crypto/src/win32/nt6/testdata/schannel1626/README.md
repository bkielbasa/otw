# SChannel test certificates (#1626)

Made for OTW's tests by `mkpki.sh` (openssl); nothing here is third-party.
`O=OTW Test`, SHA-256:

* `root.der`: "OTW Test TLS Root 1626", self-signed ECDSA P-256 CA,
  2020-2045 (its key was thrown away);
* `ca.der`: "OTW Test TLS CA 1626" under the root (pathlen 0), 2020-2040
  (its key was thrown away);
* `server.der`: "localhost" under the CA (serverAuth, DNS localhost and IP
  127.0.0.1), 2025-2035, with its key `server.key.der` (PKCS #8, a test
  fixture);
* `rsa.der`: a self-signed RSA-2048 "localhost", 2025-2035, with its key
  `rsa.key.der` (PKCS #8, a test fixture).

The probe `scripts/windows-oracle/schan1626.c` met `openssl s_server`s
with these on Windows; the tests in `nt6/schannel_tests.rs` run a rustls
server with them in the test's process and replay
`../schan1626-windows.txt` and `../schan1626-x86-windows.txt`.
