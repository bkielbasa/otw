//! A certificate's key (#1746): the properties that tie a certificate to
//! its private key, CERT_KEY_PROV_INFO_PROP_ID (2, where the key is kept),
//! CERT_KEY_CONTEXT_PROP_ID (5, a key handle the program or CRYPT32 holds)
//! and its views CERT_KEY_PROV_HANDLE_PROP_ID (1), CERT_KEY_SPEC_PROP_ID
//! (6) and CERT_NCRYPT_KEY_HANDLE_PROP_ID (78); CryptAcquireCertificatePrivateKey;
//! and what CertFindChainInStore asks of a certificate's key. As measured
//! on Windows (`scripts/windows-oracle/chain1610.c` round r1746, run
//! 51387974342, both bitnesses):
//!
//! - CRYPT_KEY_PROV_INFO is read back packed in the caller's buffer: the
//!   structure, its CRYPT_KEY_PROV_PARAMs, each parameter's bytes (taking
//!   a multiple of 8), the container's name, then the provider's (what is
//!   between is left as it was); a NULL name or no parameters take no
//!   room and read back NULL. Setting it computes the key identifier (20)
//!   first. It is kept with the certificate as a serialized store keeps
//!   it (`serialize`: seven DWORDs, the parameters' four, then the bytes
//!   and the names each padded to 8, offsets for pointers), so a system
//!   store's registry `Blob` holds it before the SHA-1 hash, and a store
//!   opened from that Blob has it;
//! - CERT_KEY_CONTEXT (cbSize, the handle, dwKeySpec; a cbSize smaller
//!   than the structure: E_INVALIDARG) is what properties 1, 6 and 78 set
//!   and read: 1 sets the handle (a spec of 0 for a new one), 6 the spec
//!   (a handle of 0), both leaving CRYPT_E_NOT_FOUND as the last error
//!   when there was no context, 78 an NCrypt key (spec
//!   CERT_NCRYPT_KEY_SPEC, no 1 to read then); 6 reads the context's
//!   spec, else CRYPT_KEY_PROV_INFO's; only 5 is enumerated;
//! - CryptAcquireCertificatePrivateKey answers the key context's handle
//!   (the caller not to free it, the last error left) with
//!   CRYPT_ACQUIRE_CACHE_FLAG or CRYPT_ACQUIRE_USE_PROV_INFO_FLAG, an
//!   NCrypt one only with a flag allowing NCrypt; else opens the key
//!   CRYPT_KEY_PROV_INFO names; with neither, CRYPT_E_NO_KEY_PROPERTY with
//!   the handle, spec and BOOL zeroed;
//! - CertFindChainInStore needs either property, compares dwKeySpec (when
//!   asked for) with the certificate's key spec as property 6 reads it,
//!   and with CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG takes a key
//!   context as there and a CRYPT_KEY_PROV_INFO only if its key is.
//!
//! OTW keeps no private keys a CRYPT_KEY_PROV_INFO could name: its CSP
//! and CNG providers have no persisted key containers. So opening the key
//! a certificate's CRYPT_KEY_PROV_INFO names answers what Windows does for
//! a key not there (NTE_BAD_KEYSET, NTE_BAD_PROV_TYPE for a CNG provider
//! without a flag allowing NCrypt), and COMPARE_KEY passes over such a
//! certificate; a key handle the program set is answered as Windows does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::certprops;
use super::wintrust::{dword_field, layout, own, pointer_field, F};
use super::{fail, set_error};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
const CRYPT_E_NO_KEY_PROPERTY: u32 = 0x8009_200B;
const NTE_BAD_KEYSET: u32 = 0x8009_0016;
const NTE_BAD_PROV_TYPE: u32 = 0x8009_0014;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;

/// The provider PFXImportCertStore names for a certificate whose key it
/// left in the file (`pfx`, #2634): opening it is STATUS_NOT_FOUND.
pub const PFX_PROVIDER: &str = "PfxProvider";

pub const KEY_PROV_HANDLE: u32 = 1;
pub const KEY_PROV_INFO: u32 = 2;
pub const KEY_CONTEXT: u32 = 5;
pub const KEY_SPEC: u32 = 6;
pub const NCRYPT_KEY_HANDLE: u32 = 78;
/// CERT_NCRYPT_KEY_SPEC: the key is an NCrypt key.
pub const NCRYPT_KEY_SPEC: u32 = 0xFFFF_FFFF;

