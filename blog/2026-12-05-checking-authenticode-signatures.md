---
title: "WinVerifyTrust for real: checking Authenticode signatures, and which roots a code-signing OS trusts"
date: 2026-12-05
issue: [141]
tags: [firefox, installer, nsis, kernel, testing]
description: "Firefox's stub installer downloads the full installer and then checks its Authenticode signature: WinVerifyTrust, then CRYPT32 to read the signer's name. OTW said TRUST_E_NOSIGNATURE to every file. Now it hashes the PE as Authenticode defines it, verifies the PKCS#7 signer and the chain with webpki, and keeps its own list of 30 code-signing roots as data."
---

Firefox's stub installer (`Firefox Installer.exe`, the 400 KB file
mozilla.org hands Windows users) downloads the real installer, about
85 MB, into `%TEMP%`. Before it runs it, it checks two things:

1. that Windows trusts the file's Authenticode signature
   (`WinVerifyTrust`), and
2. that the signer is the one it expects: the signing certificate's
   display name must be "Mozilla Corporation" and its issuer's must be one
   of the DigiCert code-signing CAs Mozilla uses.

On OTW the download worked (#75), and then the stub said "It looks like
Firefox couldn't be installed. Choose OK to start over." OTW's
`WinVerifyTrust` was a stub that answered `TRUST_E_NOSIGNATURE`
(0x800B0100) for every file, and `CryptQueryObject` failed. To the stub, a
file without a valid signature is a file it must not run.

## What the stub actually calls

The check lives in an NSIS plug-in, `CertCheck`. Tracing its calls in the
headless runner gives the whole flow:

```mermaid
sequenceDiagram
    participant S as stub (NSIS script)
    participant C as CertCheck plug-in (worker thread)
    participant W as WINTRUST
    participant K as CRYPT32
    S->>C: CheckPETrustAndInfoAsync(path, "Mozilla Corporation", "DigiCert ...")
    C->>W: WinVerifyTrust(NULL, WINTRUST_ACTION_GENERIC_VERIFY_V2, WTD_CHOICE_FILE, WTD_UI_NONE)
    W-->>C: 0 (ERROR_SUCCESS)
    C->>K: CryptQueryObject(CERT_QUERY_OBJECT_FILE, path, PKCS7_SIGNED_EMBED)
    K-->>C: HCERTSTORE + HCRYPTMSG
    C->>K: CryptMsgGetParam(CMSG_SIGNER_INFO_PARAM) (size, then data)
    K-->>C: CMSG_SIGNER_INFO (Issuer, SerialNumber)
    C->>K: CertFindCertificateInStore(CERT_FIND_SUBJECT_CERT, CERT_INFO{Issuer, Serial})
    K-->>C: PCCERT_CONTEXT
    C->>K: CertGetNameStringW(SIMPLE_DISPLAY_TYPE, 0) and (.., CERT_NAME_ISSUER_FLAG)
    K-->>C: "Mozilla Corporation", "DigiCert Trusted G4 Code Signing RSA4096 SHA384 2021 CA1"
    loop every 200 ms, up to 30 s
        S->>C: GetStatus
    end
    C-->>S: trusted, names match
    S->>S: Exec download.exe /LaunchedFromStub /INI=config.ini
```

So a stub that always says "yes" would not be enough: CertCheck reads the
signer back out of the file and compares names. And a `WinVerifyTrust`
that always says yes would be worse than the old stub that always said no:
every program OTW runs could then claim to be signed by anyone.

## What an Authenticode signature is

A signed PE has a *certificate table*, pointed at by data directory 4
(`IMAGE_DIRECTORY_ENTRY_SECURITY`). Unlike every other directory, its
"RVA" is a file offset: the table is not mapped, it is appended after the
last section. It holds `WIN_CERTIFICATE` entries; type 2 is a PKCS#7
`SignedData`. Its content is not the file but an `SpcIndirectDataContent`
(OID 1.3.6.1.4.1.311.2.1.4) that names a hash algorithm and a digest: the
*Authenticode image digest*.

That digest is over the file minus the parts the signature itself changes:

```
 file offset
 0            +-------------------------------+
              | DOS header, PE header         |  hashed
 opt+64       | CheckSum (4 bytes)            |  SKIPPED: the checksum covers the signature
              | ... rest of optional header   |  hashed
 opt+96/112   |   + 4*8: Security dir entry   |  SKIPPED: 8 bytes (PE32 / PE32+)
              | section headers, sections     |  hashed
              | anything after the sections   |  hashed (e.g. 7-Zip SFX payload)
 cert table   +-------------------------------+
              | WIN_CERTIFICATE (PKCS#7)      |  SKIPPED
              +-------------------------------+
```

The optional header's data directories start at offset 96 in a PE32 and
112 in a PE32+, so the security entry is at +128 or +144. Firefox's
`Setup.exe` is a 7-Zip self-extractor whose archive is appended after the
last section, which is why the digest must cover "everything up to the
certificate table", not "the sections".

Then the usual CMS checks:

* the signer's signed attributes carry a `messageDigest` that must equal
  the hash of the `SpcIndirectDataContent`'s contents;
* the signature is over the DER of the signed attributes, but re-tagged:
  in the message they are `[0] IMPLICIT`, for the signature they are hashed
  as a `SET OF` (tag 0x31 instead of 0xA0);
* the signer certificate (found by issuer and serial number among the
  certificates in the message) must chain to a trusted root, with the
  code-signing extended key usage (1.3.6.1.5.5.7.3.3);
* "when" is the time stamp if there is one: either a PKCS#9
  countersignature (1.2.840.113549.1.9.6) or an RFC 3161 time-stamp token
  (1.3.6.1.4.1.311.3.3.1). A signature made while the certificate was
  valid stays valid after the certificate expires; that is the whole point
  of time-stamping, and Mozilla's 2021 certificate relies on it.

## Reusing what OTW already had

OTW's kernel got TLS for #75: rustls, `rustls-webpki` and the RustCrypto
primitives, all `no_std`. A code-signing chain is a TLS chain with a
different key usage, so `wintrust` uses the same pieces:

* a small DER reader (`src/win32/trust/der.rs`) and PKCS#7 parser
  (`pkcs7.rs`) for what webpki does not parse: the SignedData, the signer
  info, the attributes, names for `CertGetNameString`;
* `webpki::EndEntityCert::verify_for_usage` with
  `KeyUsage::required(codeSigning)` for the chain, with the time stamp's
  time as "now";
* `EndEntityCert::verify_signature` with the RustCrypto algorithms for the
  signer's signature over the signed attributes (RSA PKCS#1 v1.5 and ECDSA,
  SHA-1 to SHA-512).

