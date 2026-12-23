//! CRYPT32's certificate stores. The system's stores (CA, MY, ...) open,
//! in every location, empty, as do memory and collection stores, but ROOT,
//! which holds the roots OTW trusts (#1655, `certstore::open_roots`); a
//! program may add certificates to them (`certstore`, which also has the
//! chains, `chain`, and WINTRUST's catalog functions, `catadmin`, behind
//! it, #1610). Stores read from files or messages are not opened here.
//! SChannel's TLS client (`schannel`, #1626) is reached through here too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, set_error};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
const ERROR_INVALID_PARAMETER: u32 = 87;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
/// CERT_STORE_DELETE_FLAG.
const DELETE: u32 = 0x10;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertOpenStore" => 5,
        "CertOpenSystemStoreW" | "CertOpenSystemStoreA" | "CertEnumCertificatesInStore" | "CertCloseStore" => 2,
        "CertDuplicateStore" => 1,
        "I_CertProtectFunction" => 7,
        _ => {
            return super::certstore::arg_count(name)
                .or_else(|| super::chain::arg_count(name))
                .or_else(|| super::catadmin::arg_count(name))
                .or_else(|| super::certprops::arg_count(name))
                .or_else(|| super::schannel::arg_count(name))
        }
    })
}

/// What a store provider (CERT_STORE_PROV_*, a number or its name) gives.
#[derive(Debug, PartialEq, Eq)]
pub enum Provider {
    /// A store OTW has, empty.
    Empty,
    /// A store made from encoded certificates.
    Decoded,
    Unknown,
}

pub fn provider(number: Option<u32>, name: &str) -> Provider {
    match number {
        Some(2 | 4 | 9 | 10 | 11 | 12 | 13 | 14) => Provider::Empty,
        Some(1 | 3 | 5 | 6 | 7 | 8 | 15 | 16 | 17) => Provider::Decoded,
        Some(_) => Provider::Unknown,
        None => match name.to_ascii_lowercase().as_str() {
            "memory" | "system" | "systemregistry" | "collection" | "physical" | "reg" => Provider::Empty,
            "file" | "filename" | "pkcs7" | "pkcs12" | "serialized" | "msg" | "ldap" | "smartcard" => Provider::Decoded,
            _ => Provider::Unknown,
        },
    }
}

/// CERT_SYSTEM_STORE_RELOCATE_FLAG: the parameter is a structure, not a
/// store's name.
const RELOCATE: u32 = 0x8000_0000;

/// The name of the system store CertOpenStore's provider opens, if it is
/// one: SYSTEM_A (9) and SYSTEM_REGISTRY_A (12) take an ANSI name, the
/// others (SYSTEM_W, SYSTEM_REGISTRY_W, "System", "SystemRegistry") a
/// wide one.
fn system_store_name(memory: &mut dyn GuestMemory, number: Option<u32>, name: &str, flags: u32, parameter: u32) -> Option<String> {
    let wide = match number {
        Some(9 | 12) => false,
        Some(10 | 13) => true,
        Some(_) => return None,
        None => match name.to_ascii_lowercase().as_str() {
            "system" | "systemregistry" => true,
            _ => return None,
        },
    };
    if flags & RELOCATE != 0 || parameter == 0 {
        return None;
    }
    Some(super::read_text(memory, parameter, wide))
}

/// Open a system store by name: ROOT lists the roots, the others are empty.
fn open_system(ctx: &ApiContext, name: &str) -> u64 {
    if name.eq_ignore_ascii_case("root") {
        u64::from(super::certstore::open_roots(ctx))
    } else {
        open_empty(ctx)
    }
}

