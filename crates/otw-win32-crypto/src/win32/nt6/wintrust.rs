//! WINTRUST's `WinVerifyTrust` and the CRYPT32 functions programs read a
//! signature with (#141), for 32- and 64-bit programs.
//!
//! - `WinVerifyTrust(Ex)` with WINTRUST_ACTION_GENERIC_VERIFY_V2 (and the
//!   older Authenticode and driver actions, checked the same way) on a
//!   file (WTD_CHOICE_FILE, by its open `hFile` or its path) or a file in
//!   memory (WTD_CHOICE_BLOB): the Authenticode check of `win32::trust`.
//!   Catalogs (WTD_CHOICE_CATALOG):
//!   OTW has none, so no file is signed through one (TRUST_E_NOSIGNATURE).
//!   With WTD_STATEACTION_VERIFY it keeps the result for
//!   `WTHelperProvDataFromStateData`, `WTHelperGetProvSignerFromChain` and
//!   `WTHelperGetProvCertFromChain` (the signer and its chain), until
//!   WTD_STATEACTION_CLOSE.
//! - `CryptQueryObject` on a signed PE file (the PKCS#7 it embeds), a
//!   PKCS#7 or a certificate, as a file or in memory: a message
//!   (`CryptMsgGetParam`: the signers, their CMSG_SIGNER_INFO, the
//!   certificates) and a store of its certificates
//!   (`CertFindCertificateInStore`, `CertEnumCertificatesInStore`).
//! - `CertGetNameString`, `CertNameToStr`: names as Windows writes them.
//!
//! Firefox's stub installer checks the full installer it downloaded this
//! way (its CertCheck plug-in): WinVerifyTrust must answer 0, and the
//! signer's simple display name must be "Mozilla Corporation" and its
//! issuer's the code-signing CA's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::fail;
use crate::win32::trust::{
    authenticode::{self, codes, Verified},
    der,
    pkcs7::{self, Certificate, SignedData, SignerInfo},
};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
/// As measured (chain1610 round r1718, a second signer asked for, #1628).
const CRYPT_E_INVALID_INDEX: u32 = 0x8009_1008;
const CRYPT_E_NO_MATCH: u32 = 0x8009_2009;
/// HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND), as CryptQueryObject fails on a file it cannot read.
const CRYPT_E_FILE_ERROR: u32 = 0x8007_0002;
/// X509_ASN_ENCODING | PKCS_7_ASN_ENCODING.
const ENCODING: u32 = 0x0001_0001;

/// The functions, for the 32-bit programs' list too.
pub const FUNCTIONS: &[&str] = &[
    "WinVerifyTrust",
    "WinVerifyTrustEx",
    "WTHelperProvDataFromStateData",
    "WTHelperGetProvSignerFromChain",
    "WTHelperGetProvCertFromChain",
    "CryptQueryObject",
    "CryptMsgGetParam",
    "CryptMsgClose",
    "CertFindCertificateInStore",
    "CertEnumCertificatesInStore",
    "CertGetNameStringW",
    "CertGetNameStringA",
    "CertNameToStrW",
    "CertNameToStrA",
    "CertFreeCertificateContext",
    "CertDuplicateCertificateContext",
    "CertCloseStore",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WTHelperProvDataFromStateData" | "CryptMsgClose" | "CertFreeCertificateContext" | "CertDuplicateCertificateContext" => 1,
        "WTHelperGetProvCertFromChain" | "CertEnumCertificatesInStore" | "CertCloseStore" => 2,
        "WinVerifyTrust" | "WinVerifyTrustEx" => 3,
        "WTHelperGetProvSignerFromChain" => 4,
        "CryptMsgGetParam" | "CertNameToStrW" | "CertNameToStrA" => 5,
        "CertFindCertificateInStore" | "CertGetNameStringW" | "CertGetNameStringA" => 6,
        "CryptQueryObject" => 11,
        _ => return None,
    })
}

/// What the process holds of these APIs.
#[derive(Debug, Default)]
pub struct State {
    /// Stores of certificates (from CryptQueryObject): handle to the
    /// certificates.
    stores: HashMap<u32, Vec<Vec<u8>>>,
    /// Messages: handle to the PKCS#7.
    messages: HashMap<u32, Vec<u8>>,
    /// Certificate contexts handed out: address to (store, index).
    contexts: HashMap<u32, (u32, usize)>,
    /// WinVerifyTrust's kept results: state handle to the provider data's
    /// address.
    states: HashMap<u32, u32>,
}

// ── Structures in the program's pointer size ──

/// A field of a structure: its size and alignment follow the pointer size.
#[derive(Clone, Copy)]
pub(crate) enum F {
    /// DWORD.
    D,
    /// A pointer or handle.
    P,
    /// FILETIME (two DWORDs).
    T,
    /// GUID.
    G,
    /// Where a structure inside this one starts or ends: aligned to a
    /// pointer (no field of its own).
    Align,
}

/// Offsets of `fields` and the structure's size.
pub(crate) fn layout(fields: &[F], wide: bool) -> (Vec<usize>, usize) {
    let pointer = if wide { 8 } else { 4 };
    let mut offset = 0usize;
    let mut out = Vec::new();
    let mut largest = 4;
    for field in fields {
        let (size, align) = match field {
            F::D => (4, 4),
            F::P => (pointer, pointer),
            F::T => (8, 4),
            F::G => (16, 4),
            F::Align => (0, pointer),
        };
        largest = largest.max(align);
        offset = (offset + align - 1) / align * align;
        if matches!(field, F::Align) {
            continue;
        }
        out.push(offset);
        offset += size;
    }
    (out, (offset + largest - 1) / largest * largest)
}

/// Bytes being laid out at `base`: structures and the data they point to.
pub(crate) struct Builder {
    base: u64,
    wide: bool,
    bytes: Vec<u8>,
}

impl Builder {
    pub(crate) fn new(base: u64, wide: bool) -> Self {
        Self { base, wide, bytes: Vec::new() }
    }

    pub(crate) fn wide(&self) -> bool {
        self.wide
    }

    pub(crate) fn align(&mut self) {
        while self.bytes.len() % 8 != 0 {
            self.bytes.push(0);
        }
    }

    /// Room for a structure; its fields' offsets in the bytes.
    pub(crate) fn structure(&mut self, fields: &[F]) -> Vec<usize> {
        self.align();
        let start = self.bytes.len();
        let (offsets, size) = layout(fields, self.wide);
        self.bytes.resize(start + size, 0);
        offsets.into_iter().map(|o| start + o).collect()
    }

    /// Room for `count` structures back to back, as a C array has them
    /// (element `i` at `i * sizeof`: a 32-bit CRYPT_ATTRIBUTE is 12 bytes,
    /// a CRYPT_PROVIDER_CERT 60, with no gap between them, #1629); the
    /// offsets of each one's fields.
    pub(crate) fn array(&mut self, fields: &[F], count: usize) -> Vec<Vec<usize>> {
        self.align();
        let start = self.bytes.len();
        let (offsets, size) = layout(fields, self.wide);
        self.bytes.resize(start + count * size, 0);
        (0..count).map(|i| offsets.iter().map(|o| start + i * size + o).collect()).collect()
    }

    /// Data; its address.
    pub(crate) fn data(&mut self, data: &[u8]) -> u64 {
        self.align();
        let at = self.address(self.bytes.len());
        self.bytes.extend_from_slice(data);
        at
    }

    pub(crate) fn address(&self, offset: usize) -> u64 {
        self.base + offset as u64
    }

