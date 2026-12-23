---
program: bcrypt1611.c
issues: [1611, 1638, 1701]
prints: "BCRYPT's symmetric keys, HMAC and KDFs as .NET uses them (#1611): pseudo-handles, properties and their sizes, chaining modes, key sizes, ECB/CBC/CFB with padding, size queries and short buffers, the key's own IV, GCM and CCM (layout, chained calls, a wrong tag), ChaCha20-Poly1305, export/import, DES, 3DES, RC2, RC4, HMAC, PBKDF2, HKDF, SP 800-108; rounds i and j (#1638): AES-CMAC, AES-GMAC, the AES key wrap blob, DESX, XTS-AES, the TLS 1.0/1.2 PRFs, SP 800-56A concat and CAPI_KDF; rounds k, l and m (#1701): ECDH and DH providers, key pairs, blobs, BCryptSecretAgreement and BCryptDeriveKey"
kept_as:
  - crates/otw-win32-crypto/src/win32/testdata/bcrypt1611-windows-x86.txt
  - crates/otw-win32-crypto/src/win32/testdata/bcrypt1611-windows-x64.txt
---

# bcrypt1611: `bcrypt1611.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `bcrypt1611.c` (`cl /nologo /W3 bcrypt1611.c bcrypt.lib`, x86 and x64; workflow `bcrypt1611.yml` on branch `ci-1611`, Server 2025) | One line per call: a tag, `st=` the NTSTATUS, `cb=` the ULONG written (`0xdead`: none), the bytes in hex; `prop WHO NAME` lines give a property with a NULL, a big and a one-byte-short buffer | `crates/otw-win32-crypto/src/win32/testdata/bcrypt1611-windows-x86.txt` and `-x64.txt`, replayed line by line by `cng_keys_tests.rs` |

