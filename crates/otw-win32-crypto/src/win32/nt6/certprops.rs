//! A certificate context's properties (#1625), as .NET's X509Certificate2
//! reads them (Thumbprint is CERT_SHA1_HASH_PROP_ID, HasPrivateKey looks
//! for a key's, FriendlyName is CERT_FRIENDLY_NAME_PROP_ID):
//! CertGetCertificateContextProperty, CertSetCertificateContextProperty
//! and CertEnumCertificateContextProperties. As measured on Windows
//! (`scripts/windows-oracle/schan1626.c`, round 1625, kept in
//! `testdata/schan1626-windows.txt`): a new context has none; asking for one
//! Windows computes (the hashes, the key's identifier and size, the
//! algorithms' names) makes it, and then it is enumerated, newest first
//! (the access state, 14, is answered and not kept);
//! one that is not there is CRYPT_E_NOT_FOUND, a short buffer
//! ERROR_MORE_DATA with the size needed; a property set (any bytes, even
//! for a hash) is what is read back; one removed is FALSE with the last
//! error left as it was. A store's links and copies share a certificate's
//! properties (`certstore`). The key's properties (1, 2, 5, 6, 78) are
//! `certkeys`' (#1746); CertSerializeCertificateStoreElement writes the
//! properties kept, newest first, then the certificate (round r1746).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use super::fail;
use super::wintrust::{context_certificate, own};
use crate::win32::trust::{der, pkcs7::{Certificate, Hash}};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_MORE_DATA: u32 = 234;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;

/// CERT_ENHKEY_USAGE_PROP_ID (CERT_CTL_USAGE_PROP_ID): an encoded
/// SEQUENCE OF OBJECT IDENTIFIER.
pub const ENHKEY_USAGE: u32 = 9;
pub const SHA1_HASH: u32 = 3;
pub const MD5_HASH: u32 = 4;
pub const FRIENDLY_NAME: u32 = 11;
pub const ACCESS_STATE: u32 = 14;
pub const SIGNATURE_HASH: u32 = 15;
pub const KEY_IDENTIFIER: u32 = 20;
pub const SUBJECT_PUBLIC_KEY_MD5_HASH: u32 = 25;
pub const ISSUER_SERIAL_NUMBER_MD5_HASH: u32 = 28;
pub const SUBJECT_NAME_MD5_HASH: u32 = 29;
pub const SIGN_HASH_CNG_ALG: u32 = 89;
pub const SUBJECT_PUB_KEY_BIT_LENGTH: u32 = 92;
pub const PUB_KEY_CNG_ALG_BIT_LENGTH: u32 = 93;
pub const SHA256_HASH: u32 = 107;
/// A byte Windows sets to 0 for a certificate of no store (id 121).
const ID_121: u32 = 121;
/// SHA-256 of the SubjectPublicKeyInfo (id 124).
const ID_124: u32 = 124;
/// The SHA-1 and SHA-256 hashes, one after the other (id 129).
const ID_129: u32 = 129;

/// The properties a system store's registry `Blob` keeps of a
/// certificate, besides its SHA-1 hash: CERT_KEY_PROV_INFO_PROP_ID
/// (chain1610 r1746) and CERT_FRIENDLY_NAME_PROP_ID (r1718).
const PERSISTED: [u32; 2] = [super::certkeys::KEY_PROV_INFO, FRIENDLY_NAME];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertEnumCertificateContextProperties" => 2,
        "CertGetCertificateContextProperty" | "CertSetCertificateContextProperty" | "CertSerializeCertificateStoreElement" => 4,
        _ => return None,
    })
}

/// Whose properties: a store's certificate (shared by its links), or a
/// context of another module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Object(usize),
    Context(u32),
}

#[derive(Debug, Default)]
struct Properties {
    /// Newest first.
    present: Vec<(u32, Vec<u8>)>,
    removed: HashSet<u32>,
}

#[derive(Debug, Default)]
pub struct State {
    properties: HashMap<Key, Properties>,
}

fn key(ctx: &ApiContext, context: u32) -> Key {
    super::certstore::object_of_context(ctx, context).map_or(Key::Context(context), Key::Object)
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The hash names of signature algorithms, by OID.
fn signature_hash(oid: &[u8]) -> Option<(&'static str, &'static str, Hash)> {
    const ECDSA: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03];
    const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01];
    let (family, last) = if let Some(rest) = oid.strip_prefix(ECDSA) {
        ("ECDSA", match rest {
            [2] => 256,
            [3] => 384,
            [4] => 512,
            _ => return None,
        })
    } else if let Some(rest) = oid.strip_prefix(RSA) {
        ("RSA", match rest {
            [11] => 256,
            [12] => 384,
            [13] => 512,
            _ => return None,
        })
    } else {
        return None;
    };
    Some(match last {
        256 => (family, "SHA256", Hash::Sha256),
        384 => (family, "SHA384", Hash::Sha384),
        _ => (family, "SHA512", Hash::Sha512),
    })
}

