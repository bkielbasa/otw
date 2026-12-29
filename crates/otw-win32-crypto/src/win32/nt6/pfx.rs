//! CRYPT32's PKCS #12 files (#2634): PFXIsPFXBlob, PFXVerifyPassword and
//! PFXImportCertStore over `trust::pkcs12`. As measured on Windows
//! (`scripts/windows-oracle/pfx2634.c`, run 52433194275, Server 2025 and
//! 2022, both bitnesses):
//!
//! - PFXIsPFXBlob looks at the file's layout only (one of another version
//!   is one, bytes after it do not count) and leaves 0 as the last error,
//!   FALSE too; the other two say CRYPT_E_BAD_ENCODE of such a file;
//! - a password that did not make the MAC is ERROR_INVALID_PASSWORD, as is
//!   a MAC of a hash not known; in a file without a MAC one that does not
//!   decrypt it, or a cipher not known, is NTE_FAIL. No password and an
//!   empty one are the same. PFXVerifyPassword looks at no flags;
//! - PFXImportCertStore looks at its flags first (one not known:
//!   ERROR_INVALID_PARAMETER). The store holds the file's certificates, the
//!   file's last one first, each with its friendly name only (but for its
//!   key). A file of a key alone gives an empty store and leaves
//!   ERROR_NO_TOKEN;
//! - PKCS12_ONLY_CERTIFICATES and PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES
//!   import no key: a certificate that has one gets a CRYPT_KEY_PROV_INFO
//!   naming `PfxContainer` of `PfxProvider`, which no key opens. The MAC is
//!   not looked at then, only whether the certificates decrypt; with the
//!   second those encrypted are passed over (none left: CRYPT_E_NOT_FOUND).
//!
//! **The private keys.** Without those flags Windows puts the file's keys
//! in key containers and names them in the certificates' properties (2, or
//! 5 with PKCS12_NO_PERSIST_KEY). OTW keeps no private keys (#1762), so its
//! certificates come without such a property: asked for the key,
//! CryptAcquireCertificatePrivateKey says CRYPT_E_NO_KEY_PROPERTY, as for a
//! certificate that never had one, and no container is named that is not
//! there.
//!
//! CRYPT32 faults on the flag 0x10000000; here it is one not known.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::certkeys::{ProvInfo, KEY_PROV_INFO, PFX_PROVIDER};
use super::certprops::FRIENDLY_NAME;
use super::{fail, set_error};
use crate::win32::trust::pkcs12::{self, Error, Pfx};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PASSWORD: u32 = 86;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_TOKEN: u32 = 1008;
const CRYPT_E_BAD_ENCODE: u32 = 0x8009_2002;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
const CRYPT_E_ASN1_BADTAG: u32 = 0x8009_310B;
const NTE_FAIL: u32 = 0x8009_0020;

const ONLY_CERTIFICATES: u32 = 0x400;
const ONLY_NOT_ENCRYPTED_CERTIFICATES: u32 = 0x800;
/// The flags Windows takes: CRYPT_EXPORTABLE, CRYPT_USER_PROTECTED,
/// PKCS12_INCLUDE_EXTENDED_PROPERTIES, CRYPT_MACHINE_KEYSET,
/// PKCS12_IMPORT_SILENT, PKCS12_PREFER_CNG_KSP, PKCS12_ALWAYS_CNG_KSP, the
/// two above, CRYPT_USER_KEYSET, PKCS12_ALLOW_OVERWRITE_KEY,
/// PKCS12_NO_PERSIST_KEY, PKCS12_VIRTUAL_ISOLATION_KEY and 0x100000.
const FLAGS: u32 = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200 | ONLY_CERTIFICATES | ONLY_NOT_ENCRYPTED_CERTIFICATES | 0x1000 | 0x4000 | 0x8000 | 0x1_0000 | 0x10_0000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PFXIsPFXBlob" => 1,
        "PFXVerifyPassword" | "PFXImportCertStore" => 3,
        _ => return None,
    })
}