/// CRYPT_ACQUIRE_* flags.
const ACQUIRE_CACHE: u32 = 0x1;
const ACQUIRE_USE_PROV_INFO: u32 = 0x2;
const ACQUIRE_ALLOW_NCRYPT: u32 = 0x1_0000;
const ACQUIRE_PREFER_NCRYPT: u32 = 0x2_0000;
const ACQUIRE_ONLY_NCRYPT: u32 = 0x4_0000;

/// CRYPT_KEY_PROV_INFO: container, provider, type, flags, cProvParam,
/// rgProvParam, dwKeySpec.
const PROV_INFO: &[F] = &[F::P, F::P, F::D, F::D, F::D, F::P, F::D];
/// CRYPT_KEY_PROV_PARAM: dwParam, pbData, cbData, dwFlags.
const PROV_PARAM: &[F] = &[F::D, F::P, F::D, F::D];
/// CERT_KEY_CONTEXT: cbSize, the handle, dwKeySpec.
const KEY_CONTEXT_FIELDS: &[F] = &[F::D, F::P, F::D];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptAcquireCertificatePrivateKey" => 6,
        _ => return None,
    })
}

/// Whether `id` is one of the key's properties this module answers.
pub fn is_key_property(id: u32) -> bool {
    matches!(id, KEY_PROV_HANDLE | KEY_PROV_INFO | KEY_CONTEXT | KEY_SPEC | NCRYPT_KEY_HANDLE)
}

/// A CRYPT_KEY_PROV_PARAM.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Param {
    pub id: u32,
    pub data: Vec<u8>,
    pub flags: u32,
}

/// A CRYPT_KEY_PROV_INFO: the names in UTF-16 without their NUL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProvInfo {
    pub container: Option<Vec<u16>>,
    pub provider: Option<Vec<u16>>,
    pub prov_type: u32,
    pub flags: u32,
    pub params: Vec<Param>,
    pub key_spec: u32,
}

fn pad8(n: usize) -> usize {
    (n + 7) & !7
}