Windows' error codes map onto webpki's errors: an unknown issuer is
`CERT_E_UNTRUSTEDROOT`, an expired certificate `CERT_E_EXPIRED`, a
missing key usage `CERT_E_WRONG_USAGE`, a mismatching digest
`TRUST_E_BAD_DIGEST`, a bad signature `TRUST_E_CERT_SIGNATURE` or
`NTE_BAD_SIGNATURE`, an unsigned file `TRUST_E_NOSIGNATURE`.

## Which roots does an OS trust for code?

Windows keeps its roots in the registry and fetches more from Windows
Update on demand. OTW has neither, and the Mozilla CA list it uses for TLS
(`webpki-roots`) is for servers only: Mozilla does not vet CAs for code
signing, and DigiCert Trusted Root G4, which Firefox's signature chains to,
is in it only by coincidence.

So OTW keeps its own list, as data: `src/win32/trust/roots.pem`, 30
self-signed roots, each with a comment giving its subject and SHA-1
thumbprint (checked against the published values). They are the roots
that sign the code people install on Windows today: Microsoft's own
(Root 2010 and 2011, the 2017 RSA and ECC roots, Identity Verification
2020), DigiCert (Assured ID, Global, High Assurance EV, Trusted Root G4
and the G2/G3 roots), Sectigo (AAA Certificate Services, USERTrust RSA
and ECC, COMODO RSA), GlobalSign (Code Signing Root R45, R3, R6),
Entrust, Certum, SSL.com, Go Daddy, Starfield and IdenTrust. A machine
owner can add more in `C:\ProgramData\OTW\code-signing-roots.crt`.

## Testing without anyone's key

Unit tests cannot use Firefox's installer: it is not distributed with
OTW, and is 85 MB. Instead the repository holds tiny PEs of OTW's own
(a few hundred bytes, made by a Python script), signed with
`osslsigncode` by a test PKI: a root, a code-signing CA, a signer, a
time-stamping authority. The root certificate is committed and installed
only in tests; the private keys are not committed.

