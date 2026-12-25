//! SChannel's TLS client (#1626): the security package .NET's `SslStream`
//! (HttpClient over https) and other programs drive through SSPI
//! (SECUR32/SSPICLI): EnumerateSecurityPackages and
//! QuerySecurityPackageInfo list it, AcquireCredentialsHandle takes
//! SCH_CREDENTIALS or SCHANNEL_CRED for it, InitializeSecurityContext makes
//! the handshake token by token, EncryptMessage and DecryptMessage carry
//! the records, ApplyControlToken(SCHANNEL_SHUTDOWN) and one more
//! InitializeSecurityContext make the close_notify, and
//! QueryContextAttributes answers what a program asks after the handshake:
//! the server's certificate context with the certificates it sent in its
//! store (SECPKG_ATTR_REMOTE_CERT_CONTEXT, _REMOTE_CERT_CHAIN) for the
//! program's own chain check (`chain`), the stream sizes, the connection
//! and cipher info, ALPN's protocol, the endpoint binding, no local
//! certificate and an empty issuer list.
//!
//! The TLS is rustls's (as WinINet's, `inet::tls`), with what Windows
//! Server 2025's SChannel offers: TLS 1.2 and 1.3 with AES-GCM only (no
//! ChaCha20: a server that has only that ends the handshake), the groups
//! P-256 and P-384 (no X25519). SCHANNEL_CRED alone offers TLS 1.2, as
//! Windows does. With SCH_CRED_MANUAL_CRED_VALIDATION (or
//! ISC_REQ_MANUAL_CRED_VALIDATION) the server's certificate is left to the
//! program, as .NET asks; else it is checked against OTW's roots and the
//! target name (SEC_E_UNTRUSTED_ROOT, SEC_E_WRONG_PRINCIPAL, ...).
//!
//! The caller holds the bytes (the SSPI way): a call takes whole records
//! from what it is given and says what it left (SECBUFFER_EXTRA) or how
//! many bytes the record it is in needs (SECBUFFER_MISSING,
//! SEC_E_INCOMPLETE_MESSAGE). Each record is given to rustls whole, one at
//! a time, so what rustls keeps of a handshake message spanning records
//! stays in the context, never in the caller's buffer. As measured on
//! Windows (`scripts/windows-oracle/schan1626.c` against `openssl
//! s_server`, kept as `testdata/schan1626-windows.txt`):
//!
//! - a handshake call that used records and needs more is
//!   SEC_I_CONTINUE_NEEDED (its token maybe empty) with the cut record's
//!   bytes as EXTRA; one that has no whole record is
//!   SEC_E_INCOMPLETE_MESSAGE, the count missing to the record's header
//!   (5 bytes) or its end; the expiry is 0, then "never" until the
//!   server's certificate came, then its notAfter;
//! - DecryptMessage takes one record: HEADER, DATA (decrypted where it
//!   was), TRAILER (the rest of the buffer after the data) and EXTRA (what
//!   followed the record); a TLS 1.3 post-handshake message (a session
//!   ticket) is SEC_I_RENEGOTIATE with no data and the whole buffer as
//!   EXTRA, the record marked as a handshake one, which the program gives
//!   to InitializeSecurityContext (SEC_E_OK, what followed as EXTRA); the
//!   peer's close_notify is SEC_I_CONTEXT_EXPIRED, the buffers untouched;
//!   a cut record is SEC_E_INCOMPLETE_MESSAGE with MISSING in the first two
//!   buffers (counted to the header's end, 13 bytes for TLS 1.2's AES-GCM);
//! - EncryptMessage needs the whole header and trailer and at most 16384
//!   bytes (else SEC_E_ENCRYPT_FAILURE) and sets the trailer's size to what
//!   it took (TLS 1.3 asks 44 bytes and takes 17);
//! - after the shutdown token EncryptMessage is SEC_I_CONTEXT_EXPIRED;
//! - (round 1654) SECPKG_ATTR_UNIQUE_BINDINGS is tls-unique, the first
//!   Finished message (`unique`); a handshake that fails on SChannel's own
//!   check of the certificate gives the alert it sends (TLS 1.2's
//!   plaintext, TLS 1.3's encrypted) in the output's SECBUFFER_ALERT,
//!   with or without ISC_REQ_EXTENDED_ERROR, and nowhere without that
//!   buffer (the token stays empty).
//!
//! Not done: the server side (AcceptSecurityContext), client certificates,
//! renegotiation of TLS 1.2, an empty record (EncryptMessage of no data
//! makes none: header and trailer of 0 bytes; Windows makes an empty
//! application-data record, which rustls cannot make).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ClientConnectionData, UnbufferedClientConnection, WebPkiServerVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus, WriteTraffic};
use rustls::{AlertDescription, CertificateError, CipherSuite, DigitallySignedStruct, NamedGroup, ProtocolVersion, SignatureScheme};

use super::wintrust::{dword_field, layout, own, pointer_field, F};
use crate::win32::trust::pkcs7::Certificate;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

#[path = "schannel_unique.rs"]
mod unique;

pub const SEC_E_OK: u32 = 0;
pub const SEC_I_CONTINUE_NEEDED: u32 = 0x0009_0312;
pub const SEC_I_CONTEXT_EXPIRED: u32 = 0x0009_0317;
pub const SEC_I_RENEGOTIATE: u32 = 0x0009_0321;
pub const SEC_E_INVALID_HANDLE: u32 = 0x8009_0301;
pub const SEC_E_UNSUPPORTED_FUNCTION: u32 = 0x8009_0302;
pub const SEC_E_SECPKG_NOT_FOUND: u32 = 0x8009_0305;
pub const SEC_E_INVALID_TOKEN: u32 = 0x8009_0308;
pub const SEC_E_UNKNOWN_CREDENTIALS: u32 = 0x8009_030D;
pub const SEC_E_NO_CREDENTIALS: u32 = 0x8009_030E;
pub const SEC_E_INCOMPLETE_MESSAGE: u32 = 0x8009_0318;
pub const SEC_E_BUFFER_TOO_SMALL: u32 = 0x8009_0321;
pub const SEC_E_WRONG_PRINCIPAL: u32 = 0x8009_0322;
pub const SEC_E_UNTRUSTED_ROOT: u32 = 0x8009_0325;
pub const SEC_E_ILLEGAL_MESSAGE: u32 = 0x8009_0326;
pub const SEC_E_CERT_UNKNOWN: u32 = 0x8009_0327;
pub const SEC_E_CERT_EXPIRED: u32 = 0x8009_0328;
pub const SEC_E_ENCRYPT_FAILURE: u32 = 0x8009_0329;
pub const SEC_E_DECRYPT_FAILURE: u32 = 0x8009_0330;
pub const SEC_E_ALGORITHM_MISMATCH: u32 = 0x8009_0331;

/// SecBuffer types.
pub mod buffer {
    pub const EMPTY: u32 = 0;
    pub const DATA: u32 = 1;
    pub const TOKEN: u32 = 2;
    pub const MISSING: u32 = 4;
    pub const EXTRA: u32 = 5;
    pub const TRAILER: u32 = 6;
    pub const HEADER: u32 = 7;
    pub const ALERT: u32 = 17;
    pub const APPLICATION_PROTOCOLS: u32 = 18;
}

/// SECPKG_ATTR_* asked of a context.
pub mod attr {
    pub const SIZES: u32 = 0;
    pub const LIFESPAN: u32 = 2;
    pub const STREAM_SIZES: u32 = 4;
    pub const UNIQUE_BINDINGS: u32 = 25;
    pub const ENDPOINT_BINDINGS: u32 = 26;
    pub const APPLICATION_PROTOCOL: u32 = 35;
    pub const REMOTE_CERT_CONTEXT: u32 = 0x53;
    pub const LOCAL_CERT_CONTEXT: u32 = 0x54;
    pub const ISSUER_LIST_EX: u32 = 0x59;
    pub const CONNECTION_INFO: u32 = 0x5A;
    pub const SESSION_INFO: u32 = 0x5D;
    pub const CIPHER_INFO: u32 = 0x64;
    pub const REMOTE_CERT_CHAIN: u32 = 0x67;
    pub const CONNECTION_INFO_EX: u32 = 0x6E;
}

