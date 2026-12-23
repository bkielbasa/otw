---
program: chain1610.c
issues: [1610, 1627, 1655, 1685, 1718, 1628, 1746, 1686]
prints: "CertGetCertificateChain's chain contexts (sizes, offsets, each element's TrustStatus, revocation info, usages, which store its context is in) for good, untrusted, partial, expired, not yet valid, self-signed, badly signed, wrong-usage and differently identified chains, with revocation flags, through the default engine, LocalMachine\\Root and an exclusive root store; CertVerifyCertificateChainPolicy BASE and SSL with their flags and checks; bad arguments; CertSaveStore, CertAddCertificateLinkToStore, CertCreateCertificateContext, CryptHashPublicKeyInfo; the CryptCATAdmin functions; round r1655: live public servers' chains to their roots, the ROOT store opened each way and searched, a root's own chain, and a CA cross-signed by an untrusted root; round r1685: CertGetEnhancedKeyUsage and the usage property, CertGetValidUsages, the system stores a browser's root scan opens, the roots' usages and chains, chains under usage properties; round r1746: a certificate's key properties, CryptAcquireCertificatePrivateKey, CertFindChainInStore's key filter, the MY stores; round r1686: each element's issuance usages for chains of certificates with and without certificate policies, anyPolicy, a policy mapping and policy constraints"
kept_as:
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1655-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1685-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1685-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1718-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1718-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1718b-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1718b-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1746-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1746-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1686-windows.txt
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

## Round r1655 (#1627, #1655)

Added at the end of the probe (`public_roots`, `cross_cases`; the probe
links winhttp.lib now). Runs on branch `ci-1655` (deleted after):
51337919983 (the public chains and the ROOT store) and 51340554685 (the
same, and the cross-signed CA of `testdata/chain1610/mkcross.sh`); what
came before in the output is the same as run 51311815319's. The 32-bit
probe still stops before it. What it settled:

