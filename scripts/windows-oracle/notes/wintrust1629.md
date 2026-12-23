---
program: wintrust1629.c
issues: [1629]
prints: "the sizes and field offsets of CMSG_SIGNER_INFO, CRYPT_ATTRIBUTE(S), CERT_INFO, CERT_CONTEXT, CRYPT_PROVIDER_DATA/SGNR/CERT and the WINTRUST structures in a 32- and a 64-bit process; CryptMsgGetParam(CMSG_SIGNER_INFO_PARAM)'s buffer for signed32.exe (each attribute's offset, OID, values); WinVerifyTrust's kept provider data and its chain's stride"
kept_as:
  - crates/otw-win32-crypto/src/win32/nt6/testdata/wintrust1629-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/wintrust1629-x86-windows.txt
---

# wintrust1629: `wintrust1629.c`

The structures CryptMsgGetParam and WinVerifyTrust's provider data give a
program, in its own bitness (#1629). Built 32- and 64-bit (workflow
`wintrust1629.yml`, `arch: [x86, x64]`), run from `scripts/windows-oracle`
as `wintrust1629.exe SIGNEDPE` with
`crates/otw-win32-crypto/src/win32/trust/testdata/signed32.exe` (signed by
OTW's own test CA, so WinVerifyTrust answers CERT_E_UNTRUSTEDROOT but keeps
the signer and its chain).

Runs (Windows Server 2025, branch `ci-1629`, deleted after): 51326036877,
kept: `wintrust1629-windows.txt` (x64) and `wintrust1629-x86-windows.txt`.

What Windows does:

- 32-bit: CRYPT_ATTRIBUTE is 12 bytes, CRYPT_ATTR_BLOB 8, CMSG_SIGNER_INFO
  68, CERT_INFO 112, CERT_CONTEXT 20, CRYPT_PROVIDER_DATA 136,
  CRYPT_PROVIDER_SGNR 44, CRYPT_PROVIDER_CERT 60 (64-bit: 24, 16, 136,
  208, 40, 240, 64, 88).
- CryptMsgGetParam(CMSG_SIGNER_INFO_PARAM) of signed32.exe's signer: 768
  bytes (32-bit), 928 (64-bit); its five authenticated attributes
  (content type, signing time, SpcStatementType, SpcSpOpusInfo, message
  digest: the file's order) an
  array with no gaps: rgAttr[i] at rgAttr + 12 i (24 i), each OID text and
  value after the array.
- WinVerifyTrust's kept data: cbStruct 136 / 240, the signer's 44 / 64,
  its chain's CRYPT_PROVIDER_CERTs back to back (the second at 60 / 88).

Replayed by `nt6/wintrust.rs`'s tests (sizes and offsets of every
structure OTW builds; the signer's attributes; the kept chain).