fn open_empty(ctx: &ApiContext) -> u64 {
    // HCERTSTORE: a pointer to the store.
    let store = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().nt6.stores.insert(store);
    store as u64
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (provider, encoding, provider handle, flags, parameter)
        "CertOpenStore" => {
            let (number, text) = if a[0] < 0x1_0000 { (Some(p(0)), String::new()) } else { (None, super::read_text(memory, p(0), false)) };
            match provider(number, &text) {
                Provider::Empty if p(3) & DELETE != 0 => {
                    // Deleting a store: NULL, and no error.
                    set_error(ctx, 0);
                    0
                }
                Provider::Empty => match system_store_name(memory, number, &text, p(3), p(4)) {
                    Some(store) => open_system(ctx, &store),
                    None => open_empty(ctx),
                },
                Provider::Decoded => fail(ctx, ERROR_CALL_NOT_IMPLEMENTED),
                Provider::Unknown => fail(ctx, ERROR_FILE_NOT_FOUND),
            }
        }
        // (provider handle, name)
        "CertOpenSystemStoreW" | "CertOpenSystemStoreA" => {
            let store = super::read_text(memory, p(1), name.ends_with('W'));
            if store.is_empty() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            open_system(ctx, &store)
        }
        "CertDuplicateStore" => a[0],
        // (function id, flags, text, data, size, &out, &out size): the
        // protected root stores' upkeep (INITPKI's DllInstall purges and
        // initialises them, #388). They hold nothing: done, nothing out.
        "I_CertProtectFunction" => {
            if p(5) != 0 {
                let _ = memory.write_ptr(p(5), 0);
            }
            if p(6) != 0 {
                let _ = memory.write_u32(p(6), 0);
            }
            1
        }
        "CertCloseStore" => {
            ctx.shared.borrow_mut().nt6.stores.remove(&p(0));
            super::certstore::close(ctx, p(0));
            1
        }
        // (store, previous): what was added to it (#1610).
        "CertEnumCertificatesInStore" if super::certstore::holds(ctx, p(0)) => super::certstore::enumerate(ctx, memory, p(0), p(1)),
        "CertEnumCertificatesInStore" => fail(ctx, CRYPT_E_NOT_FOUND),
        _ => {
            return super::certstore::call(ctx, memory, name, a)
                .or_else(|| super::chain::call(ctx, memory, name, a))
                .or_else(|| super::catadmin::call(ctx, memory, name, a))
                .or_else(|| super::certprops::call(ctx, memory, name, a))
                .or_else(|| super::schannel::call(ctx, memory, name, a))
        }
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, x64};
    use super::*;

    #[test]
    fn providers() {
        assert_eq!(provider(Some(13), ""), Provider::Empty); // SYSTEM_REGISTRY_W
        assert_eq!(provider(Some(8), ""), Provider::Decoded); // FILENAME_W
        assert_eq!(provider(Some(99), ""), Provider::Unknown);
        assert_eq!(provider(None, "System"), Provider::Empty);
        assert_eq!(provider(None, "PKCS7"), Provider::Decoded);
        assert_eq!(provider(None, "Nonsense"), Provider::Unknown);
    }

    #[test]
    fn system_stores_open_empty() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_bytes(0x100, &super::super::testing::wide("MY"));
        let store = call(&ctx, &mut memory, "CertOpenStore", &[13, 0, 0, 0x2_0000 | 0x4000 | 0x8000, 0x100]);
        assert_ne!(store, 0);
        assert_eq!(call(&ctx, &mut memory, "CertEnumCertificatesInStore", &[store, 0]), 0);
        assert_eq!(last_error(&ctx), CRYPT_E_NOT_FOUND);
        assert_eq!(call(&ctx, &mut memory, "CertCloseStore", &[store, 0]), 1);
        assert!(ctx.shared.borrow().nt6.stores.is_empty());
        assert_eq!(call(&ctx, &mut memory, "CertOpenStore", &[8, 0, 0, 0, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_CALL_NOT_IMPLEMENTED);
        assert_ne!(call(&ctx, &mut memory, "CertOpenSystemStoreW", &[0, 0x100]), 0);
    }
}
