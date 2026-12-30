# Authenticode test files

Made for OTW's tests (#141); nothing here is third-party.

* `test-root.pem`: the test root ("OTW Test Code Signing Root"). Its key
  was not kept.
* `*.exe`: a small PE32 (`*32.exe`) and PE32+ (`*64.exe`), not meant to
  run, written by `mkpe.py` and signed with osslsigncode 2.13 (`sign.sh`)
  by certificates of a test CA under that root (`mkpki.sh`):
  * `signed32.exe`, `signed64.exe`: "OTW Test Signer" (RSA, SHA-256);
  * `ecdsa64.exe`: "OTW Test ECDSA Signer" (P-256, SHA-384);
  * `expired32.exe`: a signer valid 2020-2021, without a time stamp;
  * `server32.exe`: a certificate for TLS servers, not code signing.

* `chains/` (#2969): a second test authority, "OTW Test Root 2"
  (`chains/test-root2.pem`; no key was kept), whose certificates carry
  their usages the way real publishers' do, and the ones that must be
  refused; all by `mkchains.sh` (osslsigncode 2.13, with its built-in
  time stamper):
  * `publisher64.exe`: "OTW Test Publisher" (code signing and a usage of
    its own) under a CA without extendedKeyUsage;
  * `plain-leaf32.exe`: a signer without extendedKeyUsage;
  * `under-server32.exe`: a signer for code signing under a CA for TLS
    servers only;
  * `past32.exe`: a signer valid in 2020 only, no time stamp;
  * `past-stamped32.exe`: the same with an RFC 3161 time stamp of
    2020-06-01, its stamper under a CA without extendedKeyUsage;
  * `past-stamped-under-code32.exe`: the same, the stamper under a CA
    for code signing only.

For CryptoAPI's signature check (#148), as Firefox's updater does it:

* `test-mar.der`: a self-signed test certificate, "OTW Test MAR Signer"
  (RSA-4096, as Mozilla's MAR keys); its key was not kept.
* `signed.mar`: a small MAR (Mozilla ARchive, Firefox's update format)
  that key signed (RSA PKCS#1 v1.5, SHA-384). `python3 mkmar.py .` makes
  both again, with a new key (the tests read them, they pin no digest).

To make the `*.exe` files again, in a scratch folder: `python3 mkpe.py plain32.exe 32`,
`python3 mkpe.py plain64.exe 64`, `bash mkpki.sh`, `bash sign.sh` (needs
osslsigncode), then copy `signed/*.exe` and `pki/root.pem` (as
`test-root.pem`) here. New keys make new files: update the digests the
tests pin (osslsigncode's "Current message digest").