    pub(crate) fn dword(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn pointer(&mut self, at: usize, value: u64) {
        if self.wide {
            self.bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        } else {
            self.dword(at, value as u32);
        }
    }

    pub(crate) fn filetime(&mut self, at: usize, unix: i64) {
        let ticks = (unix + 11_644_473_600).max(0) as u64 * 10_000_000;
        self.bytes[at..at + 8].copy_from_slice(&ticks.to_le_bytes());
    }

    /// A CRYPT_DATA_BLOB (cbData, pbData) at `at` and `at_pointer`.
    pub(crate) fn blob(&mut self, at: usize, at_pointer: usize, data: &[u8]) {
        self.dword(at, data.len() as u32);
        let address = if data.is_empty() { 0 } else { self.data(data) };
        self.pointer(at_pointer, address);
    }

    /// An OID's dotted text, terminated (ANSI); its address.
    pub(crate) fn oid(&mut self, oid: &[u8]) -> u64 {
        let mut text = der::oid_text(oid).into_bytes();
        text.push(0);
        self.data(&text)
    }

    /// A CRYPT_ALGORITHM_IDENTIFIER (pszObjId, Parameters) from an
    /// AlgorithmIdentifier element, at `fields[0..3]`.
    fn algorithm(&mut self, fields: &[usize], element: &[u8]) {
        let mut parts = der::parse(element).map(|e| e.children());
        let oid = parts.as_mut().and_then(|p| p.next(der::OID)).map(|o| o.value).unwrap_or_default();
        let parameters = parts.as_mut().and_then(|p| p.next_any()).map(|p| p.raw).unwrap_or_default();
        let address = self.oid(oid);
        self.pointer(fields[0], address);
        self.blob(fields[1], fields[2], parameters);
    }
}

/// An INTEGER's bytes as CRYPT_INTEGER_BLOB has them: little-endian.
pub(crate) fn little_endian(big: &[u8]) -> Vec<u8> {
    big.iter().rev().copied().collect()
}

/// CERT_INFO's fields.
pub(crate) const CERT_INFO: &[F] = &[
    F::D, // dwVersion
    F::Align, F::D, F::P, // SerialNumber
    F::P, F::D, F::P, // SignatureAlgorithm
    F::D, F::P, // Issuer
    F::T, F::T, // NotBefore, NotAfter
    F::D, F::P, // Subject
    F::P, F::D, F::P, F::D, F::P, F::D, F::Align, // SubjectPublicKeyInfo: Algorithm, PublicKey (cb, pb, unused bits)
    F::D, F::P, F::D, F::Align, // IssuerUniqueId
    F::D, F::P, F::D, F::Align, // SubjectUniqueId
    F::D, F::P, // cExtension, rgExtension
];

/// A CERT_INFO of a certificate.
fn cert_info(b: &mut Builder, certificate: &Certificate<'_>) -> u64 {
    let f = b.structure(CERT_INFO);
    let at = b.address(f[0]);
    let version = der::parse(certificate.raw)
        .and_then(|c| c.children().next(der::SEQUENCE))
        .and_then(|t| t.children().next(der::context(0)))
        .and_then(|v| v.children().next(der::INTEGER))
        .and_then(|v| v.value.last().copied())
        .unwrap_or(0);
    b.dword(f[0], u32::from(version));
    b.blob(f[1], f[2], &little_endian(certificate.serial));
    let signature_algorithm = der::parse(certificate.raw)
        .and_then(|c| {
            let mut outer = c.children();
            outer.next(der::SEQUENCE)?;
            outer.next(der::SEQUENCE)
        })
        .map(|a| a.raw)
        .unwrap_or_default();
    b.algorithm(&f[3..6], signature_algorithm);
    b.blob(f[6], f[7], certificate.issuer);
    b.filetime(f[8], certificate.not_before);
    b.filetime(f[9], certificate.not_after);
    b.blob(f[10], f[11], certificate.subject);
    let mut key = der::parse(certificate.public_key_info).map(|k| k.children());
    let key_algorithm = key.as_mut().and_then(|k| k.next(der::SEQUENCE)).map(|a| a.raw).unwrap_or_default();
    b.algorithm(&f[12..15], key_algorithm);
    b.blob(f[15], f[16], certificate.public_key().unwrap_or_default());
    at
}

/// CERT_CONTEXT's fields.
pub(crate) const CERT_CONTEXT: &[F] = &[F::D, F::P, F::D, F::P, F::P];

/// A CERT_CONTEXT for a certificate in `store`.
pub(crate) fn cert_context(b: &mut Builder, der: &[u8], store: u32) -> u64 {
    let f = b.structure(CERT_CONTEXT);
    let at = b.address(f[0]);
    b.dword(f[0], ENCODING & 0xFFFF);
    let encoded = b.data(der);
    b.pointer(f[1], encoded);
    b.dword(f[2], der.len() as u32);
    if let Some(certificate) = Certificate::parse(der) {
        let info = cert_info(b, &certificate);
        b.pointer(f[3], info);
    }
    b.pointer(f[4], u64::from(store));
    at
}

/// CMSG_SIGNER_INFO's fields.
const SIGNER_INFO: &[F] = &[
    F::D, // dwVersion
    F::Align, F::D, F::P, // Issuer
    F::D, F::P, // SerialNumber
    F::P, F::D, F::P, // HashAlgorithm
    F::P, F::D, F::P, // HashEncryptionAlgorithm
    F::D, F::P, // EncryptedHash
    F::D, F::P, // AuthAttrs
    F::D, F::P, // UnauthAttrs
];

/// CRYPT_ATTRIBUTES (cAttr, rgAttr) at `count` and `pointer`.
fn attributes(b: &mut Builder, count: usize, pointer: usize, list: &[pkcs7::Attribute<'_>]) {
    b.dword(count, list.len() as u32);
    if list.is_empty() {
        return;
    }
    let items = b.array(&[F::P, F::D, F::P], list.len());
    b.pointer(pointer, b.address(items[0][0]));
    for (item, attribute) in items.iter().zip(list) {
        let oid = b.oid(attribute.oid);
        b.pointer(item[0], oid);
        b.dword(item[1], attribute.values.len() as u32);
        let blobs = b.array(&[F::D, F::P], attribute.values.len());
        if let Some(first) = blobs.first() {
            b.pointer(item[2], b.address(first[0]));
        }
        for (blob, value) in blobs.iter().zip(&attribute.values) {
            b.blob(blob[0], blob[1], value.raw);
        }
    }
}

/// A CMSG_SIGNER_INFO.
fn signer_info(b: &mut Builder, signer: &SignerInfo<'_>) -> u64 {
    let f = b.structure(SIGNER_INFO);
    let at = b.address(f[0]);
    b.dword(f[0], signer.version);
    if let pkcs7::SignerId::IssuerSerial { issuer, serial } = signer.id {
        b.blob(f[1], f[2], issuer);
        b.blob(f[3], f[4], &little_endian(serial));
    }
    b.algorithm(&f[5..8], signer.digest_algorithm_raw);
    b.algorithm(&f[8..11], signer.signature_algorithm_raw);
    b.blob(f[11], f[12], signer.signature);
    attributes(b, f[13], f[14], &signer.signed());
    attributes(b, f[15], f[16], &signer.unsigned());
    at
}

/// Lay out with `build` at a new block of the process's heap; its address.
pub(crate) fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, build: impl Fn(&mut Builder) -> u64) -> u32 {
    let wide = memory.ptr_size() == 8;
    let mut probe = Builder::new(0, wide);
    build(&mut probe);
    let block = super::alloc(ctx, probe.bytes.len().max(8) as u32);
    let mut builder = Builder::new(u64::from(block), wide);
    let at = build(&mut builder);
    let _ = memory.write_bytes(block, &builder.bytes);
    at as u32
}

/// Answer a "how big, then fill" query (CryptMsgGetParam): the bytes
/// `build` lays out at the caller's buffer. Both addresses whole: a
/// 64-bit program's may be above 4 GiB (#2157).
fn answer(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, size: u64, build: impl Fn(&mut Builder) -> u64) -> u64 {
    let wide = memory.ptr_size() == 8;
    let mut probe = Builder::new(0, wide);
    build(&mut probe);
    let needed = probe.bytes.len() as u32;
    if size == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    if out == 0 {
        let _ = memory.write_u32_at(size, needed);
        return 1;
    }
    if memory.read_u32_at(size).unwrap_or(0) < needed {
        let _ = memory.write_u32_at(size, needed);
        return fail(ctx, ERROR_MORE_DATA);
    }
    let mut builder = Builder::new(out, wide);
    build(&mut builder);
    let _ = memory.write_bytes_at(out, &builder.bytes);
    let _ = memory.write_u32_at(size, needed);
    1
}

// ── WinVerifyTrust ──

/// The actions checked as Authenticode: WINTRUST_ACTION_GENERIC_VERIFY_V2,
/// WIN_SPUB_ACTION_PUBLISHED_SOFTWARE, DRIVER_ACTION_VERIFY.
const ACTIONS: [[u8; 16]; 3] = [
    guid(0x00AA_C56B, 0xCD44, 0x11D0, [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]),
    guid(0x64B9_D180, 0x8DA2, 0x11CF, [0x87, 0x36, 0x00, 0xAA, 0x00, 0xA4, 0x85, 0x57]),
    guid(0xF750_E6C3, 0x38EE, 0x11D1, [0x85, 0xE5, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]),
];

const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> [u8; 16] {
    let a = a.to_le_bytes();
    let b = b.to_le_bytes();
    let c = c.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]
}

/// WINTRUST_DATA's fields.
const WINTRUST_DATA: &[F] = &[
    F::D, // cbStruct
    F::P, // pPolicyCallbackData
    F::P, // pSIPClientData
    F::D, // dwUIChoice
    F::D, // fdwRevocationChecks
    F::D, // dwUnionChoice
    F::P, // pFile / pCatalog / pBlob / ...
    F::D, // dwStateAction
    F::P, // hWVTStateData
    F::P, // pwszURLReference
    F::D, // dwProvFlags
    F::D, // dwUIContext
    F::P, // pSignatureSettings
];
/// WINTRUST_FILE_INFO: cbStruct, pcwszFilePath, hFile, pgKnownSubject.
const FILE_INFO: &[F] = &[F::D, F::P, F::P, F::P];
/// WINTRUST_BLOB_INFO: cbStruct, gSubject, pcwszDisplayName, cbMemObject,
/// pbMemObject, cbMemSignedMsg, pbMemSignedMsg.
const BLOB_INFO: &[F] = &[F::D, F::G, F::P, F::D, F::P, F::D, F::P];

