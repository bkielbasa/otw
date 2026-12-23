# Certificate-chain test certificates (#1610)

Made for OTW's tests by `mkchain.sh` (openssl); nothing here is
third-party, and no key was kept. All RSA-2048, SHA-256, `O=OTW Test`:

* `root.der`: "OTW Test Chain Root 1610", self-signed CA, 2020-2045;
* `ca.der`: "OTW Test Chain CA 1610" under the root (pathlen 0), 2020-2040;
* leaves under the CA, each with its name as CN and DNS name:
  `server.der` (serverAuth, 2025-2035), `client.der` (clientAuth only),
  `expired.der` (2019-2021), `future.der` (2030-2035), `noeku.der` (no
  extended key usage);
* `orphan.der`: a leaf of "OTW Test Missing CA 1610", a CA not kept;
* `self.der`: a self-signed leaf, "self.otw.test" (no CA);
* `badsig.der`: `server.der` with its signature's last byte changed.

Windows' answers for chains of these (`scripts/windows-oracle/chain1610.c`,
at 2026-07-01 00:00 UTC) are kept in `../chain1610-windows.txt`, which the
tests in `nt6/chain_tests.rs` replay.
