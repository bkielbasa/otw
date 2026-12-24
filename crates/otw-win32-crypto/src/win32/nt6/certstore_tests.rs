//! Collection stores (#1913).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const ROOT: &[u8] = include_bytes!("testdata/chain1610/root.der");
const CA: &[u8] = include_bytes!("testdata/chain1610/ca.der");
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
/// CERT_STORE_PROV_MEMORY, CERT_STORE_PROV_COLLECTION.
const MEMORY: u64 = 2;
const COLLECTION: u64 = 11;

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

/// A memory store holding `der`.
fn store_of(ctx: &ApiContext, m: &mut Sparse, der: &[u8], at: u32) -> u64 {
    let store = call(ctx, m, "CertOpenStore", &[MEMORY, 0, 0, 0, 0]);
    m.write_bytes(at, der).unwrap();
    assert_eq!(call(ctx, m, "CertAddEncodedCertificateToStore", &[store, 1, u64::from(at), der.len() as u64, 4, 0]), 1);
    store
}

/// The certificates a store enumerates, as their encoded lengths.
fn listed(ctx: &ApiContext, m: &mut Sparse, store: u64) -> Vec<u32> {
    let mut out = Vec::new();
    let mut previous = 0;
    loop {
        let context = call(ctx, m, "CertEnumCertificatesInStore", &[store, previous]);
        if context == 0 {
            assert_eq!(ctx.shared.borrow().last_error, CRYPT_E_NOT_FOUND);
            return out;
        }
        // CERT_CONTEXT: encoding, pbCertEncoded, cbCertEncoded.
        let p = u64::from(m.ptr_size());
        out.push(m.read_u32((context + 2 * p) as u32).unwrap());
        previous = context;
    }
}

/// CPython's `ssl.create_default_context` puts each location's CA and ROOT
/// stores in one collection store (CertAddStoreToCollection), closes them
/// and enumerates the collection: it lists every sibling's certificates,
/// also after the siblings are closed; a handle that is no store is
/// E_INVALIDARG.
#[test]
fn a_collection_lists_the_certificates_of_the_stores_added_to_it() {
    for wide in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let mut m = Sparse::new(if wide { 8 } else { 4 });
        let collection = call(&ctx, &mut m, "CertOpenStore", &[COLLECTION, 0, 0, 0, 0]);
        assert_ne!(collection, 0);
        assert_eq!(listed(&ctx, &mut m, collection), Vec::<u32>::new(), "empty to begin with");
        let roots = store_of(&ctx, &mut m, ROOT, 0x7000_0000);
        let cas = store_of(&ctx, &mut m, CA, 0x7001_0000);
        for sibling in [roots, cas] {
            assert_eq!(call(&ctx, &mut m, "CertAddStoreToCollection", &[collection, sibling, 1, 0]), 1);
            assert_eq!(call(&ctx, &mut m, "CertCloseStore", &[sibling, 0]), 1);
        }
        assert_eq!(listed(&ctx, &mut m, collection), vec![ROOT.len() as u32, CA.len() as u32]);
        assert_eq!(call(&ctx, &mut m, "CertAddStoreToCollection", &[collection, 0x1234_5670, 1, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, E_INVALIDARG);
    }
}