const WTD_CHOICE_FILE: u32 = 1;
const WTD_CHOICE_CATALOG: u32 = 2;
const WTD_CHOICE_BLOB: u32 = 3;
const WTD_STATEACTION_VERIFY: u32 = 1;
const WTD_STATEACTION_CLOSE: u32 = 2;

/// A pointer of the program's width at a whole address: a 64-bit
/// program's structures, and what they point to, may be above 4 GiB
/// (#2157).
pub(crate) fn read_pointer_at(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    memory.read_ptr_at(at).unwrap_or(0)
}

/// Where field `index` of the structure at `base` is.
pub(crate) fn field_at(memory: &dyn GuestMemory, base: u64, fields: &[F], index: usize) -> u64 {
    let (offsets, _) = layout(fields, memory.ptr_size() == 8);
    base + offsets[index] as u64
}

/// A DWORD field of the structure at `base`.
pub(crate) fn dword_field(memory: &mut dyn GuestMemory, base: u64, fields: &[F], index: usize) -> u32 {
    let at = field_at(memory, base, fields, index);
    memory.read_u32_at(at).unwrap_or(0)
}

/// A pointer field of the structure at `base`, whole.
pub(crate) fn pointer_field(memory: &mut dyn GuestMemory, base: u64, fields: &[F], index: usize) -> u64 {
    let at = field_at(memory, base, fields, index);
    read_pointer_at(memory, at)
}

/// An OTW handle or block a program hands back (a store, message, state
/// or context; OTW's are below 4 GiB): its key, and none of them for a
/// value above.
pub(crate) fn own(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The host file behind a program's wide path.
fn host_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64) -> Result<std::path::PathBuf, u32> {
    let units = crate::win32::unicode::read_wstr_at(memory, path);
    let guest = crate::win32::crt::wide_path(&units);
    let paths = crate::win32::crt::Paths::of(ctx);
    paths.resolve(&guest, crate::win32::security::access::FileOp::Read)
}

/// The open file behind a `WINTRUST_FILE_INFO`'s `hFile` (#3071): a copy
/// that reads it from 0 without moving the caller's position, and its
/// recorded path if any.
fn open_file(ctx: &ApiContext, raw: u64) -> Option<(crate::win32::module::FileInParts, Option<String>)> {
    let raw = own(raw);
    if raw == 0 || raw == u32::MAX {
        return None;
    }
    let handle = crate::win32::no_handle::untag(ctx, raw);
    crate::win32::ipc::adopt_files(ctx, &[u64::from(handle)]);
    if !crate::win32::crt::opened_to_read(ctx, handle)
        || crate::win32::sync::access::file_denies(ctx, handle, crate::win32::sync::access::FILE_READ_DATA)
    {
        return None;
    }
    let (open, name) = {
        let shared = ctx.shared.borrow();
        let file = shared.files.get(&handle)?;
        if file.metadata().ok()?.is_dir() {
            return None;
        }
        let open = crate::win32::module::FileInParts::of(file)?;
        let name = shared.file_paths.get(&handle).map(|p| String::from_utf8_lossy(p).into_owned());
        (open, name)
    };
    if crate::win32::mapped_file::any_caches() {
        crate::win32::mapped_file::before_file_io(ctx, handle, 0, crate::kernel::pe::ReadAt::len(&open));
    }
    Some((open, name))
}

fn read_open(open: &crate::win32::module::FileInParts) -> Option<Vec<u8>> {
    use crate::kernel::pe::ReadAt;
    let len = usize::try_from(open.len()).ok()?;
    let mut bytes = std::sized::whole_file(len)?;
    (open.read_at(0, &mut bytes) == len).then_some(bytes)
}

enum Subject {
    Bytes(Vec<u8>),
    Open(crate::win32::module::FileInParts),
    Path(std::path::PathBuf),
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_TRUST").is_some()
}

/// WinVerifyTrust(hwnd, action, data): an HRESULT.
fn verify_trust(ctx: &ApiContext, memory: &mut dyn GuestMemory, action: u64, data: u64) -> u32 {
    let guid: [u8; 16] = memory.read_bytes_at(action, 16).and_then(|b| b.try_into().ok()).unwrap_or_default();
    if !ACTIONS.contains(&guid) {
        return codes::TRUST_E_PROVIDER_UNKNOWN;
    }
    if data == 0 {
        return E_INVALIDARG;
    }
    let state_slot = field_at(memory, data, WINTRUST_DATA, 8);
    let state_action = dword_field(memory, data, WINTRUST_DATA, 7);
    if state_action == WTD_STATEACTION_CLOSE {
        let handle = own(read_pointer_at(memory, state_slot));
        ctx.shared.borrow_mut().ext.get_mut::<State>().states.remove(&handle);
        return 0;
    }
    let choice = dword_field(memory, data, WINTRUST_DATA, 5);
    let info = pointer_field(memory, data, WINTRUST_DATA, 6);
    let (subject, name) = match choice {
        WTD_CHOICE_FILE => {
            if info == 0 {
                return codes::FILE_NOT_FOUND;
            }
            let path = pointer_field(memory, info, FILE_INFO, 1);
            let file = pointer_field(memory, info, FILE_INFO, 2);
            let path_name = (path != 0)
                .then(|| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, path)))
                .filter(|s| !s.is_empty());
            if let Some((open, handle_name)) = open_file(ctx, file) {
                let name = path_name.or(handle_name).unwrap_or_else(|| String::from("(handle)"));
                (Subject::Open(open), name)
            } else if path != 0 {
                match host_file(ctx, memory, path) {
                    // Read without the process's lock: an installer may be big.
                    Ok(host) => (Subject::Path(host), path_name.unwrap_or_default()),
                    Err(_) => return codes::FILE_NOT_FOUND,
                }
            } else {
                return codes::FILE_NOT_FOUND;
            }
        }
        WTD_CHOICE_BLOB => {
            let size = dword_field(memory, info, BLOB_INFO, 3);
            let at = pointer_field(memory, info, BLOB_INFO, 4);
            (Subject::Bytes(memory.read_bytes_at(at, size as usize).unwrap_or_default()), String::from("(memory)"))
        }
        WTD_CHOICE_CATALOG => return codes::TRUST_E_NOSIGNATURE,
        _ => return codes::TRUST_E_SUBJECT_FORM_UNKNOWN,
    };
    let roots = crate::win32::trust::roots();
    let now = crate::win32::clock::now_secs();
    let result = crate::win32::slow::blocking(ctx, move || {
        let bytes = match subject {
            Subject::Bytes(bytes) => bytes,
            Subject::Open(open) => match read_open(&open) {
                Some(bytes) => bytes,
                None => return Err(codes::FILE_NOT_FOUND),
            },
            Subject::Path(host) => match std::fs::read(&host) {
                Ok(bytes) => bytes,
                Err(_) => return Err(codes::FILE_NOT_FOUND),
            },
        };
        let anchors = authenticode::anchors(&roots);
        authenticode::verify_file(&bytes, &anchors, now)
    });
    if trace() {
        match &result {
            Ok(verified) => {
                let signer = Certificate::parse(&verified.signer).map(|c| pkcs7::simple_display(c.subject)).unwrap_or_default();
                eprintln!("[wintrust] {name}: signed by {signer:?}, time stamp {:?}", verified.timestamp);
            }
            Err(code) => eprintln!("[wintrust] {name}: {code:#010x}"),
        }
    }
    let code = match &result {
        Ok(_) => 0,
        Err(code) => *code,
    };
    if state_action == WTD_STATEACTION_VERIFY {
        let handle = keep_state(ctx, memory, data, result.ok(), code);
        let _ = memory.write_ptr_at(state_slot, u64::from(handle));
    }
    code
}

/// CRYPT_PROVIDER_DATA's fields, all of them: its cbStruct is Windows'
/// size (136 and 240 bytes, wintrust1629.c, #1629), which programs check
/// before reading a later field.
const PROVIDER_DATA: &[F] = &[
    F::D, // cbStruct
    F::P, // pWintrustData
    F::D, // fOpenedFile
    F::P, // hWndParent
    F::P, // pgActionID
    F::P, // hProv
    F::D, // dwError
    F::D, // dwRegSecuritySettings
    F::D, // dwRegPolicySettings
    F::P, // psPfns
    F::D, // cdwTrustStepErrors
    F::P, // padwTrustStepErrors
    F::D, // chStores
    F::P, // pahStores
    F::D, // dwEncoding
    F::P, // hMsg
    F::D, // csSigners
    F::P, // pasSigners
    F::D, // csProvPrivData
    F::P, // pasProvPrivData
    F::D, // dwSubjectChoice
    F::P, // pPDSip
    F::P, // pszUsageOID
    F::D, // fRecallWithState
    F::T, // sftSystemTime
    F::P, // pszCTLSignerUsageOID
    F::D, // dwProvFlags
    F::D, // dwFinalError
    F::P, // pRequestUsage
    F::D, // dwTrustPubSettings
    F::D, // dwUIStateFlags
    F::P, // pSigState
    F::P, // pSigSettings
];
/// CRYPT_PROVIDER_SGNR.
const PROVIDER_SIGNER: &[F] = &[
    F::D, // cbStruct
    F::T, // sftVerifyAsOf
    F::D, // csCertChain
    F::P, // pasCertChain
    F::D, // dwSignerType
    F::P, // psSigner
    F::D, // dwError
    F::D, // csCounterSigners
    F::P, // pasCounterSigners
    F::P, // pChainContext
];
/// CRYPT_PROVIDER_CERT.
const PROVIDER_CERT: &[F] = &[
    F::D, // cbStruct
    F::P, // pCert
    F::D, // fCommercial
    F::D, // fTrustedRoot
    F::D, // fSelfSigned
    F::D, // fTestCert
    F::D, // dwRevokedReason
    F::D, // dwConfidence
    F::D, // dwError
    F::P, // pTrustListContext
    F::D, // fTrustListSignerCert
    F::P, // pCtlContext
    F::D, // dwCtlError
    F::D, // fIsCyclic
    F::P, // pChainElement
];