/// The key's algorithm as CNG names it and its size in bits.
fn key_size(certificate: &Certificate<'_>) -> Option<(&'static str, u32)> {
    const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
    const RSA_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
    const P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
    const P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
    const P521: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x23];
    let spki = der::parse(certificate.public_key_info)?;
    let mut parts = spki.children();
    let algorithm = parts.next(der::SEQUENCE)?;
    let bits = parts.next(der::BIT_STRING)?.value.get(1..)?;
    let mut fields = algorithm.children();
    let oid = fields.next(der::OID)?.value;
    if oid == EC_KEY {
        let curve = fields.next(der::OID)?.value;
        let size = match curve {
            c if c == P256 => 256,
            c if c == P384 => 384,
            c if c == P521 => 521,
            _ => return None,
        };
        return Some(("ECDSA", size));
    }
    if oid == RSA_KEY {
        let key = der::parse(bits)?;
        let modulus = key.children().next(der::INTEGER)?.value;
        let modulus = &modulus[modulus.iter().position(|&b| b != 0)?..];
        let size = modulus.len() as u32 * 8 - modulus[0].leading_zeros();
        return Some(("RSA", size));
    }
    None
}

/// A property Windows computes for a certificate.
pub fn computed(der_bytes: &[u8], id: u32) -> Option<Vec<u8>> {
    let certificate = Certificate::parse(der_bytes)?;
    let key_bits = || -> Option<Vec<u8>> {
        let spki = der::parse(certificate.public_key_info)?;
        let mut parts = spki.children();
        parts.next(der::SEQUENCE)?;
        parts.next(der::BIT_STRING)?.value.get(1..).map(<[u8]>::to_vec)
    };
    let md5 = |data: &[u8]| {
        let mut md5 = crate::win32::hash::Md5::default();
        md5.update(data);
        md5.finish().to_vec()
    };
    Some(match id {
        SHA1_HASH => Hash::Sha1.digest(der_bytes),
        MD5_HASH => md5(der_bytes),
        SHA256_HASH => Hash::Sha256.digest(der_bytes),
        ID_129 => [Hash::Sha1.digest(der_bytes), Hash::Sha256.digest(der_bytes)].concat(),
        ACCESS_STATE => vec![0; 4],
        ID_121 => vec![0],
        // The signature's hash of the to-be-signed part.
        SIGNATURE_HASH => {
            let (_, _, hash) = signature_hash(certificate.signature_algorithm)?;
            let tbs = der::parse(der_bytes)?.children().next(der::SEQUENCE)?.raw;
            hash.digest(tbs)
        }
        // The subject key identifier, else the SHA-1 of the key.
        KEY_IDENTIFIER => match certificate.key_id {
            Some(id) => id.to_vec(),
            None => Hash::Sha1.digest(&key_bits()?),
        },
        SUBJECT_PUBLIC_KEY_MD5_HASH => md5(&key_bits()?),
        // The issuer's name and the serial number (little-endian, as
        // CRYPT_INTEGER_BLOB holds it).
        ISSUER_SERIAL_NUMBER_MD5_HASH => {
            let serial: Vec<u8> = certificate.serial.iter().rev().copied().collect();
            md5(&[certificate.issuer, &serial].concat())
        }
        SUBJECT_NAME_MD5_HASH => md5(certificate.subject),
        ID_124 => Hash::Sha256.digest(certificate.public_key_info),
        SIGN_HASH_CNG_ALG => {
            let (family, hash, _) = signature_hash(certificate.signature_algorithm)?;
            utf16(&format!("{family}/{hash}"))
        }
        SUBJECT_PUB_KEY_BIT_LENGTH => key_size(&certificate)?.1.to_le_bytes().to_vec(),
        PUB_KEY_CNG_ALG_BIT_LENGTH => {
            let (family, size) = key_size(&certificate)?;
            utf16(&format!("{family}/{size}"))
        }
        _ => return None,
    })
}