/// The names the package answers to, as EnumerateSecurityPackages lists
/// them (QuerySecurityPackageInfo finds them in any case).
pub const PACKAGES: [&str; 3] = ["Schannel", "Microsoft Unified Security Protocol Provider", "Default TLS SSP"];
const CAPABILITIES: u32 = 0x0041_07B3;
const PACKAGE_VERSION: u32 = 1;
const RPC_ID: u32 = 14;
const MAX_TOKEN: u32 = 24576;
const COMMENT: &str = "Schannel Security Package";

/// A credential's expiry: "never".
pub const NEVER: u64 = 0x7FFF_FF36_D596_9FFF;

const SECPKG_CRED_OUTBOUND: u32 = 2;
const SCHANNEL_CRED_VERSION: u32 = 4;
const SCH_CREDENTIALS_VERSION: u32 = 5;
const SCH_CRED_MANUAL_CRED_VALIDATION: u32 = 0x8;
const ISC_REQ_ALLOCATE_MEMORY: u32 = 0x100;
const ISC_REQ_MANUAL_CRED_VALIDATION: u32 = 0x8_0000;
const SP_PROT_TLS1_2_CLIENT: u32 = 0x800;
const SP_PROT_TLS1_3_CLIENT: u32 = 0x2000;
const SCHANNEL_SHUTDOWN: u32 = 1;
/// The largest message EncryptMessage takes.
const MAX_MESSAGE: usize = 16384;

/// SCHANNEL_CRED: dwVersion, cCreds, paCred, hRootStore, cMappers,
/// aphMappers, cSupportedAlgs, palgSupportedAlgs, grbitEnabledProtocols,
/// the cipher strengths, dwSessionLifespan, dwFlags, dwCredFormat.
const SCHANNEL_CRED: &[F] = &[F::D, F::D, F::P, F::P, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::D, F::D];
/// SCH_CREDENTIALS: dwVersion, dwCredFormat, cCreds, paCred, hRootStore,
/// cMappers, aphMappers, dwSessionLifespan, dwFlags, cTlsParameters,
/// pTlsParameters.
const SCH_CREDENTIALS: &[F] = &[F::D, F::D, F::D, F::P, F::P, F::D, F::P, F::D, F::D, F::D, F::P];
/// TLS_PARAMETERS: cAlpnIds, rgstrAlpnIds, grbitDisabledProtocols,
/// cDisabledCrypto, pDisabledCrypto, dwFlags.
const TLS_PARAMETERS: &[F] = &[F::D, F::P, F::D, F::D, F::P, F::D];
/// SecBuffer (cbBuffer, BufferType, pvBuffer) and SecBufferDesc
/// (ulVersion, cBuffers, pBuffers): the same shape.
const SEC_BUFFER: &[F] = &[F::D, F::D, F::P];
/// SecPkgInfo: fCapabilities, wVersion and wRPCID, cbMaxToken, Name,
/// Comment.
const PACKAGE_INFO: &[F] = &[F::D, F::D, F::D, F::P, F::P];

/// What a credential asks for.
#[derive(Clone, Debug)]
struct Credential {
    manual: bool,
    tls12: bool,
    tls13: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Handshake,
    Open,
    /// ApplyControlToken(SCHANNEL_SHUTDOWN): the next
    /// InitializeSecurityContext makes the close_notify.
    ShuttingDown,
    /// The close_notify was made.
    Closed,
    Failed(u32),
}

struct Context {
    conn: UnbufferedClientConnection,
    /// What rustls has not discarded of the records it was given.
    pending: Vec<u8>,
    phase: Phase,
    /// The ISC_REQ_* flags asked.
    requested: u32,
    /// A post-handshake record DecryptMessage took (its length), for the
    /// InitializeSecurityContext that follows SEC_I_RENEGOTIATE.
    renegotiate: Option<usize>,
    /// Bytes owed to the peer (an answer to a post-handshake message), for
    /// the next InitializeSecurityContext's token.
    queued: Vec<u8>,
    /// The handshake's records, until it ends; then tls-unique.
    transcript: Option<unique::Transcript>,
    secrets: Arc<unique::Secrets>,
    unique: Option<Vec<u8>>,
}

/// What the process holds of the package.
#[derive(Default)]
pub struct State {
    next: u32,
    credentials: HashMap<u32, Credential>,
    contexts: HashMap<u32, Context>,
    /// Blocks handed out for FreeContextBuffer.
    buffers: HashSet<u32>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "FreeCredentialsHandle" | "DeleteSecurityContext" | "FreeContextBuffer" => 1,
        "EnumerateSecurityPackagesW" | "EnumerateSecurityPackagesA" | "QuerySecurityPackageInfoW" | "QuerySecurityPackageInfoA"
        | "ApplyControlToken" => 2,
        "QueryContextAttributesW" | "QueryContextAttributesA" => 3,
        "EncryptMessage" | "DecryptMessage" => 4,
        "AcquireCredentialsHandleW" | "AcquireCredentialsHandleA" => 9,
        "InitializeSecurityContextW" | "InitializeSecurityContextA" => 12,
        _ => return None,
    })
}

/// The package a name means, as EnumerateSecurityPackages names it.
pub fn package(name: &str) -> Option<&'static str> {
    PACKAGES.iter().copied().find(|p| p.eq_ignore_ascii_case(name))
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_wide(bytes: &mut [u8], at: usize, text: &str) {
    for (i, unit) in text.encode_utf16().enumerate() {
        bytes[at + 2 * i..at + 2 * i + 2].copy_from_slice(&unit.to_le_bytes());
    }
}

/// A pointer of the program's at a whole address, whole: its structures,
/// buffers and strings may be above 4 GiB (#2157).
fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    if at == 0 {
        return 0;
    }
    memory.read_ptr_at(at).unwrap_or(0)
}

fn text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> String {
    super::read_text_at(memory, at, wide)
}

/// A block of the process's heap holding `bytes`, for FreeContextBuffer.
fn hand_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let at = super::alloc(ctx, bytes.len().max(8) as u32);
    if at != 0 {
        let _ = memory.write_bytes(at, bytes);
        ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.insert(at);
    }
    at
}

// ── Packages ──

/// SecPkgInfo entries for `names` (an array, one after the other), then
/// their strings, at a block handed out.
fn package_infos(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &[&str], wide: bool) -> u32 {
    let pointer_wide = memory.ptr_size() == 8;
    let (f, size) = layout(PACKAGE_INFO, pointer_wide);
    let encode = |text: &str| -> Vec<u8> {
        if wide {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            [text.as_bytes(), &[0]].concat()
        }
    };
    let strings: Vec<Vec<u8>> = core::iter::once(COMMENT).chain(names.iter().copied()).map(encode).collect();
    let total = size * names.len() + strings.iter().map(|s| s.len()).sum::<usize>();
    let at = super::alloc(ctx, total.max(8) as u32);
    if at == 0 {
        return 0;
    }
    let mut bytes = vec![0; size * names.len()];
    let mut addresses = Vec::new();
    for text in &strings {
        addresses.push(at + bytes.len() as u32);
        bytes.extend_from_slice(text);
    }
    let pointer = |bytes: &mut Vec<u8>, offset: usize, value: u32| {
        if pointer_wide {
            bytes[offset..offset + 8].copy_from_slice(&u64::from(value).to_le_bytes());
        } else {
            put_u32(bytes, offset, value);
        }
    };
    for i in 0..names.len() {
        let base = i * size;
        put_u32(&mut bytes, base + f[0], CAPABILITIES);
        put_u32(&mut bytes, base + f[1], PACKAGE_VERSION | RPC_ID << 16);
        put_u32(&mut bytes, base + f[2], MAX_TOKEN);
        pointer(&mut bytes, base + f[3], addresses[i + 1]);
        pointer(&mut bytes, base + f[4], addresses[0]);
    }
    let _ = memory.write_bytes(at, &bytes);
    ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.insert(at);
    at
}

