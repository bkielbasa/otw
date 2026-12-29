//! CRYPT32's certificate stores. The system's stores (CA, MY, ...) open,
//! in every location, empty, as do memory and collection stores, but ROOT,
//! which holds the roots OTW trusts (#1655, `certstore::open_roots`) where
//! Windows' has its roots, and the stores Windows does not have (#1685,
//! `locate`); a
//! program may add certificates to them (`certstore`, which also has the
//! chains, `chain`, and WINTRUST's catalog functions, `catadmin`, behind
//! it, #1610). Stores read from files or messages are not opened here.
//! SChannel's TLS client (`schannel`, #1626) is reached through here too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::wintrust::own;
use super::{fail, set_error};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
const ERROR_INVALID_PARAMETER: u32 = 87;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
const E_INVALIDARG: u32 = 0x8007_0057;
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
                .or_else(|| super::certusage::arg_count(name))
                .or_else(|| super::certtime::arg_count(name))
                .or_else(|| super::certfind::arg_count(name))
                .or_else(|| super::certkeys::arg_count(name))
                .or_else(|| super::cryptmsg::arg_count(name))
                .or_else(|| super::schannel::arg_count(name))
                .or_else(|| super::certctl::arg_count(name))
                .or_else(|| super::certverify::arg_count(name))
                .or_else(|| super::pfx::arg_count(name))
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
/// one, and whether the provider is the registry's: SYSTEM_A (9) and
/// SYSTEM_REGISTRY_A (12) take an ANSI name, the others (SYSTEM_W,
/// SYSTEM_REGISTRY_W, "System", "SystemRegistry") a wide one.
fn system_store_name(memory: &mut dyn GuestMemory, number: Option<u32>, name: &str, flags: u32, parameter: u64) -> Option<(String, bool)> {
    let (wide, registry) = match number {
        Some(9) => (false, false),
        Some(12) => (false, true),
        Some(10) => (true, false),
        Some(13) => (true, true),
        Some(_) => return None,
        None => match name.to_ascii_lowercase().as_str() {
            "system" => (true, false),
            "systemregistry" => (true, true),
            _ => return None,
        },
    };
    if flags & RELOCATE != 0 || parameter == 0 {
        return None;
    }
    Some((super::read_text_at(memory, parameter, wide), registry))
}

/// CERT_STORE_OPEN_EXISTING_FLAG.
const OPEN_EXISTING: u32 = 0x4000;
/// CERT_SYSTEM_STORE_* locations (dwFlags' bits 16 to 23).
const CURRENT_USER: u32 = 1;
const LOCAL_MACHINE: u32 = 2;
const CURRENT_SERVICE: u32 = 4;
const USERS: u32 = 6;
const CURRENT_USER_GROUP_POLICY: u32 = 7;
const LOCAL_MACHINE_ENTERPRISE: u32 = 9;

/// The system stores every location has (Windows' own; a program may make
/// more, which OTW does not keep).
const SYSTEM_STORES: &[&str] = &[
    "MY", "ROOT", "CA", "Trust", "Disallowed", "TrustedPeople", "TrustedPublisher", "AuthRoot", "AddressBook",
    "SmartCardRoot", "REQUEST", "TrustedDevices", "ClientAuthIssuer", "Remote Desktop", "WebHosting",
];

/// Where a system store opened by name is, as measured on Windows
/// (chain1610 round r1685, the store lines): ROOT holds the roots in the
/// system provider's user, machine and service locations, which take in
/// the machine's, and the registry provider's machine one; the user's
/// registry ROOT, group policy's and the enterprise's are empty. Through
/// the registry, the current service's stores, the user group policy's
/// ROOT and AuthRoot but the machine's and its group policy's are not
/// there (an existing store asked for: ERROR_FILE_NOT_FOUND); a name
/// Windows has no store of is not there; the users' location wants a
/// user's SID in the name (E_INVALIDARG).
enum Located {
    Roots,
    Empty,
    Missing,
    BadName,
}

fn locate(name: &str, registry: bool, flags: u32) -> Located {
    let location = flags >> 16 & 0xFF;
    if location == USERS && !name.contains('\\') {
        return Located::BadName;
    }
    let root = name.eq_ignore_ascii_case("root");
    let known = SYSTEM_STORES.iter().any(|s| s.eq_ignore_ascii_case(name));
    let there = known
        && !(registry && location == CURRENT_SERVICE)
        && !(registry && root && location == CURRENT_USER_GROUP_POLICY)
        && !(registry && name.eq_ignore_ascii_case("authroot") && matches!(location, CURRENT_USER | CURRENT_USER_GROUP_POLICY | LOCAL_MACHINE_ENTERPRISE));
    if !there {
        return Located::Missing;
    }
    let roots = root && if registry { matches!(location, 0 | LOCAL_MACHINE) } else { matches!(location, 0 | CURRENT_USER | LOCAL_MACHINE | CURRENT_SERVICE) };
    if roots {
        Located::Roots
    } else {
        Located::Empty
    }
}