/// Keep WinVerifyTrust's result for the WTHelper functions: a
/// CRYPT_PROVIDER_DATA with its signer, the signer's CMSG_SIGNER_INFO and
/// its chain of CRYPT_PROVIDER_CERTs. The state handle is the provider
/// data's address.
fn keep_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, verified: Option<Verified>, code: u32) -> u32 {
    let wide = memory.ptr_size() == 8;
    let chain: Vec<Vec<u8>> = verified.as_ref().map(|v| v.chain.clone()).unwrap_or_default();
    // A store of the chain's certificates, for their contexts.
    let store = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().ext.get_mut::<State>().stores.insert(store, chain.clone());
    let signed = verified.is_some();
    let timestamp = verified.as_ref().and_then(|v| v.timestamp);
    let now = crate::win32::clock::now_secs();
    let block = place(ctx, memory, |b| {
        let p = b.structure(PROVIDER_DATA);
        let at = b.address(p[0]);
        b.dword(p[0], layout(PROVIDER_DATA, wide).1 as u32);
        b.pointer(p[1], data);
        b.dword(p[14], ENCODING);
        b.dword(p[27], code);
        if signed {
            let s = b.structure(PROVIDER_SIGNER);
            b.dword(p[16], 1);
            b.pointer(p[17], b.address(s[0]));
            b.dword(s[0], layout(PROVIDER_SIGNER, wide).1 as u32);
            b.filetime(s[1], timestamp.unwrap_or(now));
            b.dword(s[2], chain.len() as u32);
            let certs = b.array(PROVIDER_CERT, chain.len());
            if let Some(first) = certs.first() {
                b.pointer(s[3], b.address(first[0]));
            }
            for (index, (c, der)) in certs.iter().zip(&chain).enumerate() {
                b.dword(c[0], layout(PROVIDER_CERT, wide).1 as u32);
                let context = cert_context(b, der, store);
                b.pointer(c[1], context);
                b.dword(c[3], u32::from(index + 1 == chain.len()));
            }
        }
        at
    });
    ctx.shared.borrow_mut().ext.get_mut::<State>().states.insert(block, block);
    block
}

// ── CryptQueryObject and messages ──

const CERT_QUERY_OBJECT_FILE: u32 = 1;
const CERT_QUERY_OBJECT_BLOB: u32 = 2;
const CONTENT_CERT: u32 = 1;
const CONTENT_PKCS7_SIGNED: u32 = 8;
const CONTENT_PKCS7_SIGNED_EMBED: u32 = 10;

/// What CryptQueryObject finds in bytes it is allowed to look for
/// (`expected`, CERT_QUERY_CONTENT_FLAG_*): the content type and the
/// PKCS#7 or certificate.
pub fn query(bytes: &[u8], expected: u32) -> Option<(u32, Vec<u8>)> {
    if expected & (1 << CONTENT_PKCS7_SIGNED_EMBED) != 0 {
        if let Some(signature) = authenticode::embedded_signature(bytes) {
            return Some((CONTENT_PKCS7_SIGNED_EMBED, signature.to_vec()));
        }
    }
    if expected & (1 << CONTENT_PKCS7_SIGNED) != 0 && SignedData::parse(bytes).is_some() {
        let length = der::parse(bytes)?.raw.len();
        return Some((CONTENT_PKCS7_SIGNED, bytes[..length].to_vec()));
    }
    if expected & (1 << CONTENT_CERT) != 0 && Certificate::parse(bytes).is_some() {
        let length = der::parse(bytes)?.raw.len();
        return Some((CONTENT_CERT, bytes[..length].to_vec()));
    }
    None
}

fn write_out(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_u32_at(at, value);
    }
}

/// A handle out, in the program's pointer size.
fn write_handle(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_ptr_at(at, u64::from(value));
    }
}

/// CryptQueryObject(type, object, expected content, expected format,
/// flags, &encoding, &content type, &format, &store, &message, &context).
fn query_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let bytes = match a[0] as u32 {
        CERT_QUERY_OBJECT_FILE => {
            let host = match host_file(ctx, memory, a[1]) {
                Ok(host) => host,
                Err(code) => return fail(ctx, code),
            };
            match crate::win32::slow::blocking(ctx, move || std::fs::read(host).ok()) {
                Some(bytes) => bytes,
                None => return fail(ctx, CRYPT_E_FILE_ERROR),
            }
        }
        // A CERT_BLOB: cbData, then pbData at the pointer's alignment.
        CERT_QUERY_OBJECT_BLOB => {
            let size = memory.read_u32_at(a[1]).unwrap_or(0);
            let pointer = u64::from(memory.ptr_size());
            let at = read_pointer_at(memory, a[1] + pointer);
            memory.read_bytes_at(at, size as usize).unwrap_or_default()
        }
        _ => return fail(ctx, E_INVALIDARG),
    };
    let Some((content, found)) = query(&bytes, a[2] as u32) else {
        return fail(ctx, CRYPT_E_NO_MATCH);
    };
    let certificates = if content == CONTENT_CERT {
        vec![found.clone()]
    } else {
        SignedData::parse(&found).map(|s| s.certificates.iter().map(|c| c.to_vec()).collect()).unwrap_or_default()
    };
    write_out(memory, a[5], ENCODING);
    write_out(memory, a[6], content);
    write_out(memory, a[7], 1); // CERT_QUERY_FORMAT_BINARY
    let store = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().ext.get_mut::<State>().stores.insert(store, certificates);
    if a[8] != 0 {
        write_handle(memory, a[8], store);
    }
    if content != CONTENT_CERT {
        let message = super::alloc(ctx, 16);
        ctx.shared.borrow_mut().ext.get_mut::<State>().messages.insert(message, found);
        write_handle(memory, a[9], message);
    } else {
        write_handle(memory, a[9], 0);
        if a[10] != 0 {
            let context = context_of(ctx, memory, store, 0);
            write_handle(memory, a[10], context);
        }
    }
    1
}

/// A context for the `index`th certificate of `store`.
pub(crate) fn context_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, store: u32, index: usize) -> u32 {
    let Some(der) = ctx.shared.borrow().ext.get::<State>().stores.get(&store).and_then(|s| s.get(index)).cloned() else { return 0 };
    let at = place(ctx, memory, |b| cert_context(b, &der, store));
    ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.insert(at, (store, index));
    at
}

const CMSG_TYPE_PARAM: u32 = 1;
const CMSG_CONTENT_PARAM: u32 = 2;
const CMSG_INNER_CONTENT_TYPE_PARAM: u32 = 4;
const CMSG_SIGNER_COUNT_PARAM: u32 = 5;
const CMSG_SIGNER_INFO_PARAM: u32 = 6;
const CMSG_SIGNER_CERT_INFO_PARAM: u32 = 7;
const CMSG_CERT_COUNT_PARAM: u32 = 11;
const CMSG_CERT_PARAM: u32 = 12;
const CMSG_ENCODED_MESSAGE: u32 = 29;

/// A SignedData (its ContentInfo) `cryptmsg` decoded into `message`: its
/// parameters answered as CryptQueryObject's message's are.
pub(crate) fn add_message(ctx: &ApiContext, message: u32, info: Vec<u8>) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().messages.insert(message, info);
}