// ── Credentials ──

/// What `data` (SCH_CREDENTIALS, SCHANNEL_CRED or none) asks for.
fn read_credential(memory: &mut dyn GuestMemory, data: u64) -> Result<Credential, u32> {
    let wide = memory.ptr_size() == 8;
    if data == 0 {
        return Ok(Credential { manual: false, tls12: true, tls13: true });
    }
    let field = dword_field;
    match memory.read_u32_at(data).unwrap_or(0) {
        SCHANNEL_CRED_VERSION => {
            let enabled = field(memory, data, SCHANNEL_CRED, 8);
            let flags = field(memory, data, SCHANNEL_CRED, 12);
            // No protocols named: TLS 1.2 (Windows offers no TLS 1.3 for
            // the old structure).
            let (tls12, tls13) = if enabled == 0 { (true, false) } else { (enabled & SP_PROT_TLS1_2_CLIENT != 0, enabled & SP_PROT_TLS1_3_CLIENT != 0) };
            Ok(Credential { manual: flags & SCH_CRED_MANUAL_CRED_VALIDATION != 0, tls12, tls13 })
        }
        SCH_CREDENTIALS_VERSION => {
            let flags = field(memory, data, SCH_CREDENTIALS, 8);
            let count = field(memory, data, SCH_CREDENTIALS, 9).min(16);
            let parameters = pointer_field(memory, data, SCH_CREDENTIALS, 10);
            let (_, size) = layout(TLS_PARAMETERS, wide);
            let mut disabled = 0;
            for i in 0..u64::from(count) {
                if parameters != 0 {
                    disabled |= field(memory, parameters + i * size as u64, TLS_PARAMETERS, 2);
                }
            }
            Ok(Credential {
                manual: flags & SCH_CRED_MANUAL_CRED_VALIDATION != 0,
                tls12: disabled & SP_PROT_TLS1_2_CLIENT == 0,
                tls13: disabled & SP_PROT_TLS1_3_CLIENT == 0,
            })
        }
        _ => Err(SEC_E_UNKNOWN_CREDENTIALS),
    }
}

fn new_id(ctx: &ApiContext) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next += 1;
    0x5C00_0000 + state.next
}

/// A SecHandle: the id low, a mark high; at its whole address.
fn write_handle(memory: &mut dyn GuestMemory, at: u64, id: u32) {
    if at != 0 {
        let size = u64::from(memory.ptr_size());
        let _ = memory.write_ptr_at(at, u64::from(id));
        let _ = memory.write_ptr_at(at + size, 0x1626);
    }
}

/// The id of the SecHandle at `at` (OTW's ids are below 4 GiB).
fn read_handle(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    own(read_ptr(memory, at))
}

fn acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u32 {
    // (principal, package, use, logon id, auth data, get key, its argument,
    // &credential, &expiry)
    if package(&text(memory, a[1], wide)).is_none() {
        return SEC_E_SECPKG_NOT_FOUND;
    }
    let credential = match read_credential(memory, a[4]) {
        Ok(credential) => credential,
        Err(code) => return code,
    };
    let _outbound = a[2] as u32 & SECPKG_CRED_OUTBOUND != 0;
    let id = new_id(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<State>().credentials.insert(id, credential);
    write_handle(memory, a[7], id);
    if a[8] != 0 {
        let _ = memory.write_u64_at(a[8], NEVER);
    }
    SEC_E_OK
}

// ── Buffers ──

/// A SecBuffer of a SecBufferDesc: where it is and what it says, each
/// address whole (a 64-bit program's buffers may be above 4 GiB, #2157).
#[derive(Clone, Copy, Debug)]
struct Buffer {
    at: u64,
    size: u32,
    kind: u32,
    data: u64,
}

fn buffers(memory: &mut dyn GuestMemory, desc: u64) -> Vec<Buffer> {
    if desc == 0 {
        return Vec::new();
    }
    let (offsets, size) = layout(SEC_BUFFER, memory.ptr_size() == 8);
    let count = memory.read_u32_at(desc + offsets[1] as u64).unwrap_or(0).min(16);
    let list = read_ptr(memory, desc + offsets[2] as u64);
    (0..u64::from(count))
        .map(|i| {
            let at = list + i * size as u64;
            Buffer {
                at,
                size: memory.read_u32_at(at).unwrap_or(0),
                kind: memory.read_u32_at(at + offsets[1] as u64).unwrap_or(0),
                data: read_ptr(memory, at + offsets[2] as u64),
            }
        })
        .collect()
}

fn kind(buffer: &Buffer) -> u32 {
    buffer.kind & 0x0FFF_FFFF
}

/// Set a SecBuffer's type and size, and its data pointer if given.
fn set(memory: &mut dyn GuestMemory, buffer: &Buffer, kind: u32, size: u32, data: Option<u64>) {
    let (offsets, _) = layout(SEC_BUFFER, memory.ptr_size() == 8);
    let _ = memory.write_u32_at(buffer.at, size);
    let _ = memory.write_u32_at(buffer.at + offsets[1] as u64, kind);
    if let Some(data) = data {
        let _ = memory.write_ptr_at(buffer.at + offsets[2] as u64, data);
    }
}

fn read_buffer(memory: &mut dyn GuestMemory, buffer: &Buffer) -> Vec<u8> {
    if buffer.data == 0 || buffer.size == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(buffer.data, buffer.size.min(0x100_0000) as usize).unwrap_or_default()
}

/// The protocols an SEC_APPLICATION_PROTOCOLS buffer offers for ALPN.
pub fn alpn_protocols(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let total = bytes.get(..4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let lists = bytes.get(4..(4 + total).min(bytes.len())).unwrap_or_default();
    let mut at = 0;
    while at + 6 <= lists.len() {
        let extension = u32::from_le_bytes(lists[at..at + 4].try_into().unwrap());
        let size = u16::from_le_bytes([lists[at + 4], lists[at + 5]]) as usize;
        let list = lists.get(at + 6..(at + 6 + size).min(lists.len())).unwrap_or_default();
        // SecApplicationProtocolNegotiationExt_ALPN.
        if extension == 2 {
            let mut i = 0;
            while i < list.len() {
                let length = list[i] as usize;
                if let Some(name) = list.get(i + 1..i + 1 + length) {
                    out.push(name.to_vec());
                }
                i += 1 + length;
            }
        }
        at += 6 + size;
    }
    out
}

/// The length of the whole record at the start of `bytes`, or how many
/// more bytes it needs: to `header` bytes first, then to its end.
pub fn record_length(bytes: &[u8], header: usize) -> Result<usize, usize> {
    let header = header.max(5);
    if bytes.len() < header {
        return Err(header - bytes.len());
    }
    let total = 5 + (usize::from(bytes[3]) << 8 | usize::from(bytes[4]));
    if bytes.len() < total {
        return Err(total - bytes.len());
    }
    Ok(total)
}

// ── TLS ──

#[derive(Debug)]
struct Clock;

impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        let secs = crate::win32::clock::now_secs();
        (secs > 0).then(|| UnixTime::since_unix_epoch(core::time::Duration::from_secs(secs as u64)))
    }
}