fn name_bytes(name: &[u16]) -> Vec<u8> {
    name.iter().chain([&0]).flat_map(|c| c.to_le_bytes()).collect()
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl ProvInfo {
    /// As a serialized store's element keeps it.
    pub fn serialize(&self) -> Vec<u8> {
        let head = 28 + 16 * self.params.len();
        let mut tail: Vec<u8> = Vec::new();
        let place = |bytes: &[u8], tail: &mut Vec<u8>| {
            let at = head + tail.len();
            tail.extend_from_slice(bytes);
            tail.resize(pad8(tail.len()), 0);
            at as u32
        };
        let data: Vec<u32> = self.params.iter().map(|p| place(&p.data, &mut tail)).collect();
        let container = self.container.as_ref().map_or(0, |n| place(&name_bytes(n), &mut tail));
        let provider = self.provider.as_ref().map_or(0, |n| place(&name_bytes(n), &mut tail));
        let rg = if self.params.is_empty() { 0 } else { 28 };
        let mut out: Vec<u8> = [container, provider, self.prov_type, self.flags, self.params.len() as u32, rg, self.key_spec]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        for (p, at) in self.params.iter().zip(&data) {
            for v in [p.id, *at, p.data.len() as u32, p.flags] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend(tail);
        out
    }

    /// From a serialized element; None for bytes that are not one.
    pub fn deserialize(bytes: &[u8]) -> Option<Self> {
        let w = |i: usize| word(bytes, i * 4);
        let name = |at: u32| -> Option<Option<Vec<u16>>> {
            if at == 0 {
                return Some(None);
            }
            let rest = bytes.get(at as usize..)?;
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            Some(Some(units))
        };
        let count = w(4)? as usize;
        let rg = w(5)? as usize;
        let mut params = Vec::new();
        for i in 0..count.min(64) {
            let at = rg + 16 * i;
            let (id, data, size, flags) = (word(bytes, at)?, word(bytes, at + 4)?, word(bytes, at + 8)?, word(bytes, at + 12)?);
            params.push(Param { id, data: bytes.get(data as usize..data as usize + size as usize)?.to_vec(), flags });
        }
        Some(Self { container: name(w(0)?)?, provider: name(w(1)?)?, prov_type: w(2)?, flags: w(3)?, params, key_spec: w(6)? })
    }

    /// From the program's structure at `at`: it, its names, parameters
    /// and their bytes at their whole addresses (#2157).
    fn read(memory: &mut dyn GuestMemory, at: u64) -> Self {
        let wide = memory.ptr_size() == 8;
        let (_, param_size) = layout(PROV_PARAM, wide);
        let dword = |memory: &mut dyn GuestMemory, i: usize| dword_field(memory, at, PROV_INFO, i);
        let name = |memory: &mut dyn GuestMemory, i: usize| {
            let text = pointer_field(memory, at, PROV_INFO, i);
            (text != 0).then(|| super::read_text_at(memory, text, true).encode_utf16().collect::<Vec<u16>>())
        };
        let count = dword(memory, 4).min(64);
        let list = pointer_field(memory, at, PROV_INFO, 5);
        let params = if list == 0 {
            Vec::new()
        } else {
            (0..count)
                .map(|i| {
                    let p = list + u64::from(i) * param_size as u64;
                    let size = dword_field(memory, p, PROV_PARAM, 2).min(0x1_0000);
                    let data_at = pointer_field(memory, p, PROV_PARAM, 1);
                    let data = if data_at == 0 { Vec::new() } else { memory.read_bytes_at(data_at, size as usize).unwrap_or_default() };
                    Param { id: dword_field(memory, p, PROV_PARAM, 0), data, flags: dword_field(memory, p, PROV_PARAM, 3) }
                })
                .collect()
        };
        Self {
            container: name(memory, 0),
            provider: name(memory, 1),
            prov_type: dword(memory, 2),
            flags: dword(memory, 3),
            params,
            key_spec: dword(memory, 6),
        }
    }

    /// Laid out for the program at `base`: its size and the bytes to write
    /// where (what lies between them is left alone).
    pub fn packed(&self, base: u64, wide: bool) -> (usize, Vec<(u64, Vec<u8>)>) {
        let (offsets, size) = layout(PROV_INFO, wide);
        let (param_offsets, param_size) = layout(PROV_PARAM, wide);
        let pointer = |value: u64| if wide { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() };
        let at = |offset: usize| base + offset as u64;
        let mut writes: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut next = size;
        let params_at = next;
        next += param_size * self.params.len();
        for (i, p) in self.params.iter().enumerate() {
            let entry = params_at + i * param_size;
            writes.push((at(entry + param_offsets[0]), p.id.to_le_bytes().to_vec()));
            writes.push((at(entry + param_offsets[1]), pointer(at(next))));
            writes.push((at(entry + param_offsets[2]), (p.data.len() as u32).to_le_bytes().to_vec()));
            writes.push((at(entry + param_offsets[3]), p.flags.to_le_bytes().to_vec()));
            writes.push((at(next), p.data.clone()));
            next += pad8(p.data.len());
        }
        let mut name = |n: &Option<Vec<u16>>, writes: &mut Vec<(u64, Vec<u8>)>| match n {
            Some(n) => {
                let bytes = name_bytes(n);
                let here = at(next);
                next += bytes.len();
                writes.push((here, bytes));
                here
            }
            None => 0,
        };
        let container = name(&self.container, &mut writes);
        let provider = name(&self.provider, &mut writes);
        writes.push((at(offsets[0]), pointer(container)));
        writes.push((at(offsets[1]), pointer(provider)));
        writes.push((at(offsets[2]), self.prov_type.to_le_bytes().to_vec()));
        writes.push((at(offsets[3]), self.flags.to_le_bytes().to_vec()));
        writes.push((at(offsets[4]), (self.params.len() as u32).to_le_bytes().to_vec()));
        writes.push((at(offsets[5]), pointer(if self.params.is_empty() { 0 } else { at(params_at) })));
        writes.push((at(offsets[6]), self.key_spec.to_le_bytes().to_vec()));
        (next, writes)
    }
}

/// A key context as kept: the handle and the key spec.
fn key_context(data: &[u8]) -> Option<(u64, u32)> {
    let handle = u64::from_le_bytes(data.get(..8)?.try_into().ok()?);
    Some((handle, word(data, 8)?))
}

fn keep_key_context(handle: u64, spec: u32) -> Vec<u8> {
    [handle.to_le_bytes().as_slice(), &spec.to_le_bytes()].concat()
}

/// The certificate's key, as CertFindChainInStore looks at it: its key
/// spec (property 6's) and whether a key handle is held for it.
pub struct Key {
    pub spec: u32,
    pub held: bool,
}

fn key_from(context: Option<Vec<u8>>, info: Option<Vec<u8>>) -> Option<Key> {
    if let Some((_, spec)) = context.as_deref().and_then(key_context) {
        return Some(Key { spec, held: true });
    }
    let info = ProvInfo::deserialize(&info?)?;
    Some(Key { spec: info.key_spec, held: false })
}

/// The key of a store's certificate `object`, if it has one.
pub fn key_of_object(ctx: &ApiContext, object: usize) -> Option<Key> {
    key_from(certprops::explicit(ctx, object, KEY_CONTEXT).flatten(), certprops::explicit(ctx, object, KEY_PROV_INFO).flatten())
}

fn kept(ctx: &ApiContext, context: u64, id: u32) -> Option<Vec<u8>> {
    certprops::explicit_of_context(ctx, own(context), id).flatten()
}

/// What CertGetCertificateContextProperty reads of key property `id`:
/// its size and the bytes to write where in a buffer at `base` (a whole
/// address, #2157); else the error.
pub fn get(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64, id: u32, base: u64) -> Result<(usize, Vec<(u64, Vec<u8>)>), u32> {
    let wide = memory.ptr_size() == 8;
    let pointer = |value: u64| if wide { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() };
    let held = kept(ctx, context, KEY_CONTEXT).as_deref().and_then(key_context);
    let whole = |bytes: Vec<u8>| -> Result<(usize, Vec<(u64, Vec<u8>)>), u32> { Ok((bytes.len(), vec![(base, bytes)])) };
    match id {
        KEY_PROV_INFO => {
            let info = kept(ctx, context, KEY_PROV_INFO).and_then(|d| ProvInfo::deserialize(&d)).ok_or(CRYPT_E_NOT_FOUND)?;
            Ok(info.packed(base, wide))
        }
        KEY_CONTEXT => {
            let (handle, spec) = held.ok_or(CRYPT_E_NOT_FOUND)?;
            let (offsets, size) = layout(KEY_CONTEXT_FIELDS, wide);
            let mut bytes = vec![0u8; size];
            bytes[..4].copy_from_slice(&(size as u32).to_le_bytes());
            let p = pointer(handle);
            bytes[offsets[1]..offsets[1] + p.len()].copy_from_slice(&p);
            bytes[offsets[2]..offsets[2] + 4].copy_from_slice(&spec.to_le_bytes());
            whole(bytes)
        }
        KEY_PROV_HANDLE => match held {
            Some((handle, spec)) if spec != NCRYPT_KEY_SPEC => whole(pointer(handle)),
            _ => Err(CRYPT_E_NOT_FOUND),
        },
        NCRYPT_KEY_HANDLE => match held {
            Some((handle, NCRYPT_KEY_SPEC)) => whole(pointer(handle)),
            _ => Err(CRYPT_E_NOT_FOUND),
        },
        _ => {
            let spec = match held {
                Some((_, spec)) => spec,
                None => kept(ctx, context, KEY_PROV_INFO).and_then(|d| ProvInfo::deserialize(&d)).ok_or(CRYPT_E_NOT_FOUND)?.key_spec,
            };
            whole(spec.to_le_bytes().to_vec())
        }
    }
}

/// CertSetCertificateContextProperty of key property `id` with `data`
/// (the structure's address, a DWORD's for 6, the handle itself for 1
/// and 78; 0 removes it): TRUE, or the error.
pub fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64, id: u32, data: u64) -> Result<(), u32> {
    let key = own(context);
    if data == 0 {
        // A view of the key context removes the context.
        certprops::set(ctx, key, if id == KEY_PROV_INFO { KEY_PROV_INFO } else { KEY_CONTEXT }, None);
        return Ok(());
    }
    let held = kept(ctx, context, KEY_CONTEXT).as_deref().and_then(key_context);
    // The structure's (or the DWORD's) whole address (#2157).
    let at = data;
    let new = match id {
        KEY_PROV_INFO => {
            let info = ProvInfo::read(memory, at);
            // The key's identifier is computed first (enumerated after it).
            let _ = certprops::get(ctx, memory, context, certprops::KEY_IDENTIFIER);
            certprops::set(ctx, key, KEY_PROV_INFO, Some(info.serialize()));
            return Ok(());
        }
        KEY_CONTEXT => {
            let wide = memory.ptr_size() == 8;
            let (_, size) = layout(KEY_CONTEXT_FIELDS, wide);
            if (memory.read_u32_at(at).unwrap_or(0) as usize) < size {
                return Err(E_INVALIDARG);
            }
            let handle = pointer_field(memory, at, KEY_CONTEXT_FIELDS, 1);
            (handle, dword_field(memory, at, KEY_CONTEXT_FIELDS, 2))
        }
        NCRYPT_KEY_HANDLE => (data, NCRYPT_KEY_SPEC),
        KEY_PROV_HANDLE | KEY_SPEC => {
            if held.is_none() {
                // Looked for the key context first.
                set_error(ctx, CRYPT_E_NOT_FOUND);
            }
            let (handle, spec) = held.unwrap_or((0, 0));
            if id == KEY_PROV_HANDLE {
                (data, spec)
            } else {
                (handle, memory.read_u32_at(at).unwrap_or(0))
            }
        }
        _ => return Err(E_INVALIDARG),
    };
    certprops::set(ctx, key, KEY_CONTEXT, Some(keep_key_context(new.0, new.1)));
    Ok(())
}

/// CryptAcquireCertificatePrivateKey(context, flags, reserved, &handle,
/// &key spec, &caller frees): the outs at their whole addresses (#2157).
fn acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (context, flags, out, spec_out, free_out) = (a[0], a[1] as u32, a[3], a[4], a[5]);
    let answer = |memory: &mut dyn GuestMemory, handle: u64, spec: u32| {
        if out != 0 {
            let _ = memory.write_ptr_at(out, handle);
        }
        if spec_out != 0 {
            let _ = memory.write_u32_at(spec_out, spec);
        }
        if free_out != 0 {
            let _ = memory.write_u32_at(free_out, 0);
        }
    };
    let ncrypt = flags & (ACQUIRE_ALLOW_NCRYPT | ACQUIRE_PREFER_NCRYPT | ACQUIRE_ONLY_NCRYPT) != 0;
    if let Some((handle, spec)) = kept(ctx, context, KEY_CONTEXT).as_deref().and_then(key_context) {
        if flags & (ACQUIRE_CACHE | ACQUIRE_USE_PROV_INFO) != 0 && (spec != NCRYPT_KEY_SPEC || ncrypt) {
            answer(memory, handle, spec);
            return 1;
        }
    }
    let Some(info) = kept(ctx, context, KEY_PROV_INFO).and_then(|d| ProvInfo::deserialize(&d)) else {
        answer(memory, 0, 0);
        return fail(ctx, CRYPT_E_NO_KEY_PROPERTY);
    };
    // OTW holds no key a CRYPT_KEY_PROV_INFO names: as Windows answers
    // for one not there.
    let (code, spec) = if info.prov_type == 0 {
        if ncrypt {
            // (There is no such provider as PFXImportCertStore's.)
            let pfx = info.provider.is_some_and(|p| p.iter().copied().eq(PFX_PROVIDER.encode_utf16()));
            (if pfx { STATUS_NOT_FOUND } else { NTE_BAD_KEYSET }, NCRYPT_KEY_SPEC)
        } else {
            (NTE_BAD_PROV_TYPE, 0)
        }
    } else if flags & (ACQUIRE_ALLOW_NCRYPT | ACQUIRE_ONLY_NCRYPT) != 0 {
        (NTE_BAD_KEYSET, NCRYPT_KEY_SPEC)
    } else {
        (NTE_BAD_KEYSET, info.key_spec)
    };
    answer(memory, 0, spec);
    fail(ctx, code)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    Some(match name {
        "CryptAcquireCertificatePrivateKey" => acquire(ctx, memory, args),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "certkeys_tests.rs"]
mod tests;