/// The CRYPT_DATA_BLOB at `at`: cbData, then pbData at the pointer's
/// alignment, each whole.
fn read_blob(memory: &mut dyn GuestMemory, at: u64) -> Vec<u8> {
    let size = memory.read_u32_at(at).unwrap_or(0) as usize;
    let data = memory.read_ptr_at(at + u64::from(memory.ptr_size())).unwrap_or(0);
    if at == 0 || data == 0 || size == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(data, size).unwrap_or_default()
}

fn read_password(memory: &mut dyn GuestMemory, at: u64) -> Option<Vec<u16>> {
    (at != 0).then(|| super::read_text_at(memory, at, true).encode_utf16().collect())
}

fn code(error: Error) -> u32 {
    match error {
        Error::Decode => CRYPT_E_BAD_ENCODE,
        Error::Mac => ERROR_INVALID_PASSWORD,
        Error::Decrypt => NTE_FAIL,
        Error::Certificate => CRYPT_E_ASN1_BADTAG,
    }
}

/// The certificates PFXImportCertStore puts in its store, else its error.
fn certificates(pfx: &Pfx<'_>, password: Option<&[u16]>, flags: u32) -> Result<Vec<pkcs12::Certificate>, u32> {
    if flags & (ONLY_CERTIFICATES | ONLY_NOT_ENCRYPTED_CERTIFICATES) == 0 {
        pfx.verify(password).map_err(code)?;
        return pfx.certificates(password, false).map_err(code);
    }
    let plain = flags & ONLY_NOT_ENCRYPTED_CERTIFICATES != 0;
    let found = pfx.certificates(password, plain).map_err(|error| {
        // What did not decrypt is the password's fault when the MAC says so.
        if pfx.has_mac() { pfx.verify(password).err().map_or(code(error), code) } else { code(error) }
    })?;
    if plain && found.is_empty() {
        return Err(CRYPT_E_NOT_FOUND);
    }
    Ok(found)
}

/// PFXImportCertStore(blob, password, flags).
fn import(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let flags = a[2] as u32;
    if flags & !FLAGS != 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let bytes = read_blob(memory, a[0]);
    let password = read_password(memory, a[1]);
    let Some(pfx) = pkcs12::parse(&bytes) else { return fail(ctx, CRYPT_E_BAD_ENCODE) };
    let found = match certificates(&pfx, password.as_deref(), flags) {
        Ok(found) => found,
        Err(error) => return fail(ctx, error),
    };
    let keys = flags & (ONLY_CERTIFICATES | ONLY_NOT_ENCRYPTED_CERTIFICATES) == 0;
    let left = if keys && found.is_empty() { ERROR_NO_TOKEN } else { 0 };
    let mut held = Vec::with_capacity(found.len());
    for certificate in found {
        let mut properties = Vec::new();
        if let Some(name) = certificate.name {
            properties.push((FRIENDLY_NAME, name.iter().chain([&0]).flat_map(|c| c.to_le_bytes()).collect()));
        }
        if certificate.has_key && !keys {
            let text = |t: &str| Some(t.encode_utf16().collect());
            properties.push((KEY_PROV_INFO, ProvInfo { container: text("PfxContainer"), provider: text(PFX_PROVIDER), ..ProvInfo::default() }.serialize()));
        }
        held.push((certificate.der, properties));
    }
    let store = super::certstore::store_of(ctx, held);
    set_error(ctx, left);
    u64::from(store)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "PFXIsPFXBlob" => {
            let is = pkcs12::parse(&read_blob(memory, a[0])).is_some();
            set_error(ctx, 0);
            u64::from(is)
        }
        // (blob, password, flags)
        "PFXVerifyPassword" => {
            let bytes = read_blob(memory, a[0]);
            let password = read_password(memory, a[1]);
            match pkcs12::parse(&bytes).ok_or(Error::Decode).and_then(|pfx| pfx.verify(password.as_deref())) {
                Ok(()) => {
                    set_error(ctx, 0);
                    1
                }
                Err(error) => fail(ctx, code(error)),
            }
        }
        "PFXImportCertStore" => import(ctx, memory, a),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "pfx_tests.rs"]
mod tests;