/// The server's certificate: the program's to check (manual), or OTW's
/// roots and the target name's.
#[derive(Debug)]
struct Verifier {
    manual: bool,
    check_name: bool,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.manual {
            return Ok(ServerCertVerified::assertion());
        }
        let roots = Arc::new(crate::win32::inet::tls::roots());
        let inner = WebPkiServerVerifier::builder_with_provider(roots, self.provider.clone())
            .build()
            .map_err(|_| rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer))?;
        match inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now) {
            Err(rustls::Error::InvalidCertificate(CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }))
                if !self.check_name =>
            {
                Ok(ServerCertVerified::assertion())
            }
            other => other,
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A cipher suite SChannel offers, with what it says of it.
struct Suite {
    id: CipherSuite,
    name: &'static str,
    /// AES's key length.
    bits: u32,
    /// SHA-384, else SHA-256.
    sha384: bool,
    /// A TLS 1.2 suite's certificate key: RSA, else ECDSA.
    rsa: bool,
}

/// In SChannel's order of preference. (TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256
/// was not seen on Windows; its answers follow the three that were.)
const SUITES: [Suite; 6] = [
    Suite { id: CipherSuite::TLS13_AES_256_GCM_SHA384, name: "TLS_AES_256_GCM_SHA384", bits: 256, sha384: true, rsa: false },
    Suite { id: CipherSuite::TLS13_AES_128_GCM_SHA256, name: "TLS_AES_128_GCM_SHA256", bits: 128, sha384: false, rsa: false },
    Suite { id: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, name: "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384", bits: 256, sha384: true, rsa: false },
    Suite { id: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, name: "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256", bits: 128, sha384: false, rsa: false },
    Suite { id: CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384, name: "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384", bits: 256, sha384: true, rsa: true },
    Suite { id: CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256, name: "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256", bits: 128, sha384: false, rsa: true },
];

/// The groups SChannel offers, in order.
const GROUPS: [NamedGroup; 2] = [NamedGroup::secp256r1, NamedGroup::secp384r1];

/// rustls's provider cut to what SChannel offers.
fn provider() -> CryptoProvider {
    let mut provider = rustls_rustcrypto::provider();
    provider.cipher_suites.retain(|s| SUITES.iter().any(|x| x.id == s.suite()));
    provider.cipher_suites.sort_by_key(|s| SUITES.iter().position(|x| x.id == s.suite()));
    provider.kx_groups.retain(|g| GROUPS.contains(&g.name()));
    provider.kx_groups.sort_by_key(|g| GROUPS.iter().position(|x| *x == g.name()));
    provider
}

/// The connection a credential and a context's request make with
/// `target`, offering `alpn`, and where its secrets are logged (for
/// tls-unique).
fn connect(credential: &Credential, requested: u32, target: &str, alpn: Vec<Vec<u8>>) -> Result<(UnbufferedClientConnection, Arc<unique::Secrets>), u32> {
    let provider = Arc::new(provider());
    let mut versions: Vec<&'static rustls::SupportedProtocolVersion> = Vec::new();
    if credential.tls13 {
        versions.push(&rustls::version::TLS13);
    }
    if credential.tls12 {
        versions.push(&rustls::version::TLS12);
    }
    if versions.is_empty() {
        return Err(SEC_E_ALGORITHM_MISMATCH);
    }
    let manual = credential.manual || requested & ISC_REQ_MANUAL_CRED_VALIDATION != 0;
    let name = ServerName::try_from(target.to_string()).ok();
    let verifier = Arc::new(Verifier { manual, check_name: name.is_some(), provider: provider.clone() });
    let mut config = rustls::ClientConfig::builder_with_details(provider, Arc::new(Clock))
        .with_protocol_versions(&versions)
        .map_err(|_| SEC_E_ALGORITHM_MISMATCH)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = alpn;
    let secrets = Arc::new(unique::Secrets::default());
    config.key_log = secrets.clone();
    // No target: no name sent (an address is not sent as SNI).
    let name = name.unwrap_or(ServerName::IpAddress(rustls::pki_types::IpAddr::V4(rustls::pki_types::Ipv4Addr::from([0u8, 0, 0, 0]))));
    let conn = UnbufferedClientConnection::new(Arc::new(config), name).map_err(|e| error_code(&e))?;
    Ok((conn, secrets))
}

/// The SSPI status for a TLS failure (as Windows answered: an untrusted
/// root, a server's handshake_failure alert, its protocol_version alert).
pub fn error_code(error: &rustls::Error) -> u32 {
    match error {
        rustls::Error::InvalidCertificate(error) => match error {
            CertificateError::UnknownIssuer | CertificateError::BadSignature => SEC_E_UNTRUSTED_ROOT,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => SEC_E_WRONG_PRINCIPAL,
            CertificateError::Expired
            | CertificateError::ExpiredContext { .. }
            | CertificateError::NotValidYet
            | CertificateError::NotValidYetContext { .. } => SEC_E_CERT_EXPIRED,
            _ => SEC_E_CERT_UNKNOWN,
        },
        rustls::Error::AlertReceived(AlertDescription::ProtocolVersion) => SEC_E_UNSUPPORTED_FUNCTION,
        rustls::Error::DecryptError => SEC_E_DECRYPT_FAILURE,
        rustls::Error::PeerIncompatible(_) => SEC_E_ALGORITHM_MISMATCH,
        _ => SEC_E_ILLEGAL_MESSAGE,
    }
}

/// Where a turn of the connection stopped.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    /// It needs more records.
    Blocked,
    /// The handshake is done (with a record's data if one was read).
    Open,
    Closed,
}

/// Run the connection over what it holds: encoded handshake data goes to
/// `out`, a record's data to `plain`.
fn turn(conn: &mut UnbufferedClientConnection, pending: &mut Vec<u8>, out: &mut Vec<u8>, plain: &mut Option<Vec<u8>>) -> Result<Turn, rustls::Error> {
    for _ in 0..64 {
        let UnbufferedStatus { mut discard, state } = conn.process_tls_records(&mut pending[..]);
        let mut result = None;
        match state? {
            ConnectionState::ReadTraffic(mut traffic) => {
                if let Some(record) = traffic.next_record() {
                    let record = record?;
                    discard += record.discard;
                    *plain = Some(record.payload.to_vec());
                }
                result = Some(Turn::Open);
            }
            ConnectionState::EncodeTlsData(mut encode) => {
                let start = out.len();
                out.resize(start + 2048, 0);
                loop {
                    match encode.encode(&mut out[start..]) {
                        Ok(written) => {
                            out.truncate(start + written);
                            break;
                        }
                        Err(EncodeError::InsufficientSize(size)) => out.resize(start + size.required_size, 0),
                        Err(_) => return Err(rustls::Error::General("encode".into())),
                    }
                }
            }
            ConnectionState::TransmitTlsData(transmit) => transmit.done(),
            ConnectionState::BlockedHandshake => result = Some(Turn::Blocked),
            ConnectionState::WriteTraffic(_) => result = Some(Turn::Open),
            ConnectionState::PeerClosed | ConnectionState::Closed => result = Some(Turn::Closed),
            _ => return Err(rustls::Error::General("state".into())),
        }
        pending.drain(..discard.min(pending.len()));
        if let Some(result) = result {
            return Ok(result);
        }
    }
    Err(rustls::Error::General("no progress".into()))
}