/// Open a system store by name (CertOpenStore's flags): ROOT lists the
/// roots where Windows' does, the others are empty.
///
/// The current user's and the machine's stores are kept in the registry
/// (`certreg`, #1718): a store holds what its key holds; the system
/// provider's ROOT of the current user takes in the machine's too, not
/// the other way round (round r1718); a store of a name Windows does not
/// have is there once its key is, and CertOpenStore without
/// CERT_STORE_OPEN_EXISTING_FLAG makes the key.
pub(super) fn open_system(ctx: &ApiContext, name: &str, registry: bool, flags: u32) -> u64 {
    use super::certreg;
    let location = flags >> 16 & 0xFF;
    let key = certreg::key(location, name);
    let located = match locate(name, registry, flags) {
        Located::Missing if key.as_deref().is_some_and(certreg::exists) => Located::Empty,
        located => located,
    };
    let store = match located {
        Located::Roots => super::certstore::open_roots(ctx),
        Located::BadName => return fail(ctx, E_INVALIDARG),
        Located::Missing if flags & OPEN_EXISTING != 0 => return fail(ctx, ERROR_FILE_NOT_FOUND),
        Located::Missing => {
            if let Some(key) = &key {
                certreg::create(key);
            }
            open_empty(ctx) as u32
        }
        Located::Empty => open_empty(ctx) as u32,
    };
    let mut held = key.as_deref().map(certreg::entries).unwrap_or_default();
    if name.eq_ignore_ascii_case("root") && !registry && location == CURRENT_USER {
        held.extend(certreg::key(LOCAL_MACHINE, name).map(|k| certreg::entries(&k)).unwrap_or_default());
    }
    super::certctl::opened_system(ctx, store, key.clone());
    super::certstore::keep_in(ctx, store, key, held);
    u64::from(store)
}

pub(super) fn open_empty(ctx: &ApiContext) -> u64 {
    // HCERTSTORE: a pointer to the store.
    let store = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().nt6.stores.insert(store);
    store as u64
}

/// A 64-bit program's names are read at their whole addresses (#2157):
/// CertOpenStore's provider name (one of its own strings, not a number
/// below 0x10000) and its parameter, a system store's name; the stores are
/// OTW's blocks, below 4 GiB.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (provider, encoding, provider handle, flags, parameter)
        "CertOpenStore" => {
            let (number, text) = if a[0] < 0x1_0000 { (Some(p(0)), String::new()) } else { (None, super::read_text_at(memory, a[0], false)) };
            let flags = p(3);
            match provider(number, &text) {
                Provider::Empty if flags & DELETE != 0 => {
                    // Deleting a store: NULL, and no error; a system store's
                    // key goes (round r1718).
                    if let Some((store, _)) = system_store_name(memory, number, &text, flags, a[4]) {
                        if let Some(key) = super::certreg::key(flags >> 16 & 0xFF, &store) {
                            super::certreg::delete(&key);
                        }
                    }
                    set_error(ctx, 0);
                    0
                }
                Provider::Empty => match system_store_name(memory, number, &text, flags, a[4]) {
                    Some((store, registry)) => open_system(ctx, &store, registry, flags),
                    None => match super::certprov::open(ctx, memory, number, &text, flags, a[4]) {
                        Some(opened) => opened,
                        None => super::certctl::opened(ctx, open_empty(ctx), number, &text),
                    },
                },
                Provider::Decoded => fail(ctx, ERROR_CALL_NOT_IMPLEMENTED),
                Provider::Unknown => fail(ctx, ERROR_FILE_NOT_FOUND),
            }
        }
        // (provider handle, name)
        "CertOpenSystemStoreW" | "CertOpenSystemStoreA" => {
            let store = super::read_text_at(memory, a[1], name.ends_with('W'));
            if store.is_empty() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            // The current user's, through the system provider.
            open_system(ctx, &store, false, CURRENT_USER << 16)
        }
        // The same handle, open once more (`cert2220.c`).
        "CertDuplicateStore" => {
            super::certctl::duplicated(ctx, own(a[0]));
            a[0]
        }
        // (function id, flags, text, data, size, &out, &out size): the
        // protected root stores' upkeep (INITPKI's DllInstall purges and
        // initialises them, #388). They hold nothing: done, nothing out.
        "I_CertProtectFunction" => {
            if a[5] != 0 {
                let _ = memory.write_ptr_at(a[5], 0);
            }
            if a[6] != 0 {
                let _ = memory.write_u32_at(a[6], 0);
            }
            1
        }
        "CertCloseStore" => {
            // (It goes once its duplicates and the collections it is in
            // let it go, #2220.)
            super::certctl::closed(ctx, own(a[0]));
            1
        }
        // (store, previous): what was added to it (#1610).
        "CertEnumCertificatesInStore" if super::certstore::holds(ctx, own(a[0])) => super::certstore::enumerate(ctx, memory, own(a[0]), own(a[1])),
        "CertEnumCertificatesInStore" => fail(ctx, CRYPT_E_NOT_FOUND),
        _ => {
            return super::certstore::call(ctx, memory, name, a)
                .or_else(|| super::chain::call(ctx, memory, name, a))
                .or_else(|| super::catadmin::call(ctx, memory, name, a))
                .or_else(|| super::certprops::call(ctx, memory, name, a))
                .or_else(|| super::certusage::call(ctx, memory, name, a))
                .or_else(|| super::certtime::call(ctx, memory, name, a))
                .or_else(|| super::certfind::call(ctx, memory, name, a))
                .or_else(|| super::certkeys::call(ctx, memory, name, a))
                .or_else(|| super::cryptmsg::call(ctx, memory, name, a))
                .or_else(|| super::schannel::call(ctx, memory, name, a))
                .or_else(|| super::certctl::call(ctx, memory, name, a))
                .or_else(|| super::certverify::call(ctx, memory, name, a))
                .or_else(|| super::pfx::call(ctx, memory, name, a))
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