Rounds: c (the first that ran), d (the key buffer of a 273-byte RC4 key fixed),
e (`round_e`: key sizes, RC2's effective length, names' case, the key's IV,
empty input, short padded output, GCM chained calls given an IV buffer, CCM
chaining, ChaCha20-Poly1305), f (`round_f`), g (`round_g`), h (`round_h`):
which calls change a key's own IV; i (`round_i`, #1638): AES-CMAC and
AES-GMAC, Rfc3565KeyWrapBlob, DESX, XTS-AES, TLS1_1_KDF, TLS1_2_KDF,
SP800_56A_CONCAT, CAPI_KDF; j (`round_j`): key wrap with CBC and CFB
key-encryption keys (round i's were ECB keys, which cannot wrap) and
XTS-AES's other key sizes.

What it showed (32- and 64-bit alike but ObjectLength and the structure layouts):

- Pseudo-handles: RC4 0x71, HMAC_MD5..SHA512 0x91..0xd1, 3DES 0x141/151/161
  (CBC/ECB/CFB), 3DES_112 0x171/181/191, AES 0x1a1/1b1/1c1/1d1/1e1
  (CBC/ECB/CFB/CCM/GCM), DES 0x1f1/201/211, RC2 0x251/261/271, CAPI_KDF 0x321,
  PBKDF2 0x331, SP800108_CTR_HMAC 0x341, HKDF 0x391, CHACHA20_POLY1305 0x3a1.
  They cannot be changed (BCryptSetProperty: STATUS_ACCESS_DENIED) or closed
  (STATUS_INVALID_HANDLE).
- Names are case-sensitive ("aes", "sha256": STATUS_NOT_SUPPORTED);
  BCRYPT_ALG_HANDLE_HMAC_FLAG on AES is ignored.
- Properties: a NULL buffer gives the size and success, a short one
  STATUS_BUFFER_TOO_SMALL with the size, an unknown name STATUS_NOT_SUPPORTED
  with the size left; flags other than 0 STATUS_INVALID_PARAMETER.
  ObjectLength (x86/x64): AES 0x272/0x28e (GCM's pseudo-handle 0xc92/0xcbe),
  DES 0x202/0x21e, 3DES 0x212/0x22e, 3DES_112 0x20a/0x21e, RC2 0x17a/0x19e,
  RC4 0x27a/0x28e, ChaCha 0x9a/0xa6, HMAC-SHA256 0x16e/0x1a6, the KDFs
  0x26a/0x2be. A key has no ObjectLength, KeyLengths or AuthTagLength; it has
  KeyLength, KeyStrength (3DES 168, RC2 its effective length, HKDF once
  finalized its PRK's 256), MessageBlockLength, ChainingMode and an IV.
- Chaining modes: exact names, the NUL optional; N/A STATUS_NOT_SUPPORTED,
  others STATUS_INVALID_PARAMETER. A key takes its provider's mode and RC2
  effective length. MessageBlockLength: only for CFB keys, 1 or the block
  length (CFB8 is the default); else STATUS_INVALID_PARAMETER or (ECB, a
  provider) STATUS_NOT_SUPPORTED.
- Key sizes: AES 16, 24 or 32 and more (the first 32), DES 8+, 3DES 24+,
  3DES_112 16+, RC2 2+ (16 used), RC4 1+ (64 used), ChaCha 32; RC2's
  effective length 16..1024 (9 refused).
- Block modes: the size written first (padded: to the next whole block, CFB8
  too); then a NULL input with an output, flags other than
  BCRYPT_BLOCK_PADDING, an IV for ECB: STATUS_INVALID_PARAMETER; an IV
  shorter than a block, data not whole message blocks:
  STATUS_INVALID_BUFFER_SIZE; NULL output: success; short output:
  STATUS_BUFFER_TOO_SMALL. A padded decryption needs only the data less a
  block, then STATUS_BUFFER_TOO_SMALL (part written) if the plaintext does
  not fit; refused padding STATUS_DATA_ERROR with size and bytes as
  `cng_crypt::unpad` writes them. A key keeps an IV: a call without one
  uses it, every call leaves it the IV the call ends with, a padded call
  (the last of a message) leaves it zeros (round g, h).
- GCM/CCM: the size written first; no mode info, a version not 1, cbSize
  short, padding, a tag length not 12..16 (GCM) or 4..16 even (CCM), a CCM
  nonce not 7..13: STATUS_INVALID_PARAMETER. GCM takes 8- and 16-byte nonces
  (GHASHed). A wrong tag: STATUS_AUTH_TAG_MISMATCH, GCM's plaintext written,
  CCM's zeros. Chained GCM calls need an IV buffer and a MAC context of 16+
  bytes; middle calls whole blocks (else STATUS_INVALID_BUFFER_SIZE); the
  first takes the AAD; cbAAD, cbData and BCRYPT_AUTH_MODE_IN_PROGRESS_FLAG
  are kept in the structure, the next counter block in the IV buffer, and
  the last call clears them (a wrong tag leaves them). CCM has no chained
  calls.
- ChaCha20-Poly1305: a 12-byte nonce, a 16-byte tag; a wrong tag writes
  nothing.
- Export: KeyDataBlob 'KDBM', 1, size, key; OpaqueKeyBlob (OTW's own);
  others STATUS_NOT_SUPPORTED with size 0. Import of a KeyDataBlob: magic,
  version 1 and size checked, a longer blob taken.
- HMAC: BCryptHash and BCryptCreateHash with a secret on an HMAC provider or
  pseudo-handle (a secret on a plain hash: STATUS_INVALID_PARAMETER); hash
  objects start again after BCryptFinishHash (an HMAC also without
  BCRYPT_HASH_REUSABLE_FLAG).
- KDFs: PBKDF2's hash name required and exact, the iteration count 8 bytes
  (default 10000), the salt optional; HKDF needs HkdfHashAlgorithm and then
  HkdfSaltAndFinalize or HkdfPrkAndFinalize (a salt before the hash faults
  in Windows; OTW refuses it), at most 255 blocks (STATUS_UNSUCCESSFUL);
  SP 800-108 counter mode with [i]32 || label || 0 || context || [L]32,
  SHA256 by default. A NULL or empty output STATUS_INVALID_PARAMETER.
  BCryptDeriveKeyPBKDF2 needs an HMAC provider (else STATUS_INVALID_HANDLE),
  iterations not 0 and flags 0.

Rounds i and j (#1638):

- AES-CMAC (0x101) and AES-GMAC (0x111): hash providers, by name
  "AES-CMAC"/"AES-GMAC" (case-sensitive; BCRYPT_ALG_HANDLE_HMAC_FLAG
  taken), ObjectLength 0x2d6/0x326 and 0xb46/0xb66, HashDigestLength and
  HashBlockLength 16, no key of their own (BCryptGenerateSymmetricKey:
  STATUS_NOT_SUPPORTED). The secret of BCryptCreateHash/BCryptHash an AES
  key of 16, 24 or 32 bytes (else CMAC STATUS_INVALID_PARAMETER, GMAC
  STATUS_INVALID_BUFFER_SIZE); flags but BCRYPT_HASH_REUSABLE_FLAG
  refused; the output exactly 16. CMAC's tags are RFC 4493's and SP
  800-38B's, in pieces too, starting again after a finish. GMAC takes its
  nonce as the hash object's "IV" property, 12 bytes only
  (STATUS_INVALID_BUFFER_SIZE), before any data; no IV (BCryptHash always)
  0xC000042A; a finish uses the IV up. A wrong finish size changes nothing.
- Rfc3565KeyWrapBlob: RFC 3394 with each 16-byte step through the
  key-encryption key's own mode from a zero IV: a CBC key gives RFC 3394,
  a CFB key CFB8's bytes, ECB, GCM and XTS-AES keys
  STATUS_INVALID_PARAMETER (after the size is written), a non-AES key
  STATUS_INVALID_HANDLE; the KEK is left the IV of its last step. An
  8-byte key takes the six rounds too; a 5-byte RC4 key
  STATUS_INVALID_HANDLE, a KDF key STATUS_NOT_SUPPORTED (size 0). Import:
  a wrong check STATUS_AUTH_TAG_MISMATCH, lengths not whole 8-byte blocks
  of 16 or more STATUS_INVALID_PARAMETER, DES given 16 bytes
  STATUS_INVALID_PARAMETER; the key takes the provider's mode.
  KeyDataBlob ignores an export or import key.
- DESX (0x221/0x231/0x241 CBC/ECB/CFB): 24 bytes or more (the first 24:
  DES key, input whitening, output whitening), KeyStrength 184, no GCM.
- XTS-AES (0x381): keys of 32, 48 (AES-192 halves) or 64+ bytes (the
  first 64); KeyStrength half the key; MessageBlockLength 0 until set to a
  multiple of 16 (0, 15, 17, 20 refused); the IV the first data unit's
  number, 8 bytes little-endian, one more per unit, not written back; data
  whole units, no flags; any of these wrong STATUS_INVALID_PARAMETER with
  no size written.
- TLS1_1_KDF (0x361), TLS1_2_KDF (0x371): KDF_TLS_PRF_LABEL and
  KDF_TLS_PRF_SEED required (any lengths); TLS 1.2 needs
  KDF_HASH_ALGORITHM SHA256, SHA384 or SHA512 (SHA1, MD5:
  STATUS_NOT_SUPPORTED, size not written); the TLS-list SHA-256 vector.
- SP800_56A_CONCAT (0x351): RFC 7518's ECDH-ES example; the hash and the
  party data required (any hash, MD5 too).
- CAPI_KDF (0x321): CryptDeriveKey's derivation with 64-byte pads for
  every hash; more than two hashes' bytes STATUS_INVALID_PARAMETER, size 0.
- `i tls11 seed65` reads a byte past the seed the probe filled: its
  output differs between the runs and is not replayed.

Rounds k, l and m (#1701, key agreement; `round_k`, `round_l`, `round_m`,
`round_k_dh`), replayed by `cng_agree_tests.rs`:

- Providers: ECDH_P256, ECDH_P384, ECDH_P521 and ECDH (pseudo-handles
  0x2a1, 0x2b1, 0x2c1, 0x291; DH 0x281), names case-sensitive
  (STATUS_NOT_SUPPORTED), flags STATUS_INVALID_PARAMETER, ECDH_P192
  STATUS_NOT_FOUND. Properties: KeyLengths (the curve's bits twice and 0;
  the generic provider 112, 528, 1 until it has a curve), AlgorithmName,
  ECCCurveName ("nistP256" ...), ECCParameters (BCRYPT_ECC_PARAMETER_HEADER
  version 1, prime curve, then prime, a, b, Gx, Gy, order, cofactor 1, no
  seed); no ObjectLength. The generic provider's curve-related properties
  STATUS_INVALID_PARAMETER without a curve.
- ECCCurveName: set on an opened generic provider or a generic key without
  one, any case ("NISTP256" taken and reported as given; secP256r1 too), its
  NUL required; empty, unknown names STATUS_INVALID_PARAMETER; a named
  provider's or key's, a key's second or a finalized key's
  STATUS_NOT_SUPPORTED; a pseudo-handle STATUS_ACCESS_DENIED. curve25519
  and brainpoolP256r1 are taken (generic magics) but not served by OTW.
- BCryptGenerateKeyPair: 0 or the curve's bits (a generic provider
  without a curve: 0 only), flags or a NULL out STATUS_INVALID_PARAMETER,
  another provider STATUS_NOT_SUPPORTED. BCryptFinalizeKeyPair once
  (again, an imported key: STATUS_INVALID_HANDLE), flags or no curve
  STATUS_INVALID_PARAMETER. Keys: KeyLength and KeyStrength the curve's
  bits (521 too), AlgorithmName, ECCCurveName, ECCParameters; a generic key
  without a curve only AlgorithmName (else STATUS_INVALID_PARAMETER).
- Blobs: ECCPUBLICBLOB/PUBLICBLOB and ECCPRIVATEBLOB/PRIVATEBLOB
  (BCRYPT_ECCKEY_BLOB, named magics ECK1..ECK6, X, Y, d big-endian),
  ECCFULLPUBLICBLOB/ECCFULLPRIVATEBLOB (the magic, ECCParameters, X, Y, d);
  other types STATUS_NOT_SUPPORTED with no size. Export: size first, short
  STATUS_BUFFER_TOO_SMALL, flags STATUS_INVALID_PARAMETER, a public key's
  private blob STATUS_INVALID_PARAMETER with its public blob's size, an
  unfinished key STATUS_INVALID_HANDLE (a generic one without a curve
  STATUS_INVALID_PARAMETER); keys of the generic provider export named
  magics. Import: magic and cbKey checked (generic magics 'ECKP'/'ECKV' on a
  provider with a curve), a longer blob taken, flags but
  BCRYPT_NO_KEY_VALIDATION refused; checked unless that flag: the point on
  the curve, a private key's point its own; zero X and Y computed from d; d
  0 or the order refused. A full blob on the generic provider has no
  ECCCurveName.
- BCryptSecretAgreement: the private key and a key of the same curve
  (itself too), flags or a NULL out STATUS_INVALID_PARAMETER, a symmetric
  key STATUS_INVALID_PARAMETER, NULL STATUS_INVALID_HANDLE; two public keys
  fault; a point imported unvalidated off the curve is multiplied anyway.
  The secret outlives its keys; it has no properties
  (STATUS_INVALID_HANDLE); BCryptDestroySecret of a key and BCryptDestroyKey
  of a secret STATUS_INVALID_HANDLE.
- BCryptDeriveKey: a NULL name, NULL pcbResult, flags but
  KDF_USE_SECRET_AS_HMAC_KEY_FLAG STATUS_INVALID_PARAMETER; unknown or
  lower-case names STATUS_NOT_SUPPORTED; a NULL or empty output gives the
  size. KDF_HASH_ALGORITHM needs its NUL (else STATUS_INVALID_PARAMETER),
  the exact name (else STATUS_NOT_SUPPORTED). TRUNCATE: the secret
  little-endian, a shorter output its most significant bytes. HASH:
  hash(prepends || Z || appends), SHA1 by default, every PREPEND/APPEND
  buffer in order, truncated to the output. HMAC: HMAC(KDF_HMAC_KEY or,
  with the flag, Z; prepends || Z || appends), both or neither
  STATUS_INVALID_PARAMETER (a NULL output's size before). TLS_PRF: label and
  a 64-byte seed required, 48 bytes exactly, the protocol 4 bytes; TLS 1.0's
  PRF for none, 0, 0x200, 0x300, 0x301, 0x302, 0xfeff, TLS 1.2's (its hash,
  SHA256 by default) for every other value measured. SP800_56A_CONCAT:
  AlgorithmID, PartyUInfo and PartyVInfo required (the first of each, any
  order), the hash the curve's (SHA-256, -384, -512; the one named not
  used), any length; an output uses the secret up (every later derivation
  STATUS_INVALID_PARAMETER). HKDF: STATUS_INVALID_PARAMETER for every list.
- DH (measured for #1716, not served): KeyLengths 512..4096 step 64, default
  parameters for a key without DHParameters, DHParameters set on a key
  before it is finalized (after: taken, and the key breaks).

Not answered (OTW's choice, in the code): RC2 effective lengths 10..15, GCM
nonces other than 8, 12 and 16 bytes, a chained call's IV buffer under 12
bytes, a padded decryption's effect on the key's IV; #1638: which of
SP800_56A_CONCAT's AlgorithmID, PartyUInfo and PartyVInfo are required
(OTW: all three), XTS-AES keys of 49 to 63 bytes (refused) and data unit
lengths not powers of two, a unit number past 2^64, RC4 keys of whole
8-byte blocks under key wrap (wrapped), the order of the wrap checks; #1701:
HMAC outputs shorter than the hash (truncated), the order of the
derivation checks, an unvalidated private key of 0 or the order
(refused), a curve name without its NUL on a provider, TLS_PRF protocols
not listed (TLS 1.2's), unfinished keys in BCryptSecretAgreement
(STATUS_INVALID_HANDLE).

## Runs

| Run | Date | Windows | Branch |
| --- | --- | --- | --- |
| 51311029835, 51311360950, 51311948449, 51312970137, 51314148193, 51315223645 | 2026-12-23 | Server 2025, x86 and x64 (rounds c to h; the testdata is round h's output) | `ci-1611` (deleted) |
| 51343551190, 51344212567 | 2026-12-23 | Server 2025, x86 and x64 (rounds i and j, #1638; the testdata is round j's output) | `ci-1638` (deleted) |
| 51350209929, 51351041805, 51351659642 | 2026-12-23 | Server 2025, x86 and x64 (rounds k, l and m, #1701; the testdata is round m's output) | `ci-1701` (deleted) |