| test file | what it pins |
|---|---|
| `signed32.exe`, `signed64.exe` | PE32 and PE32+ digests (the security entry moves) |
| `ecdsa64.exe` | ECDSA P-256 with SHA-384 |
| one byte of code changed | `TRUST_E_BAD_DIGEST` |
| checksum changed | still valid: the checksum is not hashed |
| a signature byte changed | `NTE_BAD_SIGNATURE` |
| `expired32.exe` | `CERT_E_EXPIRED` (no time stamp) |
| `server32.exe` | `CERT_E_WRONG_USAGE` (a TLS server certificate) |
| real roots only | `CERT_E_UNTRUSTEDROOT` |

And the CertCheck flow itself is a unit test, for x86 and x64 struct
layouts (`CERT_INFO` is 112 bytes on x86, 208 on x64: the nested
`CRYPT_INTEGER_BLOB`s and `CERT_NAME_BLOB`s are 8-byte aligned there, which
the first version of the layout code got wrong by 8 bytes).

## The real thing

With the real stub, the real download through a local proxy, and
`OTW_TRACE_TRUST=1`:

```
[wintrust] C:\TEMP\nsr0337.TMP\download.exe: signed by "Mozilla Corporation", time stamp Some(1795032130)
```

The chain in that file is Mozilla Corporation (RSA-4096) to "DigiCert
Trusted G4 Code Signing RSA4096 SHA384 2021 CA1" to DigiCert Trusted Root
G4. The message also carries a cross-certificate from DigiCert Assured ID
Root CA and a self-signed `CN=Dummy` certificate that Mozilla's build adds
after signing; the chain builder has to ignore both. The time stamp is a
legacy PKCS#9 countersignature by DigiCert's 2026 time-stamp responder.

The stub then wrote `config.ini` and ran `download.exe /LaunchedFromStub`,
which installed Firefox. In the headless runner that takes a while: the
7-Zip extraction of `Setup.exe` took about four minutes under the
emulator, longer than the 240 s the stub waits for `install.log` to
appear, so the headless test checks the installation on disk rather than
the stub's verdict.

On bare metal (a QEMU VM booting OTW, real internet, the stub started from
the Run dialog and elevated through the UAC prompt) the whole thing takes
under three minutes. The kernel's process log tells the story:

```
process 0x1028 starts alongside 0x101c: "...\7zS400B5CF0\.\setup-stub.exe" /UAC:201000 /NCRC
process 0x1038 starts alongside 0x1028: "...\nsgA95E.TMP\download.exe" /LaunchedFromStub /INI=...\config.ini
process 0x104c starts alongside 0x1038: .\setup.exe /LaunchedFromStub /INI=...\config.ini
process 0x1054 starts alongside 0x104c: "...\Mozilla Firefox\maintenanceservice_installer.exe"
...\download.exe ran 13169 ms, 152933 system calls, 4 threads
process 0x106c starts alongside 0x101c: "...\Mozilla Firefox\firefox.exe" -first-startup
Firefox Installer.exe exited with 0
```

`download.exe` starting at all means `WinVerifyTrust` and the name checks
passed; `firefox.exe -first-startup` is the stub's "launch the app" step,
which it takes only after it has seen `install.log` appear. A Firefox icon
is on the desktop. (That `firefox.exe` then fails to load on bare metal is
a separate loader problem, #146.)

## One more user: the UAC prompt

The same check answers a question OTW's User Account Control prompt used
to leave open. The bare-metal run's prompt said "Verified publisher:
Unknown" for Mozilla's stub, because OTW checked no signatures. The prompt
now shows the signer's name when the program's signature checks out, and
"Unknown" when it is unsigned or does not verify, as Windows does.

## What it teaches

* "Trust" APIs are two APIs: the verdict (`WinVerifyTrust`) and the
  identity (CRYPT32). Installers that check signatures usually want both,
  and the second needs the same parsed message as the first.
* The Authenticode digest is defined by what it skips. Get one offset
  wrong (PE32 versus PE32+) and every 64-bit file fails.
* A root store is policy. Committing it as a readable list, one comment
  per root, makes the policy reviewable.
