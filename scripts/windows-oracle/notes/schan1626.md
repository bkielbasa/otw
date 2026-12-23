---
program: schan1626.c
issues: [1626, 1625]
prints: "SChannel's TLS client against openssl s_server on loopback: structure sizes, the Schannel packages' info, AcquireCredentialsHandle with SCH_CREDENTIALS and SCHANNEL_CRED, every InitializeSecurityContext call of each handshake (status, attributes, expiry, the records given, EXTRA and MISSING, the token), QueryContextAttributes of each attribute after it (the remote certificate context and its store, stream sizes, connection and cipher info, ALPN, bindings), EncryptMessage and DecryptMessage on a request and its reply (cut records, SEC_I_RENEGOTIATE for TLS 1.3 tickets, close_notify), the shutdown token, automatic validation of an untrusted chain; a certificate context's properties"
kept_as:
  - crates/otw-win32-crypto/src/win32/nt6/testdata/schan1626-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/schan1626-x86-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/certprops1625-windows.txt
  - crates/otw-win32-crypto/src/win32/nt6/testdata/certprops1625-x86-windows.txt
---

# schan1626: `schan1626.c`

SChannel's client as .NET's `SslStream` drives it (#1626), with the test
certificates and key made for it by
`crates/otw-win32-crypto/src/win32/nt6/testdata/schannel1626/mkpki.sh`
(ECDSA P-256 root, CA and server certificate for localhost; a self-signed
RSA one; the servers' keys are test fixtures). Built 32- and 64-bit
(workflow `schan1626.yml`, a matrix of `arch: [x86, x64]`). The workflow
starts `openssl s_server -www` (the runner's OpenSSL 3.6) on
127.0.0.1:44330 to 44342, each with one protocol, suite, group, certificate
and ALPN setting, then runs `schan1626.exe CERTFOLDER`; the probe connects
to each, makes the handshake as .NET does (SCH_CREDENTIALS with
SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS |
SCH_SEND_AUX_RECORD | SCH_USE_STRONG_CRYPTO, ISC_REQ_ALLOCATE_MEMORY |
STREAM | CONFIDENTIALITY | REPLAY_DETECT | SEQUENCE_DETECT |
EXTENDED_ERROR), giving the server's first flight cut after 3 bytes, after
10 bytes and after its first record and 3 bytes, then whole.

Runs (Windows Server 2025, branch `ci-1626`, deleted after): 51318321621
(round 1626: the renegotiate call had no credential, so the replies after a
TLS 1.3 ticket were not read), 51319099597 (round 1626b: the credential
given, a record and 3 bytes, a cut inside a record for DecryptMessage,
CONNECTION_INFO_EX), 51319674979 (round 1626c: X25519-only, P-256 TLS 1.2,
RSA and no-ALPN servers; the kept output).

What it settled:

- the packages: "Schannel", "Microsoft Unified Security Protocol Provider"
  and "Default TLS SSP", caps 004107B3, RPC id 14, max token 24576,
  "Schannel Security Package"; QuerySecurityPackageInfoW finds them in any
  case;
- SChannel offers no ChaCha20 and no X25519 (those servers' handshake
  failure, SEC_E_ILLEGAL_MESSAGE); SCHANNEL_CRED offers TLS 1.2 only (a
  TLS 1.3 server's protocol_version alert: SEC_E_UNSUPPORTED_FUNCTION);
- a handshake call that used records and needs more is
  SEC_I_CONTINUE_NEEDED with EXTRA, one without a whole record is
  SEC_E_INCOMPLETE_MESSAGE with MISSING (to the header, then the record's
  end); expiry 0, then "never", then the server certificate's notAfter;
- the remote certificate context's store holds what the server sent, its
  own first, a new store and context each query (REMOTE_CERT_CHAIN the
  same); no local certificate (SEC_E_NO_CREDENTIALS);
- DecryptMessage's buffers for data, a TLS 1.3 ticket (SEC_I_RENEGOTIATE,
  then InitializeSecurityContext SEC_E_OK with EXTRA) and close_notify;
  EncryptMessage's checks; the shutdown token.

Round 1625 (#1625; runs 51322064620, a fault on a NULL context ended it;
51323978331, the fault caught; 51324677641, round 1625c with the RSA
certificate too, kept as `certprops1625-*.txt`, the properties sections
only) reads every property id 1 to 130 of a new certificate context:

- a new context has none; asking for 3, 4, 14, 15, 20, 25, 28, 29, 89, 92,
  93, 107, 121, 124 or 129 computes it (the hashes of the certificate, of
  the signed part, of the key, of the issuer and little-endian serial, of
  the subject; the key's identifier, size and CNG names) and it is
  enumerated after, newest first; any other id is CRYPT_E_NOT_FOUND;
- a short buffer is ERROR_MORE_DATA with the size; a property set is read
  back as set (any size, a hash too); one removed is FALSE with the last
  error left as it was; a NULL context faults;
- the 32-bit "get FRIENDLY_NAME ... size 4096" is the probe's: cl read the
  size before the call there.

The tests replaying it are in `crates/otw-win32-crypto/src/win32/nt6/schannel_tests.rs`
and `certprops_tests.rs`.