/// CryptMsgGetParam(message, parameter, index, data, &size).
fn message_param(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let Some(message) = ctx.shared.borrow().ext.get::<State>().messages.get(&own(a[0])).cloned() else {
        return fail(ctx, E_INVALIDARG);
    };
    let Some(signed) = SignedData::parse(&message) else {
        return fail(ctx, E_INVALIDARG);
    };
    let index = a[2] as u32 as usize;
    let dword = |value: u32| move |b: &mut Builder| b.data(&value.to_le_bytes());
    match a[1] as u32 {
        CMSG_TYPE_PARAM => answer(ctx, memory, a[3], a[4], dword(2)), // CMSG_SIGNED
        CMSG_SIGNER_COUNT_PARAM => answer(ctx, memory, a[3], a[4], dword(signed.signers.len() as u32)),
        CMSG_CERT_COUNT_PARAM => answer(ctx, memory, a[3], a[4], dword(signed.certificates.len() as u32)),
        CMSG_CONTENT_PARAM => {
            // The content's whole element (an SpcIndirectDataContent with
            // its tag and length, as measured, #1628).
            let content = signed.content.map(|c| c.raw.to_vec()).unwrap_or_default();
            answer(ctx, memory, a[3], a[4], |b| b.data(&content))
        }
        CMSG_INNER_CONTENT_TYPE_PARAM => {
            let text = der::oid_text(signed.content_type);
            answer(ctx, memory, a[3], a[4], |b| b.data(&[text.as_bytes(), b"\0"].concat()))
        }
        CMSG_ENCODED_MESSAGE => answer(ctx, memory, a[3], a[4], |b| b.data(signed.raw)),
        CMSG_SIGNER_INFO_PARAM => match signed.signers.get(index) {
            Some(signer) => answer(ctx, memory, a[3], a[4], |b| signer_info(b, signer)),
            None => fail(ctx, CRYPT_E_INVALID_INDEX),
        },
        CMSG_SIGNER_CERT_INFO_PARAM => match signed.signers.get(index) {
            Some(signer) => answer(ctx, memory, a[3], a[4], |b| {
                let f = b.structure(CERT_INFO);
                if let pkcs7::SignerId::IssuerSerial { issuer, serial } = signer.id {
                    b.blob(f[1], f[2], &little_endian(serial));
                    b.blob(f[6], f[7], issuer);
                }
                b.address(f[0])
            }),
            None => fail(ctx, CRYPT_E_INVALID_INDEX),
        },
        CMSG_CERT_PARAM => match signed.certificates.get(index) {
            Some(certificate) => answer(ctx, memory, a[3], a[4], |b| b.data(certificate)),
            None => fail(ctx, CRYPT_E_INVALID_INDEX),
        },
        _ => fail(ctx, E_INVALIDARG),
    }
}

// ── Stores and certificates ──

/// A blob (cbData, pbData) at `at`: pbData at the pointer's alignment
/// (offset 8 in a 64-bit program), each at its whole address.
pub(crate) fn read_blob(memory: &mut dyn GuestMemory, at: u64) -> Vec<u8> {
    let size = memory.read_u32_at(at).unwrap_or(0);
    let pointer_size = u64::from(memory.ptr_size());
    let pointer = read_pointer_at(memory, at + pointer_size);
    if pointer == 0 || size > 0x10_0000 {
        return Vec::new();
    }
    memory.read_bytes_at(pointer, size as usize).unwrap_or_default()
}

/// The encoded certificate of a CERT_CONTEXT.
/// The certificates of a store CryptQueryObject made, if `store` is one.
pub(crate) fn store_certificates(ctx: &ApiContext, store: u32) -> Option<Vec<Vec<u8>>> {
    ctx.shared.borrow().ext.get::<State>().stores.get(&store).cloned()
}

pub(crate) fn context_certificate(memory: &mut dyn GuestMemory, context: u64) -> Vec<u8> {
    if context == 0 {
        return Vec::new();
    }
    let pointer = pointer_field(memory, context, CERT_CONTEXT, 1);
    let size = dword_field(memory, context, CERT_CONTEXT, 2);
    if pointer == 0 || size > 0x10_0000 {
        return Vec::new();
    }
    memory.read_bytes_at(pointer, size as usize).unwrap_or_default()
}

const CERT_FIND_ANY: u32 = 0;
const CERT_FIND_SHA1_HASH: u32 = 0x1_0000;
const CERT_FIND_SUBJECT_CERT: u32 = 0xB_0000;
const CERT_FIND_SUBJECT_STR_A: u32 = 0x7_0007;
const CERT_FIND_SUBJECT_STR_W: u32 = 0x8_0007;
const CERT_FIND_ISSUER_STR_A: u32 = 0x7_0004;
const CERT_FIND_ISSUER_STR_W: u32 = 0x8_0004;

/// Whether a certificate is what CertFindCertificateInStore looks for.
pub(crate) fn found(memory: &mut dyn GuestMemory, certificate: &Certificate<'_>, kind: u32, parameter: u64) -> Option<bool> {
    Some(match kind {
        CERT_FIND_ANY => true,
        CERT_FIND_SUBJECT_CERT => {
            let serial_at = field_at(memory, parameter, CERT_INFO, 1);
            let issuer_at = field_at(memory, parameter, CERT_INFO, 6);
            let serial = read_blob(memory, serial_at);
            let issuer = read_blob(memory, issuer_at);
            let big: Vec<u8> = little_endian(&serial);
            certificate.matches(&pkcs7::SignerId::IssuerSerial { issuer: &issuer, serial: &big })
        }
        CERT_FIND_SHA1_HASH => read_blob(memory, parameter) == crate::win32::cryptapi::sha1(certificate.raw),
        CERT_FIND_SUBJECT_STR_A | CERT_FIND_SUBJECT_STR_W | CERT_FIND_ISSUER_STR_A | CERT_FIND_ISSUER_STR_W => {
            let wide = kind >> 16 == 8;
            let wanted = super::read_text_at(memory, parameter, wide).to_lowercase();
            let name = if kind & 0xFFFF == 7 { certificate.subject } else { certificate.issuer };
            pkcs7::name_to_string(name, 3).to_lowercase().contains(&wanted)
        }
        _ => return None,
    })
}

/// CertFindCertificateInStore(store, encoding, flags, type, parameter, previous).
fn find_certificate(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let store = own(a[0]);
    let Some(certificates) = ctx.shared.borrow().ext.get::<State>().stores.get(&store).cloned() else {
        return fail(ctx, CRYPT_E_NOT_FOUND);
    };
    let start = match a[5] {
        0 => 0,
        previous => ctx.shared.borrow().ext.get::<State>().contexts.get(&own(previous)).map_or(certificates.len(), |&(_, index)| index + 1),
    };
    for (index, der) in certificates.iter().enumerate().skip(start) {
        let Some(certificate) = Certificate::parse(der) else { continue };
        match found(memory, &certificate, a[3] as u32, a[4]) {
            Some(true) => return u64::from(context_of(ctx, memory, store, index)),
            Some(false) => {}
            None => return fail(ctx, E_INVALIDARG),
        }
    }
    fail(ctx, CRYPT_E_NOT_FOUND)
}

const CERT_NAME_EMAIL_TYPE: u32 = 1;
const CERT_NAME_RDN_TYPE: u32 = 2;
const CERT_NAME_ATTR_TYPE: u32 = 3;
const CERT_NAME_SIMPLE_DISPLAY_TYPE: u32 = 4;
const CERT_NAME_FRIENDLY_DISPLAY_TYPE: u32 = 5;
const CERT_NAME_ISSUER_FLAG: u32 = 1;

/// The name CertGetNameString gives for a certificate.
pub fn certificate_name(certificate: &Certificate<'_>, kind: u32, flags: u32, oid: Option<&[u8]>, format: u32) -> String {
    let name = if flags & CERT_NAME_ISSUER_FLAG != 0 { certificate.issuer } else { certificate.subject };
    match kind {
        CERT_NAME_SIMPLE_DISPLAY_TYPE | CERT_NAME_FRIENDLY_DISPLAY_TYPE => pkcs7::simple_display(name),
        CERT_NAME_ATTR_TYPE => oid.map(|oid| pkcs7::attribute(name, oid)).unwrap_or_default(),
        CERT_NAME_RDN_TYPE => pkcs7::name_to_string(name, if format == 0 { 1 } else { format }),
        CERT_NAME_EMAIL_TYPE => pkcs7::attribute(name, &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x01]),
        _ => String::new(),
    }
}

/// Write `text` as a string the caller sized (`capacity` units, 0 or no
/// buffer: just the size); the units written or needed, terminator
/// included.
#[cfg(test)]
fn give_text(memory: &mut dyn GuestMemory, text: &str, out: u32, capacity: u32, wide: bool) -> u64 {
    give_text_at(memory, text, u64::from(out), capacity, wide)
}

/// [`give_text`] at a whole address (#2157).
fn give_text_at(memory: &mut dyn GuestMemory, text: &str, out: u64, capacity: u32, wide: bool) -> u64 {
    let needed = super::text_units(text, wide) + 1;
    if out == 0 || capacity == 0 {
        return u64::from(needed);
    }
    if capacity >= needed {
        super::write_text_at(memory, out, text, wide);
        return u64::from(needed);
    }
    // Cut to fit, still terminated.
    let cut: String = if wide {
        String::from_utf16_lossy(&text.encode_utf16().take(capacity as usize - 1).collect::<Vec<_>>())
    } else {
        text.chars().take(capacity as usize - 1).collect()
    };
    super::write_text_at(memory, out, &cut, wide);
    u64::from(capacity)
}

