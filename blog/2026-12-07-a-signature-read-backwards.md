---
title: "A signature read backwards: CryptoAPI's byte order and Firefox's update check"
date: 2026-12-07
issue: [148, 157]
tags: [firefox, advapi32, testing]
description: "Firefox's updater checks an update's signature with the old CryptoAPI, and turns the signature around before it asks: CryptoAPI keeps big numbers least significant byte first. OTW now imports a certificate's RSA key, hashes with SHA-384 and checks the signature, and the real updater accepted Mozilla's real signature on a 12 MB update."
---

Firefox updates itself in two steps. The browser downloads an update
archive, a MAR (Mozilla ARchive), into the user's profile area, and then
starts `updater.exe` to apply it, or to *stage* it: patch a copy of the
program in `Program Files\Mozilla Firefox\updated` while the browser keeps
running, so the next start only has to swap folders. Before the updater
touches a single file it checks the archive's signature against the
certificates compiled into it. A MAR that does not verify is refused.

## The symptom

OTW's Firefox start test (`tests/firefox_start.rs`) runs Firefox for
150 seconds in the headless runner with missing functions stubbed and
reported. Since Authenticode landed (#141) the report had one line:

```
[process] updater.exe starts as process 0x1578 alongside 0x1: "C:\Program Files\Mozilla Firefox\updater.exe" 3 "C:\WINDOWS\Application Data\Mozilla-...\updates\308046B0AF4A39CB\updates\0" "C:\Program Files\Mozilla Firefox" ...
[stub] updater.exe ended; functions OTW lacks that it called (stubbed): 1
    updater.exe CRYPT32.dll!CryptImportPublicKeyInfo
[process] updater.exe (process 0x1578) exited with 0x1
```

Two things in there are worth a second look. First, a fresh profile on
a fresh drive had an update to stage at all: Firefox 161.0 asked Mozilla's
update server, got 161.0.1, and downloaded a 12,566,848-byte partial MAR
within the test's first minutes. Second, the updater got as far as
`CryptImportPublicKeyInfo`, which means the archive opened and
`CryptQueryObject` (#141) had handed it Mozilla's signing certificate.
The next step, making a key of that certificate, was missing, so the
check failed and the updater exited 1, as it would on Windows for a
forged MAR.

## What the updater calls

Mozilla's `modules/libmar/verify` has one small file of CryptoAPI glue,
`cryptox.c`, and the walk over the archive in `mar_verify.c`. The calls
`updater.exe` imports are exactly those (`CryptAcquireContextA`,
`CryptQueryObject`, `CryptImportPublicKeyInfo`, `CryptCreateHash`,
`CryptHashData`, `CryptVerifySignatureA`, `CryptDestroyKey`,
`CryptDestroyHash`, `CryptReleaseContext`):

```mermaid
sequenceDiagram
    participant U as updater.exe (mar_verify.c / cryptox.c)
    participant A as ADVAPI32 (OTW cryptapi)
    participant C as CRYPT32 (OTW)
    U->>A: CryptAcquireContextA(PROV_RSA_AES, CRYPT_VERIFYCONTEXT)
    U->>C: CryptQueryObject(BLOB, CONTENT_FLAG_CERT) -> CERT_CONTEXT
    U->>C: CryptImportPublicKeyInfo(&ctx->pCertInfo->SubjectPublicKeyInfo)
    C-->>U: HCRYPTKEY (RSA-4096)
    U->>A: CryptCreateHash(CALG_SHA_384)
    loop header, then every signature's id and length, then the rest
        U->>A: CryptHashData(chunk)
    end
    Note over U: reverse the signature bytes
    U->>A: CryptVerifySignatureA(hash, reversed sig, 512, key, NULL, 0)
    A-->>U: TRUE / NTE_BAD_SIGNATURE
    U->>A: CryptDestroyHash, CryptDestroyKey, CryptReleaseContext
```

What is signed is the whole file with the signatures' own bytes left out.
`mar_verify.c` hashes the 20-byte header (`MAR1`, the index offset, the
file size, the signature count), then for each signature its algorithm id
and length but not its bytes, then everything after the signature block
in 4 KB reads:

| bytes | field | hashed |
|---|---|---|
| 0..4 | `"MAR1"` | yes |
| 4..8 | offset of the index | yes |
| 8..16 | size of the file | yes |
| 16..20 | number of signatures | yes |
| 20..24 | algorithm (2 = RSA-PKCS1-SHA384) | yes |
| 24..28 | signature length (512) | yes |
| 28..540 | the signature | **no** |
| 540.. | product block, files, index | yes |

## The byte order

The interesting line in `cryptox.c` is the one before
`CryptVerifySignature`:

```c
/* Windows APIs expect the bytes in the signature to be in little-endian
 * order, but we write the signature in big-endian order. */
for (i = 0; i < signatureLen; i++)
    signatureReversed[i] = signature[signatureLen - 1 - i];
```

An RSA signature is a number smaller than the modulus. PKCS#1, openssl,
and the MAR file write it as a big-endian octet string. CryptoAPI dates
from the time of `PUBLICKEYBLOB`, where the modulus is stored as an x86
integer, least significant byte first, and its signature functions keep
that: `CryptSignHash` writes a signature little-endian and
`CryptVerifySignature` reads one that way. Every program that verifies
something signed elsewhere through CryptoAPI has a reversal loop like
this one.

So OTW's `CryptVerifySignature` has to turn the bytes around once more
before it hands them to RustCrypto's `rsa` (which, like PKCS#1, reads
big-endian):

```mermaid
flowchart LR
    F["MAR file: sig big-endian<br/>0x5d 0x91 ... 0x0c"] -->|updater reverses| L["CryptVerifySignature argument:<br/>0x0c ... 0x91 0x5d"]
    L -->|OTW reverses| B["rsa::RsaPublicKey::verify:<br/>0x5d 0x91 ... 0x0c"]
    B --> P["s^e mod n = 00 01 FF..FF 00 || DigestInfo(SHA-384) || hash"]
```

Get either reversal wrong and the check fails for every signature, which
looks exactly like a forged update: the updater says nothing more than
"signature verify failed", the update is never applied, Firefox tries
again another day. The unit test pins both directions: the test MAR's
signature reversed verifies, the same bytes in file order are refused
with `NTE_BAD_SIGNATURE`.

The rest is bookkeeping. `CryptImportPublicKeyInfo` reads a
`CERT_PUBLIC_KEY_INFO` (an OID string pointer, a parameters blob, the key
bits as a `CRYPT_BIT_STRING`, all in the process's pointer size), checks
for `szOID_RSA_RSA` (`1.2.840.113549.1.1.1`) and parses the DER
`RSAPublicKey { modulus, publicExponent }`. `CryptVerifySignature` takes
the hash's value (finishing the hash), puts the DigestInfo prefix of the
hash's algorithm before it (`30 41 30 0d 06 09 60 86 48 01 65 03 04 02 02
05 00 04 30` for SHA-384), and checks PKCS#1 v1.5 padding, requiring the
signature to be exactly as long as the modulus as rsaenh does. SHA-384 and
SHA-512 come from the `sha2` crate already in the tree for Authenticode.

## Testing it without Mozilla's key

The updater only trusts Mozilla's release certificates, so a test cannot
sign a MAR the real `updater.exe` will accept. The unit tests do the next
best thing: `trust/testdata/mkmar.py` makes a 4096-bit key in a temporary
folder, a self-signed certificate for it, and a small MAR laid out as
libmar writes one, signed over the same bytes `mar_verify.c` hashes; the
key is thrown away. A Rust copy of `mar_verify_extracted_signatures` then
makes the updater's calls through OTW's real dispatch, once as a 64-bit
process and once as a 32-bit one (the structures' layouts differ): it
verifies, and flipping one bit of a file in the archive, of the index, of
the header or of the signature itself makes `CryptVerifySignatureA` fail
with `NTE_BAD_SIGNATURE`.

The real program then confirmed it: in a long headless run the updater
took Mozilla's 161.0 to 161.0.1 partial MAR, verified Mozilla's signature
and went on to `PREPARE PATCH` and `EXECUTE PATCH` for every file, which
it only does after the check passed.

## What came after

Staging did not finish. Patching `xul.dll`, by far the largest file, the
updater wrote `failed: 12`, its `BSPATCH_MEM_ERROR`: an allocation for
the patched file failed in OTW. That is #157. It fails safe: nothing is
swapped in, Firefox keeps running the old version.

It also changes what the Firefox start test watches. Before, the updater
exited within seconds of starting; now it runs for minutes patching
files on the test's own copy of the program folder. The test lets it:
it is what Firefox does on Windows, it touches nothing outside the test's
drive, and an updater that ends during the run reports the functions it
needed like any other process.

## What it teaches

* CryptoAPI's numbers are little-endian, signatures included, while every
  format around them (PKCS#1, X.509, openssl's output, Mozilla's MAR) is
  big-endian. A verifier that skips a reversal fails every signature,
  and to the program that is indistinguishable from an attack.
* A "missing function" on a security path rarely crashes anything: the
  program takes the failure as a bad signature and quietly does less.
  The stub report is what showed it.
* Test keys can be made by the test's generator and thrown away: commit
  the certificate and the signed file, never the private key.