/// The property `id` of `context`: kept, else computed now (and kept).
fn property(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64, id: u32) -> Result<Vec<u8>, Option<u32>> {
    let key = key(ctx, own(context));
    {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        if let Some(props) = state.properties.get(&key) {
            if let Some((_, data)) = props.present.iter().find(|(i, _)| *i == id) {
                return Ok(data.clone());
            }
            if props.removed.contains(&id) {
                // The usages removed are not found (chain1610 r1685).
                return Err((id == ENHKEY_USAGE).then_some(CRYPT_E_NOT_FOUND));
            }
        }
    }
    // A root of the ROOT store has the usages it is trusted for (#1685),
    // until a program changes them.
    if let (ENHKEY_USAGE, Key::Object(object)) = (id, key) {
        return super::certstore::default_usages(ctx, object).map(|usages| encode_usages(&usages)).ok_or(Some(CRYPT_E_NOT_FOUND));
    }
    let der_bytes = context_certificate(memory, context);
    let data = computed(&der_bytes, id).ok_or(Some(CRYPT_E_NOT_FOUND))?;
    // The access state is answered each time and not kept.
    if id == ACCESS_STATE {
        return Ok(data);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().properties.entry(key).or_default().present.insert(0, (id, data.clone()));
    if let (SHA1_HASH, Key::Object(object)) = (id, key) {
        super::certstore::set_hashed(ctx, object);
    }
    Ok(data)
}

/// Usages (OIDs' contents) as CERT_ENHKEY_USAGE_PROP_ID holds them.
pub fn encode_usages(usages: &[Vec<u8>]) -> Vec<u8> {
    der::encode(der::SEQUENCE, &usages.iter().flat_map(|u| der::encode(der::OID, u)).collect::<Vec<u8>>())
}

/// CERT_ENHKEY_USAGE_PROP_ID's usages; None for bytes that are not.
pub fn decode_usages(data: &[u8]) -> Option<Vec<Vec<u8>>> {
    let sequence = der::parse(data).filter(|t| t.tag == der::SEQUENCE && t.raw.len() == data.len())?;
    let mut reader = sequence.children();
    let mut out = Vec::new();
    while !reader.is_empty() {
        out.push(reader.next(der::OID)?.value.to_vec());
    }
    Some(out)
}

/// The property `id` of `context` as CertGetCertificateContextProperty
/// reads it: its data, else the error (None: removed, no error set).
pub fn get(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64, id: u32) -> Result<Vec<u8>, Option<u32>> {
    property(ctx, memory, context, id)
}

/// Set `context`'s property `id` (None removes it); a store's certificate
/// kept in the registry is written there again when a property its
/// `Blob` keeps changes.
pub fn set(ctx: &ApiContext, context: u32, id: u32, data: Option<Vec<u8>>) {
    let key = key(ctx, context);
    {
        let mut shared = ctx.shared.borrow_mut();
        let props = shared.ext.get_mut::<State>().properties.entry(key).or_default();
        props.present.retain(|(i, _)| *i != id);
        match data {
            Some(data) => {
                props.removed.remove(&id);
                props.present.insert(0, (id, data));
            }
            None => {
                props.removed.insert(id);
            }
        }
    }
    if let (true, Key::Object(object)) = (PERSISTED.contains(&id), key) {
        super::certstore::persist(ctx, object);
    }
}

/// A property a store's certificate `object` came with (its registry
/// `Blob`'s), after those before it: enumerated first.
pub fn load(ctx: &ApiContext, object: usize, id: u32, data: Vec<u8>) {
    let mut shared = ctx.shared.borrow_mut();
    let props = shared.ext.get_mut::<State>().properties.entry(Key::Object(object)).or_default();
    props.present.retain(|(i, _)| *i != id);
    props.present.insert(0, (id, data));
}

/// The properties of `object` its registry `Blob` keeps before the
/// SHA-1 hash, newest first.
pub fn persisted(ctx: &ApiContext, object: usize) -> Vec<(u32, Vec<u8>)> {
    let shared = ctx.shared.borrow();
    let Some(props) = shared.ext.get::<State>().properties.get(&Key::Object(object)) else { return Vec::new() };
    props.present.iter().filter(|(id, _)| PERSISTED.contains(id)).cloned().collect()
}

/// CertSerializeCertificateStoreElement(context, flags, buffer, &size):
/// the context's properties, newest first (but a key handle's), then the
/// certificate, as serialized store elements (round r1746).
fn serialize(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    if a[0] == 0 || a[3] == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let present: Vec<(u32, Vec<u8>)> = {
        let shared = ctx.shared.borrow();
        shared.ext.get::<State>().properties.get(&key(ctx, own(a[0]))).map(|p| p.present.clone()).unwrap_or_default()
    };
    let mut out = Vec::new();
    let der = context_certificate(memory, a[0]);
    for (id, data) in present.iter().filter(|(id, _)| *id != super::certkeys::KEY_CONTEXT).map(|(i, d)| (*i, d.as_slice())).chain([(0x20, der.as_slice())]) {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    let room = memory.read_u32_at(a[3]).unwrap_or(0) as usize;
    let _ = memory.write_u32_at(a[3], out.len() as u32);
    if a[2] == 0 {
        return 1;
    }
    if room < out.len() {
        return fail(ctx, ERROR_MORE_DATA);
    }
    let _ = memory.write_bytes_at(a[2], &out);
    1
}

/// What a program made of property `id` of a store's certificate
/// `object` (its links' and copies' too): Some(the data, None when
/// removed), None if it neither set nor removed it.
pub fn explicit(ctx: &ApiContext, object: usize, id: u32) -> Option<Option<Vec<u8>>> {
    explicit_key(ctx, Key::Object(object), id)
}

/// As [`explicit`], for a context.
pub fn explicit_of_context(ctx: &ApiContext, context: u32, id: u32) -> Option<Option<Vec<u8>>> {
    explicit_key(ctx, key(ctx, context), id)
}

fn explicit_key(ctx: &ApiContext, key: Key, id: u32) -> Option<Option<Vec<u8>>> {
    let shared = ctx.shared.borrow();
    let props = shared.ext.get::<State>().properties.get(&key)?;
    if let Some((_, data)) = props.present.iter().find(|(i, _)| *i == id) {
        return Some(Some(data.clone()));
    }
    props.removed.contains(&id).then_some(None)
}

/// The functions take a 64-bit program's buffers, sizes and blobs whole
/// (#2157); a context is OTW's block (or the program's CERT_CONTEXT, read
/// whole).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let a = args;
    Some(match name {
        // (context, id, data, &size)
        "CertGetCertificateContextProperty" => {
            let (id, data_at, size_at) = (a[1] as u32, a[2], a[3]);
            if a[0] == 0 || size_at == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            if super::certkeys::is_key_property(id) {
                // Laid out in the caller's buffer, what is between left alone.
                let (size, writes) = match super::certkeys::get(ctx, memory, a[0], id, data_at) {
                    Ok(packed) => packed,
                    Err(code) => {
                        // The size is 0 then (round r1746).
                        let _ = memory.write_u32_at(size_at, 0);
                        return Some(fail(ctx, code));
                    }
                };
                let room = memory.read_u32_at(size_at).unwrap_or(0) as usize;
                let _ = memory.write_u32_at(size_at, size as u32);
                if data_at == 0 {
                    return Some(1);
                }
                if room < size {
                    return Some(fail(ctx, ERROR_MORE_DATA));
                }
                for (at, bytes) in writes {
                    let _ = memory.write_bytes_at(at, &bytes);
                }
                return Some(1);
            }
            let data = match property(ctx, memory, a[0], id) {
                Ok(data) => data,
                Err(Some(code)) => return Some(fail(ctx, code)),
                Err(None) => return Some(0),
            };
            let room = memory.read_u32_at(size_at).unwrap_or(0) as usize;
            if data_at == 0 {
                let _ = memory.write_u32_at(size_at, data.len() as u32);
                return Some(1);
            }
            if room < data.len() {
                let _ = memory.write_u32_at(size_at, data.len() as u32);
                return Some(fail(ctx, ERROR_MORE_DATA));
            }
            let _ = memory.write_bytes_at(data_at, &data);
            let _ = memory.write_u32_at(size_at, data.len() as u32);
            1
        }
        // (context, id, flags, data): a CRYPT_DATA_BLOB (cbData, then
        // pbData at the pointer's alignment), NULL to remove.
        "CertSetCertificateContextProperty" => {
            let (id, blob) = (a[1] as u32, a[3]);
            if a[0] == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            if super::certkeys::is_key_property(id) {
                // The handles are the data itself, in the pointer's size.
                return Some(match super::certkeys::set(ctx, memory, a[0], id, blob) {
                    Ok(()) => 1,
                    Err(code) => fail(ctx, code),
                });
            }
            let data = if blob == 0 {
                None
            } else {
                let size = memory.read_u32_at(blob).unwrap_or(0);
                let at = memory.read_ptr_at(blob + u64::from(memory.ptr_size())).unwrap_or(0);
                Some(if size == 0 || at == 0 || size > 0x10_0000 { Vec::new() } else { memory.read_bytes_at(at, size as usize).unwrap_or_default() })
            };
            set(ctx, own(a[0]), id, data);
            1
        }
        "CertSerializeCertificateStoreElement" => serialize(ctx, memory, a),
        // (context, previous id): the next one there, newest first.
        "CertEnumCertificateContextProperties" => {
            let (key, previous) = (key(ctx, own(a[0])), a[1] as u32);
            let shared = ctx.shared.borrow();
            let ids: Vec<u32> = shared.ext.get::<State>().properties.get(&key).map(|p| p.present.iter().map(|(i, _)| *i).collect()).unwrap_or_default();
            let next = if previous == 0 { ids.first() } else { ids.iter().skip_while(|&&i| i != previous).nth(1) };
            u64::from(next.copied().unwrap_or(0))
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "certprops_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "certprops_high_tests.rs"]
mod high_tests;