/// CertGetNameString(context, type, flags, type parameter, out, capacity).
fn get_name(memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u64 {
    let der = context_certificate(memory, a[0]);
    let (kind, parameter) = (a[1] as u32, a[3]);
    let text = match Certificate::parse(&der) {
        Some(certificate) => {
            let oid = (kind == CERT_NAME_ATTR_TYPE && parameter != 0).then(|| super::read_text_at(memory, parameter, false)).and_then(|t| der::oid_bytes(&t));
            let format = if kind == CERT_NAME_RDN_TYPE && parameter != 0 { memory.read_u32_at(parameter).unwrap_or(0) } else { 0 };
            certificate_name(&certificate, kind, a[2] as u32, oid.as_deref(), format)
        }
        None => String::new(),
    };
    give_text_at(memory, &text, a[4], a[5] as u32, wide)
}

/// Element `index` of the array of `size`-byte structures whose pointer
/// is field `list` of the structure at `base`, if field `count` counts it.
fn element(memory: &mut dyn GuestMemory, base: u64, fields: &[F], (count, list): (usize, usize), index: u32, size: usize) -> Option<u64> {
    if base == 0 || index >= dword_field(memory, base, fields, count) {
        return None;
    }
    Some(pointer_field(memory, base, fields, list) + u64::from(index) * size as u64)
}

/// The functions take a 64-bit program's pointers whole (#2157): its
/// structures, strings and outs may be above 4 GiB; a handle OTW gave
/// (store, message, state, context) is one of its own blocks, below.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let wide = memory.ptr_size() == 8;
    Some(match name {
        "WinVerifyTrust" | "WinVerifyTrustEx" => u64::from(verify_trust(ctx, memory, args[1], args[2])),
        // The state handle is the provider data's address.
        "WTHelperProvDataFromStateData" => match ctx.shared.borrow().ext.get::<State>().states.get(&own(args[0])) {
            Some(&data) => u64::from(data),
            None => 0,
        },
        // (provider data, signer index, counter-signer?, counter-signer index)
        "WTHelperGetProvSignerFromChain" => {
            if args[2] as u32 != 0 {
                return Some(0);
            }
            element(memory, args[0], PROVIDER_DATA, (16, 17), args[1] as u32, layout(PROVIDER_SIGNER, wide).1).unwrap_or(0)
        }
        // (signer, certificate index)
        "WTHelperGetProvCertFromChain" => element(memory, args[0], PROVIDER_SIGNER, (2, 3), args[1] as u32, layout(PROVIDER_CERT, wide).1).unwrap_or(0),
        "CryptQueryObject" => query_object(ctx, memory, args),
        // A message a program decodes itself (`cryptmsg`, #1628) first.
        "CryptMsgGetParam" => super::cryptmsg::param(ctx, memory, args).unwrap_or_else(|| message_param(ctx, memory, args)),
        "CryptMsgClose" => {
            super::cryptmsg::close(ctx, own(args[0]));
            ctx.shared.borrow_mut().ext.get_mut::<State>().messages.remove(&own(args[0]));
            1
        }
        // Other stores: `certstore` (#1610).
        "CertFindCertificateInStore" if store_certificates(ctx, own(args[0])).is_some() => find_certificate(ctx, memory, args),
        "CertFindCertificateInStore" => return None,
        "CertEnumCertificatesInStore" => {
            let store = own(args[0]);
            if !ctx.shared.borrow().ext.get::<State>().stores.contains_key(&store) {
                return None; // a system store (`crypt`)
            }
            let next = match args[1] {
                0 => 0,
                previous => ctx.shared.borrow().ext.get::<State>().contexts.get(&own(previous)).map_or(usize::MAX, |&(_, i)| i + 1),
            };
            match context_of(ctx, memory, store, next) {
                0 => fail(ctx, CRYPT_E_NOT_FOUND),
                context => u64::from(context),
            }
        }
        "CertGetNameStringW" => get_name(memory, args, true),
        "CertGetNameStringA" => get_name(memory, args, false),
        // (encoding, &name blob, format, out, capacity)
        "CertNameToStrW" | "CertNameToStrA" => {
            let encoded = read_blob(memory, args[1]);
            let text = pkcs7::name_to_string(&encoded, args[2] as u32);
            give_text_at(memory, &text, args[3], args[4] as u32, name.ends_with('W'))
        }
        "CertFreeCertificateContext" => {
            ctx.shared.borrow_mut().ext.get_mut::<State>().contexts.remove(&own(args[0]));
            1
        }
        "CertDuplicateCertificateContext" => args[0],
        "CertCloseStore" => {
            if ctx.shared.borrow_mut().ext.get_mut::<State>().stores.remove(&own(args[0])).is_none() {
                return None; // a system store (`crypt`)
            }
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
mod file_tests;

#[cfg(test)]
#[path = "wintrust_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, read_wide, x64, Sparse};
    use super::*;

    const SIGNED32: &[u8] = include_bytes!("../trust/testdata/signed32.exe");
    const SIGNED64: &[u8] = include_bytes!("../trust/testdata/signed64.exe");
    /// Where the tests put what they pass.
    const DATA: u32 = 0x6000_0000;
    const OUT: u32 = 0x6100_0000;

    fn x86() -> (ApiContext, Sparse) {
        (ApiContext::default(), Sparse::new(4))
    }

    fn pointer_size(memory: &Sparse) -> u32 {
        memory.1
    }

    fn write_pointer(memory: &mut Sparse, at: u32, value: u32) {
        if pointer_size(memory) == 8 {
            memory.write_bytes(at, &u64::from(value).to_le_bytes());
        } else {
            memory.write_u32(at, value);
        }
    }

    fn u32_at(memory: &mut Sparse, at: u32) -> u32 {
        memory.read_u32(at).unwrap()
    }

    /// A CERT_BLOB at `at` for `bytes` (put after it).
    fn blob(memory: &mut Sparse, at: u32, bytes: &[u8]) -> u32 {
        let data = at + 0x100;
        memory.write_bytes(data, bytes);
        memory.write_u32(at, bytes.len() as u32);
        write_pointer(memory, at + pointer_size(memory), data);
        at
    }

    #[test]
    fn structures_have_windows_sizes() {
        assert_eq!(layout(WINTRUST_DATA, false).1, 52);
        assert_eq!(layout(WINTRUST_DATA, true).1, 88);
        assert_eq!(layout(CERT_INFO, false).1, 112);
        assert_eq!(layout(CERT_INFO, true).1, 208);
        assert_eq!(layout(CERT_CONTEXT, false).1, 20);
        assert_eq!(layout(CERT_CONTEXT, true).1, 40);
        assert_eq!(layout(SIGNER_INFO, false).1, 68);
        assert_eq!(layout(SIGNER_INFO, true).1, 136);
        // Nested structures start on a pointer: SerialNumber, Issuer.
        assert_eq!((layout(CERT_INFO, true).0[1], layout(CERT_INFO, true).0[6]), (8, 48));
        assert_eq!(layout(SIGNER_INFO, true).0[1], 8);
        assert_eq!(layout(FILE_INFO, true).1, 32);
        assert_eq!(layout(BLOB_INFO, false).1, 40);
        // CRYPT_PROVIDER_DATA's signers, where programs read them.
        assert_eq!(layout(PROVIDER_DATA, false).0[16..18], [64, 68]);
        assert_eq!(layout(PROVIDER_DATA, true).0[16..18], [120, 128]);
    }

    /// What Firefox's stub installer's CertCheck plug-in does: the signer's
    /// certificate, through the signer's issuer and serial number, and its
    /// names.
    fn signer_names(ctx: &ApiContext, memory: &mut Sparse, file: &[u8]) -> (String, String) {
        let wide = pointer_size(memory) == 8;
        let object = blob(memory, DATA, file);
        let outs = OUT;
        let args = [2, u64::from(object), 1 << 10, 2, 0, u64::from(outs), u64::from(outs + 8), u64::from(outs + 16), u64::from(outs + 24), u64::from(outs + 32), 0];
        assert_eq!(call(ctx, memory, "CryptQueryObject", &args), 1);
        assert_eq!(u32_at(memory, outs), ENCODING);
        assert_eq!(u32_at(memory, outs + 8), CONTENT_PKCS7_SIGNED_EMBED);
        let (store, message) = (u32_at(memory, outs + 24), u32_at(memory, outs + 32));
        // CMSG_SIGNER_INFO_PARAM: the size, then the data.
        let size = OUT + 0x100;
        assert_eq!(call(ctx, memory, "CryptMsgGetParam", &[u64::from(message), 6, 0, 0, u64::from(size)]), 1);
        let needed = u32_at(memory, size);
        assert!(needed > 68);
        memory.write_u32(size, needed - 1);
        let info = OUT + 0x1000;
        assert_eq!(call(ctx, memory, "CryptMsgGetParam", &[u64::from(message), 6, 0, u64::from(info), u64::from(size)]), 0);
        assert_eq!(last_error(ctx), ERROR_MORE_DATA);
        assert_eq!(call(ctx, memory, "CryptMsgGetParam", &[u64::from(message), 6, 0, u64::from(info), u64::from(size)]), 1);
        // A CERT_INFO with the signer's Issuer and SerialNumber.
        let signer = layout(SIGNER_INFO, wide).0;
        let cert_info = layout(CERT_INFO, wide).0;
        let wanted = OUT + 0x8000;
        let copy = |memory: &mut Sparse, from: usize, to: usize| {
            let bytes = memory.read_bytes(info + signer[from] as u32, if wide { 16 } else { 8 }).unwrap();
            memory.write_bytes(wanted + cert_info[to] as u32, &bytes);
        };
        copy(memory, 1, 6); // Issuer
        copy(memory, 3, 1); // SerialNumber
        let context = call(ctx, memory, "CertFindCertificateInStore", &[u64::from(store), 0x10001, 0, 0xB_0000, u64::from(wanted), 0]);
        assert_ne!(context, 0);
        let name = |memory: &mut Sparse, flags: u64| {
            let length = call(ctx, memory, "CertGetNameStringW", &[context, 4, flags, 0, 0, 0]);
            assert_eq!(call(ctx, memory, "CertGetNameStringW", &[context, 4, flags, 0, u64::from(OUT + 0x9000), length]), length);
            read_wide(memory, OUT + 0x9000)
        };
        let names = (name(memory, 0), name(memory, 1));
        assert_eq!(call(ctx, memory, "CertFreeCertificateContext", &[context]), 1);
        assert_eq!(call(ctx, memory, "CertCloseStore", &[u64::from(store), 0]), 1);
        assert_eq!(call(ctx, memory, "CryptMsgClose", &[u64::from(message)]), 1);
        names
    }

    #[test]
    fn the_signer_and_its_issuer_by_name_as_certcheck_reads_them() {
        let expected = (String::from("OTW Test Signer"), String::from("OTW Test Code Signing CA"));
        let (ctx, mut memory) = x86();
        assert_eq!(signer_names(&ctx, &mut memory, SIGNED32), expected);
        let (ctx, mut memory) = x64();
        assert_eq!(signer_names(&ctx, &mut memory, SIGNED64), expected);
        assert!(ctx.shared.borrow().ext.get::<State>().stores.is_empty());
    }

    #[test]
    fn query_object_takes_only_what_it_is_asked_for() {
        assert_eq!(query(SIGNED32, 1 << 10).map(|q| q.0), Some(CONTENT_PKCS7_SIGNED_EMBED));
        let signature = authenticode::embedded_signature(SIGNED32).unwrap();
        assert_eq!(query(signature, 1 << 10), None);
        assert_eq!(query(signature, 1 << 8).map(|q| q.0), Some(CONTENT_PKCS7_SIGNED));
        let certificate = SignedData::parse(signature).unwrap().certificates[0].to_vec();
        assert_eq!(query(&certificate, 1 << 1).map(|q| q.0), Some(CONTENT_CERT));
        let (ctx, mut memory) = x86();
        let object = blob(&mut memory, DATA, b"not signed");
        assert_eq!(call(&ctx, &mut memory, "CryptQueryObject", &[2, u64::from(object), 0x3FFE, 2, 0, 0, 0, 0, 0, 0, 0]), 0);
        assert_eq!(last_error(&ctx), CRYPT_E_NO_MATCH);
    }

    /// WinVerifyTrust on a file in memory (WTD_CHOICE_BLOB).
    fn verify(ctx: &ApiContext, memory: &mut Sparse, file: &[u8], action: u32) -> (u64, u32) {
        let wide = pointer_size(memory) == 8;
        memory.write_bytes(DATA, &ACTIONS[0]);
        let bytes = DATA + 0x1000;
        memory.write_bytes(bytes, file);
        let blob_info = DATA + 0x100;
        let b = layout(BLOB_INFO, wide).0;
        memory.write_u32(blob_info, layout(BLOB_INFO, wide).1 as u32);
        memory.write_u32(blob_info + b[3] as u32, file.len() as u32);
        write_pointer(memory, blob_info + b[4] as u32, bytes);
        let data = DATA + 0x200;
        let d = layout(WINTRUST_DATA, wide).0;
        memory.write_u32(data, layout(WINTRUST_DATA, wide).1 as u32);
        memory.write_u32(data + d[3] as u32, 2); // WTD_UI_NONE
        memory.write_u32(data + d[5] as u32, WTD_CHOICE_BLOB);
        write_pointer(memory, data + d[6] as u32, blob_info);
        memory.write_u32(data + d[7] as u32, action);
        let result = call(ctx, memory, "WinVerifyTrust", &[u64::MAX, u64::from(DATA), u64::from(data)]);
        (result, u32_at(memory, data + d[8] as u32))
    }

    #[test]
    fn win_verify_trust_checks_the_signature() {
        crate::win32::trust::trust_test_root();
        let both: [(fn() -> (ApiContext, Sparse), &[u8]); 2] = [(x86, SIGNED32), (x64, SIGNED64)];
        for (make, file) in both {
            let (ctx, mut memory) = make();
            assert_eq!(verify(&ctx, &mut memory, file, 0).0, 0);
            let mut tampered = file.to_vec();
            tampered[0x400] ^= 1;
            assert_eq!(verify(&ctx, &mut memory, &tampered, 0).0, u64::from(codes::TRUST_E_BAD_DIGEST));
        }
        crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
        let (ctx, mut memory) = x86();
        assert_eq!(verify(&ctx, &mut memory, SIGNED32, 0).0, u64::from(codes::CERT_E_UNTRUSTEDROOT), "the test root is not OTW's");
    }

    #[test]
    fn the_kept_state_gives_the_signer_and_its_chain() {
        crate::win32::trust::trust_test_root();
        let (ctx, mut memory) = x64();
        let (result, state) = verify(&ctx, &mut memory, SIGNED64, WTD_STATEACTION_VERIFY);
        assert_eq!(result, 0);
        assert_ne!(state, 0);
        let data = call(&ctx, &mut memory, "WTHelperProvDataFromStateData", &[u64::from(state)]);
        assert_ne!(data, 0);
        let signer = call(&ctx, &mut memory, "WTHelperGetProvSignerFromChain", &[data, 0, 0, 0]);
        assert_ne!(signer, 0);
        assert_eq!(call(&ctx, &mut memory, "WTHelperGetProvSignerFromChain", &[data, 1, 0, 0]), 0);
        let cert = call(&ctx, &mut memory, "WTHelperGetProvCertFromChain", &[signer, 0]);
        let context = memory.read_u32(cert as u32 + layout(PROVIDER_CERT, true).0[1] as u32).unwrap();
        let length = call(&ctx, &mut memory, "CertGetNameStringW", &[u64::from(context), 4, 0, 0, u64::from(OUT), 64]);
        assert_eq!(read_wide(&mut memory, OUT), "OTW Test Signer");
        assert_eq!(length, 16);
        let issuer = call(&ctx, &mut memory, "WTHelperGetProvCertFromChain", &[signer, 1]);
        assert_ne!(issuer, 0);
        assert_eq!(call(&ctx, &mut memory, "WTHelperGetProvCertFromChain", &[signer, 2]), 0);
        // Closed.
        let d = layout(WINTRUST_DATA, true).0;
        memory.write_u32(DATA + 0x200 + d[7] as u32, WTD_STATEACTION_CLOSE);
        assert_eq!(call(&ctx, &mut memory, "WinVerifyTrust", &[0, u64::from(DATA), u64::from(DATA + 0x200)]), 0);
        assert_eq!(call(&ctx, &mut memory, "WTHelperProvDataFromStateData", &[u64::from(state)]), 0);
        crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
    }

    #[test]
    fn unknown_actions_and_catalogs() {
        let (ctx, mut memory) = x86();
        memory.write_bytes(DATA, &[0x11; 16]);
        assert_eq!(call(&ctx, &mut memory, "WinVerifyTrust", &[0, u64::from(DATA), u64::from(DATA + 0x200)]), u64::from(codes::TRUST_E_PROVIDER_UNKNOWN));
        memory.write_bytes(DATA, &ACTIONS[0]);
        let d = layout(WINTRUST_DATA, false).0;
        memory.write_u32(DATA + 0x200 + d[5] as u32, WTD_CHOICE_CATALOG);
        assert_eq!(call(&ctx, &mut memory, "WinVerifyTrust", &[0, u64::from(DATA), u64::from(DATA + 0x200)]), u64::from(codes::TRUST_E_NOSIGNATURE));
    }

    #[test]
    fn names_are_cut_to_the_buffer_and_still_terminated() {
        let (_, mut memory) = x86();
        assert_eq!(give_text(&mut memory, "Mozilla Corporation", 0, 0, true), 20);
        assert_eq!(give_text(&mut memory, "Mozilla Corporation", OUT, 8, true), 8);
        assert_eq!(read_wide(&mut memory, OUT), "Mozilla");
    }

    /// What wintrust1629.c printed on Windows Server 2025 (run 51326036877,
    /// #1629), 64- and 32-bit: the structures' sizes and offsets, the
    /// signer info of signed32.exe and WinVerifyTrust's kept chain.
    const MEASURED64: &str = include_str!("testdata/wintrust1629-windows.txt");
    const MEASURED32: &str = include_str!("testdata/wintrust1629-x86-windows.txt");

    /// A measured structure's fields as OTW lays it out; a field's index
    /// among them. None: a structure OTW builds no copy of.
    fn measured_structure(name: &str) -> Option<(&'static [F], &'static [(&'static str, usize)])> {
        Some(match name {
            "CRYPT_ATTR_BLOB" => (&[F::D, F::P], &[]),
            "CRYPT_ATTRIBUTE" => (&[F::P, F::D, F::P], &[("cValue", 1), ("rgValue", 2)]),
            "CRYPT_ATTRIBUTES" => (&[F::D, F::P], &[("rgAttr", 1)]),
            "CMSG_SIGNER_INFO" => (SIGNER_INFO, &[("Issuer", 1), ("SerialNumber", 3), ("HashAlgorithm", 5), ("HashEncryptionAlgorithm", 8), ("EncryptedHash", 11), ("AuthAttrs", 13), ("UnauthAttrs", 15)]),
            "CERT_INFO" => (
                CERT_INFO,
                &[("SerialNumber", 1), ("SignatureAlgorithm", 3), ("Issuer", 6), ("NotBefore", 8), ("NotAfter", 9), ("Subject", 10), ("SubjectPublicKeyInfo", 12), ("IssuerUniqueId", 18), ("SubjectUniqueId", 21), ("cExtension", 24), ("rgExtension", 25)],
            ),
            "CERT_CONTEXT" => (CERT_CONTEXT, &[("pbCertEncoded", 1), ("cbCertEncoded", 2), ("pCertInfo", 3), ("hCertStore", 4)]),
            "CRYPT_PROVIDER_DATA" => (PROVIDER_DATA, &[("dwEncoding", 14), ("csSigners", 16), ("pasSigners", 17), ("sftSystemTime", 24), ("dwFinalError", 27)]),
            "CRYPT_PROVIDER_SGNR" => (
                PROVIDER_SIGNER,
                &[("sftVerifyAsOf", 1), ("csCertChain", 2), ("pasCertChain", 3), ("dwSignerType", 4), ("psSigner", 5), ("dwError", 6), ("csCounterSigners", 7), ("pasCounterSigners", 8), ("pChainContext", 9)],
            ),
            "CRYPT_PROVIDER_CERT" => (
                PROVIDER_CERT,
                &[("pCert", 1), ("fTrustedRoot", 3), ("dwError", 8), ("pTrustListContext", 9), ("fTrustListSignerCert", 10), ("pCtlContext", 11), ("dwCtlError", 12), ("fIsCyclic", 13), ("pChainElement", 14)],
            ),
            "WINTRUST_DATA" => (WINTRUST_DATA, &[]),
            "WINTRUST_FILE_INFO" => (FILE_INFO, &[]),
            "WINTRUST_BLOB_INFO" => (BLOB_INFO, &[]),
            _ => return None,
        })
    }

    #[test]
    fn every_structure_built_has_windows_measured_size_and_offsets() {
        for (measured, wide) in [(MEASURED64, true), (MEASURED32, false)] {
            let mut checked = 0;
            for line in measured.lines() {
                let words: Vec<&str> = line.split(' ').collect();
                let (what, value) = match words[..] {
                    [kind @ ("size" | "off"), what, value] => ((kind, what), value.parse::<usize>().unwrap()),
                    _ => continue,
                };
                let (name, field) = what.1.split_once('.').map_or((what.1, None), |(n, f)| (n, Some(f)));
                let Some((fields, named)) = measured_structure(name) else {
                    assert!(matches!(name, "CRYPT_ALGORITHM_IDENTIFIER" | "CRYPT_BIT_BLOB" | "CERT_PUBLIC_KEY_INFO" | "CERT_EXTENSION"), "{line}: not built, inside others");
                    continue;
                };
                let (offsets, size) = layout(fields, wide);
                match field {
                    None => assert_eq!(size, value, "{line} (wide {wide})"),
                    Some(field) => {
                        let index = named.iter().find(|(n, _)| *n == field).unwrap_or_else(|| panic!("{line}: field unknown")).1;
                        assert_eq!(offsets[index], value, "{line} (wide {wide})");
                    }
                }
                checked += 1;
            }
            assert_eq!(checked, 60, "wide {wide}");
        }
    }

    /// A terminated ANSI text at `at`.
    fn text_at(memory: &mut Sparse, at: u32) -> String {
        let mut out = Vec::new();
        loop {
            let byte = memory.read_bytes(at + out.len() as u32, 1).unwrap()[0];
            if byte == 0 {
                return String::from_utf8(out).unwrap();
            }
            out.push(byte);
        }
    }

    #[test]
    fn a_signers_attributes_are_an_array_without_gaps_in_both_bitnesses() {
        let both: [(fn() -> (ApiContext, Sparse), &str); 2] = [(x86, MEASURED32), (x64, MEASURED64)];
        for (make, measured) in both {
            let (ctx, mut memory) = make();
            let memory = &mut memory;
            let wide = pointer_size(memory) == 8;
            let read_pointer = |memory: &mut Sparse, at: u32| u32_at(memory, at);
            let object = blob(memory, DATA, SIGNED32);
            let outs = OUT;
            let args = [2, u64::from(object), 1 << 10, 2, 0, u64::from(outs), u64::from(outs + 8), u64::from(outs + 16), u64::from(outs + 24), u64::from(outs + 32), 0];
            assert_eq!(call(&ctx, memory, "CryptQueryObject", &args), 1);
            let message = u32_at(memory, outs + 32);
            let size = OUT + 0x100;
            assert_eq!(call(&ctx, memory, "CryptMsgGetParam", &[u64::from(message), 6, 0, 0, u64::from(size)]), 1);
            let info = OUT + 0x1000;
            assert_eq!(call(&ctx, memory, "CryptMsgGetParam", &[u64::from(message), 6, 0, u64::from(info), u64::from(size)]), 1);
            let signer = layout(SIGNER_INFO, wide).0;
            let (attribute, stride) = layout(&[F::P, F::D, F::P], wide);
            assert_eq!(stride, if wide { 24 } else { 12 });
            // Windows' attributes, in its order: their OIDs, counts and
            // first values' sizes.
            let windows: Vec<(String, u32, u32)> = measured
                .lines()
                .filter(|l| l.starts_with("  auth["))
                .map(|l| {
                    let word = |key: &str| l.split(' ').find_map(|w| w.strip_prefix(key)).unwrap().to_string();
                    (word("oid="), word("values=").parse().unwrap(), word("v0=").split('@').next().unwrap().parse().unwrap())
                })
                .collect();
            assert_eq!(windows.len(), 5);
            assert_eq!(u32_at(memory, info + signer[13] as u32), windows.len() as u32);
            let array = read_pointer(memory, info + signer[14] as u32);
            for (i, (oid, values, first)) in windows.iter().enumerate() {
                // rgAttr[i] at rgAttr + i * sizeof(CRYPT_ATTRIBUTE).
                let item = array + (i * stride) as u32;
                let name = read_pointer(memory, item + attribute[0] as u32);
                assert_eq!(&text_at(memory, name), oid, "attribute {i} (wide {wide})");
                assert_eq!(u32_at(memory, item + attribute[1] as u32), *values, "attribute {i}");
                let value = read_pointer(memory, item + attribute[2] as u32);
                assert_eq!(u32_at(memory, value), *first, "attribute {i}'s value");
            }
            assert_eq!(u32_at(memory, info + signer[15] as u32), 0, "no unsigned attributes");
        }
    }

    #[test]
    fn the_kept_chain_is_an_array_of_windows_sized_provider_certs() {
        crate::win32::trust::trust_test_root();
        let both: [(fn() -> (ApiContext, Sparse), &[u8], &str); 2] = [(x86, SIGNED32, MEASURED32), (x64, SIGNED64, MEASURED64)];
        for (make, file, measured) in both {
            let (ctx, mut memory) = make();
            let wide = pointer_size(&memory) == 8;
            let word = |prefix: &str, key: &str| -> u32 {
                let line = measured.lines().find(|l| l.starts_with(prefix)).unwrap();
                line.split(' ').find_map(|w| w.strip_prefix(key)).unwrap().parse().unwrap()
            };
            let (_, state) = verify(&ctx, &mut memory, file, WTD_STATEACTION_VERIFY);
            let data = call(&ctx, &mut memory, "WTHelperProvDataFromStateData", &[u64::from(state)]) as u32;
            assert_eq!(u32_at(&mut memory, data), word("provdata ", "cb="), "CRYPT_PROVIDER_DATA's cbStruct (wide {wide})");
            let signer = call(&ctx, &mut memory, "WTHelperGetProvSignerFromChain", &[u64::from(data), 0, 0, 0]) as u32;
            assert_eq!(u32_at(&mut memory, signer), word("signer cb", "cb="), "CRYPT_PROVIDER_SGNR's cbStruct");
            let s = layout(PROVIDER_SIGNER, wide).0;
            assert_eq!(u32_at(&mut memory, signer + s[2] as u32), word("signer cb", "certs="));
            let first = u32_at(&mut memory, signer + s[3] as u32);
            for i in 0..2u32 {
                let line = format!("  cert[{i}] ");
                let cert = call(&ctx, &mut memory, "WTHelperGetProvCertFromChain", &[u64::from(signer), u64::from(i)]) as u32;
                assert_eq!(cert - first, word(&line, "at="), "cert {i}: element i at i * sizeof (wide {wide})");
                assert_eq!(u32_at(&mut memory, cert), word(&line, "cb="), "cert {i}'s cbStruct");
                assert_ne!(u32_at(&mut memory, cert + layout(PROVIDER_CERT, wide).0[1] as u32), 0, "cert {i}'s context");
            }
        }
        crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
    }
}