- a public server's chain (letsencrypt.org, github.com, www.digicert.com,
  www.google.com, built now with the certificates the server sent) ends at
  a self-signed root that the ROOT store holds: 3 to 5 elements, the root
  0x10c (no authority key identifier) or 0x10a, error 0, the chain's info
  0x100; BASE and SSL (with the host's name) OK. Windows follows the
  cross-signed intermediates the server sent (Let's Encrypt's to ISRG Root
  X1; Google's and DigiCert's to GlobalSign Root CA and DigiCert Global
  Root CA, roots Mozilla's list no longer has);
- the elements' application usages are narrowed by the root's own usages
  (a property of each root in Windows' ROOT store, #1685) and their
  issuance usages are the certificates' policies (#1686); neither is OTW's;
- the ROOT store holds the same certificates (554 on the runner) for
  CurrentUser and LocalMachine, CertOpenSystemStore("ROOT") and an ANSI
  "ROOT"; CA is another store (3); a root found by subject name and by its
  SHA-1 is in the store it was found in; ISRG Root X1 alone is a chain of
  one element 0x10c, trusted;
- a CA given both under a trusted root and cross-signed by an untrusted
  one, in either order: the chain ends at the trusted root; with neither
  root trusted, at the untrusted root that was given rather than short of
  the one that was not; the cross-signed CA alone stops short (partial).

Kept as `crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1655-windows.txt`
(64-bit, run 51340554685, from `roots user` on; no certificate of the
servers is kept, only what Windows printed).

## Round r1685 (#1685)

Run alone (`chain1610.exe CERTFOLDER SIGNEDPE r1685`, a second command
of the workflow), so that the 32-bit probe gets to it. Run 51348704880 on
branch `ci-1685` (deleted after), both bitnesses. What it settled:

- CertGetEnhancedKeyUsage with flags 0 (or 6) gives the extension's
  usages that the property names, either one when the other is missing,
  and none when neither is there: TRUE, cUsageIdentifier 0 and
  CRYPT_E_NOT_FOUND (good for all uses); the last error is
  CRYPT_E_NOT_FOUND whenever there is no property, 0 when there is (an
  empty property, or lists sharing nothing: no usage, error 0, good for
  none). The block is packed (structure, pointers, text); a NULL buffer
  gets the size, a short one ERROR_MORE_DATA with the size, a big one the
  block with the size left as given. Flag 2 (extension only) or 4
  (property only) decodes as CryptDecodeObject does: each text at an
  8-byte boundary, the size rounded to 8 and written back; missing:
  FALSE, CRYPT_E_NOT_FOUND, the size untouched; a short buffer is written
  to (what is not settled). Other flags: ERROR_INVALID_PARAMETER. A
  property that is no SEQUENCE OF OID: flags 4 CRYPT_E_ASN1_BADTAG; flags
  0 as none, the size query's last error the decoder's;
- CertSetEnhancedKeyUsage keeps the DER (an empty list `3000`), NULL
  removes it with the last error left; CertAddEnhancedKeyUsageIdentifier
  puts an OID first unless it is there; CertRemoveEnhancedKeyUsageIdentifier
  takes it out and removes the property with the last one;
  CertGetValidUsages intersects the certificates' usages (flags 0), -1 and
  size 0 when all are good for all, the OID pointers then the packed text;
- the system stores a browser's scan opens, read-only and existing only:
  through the registry provider, the machine's ROOT has the roots (535),
  the user's ROOT, group policy's and the enterprise's are empty, the user
  group policy's ROOT, the current service's stores and some AuthRoots
  are not there (ERROR_FILE_NOT_FOUND), the users' location wants a SID
  (E_INVALIDARG); through the system provider, ROOT has the roots (554)
  for the user, the machine and the service;
- the roots' usages: 47 of the 554 have the property client and server
  authentication (ISRG Root X1 among them), 26 server authentication
  alone, 11 none at all (good for all); their own chains for server
  authentication take 125-157 ms for 535-554 roots;
- a root's usage property narrows every element's application usages
  and marks each element that leaves out the usage asked for
  IS_NOT_VALID_FOR_USAGE; a leaf's or a CA's property narrows it and
  those below; a property removed is any usage again.

Kept as `crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1685-windows.txt`
and `chain1610-r1685-x86-windows.txt`: all but the scan's tallies of
usage lists and chains (Microsoft's per-root data; the lists counted
above are kept) and the timings.

## Round r1718 (#1718, #1628)

Run alone (`chain1610.exe CERTFOLDER SIGNEDPE r1718`, at the end of the
file; the probe starts itself again with `r1718child` as another
process). Runs on branch `ci-1718` (deleted after), both bitnesses:
51380707289 (everything up to the messages; CryptMsgUpdate of a NULL
message ended the process, the call was taken out) and 51381398332 (with
`R1718_TAIL` set: CertFindChainInStore again, the policies, the user's
ROOT). What it settled:

- a root added to LocalMachine\Root (CertAddCertificateContextToStore,
  CertAddEncodedCertificateToStore) is trusted at once by the default
  engine, after its store is closed and in another process, and no more
  once deleted; a store handle lists what was there when it was opened and
  what it changed itself (one opened before the add does not list it, one
  that listed it still does after another handle deleted it); the user's
  system ROOT takes in the machine's, the user's registry ROOT does not,
  the machine's does not take in the user's;
- it is kept as `HKLM\SOFTWARE\Microsoft\SystemCertificates\ROOT\Certificates\<SHA-1>`
  with a REG_BINARY `Blob`: serialized elements, the SHA-1 hash property
  then the certificate for a plain add (more cached properties once chains
  used it, a friendly name set is written through); a Blob written there
  by hand is trusted at once and listed by a store opened after;
- a certificate in LocalMachine\Disallowed is revoked and explicitly
  distrusted (0x04000004): a CA or the end there ends the chain (partial,
  its info 0), a root there is still the top (0x04000024, info 0x10a);
  BASE and SSL answer CRYPT_E_REVOKED at that element;
- a store a program names is not there with CERT_STORE_OPEN_EXISTING_FLAG
  (ERROR_FILE_NOT_FOUND), made without it (a key with Certificates, CRLs,
  CTLs), kept for the next handle and another process, gone with
  CERT_STORE_DELETE_FLAG (NULL, last error 0); the same for the user;
- adding to and deleting from CurrentUser\Root ask the user: a message
  box of the process (Yes and No buttons, IDs 6 and 7), answered Yes by
  the probe; the root is then trusted, kept under HKCU and listed in
  `Root\ProtectedRoots`; not in the machine's ROOT;
- CertFindChainInStore (CERT_CHAIN_FIND_BY_ISSUER): the store's
  certificates in its order that have a key provider property (any, with
  CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG; a key that is not there is passed
  by only with CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG), its dwKeySpec
  the one asked, good for the usage asked, then the callback, then an
  issuer named in rgIssuer anywhere up the chain (the indexes: chain 0,
  the element above the one it issued); each a chain built now with the
  store, CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_FLAG leaving the issuers out;
  CRYPT_E_NOT_FOUND at the end; another find type, a structure smaller
  than the indexes' or none: E_INVALIDARG; the encoding not looked at;
- CertGetSubjectCertificateFromStore by issuer and serial number (another
  context of the store; CRYPT_E_NOT_FOUND, also for encoding 0);
  CertFreeCRLContext and CertFreeCTLContext of NULL: TRUE, the last error
  left;
- CryptMsgOpenToDecode and CryptMsgUpdate of a PE's signature and of a
  certificates-only PKCS #7: the parameters' sizes and values, the
  errors of a message updated twice, in pieces, with a type given, cut
  short or not one;
- the AUTHENTICODE, AUTHENTICODE_TS, BASIC_CONSTRAINTS, NT_AUTH,
  MICROSOFT_ROOT and EV policies on the test chains.

The second run's 32-bit probe once built the trusted-prop chain before the
root added just before was seen (a partial chain); run 51380707289's
answers are the ones kept for CertFindChainInStore. Kept as
`crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1718-windows.txt`
and `chain1610-r1718-x86-windows.txt` (the first run) and
`chain1610-r1718b-windows.txt`, `chain1610-r1718b-x86-windows.txt` (the
second, from the policies on, without the other processes' windows the
dialog watcher met).

## Round r1746 (#1746)

Run alone (`chain1610.exe CERTFOLDER SIGNEDPE r1746`, at the end of the
file; links ncrypt.lib). Run 51387974342 on branch `ci-1746` (deleted
after), both bitnesses, one command of a trimmed workflow. The probe makes
its own keys: a CSP key and a CNG key (`otw-1746-cng`, deleted after),
each with a certificate from CertCreateSelfSignCertificate, and an
ephemeral NCrypt key. What it settled:

- the current user's MY store, through the system and the registry
  provider, read-only and existing only, and CertOpenSystemStoreW: there,
  empty on the runner; CertFindChainInStore with flags 0 finds nothing,
  CRYPT_E_NOT_FOUND (the machine's MY holds the runner's own
  certificates: not kept);
- CERT_KEY_PROV_INFO_PROP_ID (2) is kept and read back packed: the
  structure (48 bytes or 28), the parameters (24 or 16 each), each
  parameter's bytes taking a multiple of 8, the container's name, then the
  provider's; what lies between is left as it was; NULL names and no
  parameters take no room. A NULL buffer gets the size, a short one
  ERROR_MORE_DATA with it, a missing property CRYPT_E_NOT_FOUND with the
  size set to 0. Setting it computes the key identifier (20) first and
  leaves the last error; removing it with NULL (also when not there) is
  TRUE, the last error left. Another context of the store has it; the file
  context it was copied from does not;
- CertSerializeCertificateStoreElement writes the properties, newest
  first, then the certificate; property 2 is seven DWORDs (offsets for the
  names and the parameters), 16 bytes a parameter, then the bytes and the
  names each padded with zeros to 8, the same in both bitnesses;
- in a registry store, setting it writes the certificate's `Blob` again as
  property 2, the SHA-1 hash, the certificate (the last error 0); a store
  opened after has it (enumerated after the hash) and finds the chain;
- CERT_KEY_SPEC_PROP_ID (6) reads the key context's spec, else property
  2's; setting 6 (a DWORD) or CERT_KEY_PROV_HANDLE_PROP_ID (1, the handle
  itself) makes a CERT_KEY_CONTEXT_PROP_ID (5) with a handle or spec of 0,
  leaving CRYPT_E_NOT_FOUND as the last error; CERT_NCRYPT_KEY_HANDLE_PROP_ID
  (78, the handle) makes one of spec CERT_NCRYPT_KEY_SPEC and no
  property 1; only 5 is enumerated; a CERT_KEY_CONTEXT of cbSize 4 is
  E_INVALIDARG;
- CryptAcquireCertificatePrivateKey: no key property, CRYPT_E_NO_KEY_PROPERTY
  with the handle, spec and BOOL zeroed; a key context's handle only with
  CRYPT_ACQUIRE_CACHE_FLAG or CRYPT_ACQUIRE_USE_PROV_INFO_FLAG (an NCrypt
  one with CACHE and PREFER_NCRYPT), not to be freed, the last error
  left; a property 2 naming a CSP key not there: NTE_BAD_KEYSET, the spec
  the property's or CERT_NCRYPT_KEY_SPEC with ALLOW or ONLY_NCRYPT; a CNG
  provider (type 0): NTE_BAD_PROV_TYPE (spec 0) without an NCrypt flag,
  NTE_BAD_KEYSET with one; a key there: a new handle to free (CACHE: kept
  as property 5, not to free), PREFER or ONLY_NCRYPT an NCrypt handle;
- CertFindChainInStore takes a certificate with property 2 or 5, of the
  dwKeySpec asked for (5's spec first); COMPARE_KEY passes a key context
  (even one of handle 0) and a property 2 only if its key is there.

Kept as `crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1746-windows.txt`
and `chain1610-r1746-x86-windows.txt`, without the machine's MY store
lines; `certkeys_tests.rs` replays them up to the keys the probe made.

## Round r1686 (#1686)

Run alone (`chain1610.exe PKI1686 SIGNEDPE r1686`, at the end of the
file) over a test PKI the workflow makes first with `chain1686-pki.sh`
(openssl in Git Bash, fresh P-256 keys, thrown away): a root without
policies and one with 2.23.140.1.2.1 (P1), CAs with {P1 with a CPS
qualifier, P2}, {P1}, anyPolicy, none, P1 mapped to P3 (policyMappings)
and anyPolicy with requireExplicitPolicy 0, and leaves under them; each
chain built now under an engine whose exclusive root store holds both
roots. Run 51446414430 (Windows Server 2025, 64-bit, branch `ci-1654`,
deleted after).

What it settled (pIssuanceUsage of each element):

- from the top down, each certificate's policies narrowed by the ones
  above, in its own order: {P1, P2} under {P1} is {P1}; {P2} under {P1}
  is an empty list; anyPolicy is NULL (any) and takes what is above
  ({P1} under {P1}); anyPolicy under anyPolicy NULL;
- a certificate without the extension lists none (an empty list, its
  pointer set) and so does everything below it; a self-signed top
  without it is NULL; a self-signed top's own policies count ({P1} at
  the root, {P1} below it);
- below the CA mapping P1 to P3, the leaf's P3 is listed as P1;
- requireExplicitPolicy changes no list; a leaf without policies under
  it (none valid at the end) makes the chain's and the simple chain's
  error CERT_TRUST_NO_ISSUANCE_CHAIN_POLICY (0x2000000), a leaf with P1
  under it their information CERT_TRUST_HAS_ISSUANCE_CHAIN_POLICY
  (0x200), on no element; disjoint policies without the constraint are
  neither. No element of any case had an error.

Kept as `crates/otw-win32-crypto/src/win32/nt6/testdata/chain1610-r1686-windows.txt`;
`chain_policy_tests.rs` makes certificates of the same shape and replays
it.
