//! A certificate's enhanced key usages (#1685): CertGetEnhancedKeyUsage,
//! CertSetEnhancedKeyUsage, CertAddEnhancedKeyUsageIdentifier,
//! CertRemoveEnhancedKeyUsageIdentifier and CertGetValidUsages, for 32- and
//! 64-bit programs, as measured on Windows (`scripts/windows-oracle/
//! chain1610.c` round r1685, kept in `testdata/chain1610-r1685-*.txt`).
//!
//! The usages are the certificate's extension (extKeyUsage), its usage
//! property (CERT_ENHKEY_USAGE_PROP_ID, an encoded SEQUENCE OF OBJECT
//! IDENTIFIER, which a root of the ROOT store has, `certstore`), or both
//! (the extension's that the property names). Asked for both (flags 0),
//! a certificate with neither is good for every use: TRUE, no usage and
//! CRYPT_E_NOT_FOUND, which is the last error whenever it has no property;
//! one whose two lists share nothing is good for none (no usage, error 0).
//! A browser's scan of the system's roots asks this of each (Firefox's
//! enterprise roots, which stopped at it before).
//!
//! The CERT_ENHKEY_USAGE given back is one block: the structure, the
//! pointers, the OIDs' text. Both usages together pack the text and leave
//! the size given alone when it was enough; one of them (flag
//! CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG or _PROP_ONLY_) is decoded as
//! CryptDecodeObject lays it out, each text at an 8-byte boundary, the size
//! rounded up to 8 and written back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::certprops::{self, ENHKEY_USAGE};
use super::wintrust::{context_certificate, own};
use super::{fail, set_error};
use crate::win32::trust::{der, x509};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
/// CRYPT_E_ASN1_BADTAG: a property that is no SEQUENCE OF OID.
const CRYPT_E_ASN1_BADTAG: u32 = 0x8009_310B;

/// CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG.
pub const EXT_ONLY: u32 = 2;
/// CERT_FIND_PROP_ONLY_ENHKEY_USAGE_FLAG.
pub const PROP_ONLY: u32 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertSetEnhancedKeyUsage" | "CertAddEnhancedKeyUsageIdentifier" | "CertRemoveEnhancedKeyUsageIdentifier" => 2,
        "CertGetEnhancedKeyUsage" => 4,
        "CertGetValidUsages" => 5,
        _ => return None,
    })
}

/// The usage property of `context`: Ok(None) when it has none, Err for
/// bytes that are no usages.
fn property(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64) -> Result<Option<Vec<String>>, u32> {
    match certprops::get(ctx, memory, context, ENHKEY_USAGE) {
        Ok(data) => certprops::decode_usages(&data).map(|u| Some(u.iter().map(|o| der::oid_text(o)).collect())).ok_or(CRYPT_E_ASN1_BADTAG),
        Err(_) => Ok(None),
    }
}

/// The extension's usages.
fn extension(memory: &mut dyn GuestMemory, context: u64) -> Option<Vec<String>> {
    let certificate = context_certificate(memory, context);
    x509::extensions(&certificate).usages.map(|u| u.iter().map(|o| der::oid_text(o)).collect())
}

/// Both usages together: the list, and the last error a call leaves when
/// it was asked for its size (`query`) or for the list.
pub fn combined(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64, query: bool) -> (Vec<String>, u32) {
    let ext = extension(memory, context);
    let (prop, error) = match property(ctx, memory, context) {
        Ok(Some(prop)) => (Some(prop), 0),
        Ok(None) => (None, CRYPT_E_NOT_FOUND),
        // Measured: the decoder's error for the size, then none found.
        Err(code) => (None, if query { code } else { CRYPT_E_NOT_FOUND }),
    };
    let list = match (ext, prop) {
        (Some(ext), Some(prop)) => ext.into_iter().filter(|u| prop.contains(u)).collect(),
        (Some(list), None) | (None, Some(list)) => list,
        (None, None) => Vec::new(),
    };
    (list, error)
}

