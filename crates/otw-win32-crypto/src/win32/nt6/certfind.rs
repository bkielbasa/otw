//! CRYPT32's searches of a store beyond CertFindCertificateInStore (#1628):
//! CertFindChainInStore, which Firefox's client-certificate code calls,
//! CertGetSubjectCertificateFromStore, which a signature check calls with
//! a message's signer, and CertFreeCRLContext and CertFreeCTLContext. As
//! measured on Windows (`scripts/windows-oracle/chain1610.c` round r1718,
//! the findchain and subject cases).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::wintrust::{layout, little_endian, own, read_blob, F};
use super::{certstore, chain, fail};
use crate::win32::trust::{der, pkcs7::Certificate};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;

/// CERT_CHAIN_FIND_BY_ISSUER and its flags.
const FIND_BY_ISSUER: u32 = 1;
const COMPARE_KEY: u32 = 0x1;
const NO_KEY: u32 = 0x4000;
const CACHE_ONLY: u32 = 0x8000;

/// CERT_CHAIN_FIND_BY_ISSUER_PARA: cbSize, pszUsageIdentifier, dwKeySpec,
/// dwAcquirePrivateKeyFlags, cIssuer, rgIssuer, pfnFindCallback,
/// pvFindArg, pdwIssuerChainIndex, pdwIssuerElementIndex.
const FIND_PARA: &[F] = &[F::D, F::P, F::D, F::D, F::D, F::P, F::P, F::P, F::P, F::P];
/// CERT_NAME_BLOB.
const BLOB: &[F] = &[F::D, F::P];
/// CERT_INFO's dwVersion, SerialNumber, SignatureAlgorithm and Issuer.
const CERT_INFO_HEAD: &[F] = &[F::D, F::Align, F::D, F::P, F::P, F::D, F::P, F::D, F::P];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertFreeCRLContext" | "CertFreeCTLContext" => 1,
        "CertEnumCRLsInStore" => 2,
        "CertGetSubjectCertificateFromStore" => 3,
        "CertFindChainInStore" => 6,
        _ => return None,
    })
}

#[derive(Debug, Default)]
pub struct State {
    /// The chains CertFindChainInStore gave: where in its store each one's
    /// certificate is, so that the next search goes on after it.
    found: HashMap<u32, usize>,
}

fn pointer(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    memory.read_ptr_at(at).unwrap_or(0)
}

/// What a search asks of the certificates, from its structure.
struct Search {
    usage: Option<Vec<u8>>,
    /// dwKeySpec: 0 for any.
    key_spec: u32,
    issuers: Vec<Vec<u8>>,
    callback: u64,
    argument: u64,
    /// Where the indexes of the issuer found go, if the structure has them.
    indexes: Option<(u64, u64)>,
}

/// The structure, what it points to and where the indexes go, at their
/// whole addresses (#2157).
fn search(memory: &mut dyn GuestMemory, para: u64) -> Option<Search> {
    let wide = memory.ptr_size() == 8;
    let (offsets, _) = layout(FIND_PARA, wide);
    let size = memory.read_u32_at(para).unwrap_or(0) as usize;
    // Smaller than the structure before its indexes: E_INVALIDARG (a size
    // of 4 measured), as the indexes are left out of one that ends there.
    if size < offsets[8] {
        return None;
    }
    let at = |i: usize| para + offsets[i] as u64;
    let usage_text = pointer(memory, at(1));
    let usage = (usage_text != 0).then(|| der::oid_bytes(&super::read_text_at(memory, usage_text, false))).flatten();
    let count = memory.read_u32_at(at(4)).unwrap_or(0).min(256);
    let list = pointer(memory, at(5));
    let blob = layout(BLOB, wide).1 as u64;
    let issuers = if list == 0 { Vec::new() } else { (0..u64::from(count)).map(|i| read_blob(memory, list + i * blob)).collect() };
    let (callback, argument) = (pointer(memory, at(6)), pointer(memory, at(7)));
    let pointer_size = memory.ptr_size() as usize;
    let indexes = (size >= offsets[9] + pointer_size).then(|| (pointer(memory, at(8)), pointer(memory, at(9))));
    let key_spec = memory.read_u32_at(at(2)).unwrap_or(0);
    Some(Search { usage, key_spec, issuers, callback, argument, indexes })
}

fn free_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().found.remove(&at);
    let _ = chain::call(ctx, memory, "CertFreeCertificateChain", &[u64::from(at)]);
}