/// Do `write` with the connection's writer (once it is open), handshake
/// data it had to send first going to `out`.
fn with_writer<R>(conn: &mut UnbufferedClientConnection, out: &mut Vec<u8>, write: impl FnOnce(&mut WriteTraffic<'_, ClientConnectionData>) -> R) -> Option<R> {
    let mut write = Some(write);
    for _ in 0..8 {
        let status = conn.process_tls_records(&mut []);
        match status.state.ok()? {
            ConnectionState::WriteTraffic(mut traffic) => return Some((write.take()?)(&mut traffic)),
            ConnectionState::EncodeTlsData(mut encode) => {
                let start = out.len();
                out.resize(start + 2048, 0);
                let written = encode.encode(&mut out[start..]).ok()?;
                out.truncate(start + written);
            }
            ConnectionState::TransmitTlsData(transmit) => transmit.done(),
            _ => return None,
        }
    }
    None
}

/// A record's header and the most its trailer takes.
fn overhead(conn: &UnbufferedClientConnection) -> (usize, usize) {
    if conn.protocol_version() == Some(ProtocolVersion::TLSv1_3) {
        (5, 17)
    } else {
        // AES-GCM: the explicit nonce after the header.
        (13, 16)
    }
}

fn tls13(conn: &UnbufferedClientConnection) -> bool {
    conn.protocol_version() == Some(ProtocolVersion::TLSv1_3)
}

fn filetime(unix: i64) -> u64 {
    (unix + 11_644_473_600).max(0) as u64 * 10_000_000
}

/// The server's certificates, its own first.
fn peer_certificates(conn: &UnbufferedClientConnection) -> Vec<Vec<u8>> {
    conn.peer_certificates().map(|list| list.iter().map(|c| c.as_ref().to_vec()).collect()).unwrap_or_default()
}

/// A context's expiry: the server certificate's notAfter once it came.
fn expiry(conn: &UnbufferedClientConnection) -> u64 {
    match peer_certificates(conn).first().and_then(|der| Certificate::parse(der).map(|c| c.not_after)) {
        Some(not_after) => filetime(not_after),
        None => NEVER,
    }
}

// ── InitializeSecurityContext ──

/// Give `token` to the program in the output's SECBUFFER_TOKEN. As
/// Windows does (`isc1967`): with ISC_REQ_ALLOCATE_MEMORY and no TOKEN
/// buffer the first SECBUFFER_EMPTY one takes it and becomes the TOKEN
/// (libcurl's first call gives one EMPTY buffer, #1967); with neither, or
/// only an EMPTY one without that flag, it is SEC_E_INVALID_TOKEN.
fn give_token(ctx: &ApiContext, memory: &mut dyn GuestMemory, output: &[Buffer], requested: u32, token: &[u8]) -> Result<(), u32> {
    let allocate = requested & ISC_REQ_ALLOCATE_MEMORY != 0;
    let found = output.iter().find(|b| kind(b) == buffer::TOKEN).or_else(|| output.iter().find(|b| allocate && kind(b) == buffer::EMPTY));
    let Some(buffer) = found else {
        return if token.is_empty() { Ok(()) } else { Err(SEC_E_INVALID_TOKEN) };
    };
    if requested & ISC_REQ_ALLOCATE_MEMORY != 0 {
        let at = if token.is_empty() { 0 } else { hand_out(ctx, memory, token) };
        set(memory, buffer, buffer::TOKEN, token.len() as u32, Some(u64::from(at)));
        return Ok(());
    }
    if (buffer.size as usize) < token.len() {
        return Err(SEC_E_BUFFER_TOO_SMALL);
    }
    let _ = memory.write_bytes_at(buffer.data, token);
    set(memory, buffer, buffer::TOKEN, token.len() as u32, None);
    Ok(())
}

/// What one InitializeSecurityContext call does with a context.
struct Step {
    status: u32,
    token: Vec<u8>,
    /// Bytes of the input left (SECBUFFER_EXTRA) or missing
    /// (SECBUFFER_MISSING).
    extra: u32,
    missing: u32,
    expiry: u64,
    /// The alert a failed handshake sends, for SECBUFFER_ALERT.
    alert: Vec<u8>,
}

impl Step {
    fn new(status: u32) -> Self {
        Self { status, token: Vec::new(), extra: 0, missing: 0, expiry: 0, alert: Vec::new() }
    }
}

/// The handshake over the records in `input`.
fn handshake(context: &mut Context, input: &[u8]) -> Step {
    let mut at = 0;
    let mut used = false;
    let mut out = core::mem::take(&mut context.queued);
    let mut open = false;
    while !open {
        let length = match record_length(&input[at..], 5) {
            Ok(length) => length,
            Err(missing) if !used => return Step { missing: missing as u32, ..Step::new(SEC_E_INCOMPLETE_MESSAGE) },
            Err(_) => break,
        };
        let record = &input[at..at + length];
        context.pending.extend_from_slice(record);
        at += length;
        used = true;
        let mut plain = None;
        let sent = out.len();
        let turned = turn(&mut context.conn, &mut context.pending, &mut out, &mut plain);
        if let Some(transcript) = &mut context.transcript {
            transcript.server(record);
            transcript.client(&out[sent..]);
        }
        match turned {
            Ok(Turn::Blocked) => {}
            Ok(Turn::Open) => open = true,
            Ok(Turn::Closed) => return fail(context, SEC_E_ILLEGAL_MESSAGE),
            Err(error) => {
                let mut step = fail(context, error_code(&error));
                step.alert = pending_alert(&mut context.conn, &mut context.pending);
                return step;
            }
        }
    }
    let status = if open {
        context.phase = Phase::Open;
        if let Some(transcript) = context.transcript.take() {
            let suite = suite_of(&context.conn).map(|s| unique::Suite { sha384: s.sha384, aes256: s.bits == 256 });
            context.unique = suite.and_then(|suite| unique::tls_unique(&transcript, &context.secrets, tls13(&context.conn), suite));
        }
        SEC_E_OK
    } else {
        SEC_I_CONTINUE_NEEDED
    };
    Step { status, token: out, extra: (input.len() - at) as u32, missing: 0, expiry: expiry(&context.conn), alert: Vec::new() }
}

fn fail(context: &mut Context, code: u32) -> Step {
    context.phase = Phase::Failed(code);
    context.transcript = None;
    Step::new(code)
}

/// What rustls queued to send when the handshake failed: its alert
/// (encrypted once the handshake keys are in use, as TLS 1.3's after the
/// ServerHello). Asked over the records it failed in (`pending`): what it
/// keeps of a handshake message points into them.
fn pending_alert(conn: &mut UnbufferedClientConnection, pending: &mut [u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..4 {
        match conn.process_tls_records(pending).state {
            Ok(ConnectionState::EncodeTlsData(mut encode)) => {
                let start = out.len();
                out.resize(start + 256, 0);
                match encode.encode(&mut out[start..]) {
                    Ok(written) => out.truncate(start + written),
                    Err(_) => {
                        out.truncate(start);
                        break;
                    }
                }
            }
            Ok(ConnectionState::TransmitTlsData(transmit)) => transmit.done(),
            _ => break,
        }
    }
    out
}

/// Give `alert` to the program in the output's SECBUFFER_ALERT; nowhere
/// without one (as measured: the token stays empty).
fn give_alert(ctx: &ApiContext, memory: &mut dyn GuestMemory, output: &[Buffer], requested: u32, alert: &[u8]) {
    let Some(buffer) = output.iter().find(|b| kind(b) == buffer::ALERT) else { return };
    if alert.is_empty() {
        return;
    }
    if requested & ISC_REQ_ALLOCATE_MEMORY != 0 {
        let at = hand_out(ctx, memory, alert);
        set(memory, buffer, buffer::ALERT, alert.len() as u32, Some(u64::from(at)));
    } else if buffer.size as usize >= alert.len() {
        let _ = memory.write_bytes_at(buffer.data, alert);
        set(memory, buffer, buffer::ALERT, alert.len() as u32, None);
    }
}

/// A call on a context made before.
fn step(context: &mut Context, input: Option<&[u8]>) -> Step {
    match context.phase {
        Phase::Handshake => handshake(context, input.unwrap_or_default()),
        Phase::ShuttingDown => {
            let mut out = Vec::new();
            let sent = with_writer(&mut context.conn, &mut out, |traffic| {
                let mut buffer = vec![0; 64];
                loop {
                    match traffic.queue_close_notify(&mut buffer) {
                        Ok(written) => break Some(buffer[..written].to_vec()),
                        Err(EncryptError::InsufficientSize(size)) => buffer.resize(size.required_size, 0),
                        Err(_) => break None,
                    }
                }
            });
            out.extend(sent.flatten().unwrap_or_default());
            context.phase = Phase::Closed;
            Step { token: out, expiry: expiry(&context.conn), ..Step::new(SEC_E_OK) }
        }
        Phase::Closed => Step::new(SEC_E_INCOMPLETE_MESSAGE),
        Phase::Failed(code) => Step::new(code),
        Phase::Open => {
            // After SEC_I_RENEGOTIATE: the post-handshake record taken, what
            // followed it given back.
            let input = input.unwrap_or_default();
            let taken = context.renegotiate.take().unwrap_or(0).min(input.len());
            let token = core::mem::take(&mut context.queued);
            Step { token, extra: (input.len() - taken) as u32, expiry: expiry(&context.conn), ..Step::new(SEC_E_OK) }
        }
    }
}

fn initialize(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u32 {
    // (credential, context, target, request, reserved, data representation,
    // input, reserved, &new context, output, &attributes, &expiry)
    let requested = a[3] as u32;
    let input = buffers(memory, a[6]);
    let output = buffers(memory, a[9]);
    let token_at = input.iter().position(|b| kind(b) == buffer::TOKEN);
    let token = token_at.map(|i| read_buffer(memory, &input[i]));
    let existing = read_handle(memory, a[1]);
    let (step, id) = if existing == 0 {
        let credential = read_handle(memory, a[0]);
        let Some(credential) = ctx.shared.borrow().ext.get::<State>().credentials.get(&credential).cloned() else {
            return SEC_E_INVALID_HANDLE;
        };
        let alpn = input.iter().find(|b| kind(b) == buffer::APPLICATION_PROTOCOLS).map(|b| alpn_protocols(&read_buffer(memory, b))).unwrap_or_default();
        let target = text(memory, a[2], wide);
        let (conn, secrets) = match connect(&credential, requested, &target, alpn) {
            Ok(made) => made,
            Err(code) => return code,
        };
        let mut context = Context {
            conn,
            pending: Vec::new(),
            phase: Phase::Handshake,
            requested,
            renegotiate: None,
            queued: Vec::new(),
            transcript: Some(unique::Transcript::default()),
            secrets,
            unique: None,
        };
        let mut out = Vec::new();
        let mut plain = None;
        let status = match turn(&mut context.conn, &mut context.pending, &mut out, &mut plain) {
            Ok(Turn::Blocked) => SEC_I_CONTINUE_NEEDED,
            Ok(_) => SEC_E_INTERNAL_ERROR,
            Err(error) => error_code(&error),
        };
        if let Some(transcript) = &mut context.transcript {
            transcript.client(&out);
        }
        if status != SEC_I_CONTINUE_NEEDED {
            return status;
        }
        let id = new_id(ctx);
        ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.insert(id, context);
        write_handle(memory, a[8], id);
        (Step { token: out, ..Step::new(status) }, id)
    } else {
        let mut shared = ctx.shared.borrow_mut();
        let Some(context) = shared.ext.get_mut::<State>().contexts.get_mut(&existing) else {
            return SEC_E_INVALID_HANDLE;
        };
        context.requested = requested;
        (step(context, token.as_deref()), existing)
    };
    let _ = id;
    if let Err(code) = give_token(ctx, memory, &output, requested, &step.token) {
        return code;
    }
    give_alert(ctx, memory, &output, requested, &step.alert);
    // What was left of the input, or what it lacks: in the buffer after
    // the token.
    if let Some(next) = token_at.and_then(|i| input.get(i + 1)) {
        if step.missing != 0 {
            set(memory, next, buffer::MISSING, step.missing, None);
        } else if step.extra != 0 {
            set(memory, next, buffer::EXTRA, step.extra, None);
        }
    }
    if a[10] != 0 {
        let _ = memory.write_u32_at(a[10], requested);
    }
    if a[11] != 0 {
        let _ = memory.write_u64_at(a[11], step.expiry);
    }
    step.status
}

const SEC_E_INTERNAL_ERROR: u32 = 0x8009_0304;

// ── Messages ──

fn context_mut<R>(ctx: &ApiContext, id: u32, f: impl FnOnce(&mut Context) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().contexts.get_mut(&id).map(f)
}

fn encrypt(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, desc: u64) -> u32 {
    let list = buffers(memory, desc);
    let find = |wanted: u32| list.iter().find(|b| kind(b) == wanted).copied();
    let (header, data, trailer) = (find(buffer::HEADER), find(buffer::DATA), find(buffer::TRAILER));
    let plain = data.map(|d| read_buffer(memory, &d)).unwrap_or_default();
    let record = context_mut(ctx, id, |context| match context.phase {
        Phase::Open => {
            let (header_size, trailer_size) = overhead(&context.conn);
            let (Some(header), Some(data), Some(trailer)) = (header, data, trailer) else { return Err(SEC_E_ENCRYPT_FAILURE) };
            if (header.size as usize) < header_size || data.size as usize > MAX_MESSAGE || (trailer.size as usize) < trailer_size {
                return Err(SEC_E_ENCRYPT_FAILURE);
            }
            let mut ahead = Vec::new();
            let record = with_writer(&mut context.conn, &mut ahead, |traffic| {
                let mut buffer = vec![0; plain.len() + 64];
                loop {
                    match traffic.encrypt(&plain, &mut buffer) {
                        Ok(written) => break Some(buffer[..written].to_vec()),
                        Err(EncryptError::InsufficientSize(size)) => buffer.resize(size.required_size, 0),
                        Err(_) => break None,
                    }
                }
            });
            context.queued.extend(ahead);
            record.flatten().map(|r| (r, header_size)).ok_or(SEC_E_ENCRYPT_FAILURE)
        }
        Phase::Closed | Phase::ShuttingDown => Err(SEC_I_CONTEXT_EXPIRED),
        Phase::Handshake | Phase::Failed(_) => Err(SEC_E_INVALID_HANDLE),
    });
    let (record, header_size) = match record {
        None => return SEC_E_INVALID_HANDLE,
        Some(Err(code)) => return code,
        Some(Ok(record)) => record,
    };
    let (header, data, trailer) = (header.unwrap(), data.unwrap(), trailer.unwrap());
    if record.len() < header_size + plain.len() {
        // rustls makes no record of nothing (Windows makes an empty one):
        // nothing to send, a header and a trailer of none.
        if plain.is_empty() && record.is_empty() {
            set(memory, &header, buffer::HEADER, 0, None);
            set(memory, &trailer, buffer::TRAILER, 0, None);
            return SEC_E_OK;
        }
        return SEC_E_ENCRYPT_FAILURE;
    }
    let rest = &record[header_size + plain.len()..];
    if rest.len() > trailer.size as usize {
        return SEC_E_ENCRYPT_FAILURE;
    }
    let _ = memory.write_bytes_at(header.data, &record[..header_size]);
    let _ = memory.write_bytes_at(data.data, &record[header_size..header_size + plain.len()]);
    let _ = memory.write_bytes_at(trailer.data, rest);
    set(memory, &trailer, buffer::TRAILER, rest.len() as u32, None);
    SEC_E_OK
}

/// What DecryptMessage made of a record.
enum Read {
    Data(Vec<u8>),
    Renegotiate,
    Closed,
}

fn decrypt(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, desc: u64) -> u32 {
    let list = buffers(memory, desc);
    let Some(data) = list.iter().find(|b| kind(b) == buffer::DATA).copied() else { return SEC_E_INVALID_TOKEN };
    let bytes = read_buffer(memory, &data);
    let header = context_mut(ctx, id, |context| (overhead(&context.conn).0, context.phase));
    let Some((header, phase)) = header else { return SEC_E_INVALID_HANDLE };
    if matches!(phase, Phase::Handshake | Phase::Failed(_)) {
        return SEC_E_INVALID_HANDLE;
    }
    let length = match record_length(&bytes, header) {
        Ok(length) => length,
        Err(missing) => {
            for buffer in list.iter().take(2) {
                set(memory, buffer, buffer::MISSING, missing as u32, None);
            }
            return SEC_E_INCOMPLETE_MESSAGE;
        }
    };
    let read = context_mut(ctx, id, |context| {
        context.pending.extend_from_slice(&bytes[..length]);
        let mut out = Vec::new();
        let mut plain = None;
        let turned = turn(&mut context.conn, &mut context.pending, &mut out, &mut plain);
        context.queued.extend(out);
        match turned {
            Ok(Turn::Closed) => Ok(Read::Closed),
            Ok(_) => match plain {
                Some(plain) => Ok(Read::Data(plain)),
                None => {
                    context.renegotiate = Some(length);
                    Ok(Read::Renegotiate)
                }
            },
            Err(rustls::Error::AlertReceived(AlertDescription::CloseNotify)) => Ok(Read::Closed),
            Err(error) => Err(error_code(&error)),
        }
    });
    let given = bytes.len() as u32;
    let length = length as u32;
    let header = header as u32;
    // Where in the program's buffer, whole.
    let within = |offset: u32| data.data + u64::from(offset);
    let place = |memory: &mut dyn GuestMemory, index: usize, kind: u32, size: u32, at: u64| {
        if let Some(buffer) = list.get(index) {
            set(memory, buffer, kind, size, Some(at));
        }
    };
    match read {
        None => SEC_E_INVALID_HANDLE,
        Some(Err(code)) => code,
        Some(Ok(Read::Closed)) => SEC_I_CONTEXT_EXPIRED,
        Some(Ok(Read::Data(plain))) => {
            let size = plain.len() as u32;
            let _ = memory.write_bytes_at(within(header), &plain);
            place(memory, 0, buffer::HEADER, header, data.data);
            place(memory, 1, buffer::DATA, size, within(header));
            place(memory, 2, buffer::TRAILER, given - header - size, within(header + size));
            if given > length {
                place(memory, 3, buffer::EXTRA, given - length, within(length));
            }
            SEC_E_OK
        }
        Some(Ok(Read::Renegotiate)) => {
            // The record marked as a handshake one, the whole buffer given
            // back for InitializeSecurityContext.
            let _ = memory.write_bytes_at(data.data, &[22]);
            place(memory, 0, buffer::HEADER, header, data.data);
            place(memory, 1, buffer::DATA, 0, within(header));
            place(memory, 2, buffer::TRAILER, given - header, within(header));
            place(memory, 3, buffer::EXTRA, given, data.data);
            SEC_I_RENEGOTIATE
        }
    }
}

// ── QueryContextAttributes ──

fn suite_of(conn: &UnbufferedClientConnection) -> Option<&'static Suite> {
    let id = conn.negotiated_cipher_suite()?.suite();
    SUITES.iter().find(|s| s.id == id)
}

/// The negotiated group's number and strength (P-256: 23, 256 bits).
fn group(conn: &UnbufferedClientConnection) -> (u32, u32) {
    match conn.negotiated_key_exchange_group().map(|g| g.name()) {
        Some(NamedGroup::secp384r1) => (24, 384),
        Some(NamedGroup::secp256r1) => (23, 256),
        Some(other) => (u32::from(u16::from(other)), 0),
        None => (0, 0),
    }
}

/// CALG_AES_128 / CALG_AES_256, CALG_SHA_256 / CALG_SHA_384,
/// CALG_ECDH_EPHEM.
fn algorithms(suite: &Suite) -> (u32, u32) {
    (if suite.bits == 256 { 0x6610 } else { 0x660E }, if suite.sha384 { 0x800D } else { 0x800C })
}
const CALG_ECDH_EPHEM: u32 = 0xAE06;

/// The answer of attribute `attribute` for an open context, as bytes for
/// the program's buffer, or a status.
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: &Context, attribute: u32) -> Result<Vec<u8>, u32> {
    let conn = &context.conn;
    let wide = memory.ptr_size() == 8;
    let pointer = |value: u32| if wide { u64::from(value).to_le_bytes().to_vec() } else { value.to_le_bytes().to_vec() };
    let v13 = tls13(conn);
    let protocol = if v13 { SP_PROT_TLS1_3_CLIENT } else { SP_PROT_TLS1_2_CLIENT };
    let suite = suite_of(conn);
    let (group, strength) = group(conn);
    Ok(match attribute {
        attr::SIZES => {
            // cbMaxToken, cbMaxSignature, cbBlockSize, cbSecurityTrailer.
            let mut out = vec![0; 16];
            put_u32(&mut out, 0, 16368);
            put_u32(&mut out, 4, 16);
            put_u32(&mut out, 8, 16);
            put_u32(&mut out, 12, if v13 { 22 } else { 29 });
            out
        }
        attr::STREAM_SIZES => {
            let mut out = vec![0; 20];
            let (header, trailer) = if v13 { (5, 44) } else { (13, 16) };
            put_u32(&mut out, 0, header);
            put_u32(&mut out, 4, trailer);
            put_u32(&mut out, 8, MAX_MESSAGE as u32);
            put_u32(&mut out, 12, 4);
            put_u32(&mut out, 16, 16);
            out
        }
        attr::LIFESPAN => {
            let certificates = peer_certificates(conn);
            let certificate = certificates.first().and_then(|d| Certificate::parse(d).map(|c| (c.not_before, c.not_after)));
            let (start, end) = certificate.map_or((0, NEVER), |(a, b)| (filetime(a), filetime(b)));
            [start.to_le_bytes(), end.to_le_bytes()].concat()
        }
        attr::CONNECTION_INFO => {
            let suite = suite.ok_or(SEC_E_INVALID_HANDLE)?;
            let (cipher, hash) = algorithms(suite);
            let mut out = vec![0; 28];
            put_u32(&mut out, 0, protocol);
            put_u32(&mut out, 4, cipher);
            put_u32(&mut out, 8, suite.bits);
            put_u32(&mut out, 12, hash);
            put_u32(&mut out, 20, if v13 { 0 } else { CALG_ECDH_EPHEM });
            put_u32(&mut out, 24, strength);
            out
        }
        attr::CONNECTION_INFO_EX => {
            let suite = suite.ok_or(SEC_E_INVALID_HANDLE)?;
            let mut out = vec![0; 404];
            put_u32(&mut out, 0, 1);
            put_u32(&mut out, 4, protocol);
            put_wide(&mut out, 8, "AES");
            put_u32(&mut out, 136, suite.bits);
            if !v13 {
                put_wide(&mut out, 272, "ECDH");
            }
            put_u32(&mut out, 400, strength);
            out
        }
        attr::CIPHER_INFO => {
            let suite = suite.ok_or(SEC_E_INVALID_HANDLE)?;
            let number = u32::from(u16::from(suite.id));
            let mut out = vec![0; 680];
            put_u32(&mut out, 0, 1);
            put_u32(&mut out, 4, if v13 { 0x304 } else { 0x303 });
            put_u32(&mut out, 8, number);
            put_u32(&mut out, 12, number);
            put_wide(&mut out, 16, suite.name);
            put_wide(&mut out, 144, "AES");
            put_u32(&mut out, 272, suite.bits);
            put_u32(&mut out, 276, 16);
            if !v13 {
                put_wide(&mut out, 412, "ECDH");
                put_u32(&mut out, 544, 65536);
                put_wide(&mut out, 548, if suite.rsa { "RSA" } else { "ECDSA" });
            }
            put_u32(&mut out, 676, group);
            out
        }
        attr::APPLICATION_PROTOCOL => {
            let mut out = vec![0; 264];
            if let Some(protocol) = conn.alpn_protocol() {
                // SecApplicationProtocolNegotiationStatus_Success, _ALPN.
                put_u32(&mut out, 0, 1);
                put_u32(&mut out, 4, 2);
                out[8] = protocol.len().min(255) as u8;
                let n = protocol.len().min(255);
                out[9..9 + n].copy_from_slice(&protocol[..n]);
            }
            out
        }
        attr::REMOTE_CERT_CONTEXT | attr::REMOTE_CERT_CHAIN => {
            // A store of its own each time, holding what the server sent,
            // its certificate first.
            let certificates = peer_certificates(conn);
            if certificates.is_empty() {
                return Err(SEC_E_NO_CREDENTIALS);
            }
            pointer(remote_context(ctx, memory, &certificates))
        }
        attr::LOCAL_CERT_CONTEXT => return Err(SEC_E_NO_CREDENTIALS),
        attr::ISSUER_LIST_EX => vec![0; if wide { 16 } else { 8 }],
        attr::SESSION_INFO => vec![0; 40],
        attr::ENDPOINT_BINDINGS | attr::UNIQUE_BINDINGS => {
            let bindings = if attribute == attr::UNIQUE_BINDINGS {
                // As SECPKG_ATTR_ENDPOINT_BINDINGS: SecPkgContext_Bindings,
                // the block freed with FreeContextBuffer (round 1654).
                channel_bindings(b"tls-unique:", context.unique.as_deref().ok_or(SEC_E_UNSUPPORTED_FUNCTION)?)
            } else {
                let certificates = peer_certificates(conn);
                endpoint_bindings(certificates.first().ok_or(SEC_E_NO_CREDENTIALS)?)
            };
            let at = hand_out(ctx, memory, &bindings);
            let mut out = vec![0; if wide { 16 } else { 8 }];
            put_u32(&mut out, 0, bindings.len() as u32);
            let p = pointer(at);
            let offset = if wide { 8 } else { 4 };
            out[offset..offset + p.len()].copy_from_slice(&p);
            out
        }
        _ => return Err(SEC_E_UNSUPPORTED_FUNCTION),
    })
}

/// A CERT_CONTEXT of `certificates[0]` in a new store holding them all,
/// enumerated in the order given.
pub fn remote_context(ctx: &ApiContext, memory: &mut dyn GuestMemory, certificates: &[Vec<u8>]) -> u32 {
    let store = super::certstore::new_store(ctx);
    let mut first = 0;
    // A store gives its newest first.
    for (i, der) in certificates.iter().enumerate().rev() {
        let at = super::certstore::context_in(ctx, memory, store, der);
        if i == 0 {
            first = at;
        }
    }
    first
}

/// SEC_CHANNEL_BINDINGS with "tls-server-end-point:" and the hash of the
/// server's certificate (RFC 5929: its signature's hash, SHA-256 for MD5
/// and SHA-1).
pub fn endpoint_bindings(der: &[u8]) -> Vec<u8> {
    use crate::win32::trust::pkcs7::Hash;
    const SHA384: &[&[u8]] = &[&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03], &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C]];
    const SHA512: &[&[u8]] = &[&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04], &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D]];
    let algorithm = Certificate::parse(der).map(|c| c.signature_algorithm).unwrap_or_default();
    let hash = if SHA384.contains(&algorithm) {
        Hash::Sha384
    } else if SHA512.contains(&algorithm) {
        Hash::Sha512
    } else {
        Hash::Sha256
    };
    channel_bindings(b"tls-server-end-point:", &hash.digest(der))
}