fn align8(n: u32) -> u32 {
    (n + 7) & !7
}

/// A CERT_ENHKEY_USAGE block of `usages` at `base` (None: just its size),
/// the text packed or (`decoded`) as CryptDecodeObject places it; its size.
/// The block is the program's: written at its whole address, its
/// pointers whole (#2157).
fn lay_out(memory: &mut dyn GuestMemory, base: Option<u64>, usages: &[String], decoded: bool) -> u32 {
    let pointer = memory.ptr_size();
    let header = 2 * pointer;
    let mut at = header + usages.len() as u32 * pointer;
    if decoded {
        at = align8(at);
    }
    let mut texts = Vec::with_capacity(usages.len());
    for usage in usages {
        texts.push(at);
        at += usage.len() as u32 + 1;
        if decoded {
            at = align8(at);
        }
    }
    if let Some(base) = base {
        let field = |offset: u32| base + u64::from(offset);
        let _ = memory.write_u32_at(base, usages.len() as u32);
        if pointer == 8 {
            let _ = memory.write_u32_at(field(4), 0);
        }
        let _ = memory.write_ptr_at(field(pointer), field(header));
        for (index, (usage, &offset)) in usages.iter().zip(&texts).enumerate() {
            let _ = memory.write_ptr_at(field(header + index as u32 * pointer), field(offset));
            let _ = memory.write_bytes_at(field(offset), &[usage.as_bytes(), &[0]].concat());
        }
    }
    at
}

/// CertGetEnhancedKeyUsage(context, flags, usage, &size).
fn get_usage(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (context, flags, out, size_at) = (a[0], a[1] as u32, a[2], a[3]);
    if flags & !(EXT_ONLY | PROP_ONLY) != 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    if context == 0 || size_at == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let room = memory.read_u32_at(size_at).unwrap_or(0);
    if flags == EXT_ONLY || flags == PROP_ONLY {
        let list = if flags == EXT_ONLY {
            extension(memory, context).ok_or(CRYPT_E_NOT_FOUND)
        } else {
            property(ctx, memory, context).and_then(|p| p.ok_or(CRYPT_E_NOT_FOUND))
        };
        let list = match list {
            Ok(list) => list,
            Err(code) => return fail(ctx, code),
        };
        let size = lay_out(memory, None, &list, true);
        let _ = memory.write_u32_at(size_at, size);
        if out == 0 {
            set_error(ctx, 0);
            return 1;
        }
        if room < size {
            return fail(ctx, ERROR_MORE_DATA);
        }
        lay_out(memory, Some(out), &list, true);
        set_error(ctx, 0);
        return 1;
    }
    let (list, error) = combined(ctx, memory, context, out == 0);
    let size = lay_out(memory, None, &list, false);
    if out == 0 {
        let _ = memory.write_u32_at(size_at, size);
        set_error(ctx, error);
        return 1;
    }
    if room < size {
        let _ = memory.write_u32_at(size_at, size);
        return fail(ctx, ERROR_MORE_DATA);
    }
    // Enough room: the size given is left as it was.
    lay_out(memory, Some(out), &list, false);
    set_error(ctx, error);
    1
}

/// The OIDs of a CERT_ENHKEY_USAGE at `at`.
/// (cUsageIdentifier, then rgpszUsageIdentifier at the pointer's
/// alignment), the list and its strings at their whole addresses.
fn read_usage(memory: &mut dyn GuestMemory, at: u64) -> Vec<String> {
    let pointer = u64::from(memory.ptr_size());
    let count = memory.read_u32_at(at).unwrap_or(0).min(256);
    let list = memory.read_ptr_at(at + pointer).unwrap_or(0);
    (0..u64::from(count))
        .map(|i| {
            let text = memory.read_ptr_at(list + i * pointer).unwrap_or(0);
            super::read_text_at(memory, text, false)
        })
        .collect()
}