/// CertFindChainInStore(store, encoding, flags, CERT_CHAIN_FIND_BY_ISSUER,
/// para, previous chain): the next certificate of the store, in its order,
/// that has a key provider property (any with
/// CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG), is good for the usage asked,
/// that the callback takes and one of whose chain's certificates an issuer
/// named issued; its chain, built now with the store's certificates (none
/// with CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_FLAG). The previous chain is
/// let go of; CRYPT_E_NOT_FOUND after the last. The encoding is not looked
/// at. A key is a CERT_KEY_PROV_INFO_PROP_ID or a CERT_KEY_CONTEXT_PROP_ID
/// (`certkeys`, #1746), of the dwKeySpec asked for.
fn find_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (store, flags, kind, para, previous) = (own(a[0]), a[2] as u32, a[3] as u32, a[4], own(a[5]));
    if kind != FIND_BY_ISSUER || para == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let Some(search) = search(memory, para) else { return fail(ctx, E_INVALIDARG) };
    let start = if previous == 0 {
        0
    } else {
        let after = ctx.shared.borrow().ext.get::<State>().found.get(&previous).map_or(usize::MAX - 1, |&i| i) + 1;
        free_chain(ctx, memory, previous);
        after
    };
    let objects = certstore::objects(ctx, store);
    let roots = chain::system_roots();
    let now = crate::win32::clock::now_secs();
    for (index, (der, object)) in objects.iter().enumerate().skip(start) {
        if flags & NO_KEY == 0 {
            // A key provider's information or a key context; dwKeySpec,
            // when asked for, its key spec; with COMPARE_KEY a key there:
            // a key context's, as OTW holds no key a provider's
            // information names (round r1746).
            let Some(key) = super::certkeys::key_of_object(ctx, *object) else { continue };
            if (search.key_spec != 0 && key.spec != search.key_spec) || (flags & COMPARE_KEY != 0 && !key.held) {
                continue;
            }
        }
        let context = certstore::context(ctx, memory, store, *object);
        let stores = if flags & CACHE_ONLY != 0 { Vec::new() } else { vec![store] };
        let (at, built) = chain::make_chain(ctx, memory, u64::from(context), der, &stores, &roots, now, None, 0);
        let usable = match (&search.usage, built.elements.first().and_then(|e| e.application.as_ref())) {
            (Some(usage), Some(valid)) => valid.contains(usage),
            _ => true,
        };
        if !usable {
            free_chain(ctx, memory, at);
            continue;
        }
        if search.callback != 0 && memory.call_guest_at(search.callback, &[u64::from(context), search.argument]).unwrap_or(0) as u32 == 0 {
            free_chain(ctx, memory, at);
            continue;
        }
        if !search.issuers.is_empty() {
            // The first certificate up the chain an issuer named issued:
            // the indexes name the element above it.
            let issued = built.elements.iter().position(|e| Certificate::parse(&e.certificate).is_some_and(|c| search.issuers.iter().any(|n| n.as_slice() == c.issuer)));
            let Some(element) = issued else {
                free_chain(ctx, memory, at);
                continue;
            };
            if let Some((chain_index, element_index)) = search.indexes {
                if chain_index != 0 {
                    let _ = memory.write_u32_at(chain_index, 0);
                }
                if element_index != 0 {
                    let _ = memory.write_u32_at(element_index, element as u32 + 1);
                }
            }
        }
        ctx.shared.borrow_mut().ext.get_mut::<State>().found.insert(at, index);
        // What the chain's building leaves, as CertGetCertificateChain's.
        super::set_error(ctx, CRYPT_E_NOT_FOUND);
        return u64::from(at);
    }
    fail(ctx, CRYPT_E_NOT_FOUND)
}

/// CertGetSubjectCertificateFromStore(store, encoding, CERT_INFO): the
/// store's certificate of the issuer and serial number given (another
/// context than the one the information came from), the last error left;
/// CRYPT_E_NOT_FOUND, an encoding without X509_ASN_ENCODING's too.
fn subject(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (store, encoding, info) = (own(a[0]), a[1] as u32, a[2]);
    if encoding & 0xFFFF != 1 || info == 0 {
        return fail(ctx, CRYPT_E_NOT_FOUND);
    }
    let (offsets, _) = layout(CERT_INFO_HEAD, memory.ptr_size() == 8);
    let serial = read_blob(memory, info + offsets[1] as u64);
    let issuer = read_blob(memory, info + offsets[6] as u64);
    let trimmed = |le: &[u8]| {
        let end = le.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        le[..end].to_vec()
    };
    let wanted = trimmed(&serial);
    let matches = |der: &[u8]| Certificate::parse(der).is_some_and(|c| c.issuer == issuer.as_slice() && trimmed(&little_endian(c.serial)) == wanted);
    if let Some(certificates) = super::wintrust::store_certificates(ctx, store) {
        if let Some(index) = certificates.iter().position(|c| matches(c)) {
            return u64::from(super::wintrust::context_of(ctx, memory, store, index));
        }
        return fail(ctx, CRYPT_E_NOT_FOUND);
    }
    match certstore::objects(ctx, store).into_iter().find(|(der, _)| matches(der)) {
        Some((_, object)) => u64::from(certstore::context(ctx, memory, store, object)),
        None => fail(ctx, CRYPT_E_NOT_FOUND),
    }
}

/// The functions take a 64-bit program's structures and outs whole
/// (#2157); the stores and chains are OTW's.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    Some(match name {
        "CertFindChainInStore" => find_chain(ctx, memory, args),
        "CertGetSubjectCertificateFromStore" => subject(ctx, memory, args),
        // OTW makes no CRL or CTL contexts: TRUE, NULL too, the last error
        // left.
        "CertFreeCRLContext" | "CertFreeCTLContext" => 1,
        // No store holds a CRL: none to enumerate. GnuTLS reads them as
        // it loads the system's certificates, and VLC ended there (#2984).
        "CertEnumCRLsInStore" => fail(ctx, CRYPT_E_NOT_FOUND),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "certfind_tests.rs"]
mod tests;