/// SEC_CHANNEL_BINDINGS with no addresses and application data `prefix`
/// and `value`, after the structure.
pub fn channel_bindings(prefix: &[u8], value: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 32];
    put_u32(&mut out, 24, (prefix.len() + value.len()) as u32);
    put_u32(&mut out, 28, 32);
    out.extend(prefix);
    out.extend(value);
    out
}

fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, attribute: u32, out: u64) -> u32 {
    // Taken out for the call: answering adds certificates to stores.
    let Some(context) = ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.remove(&id) else { return SEC_E_INVALID_HANDLE };
    let result = if matches!(context.phase, Phase::Handshake | Phase::Failed(_)) {
        Err(SEC_E_INVALID_HANDLE)
    } else {
        answer(ctx, memory, &context, attribute)
    };
    ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.insert(id, context);
    match result {
        Ok(bytes) => {
            if out != 0 {
                let _ = memory.write_bytes_at(out, &bytes);
            }
            SEC_E_OK
        }
        Err(code) => code,
    }
}

/// The package's functions take a 64-bit program's handles' addresses,
/// buffer descriptions, buffers, names and outs whole (#2157); the
/// credentials and contexts are ids of OTW's, the blocks it hands out its
/// own, below 4 GiB.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let a = args;
    let wide = name.ends_with('W');
    let status = match name {
        // (&count, &list)
        "EnumerateSecurityPackagesW" | "EnumerateSecurityPackagesA" => {
            let list = package_infos(ctx, memory, &PACKAGES, wide);
            if a[0] != 0 {
                let _ = memory.write_u32_at(a[0], PACKAGES.len() as u32);
            }
            if a[1] != 0 {
                let _ = memory.write_ptr_at(a[1], u64::from(list));
            }
            SEC_E_OK
        }
        // (name, &info)
        "QuerySecurityPackageInfoW" | "QuerySecurityPackageInfoA" => match package(&text(memory, a[0], wide)) {
            Some(found) => {
                let info = package_infos(ctx, memory, &[found], wide);
                let _ = memory.write_ptr_at(a[1], u64::from(info));
                SEC_E_OK
            }
            None => SEC_E_SECPKG_NOT_FOUND,
        },
        "AcquireCredentialsHandleW" | "AcquireCredentialsHandleA" => acquire(ctx, memory, a, wide),
        "FreeCredentialsHandle" => {
            let id = read_handle(memory, a[0]);
            if ctx.shared.borrow_mut().ext.get_mut::<State>().credentials.remove(&id).is_some() { SEC_E_OK } else { SEC_E_INVALID_HANDLE }
        }
        "InitializeSecurityContextW" | "InitializeSecurityContextA" => initialize(ctx, memory, a, wide),
        "DeleteSecurityContext" => {
            let id = read_handle(memory, a[0]);
            if ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.remove(&id).is_some() { SEC_E_OK } else { SEC_E_INVALID_HANDLE }
        }
        // (context, attribute, buffer)
        "QueryContextAttributesW" | "QueryContextAttributesA" => {
            let id = read_handle(memory, a[0]);
            query(ctx, memory, id, a[1] as u32, a[2])
        }
        // (context, quality, message, sequence number)
        "EncryptMessage" => {
            let id = read_handle(memory, a[0]);
            encrypt(ctx, memory, id, a[2])
        }
        // (context, message, sequence number, &quality)
        "DecryptMessage" => {
            let id = read_handle(memory, a[0]);
            decrypt(ctx, memory, id, a[1])
        }
        // (context, input)
        "ApplyControlToken" => {
            let id = read_handle(memory, a[0]);
            let list = buffers(memory, a[1]);
            let control = list.first().filter(|b| kind(b) == buffer::TOKEN && b.size >= 4).map(|b| memory.read_u32_at(b.data).unwrap_or(0));
            match context_mut(ctx, id, |context| {
                if control != Some(SCHANNEL_SHUTDOWN) {
                    return SEC_E_UNSUPPORTED_FUNCTION;
                }
                if context.phase == Phase::Open {
                    context.phase = Phase::ShuttingDown;
                }
                SEC_E_OK
            }) {
                Some(status) => status,
                None => SEC_E_INVALID_HANDLE,
            }
        }
        // A block the packages handed out (OTW's other answers have none).
        "FreeContextBuffer" => {
            let block = own(a[0]);
            if ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.remove(&block) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            SEC_E_OK
        }
        _ => return None,
    };
    Some(u64::from(status))
}

#[cfg(test)]
#[path = "schannel_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "schannel_high_tests.rs"]
mod high_tests;