/// Keep `usages` as `context`'s property (None removes it).
fn store(ctx: &ApiContext, context: u32, usages: Option<&[String]>) {
    let data = usages.map(|u| certprops::encode_usages(&u.iter().filter_map(|o| der::oid_bytes(o)).collect::<Vec<_>>()));
    certprops::set(ctx, context, ENHKEY_USAGE, data);
}

/// CertGetValidUsages(count, contexts, &oids, oids, &size): the usages all
/// the certificates are good for, -1 for all.
fn valid_usages(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (count, contexts, number_at, out, size_at) = (a[0] as u32, a[1], a[2], a[3], a[4]);
    let pointer = memory.ptr_size();
    let mut result: Option<Vec<String>> = None;
    for index in 0..count.min(4096) {
        let context = memory.read_ptr_at(contexts + u64::from(index * pointer)).unwrap_or(0);
        let (list, error) = combined(ctx, memory, context, false);
        set_error(ctx, error);
        if list.is_empty() && error == CRYPT_E_NOT_FOUND {
            continue; // good for all
        }
        result = Some(match result {
            None => list,
            Some(so_far) => so_far.into_iter().filter(|u| list.contains(u)).collect(),
        });
    }
    let Some(result) = result else {
        let _ = memory.write_u32_at(number_at, u32::MAX);
        let _ = memory.write_u32_at(size_at, 0);
        return 1;
    };
    let _ = memory.write_u32_at(number_at, result.len() as u32);
    let texts = result.len() as u32 * pointer;
    let size = texts + result.iter().map(|u| u.len() as u32 + 1).sum::<u32>();
    if out == 0 {
        let _ = memory.write_u32_at(size_at, size);
        return 1;
    }
    if memory.read_u32_at(size_at).unwrap_or(0) < size {
        let _ = memory.write_u32_at(size_at, size);
        return fail(ctx, ERROR_MORE_DATA);
    }
    let mut at = texts;
    for (index, usage) in result.iter().enumerate() {
        let _ = memory.write_ptr_at(out + u64::from(index as u32 * pointer), out + u64::from(at));
        let _ = memory.write_bytes_at(out + u64::from(at), &[usage.as_bytes(), &[0]].concat());
        at += usage.len() as u32 + 1;
    }
    1
}

/// The functions take a 64-bit program's usages, OIDs, lists and outs
/// whole (#2157); a context is OTW's (or the program's, read whole).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let a = args;
    Some(match name {
        "CertGetEnhancedKeyUsage" => get_usage(ctx, memory, a),
        // (context, usage): NULL removes the property, the last error left.
        "CertSetEnhancedKeyUsage" => {
            if a[0] == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            if a[1] == 0 {
                store(ctx, own(a[0]), None);
                return Some(1);
            }
            let usages = read_usage(memory, a[1]);
            store(ctx, own(a[0]), Some(&usages));
            set_error(ctx, 0);
            1
        }
        // (context, OID): put first, unless it is there.
        "CertAddEnhancedKeyUsageIdentifier" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            let oid = super::read_text_at(memory, a[1], false);
            let mut usages = property(ctx, memory, a[0]).ok().flatten().unwrap_or_default();
            if !usages.contains(&oid) {
                usages.insert(0, oid);
            }
            store(ctx, own(a[0]), Some(&usages));
            set_error(ctx, 0);
            1
        }
        // (context, OID): the property goes with its last usage.
        "CertRemoveEnhancedKeyUsageIdentifier" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(fail(ctx, E_INVALIDARG));
            }
            let oid = super::read_text_at(memory, a[1], false);
            if let Some(mut usages) = property(ctx, memory, a[0]).ok().flatten() {
                usages.retain(|u| *u != oid);
                store(ctx, own(a[0]), (!usages.is_empty()).then_some(usages.as_slice()));
            }
            set_error(ctx, 0);
            1
        }
        "CertGetValidUsages" => valid_usages(ctx, memory, a),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "certusage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "certusage_high_tests.rs"]
mod high_tests;
