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
