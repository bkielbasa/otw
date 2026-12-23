---
program: chain1610.c
issues: [1610]
prints: "CertGetCertificateChain's chain contexts (sizes, offsets, each element's TrustStatus, revocation info, usages, which store its context is in) for good, untrusted, partial, expired, not yet valid, self-signed, badly signed, wrong-usage and differently identified chains, with revocation flags, through the default engine, LocalMachine\\Root and an exclusive root store; CertVerifyCertificateChainPolicy BASE and SSL with their flags and checks; bad arguments; CertSaveStore, CertAddCertificateLinkToStore, CertCreateCertificateContext, CryptHashPublicKeyInfo; the CryptCATAdmin functions"
kept_as:
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-x86-windows.txt
---

# chain1610: `chain1610.c`

Certificate chains, stores and catalog hashes (#1610), with test
certificates made for it by
`crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610/mkchain.sh` (no
key kept). Built 32- and 64-bit (workflow `chain1610.yml`, a matrix of
`arch: [x86, x64]`), run from `scripts/windows-oracle` as
`chain1610.exe CERTFOLDER SIGNEDPE` (the certificates' folder and
`crates/otw-win32-crypto/src/win32/trust/testdata/signed32.exe`). Chains
are built at 2026-07-01 00:00 UTC (`pTime`) but for the `-now` cases. The
test root is trusted for the run by adding it to LocalMachine\Root (the
runner is an administrator; it is deleted at the end) or through a chain
engine whose hExclusiveRoot holds it.

Runs (Windows Server 2025, branch `ci-1610`, deleted after): 51309917367
(did not build: CERT_CHAIN_PARA's extra fields need
CERT_CHAIN_PARA_HAS_EXTRA_FIELDS), 51310378172 (round 1, 64-bit only),
51311206115 (round 2: more certificates and policy flags; new test
certificates, so round 1's answers are not kept) and 51311815319 (the same
answers as 51311206115, stdout unbuffered). The 32-bit probe stops in its
own teardown after CryptHashPublicKeyInfo (its answers up to there are the
64-bit ones but for the sizes); the cause was not chased.

What it settled:

- the structures' sizes and offsets in 32- and 64-bit processes;
- an element's info: HAS_KEY_MATCH_ISSUER (an authority key identifier),
  HAS_EXACT_MATCH_ISSUER (issuer and serial number), HAS_NAME_MATCH_ISSUER
  (none), whether or not the issuer was found; HAS_PREFERRED_ISSUER once a
  good issuer is found; a self-signed top 0x10a; IS_FROM_EXCLUSIVE_TRUST_STORE
  on a root from an exclusive store; the chain's info HAS_PREFERRED_ISSUER
  when every element has it;
- errors: IS_NOT_TIME_VALID on the element, IS_NOT_VALID_FOR_USAGE on the
  end only, IS_UNTRUSTED_ROOT on the self-signed top, a bad signature on
  the element signed (its issuer kept), IS_PARTIAL_CHAIN on the chain only;
  revocation without a CRL: REVOCATION_STATUS_UNKNOWN with
  CRYPT_E_NO_REVOCATION_CHECK, or with IS_OFFLINE_REVOCATION and
  CRYPT_E_REVOCATION_OFFLINE when the chain is not trusted; which elements
  END_CERT, CHAIN and CHAIN_EXCLUDE_ROOT check;
- pIssuanceUsage empty but for a self-signed top, pApplicationUsage the
  EKUs (null for any), dwCreateFlags the flags given, the end element's
  context the one given, the last error CRYPT_E_NOT_FOUND after a chain;
- the policies' order (signature, root or partial chain, usage, time, the
  SSL name, revocation), codes, element indexes and the flags and checks
  that leave each out;
- CertSaveStore's serialized and PKCS #7 forms (the newest certificate
  first, a SHA-1 property for certificates added other than with
  CERT_STORE_ADD_ALWAYS, a PKCS #7's size asked 4 more than it takes),
  links, CertCreateCertificateContext's errors and store,
  CryptHashPublicKeyInfo (MD5 when no algorithm is named);
- CryptCATAdmin*: a text file's hash is the hash of its bytes, a PE's its
  Authenticode digest; no catalog holds it (ERROR_NOT_FOUND), and the
  errors for bad handles and buffers.

Kept as `crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-windows.txt`
(64-bit, run 51311815319) and `chain1610-x86-windows.txt` (32-bit), which
`crates/otw-win32-crypto/src/win32/nt6/chain_tests.rs` replays line by
line.
