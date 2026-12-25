//! CertOpenStore's other providers of stores kept in the registry
//! (#2220): a system store's physical store (CERT_STORE_PROV_PHYSICAL_W,
//! "Physical") and a store in a key of the program's (CERT_STORE_PROV_REG,
//! "Reg"). As measured on Windows (windows-oracle `cert2220.c`, run
//! 51838333016, the `physical` and `registry key` lines): both answer
//! CertControlStore as a system store does; `NAME\.Default` is the
//! system store's own key, a physical store Windows has none of
//! ERROR_FILE_NOT_FOUND; a store in a key holds what the key's
//! `Certificates` subkey holds, and what is added to it is kept there
//! (another store opened on the key has it once it is read anew).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{registry, ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
/// CERT_SYSTEM_STORE_RELOCATE_FLAG: the parameter is a structure.
const RELOCATE: u32 = 0x8000_0000;
/// The physical stores Windows names (wincrypt.h's
/// CERT_PHYSICAL_STORE_*_NAME) beside `.Default`: OTW keeps none of them
/// apart, they open as before (empty).
const OTHER_PHYSICAL: [&str; 7] = [".GroupPolicy", ".LocalMachine", ".UserCertificate", ".LocalMachineGroupPolicy", ".Enterprise", ".AuthRoot", ".SmartCard"];

/// The store CertOpenStore's `number` or `name` provider opens with
/// `flags` and `parameter` (0 with the last error set: none), if it is
/// one of these and the parameter says which store.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, number: Option<u32>, name: &str, flags: u32, parameter: u64) -> Option<u64> {
    let name = name.to_ascii_lowercase();
    match (number, name.as_str()) {
        (Some(14), _) | (None, "physical") => {
            if flags & RELOCATE != 0 || parameter == 0 {
                return None;
            }
            let text = super::read_text_at(memory, parameter, true);
            let (store, physical) = text.split_once('\\')?;
            if physical.eq_ignore_ascii_case(".Default") {
                Some(super::crypt::open_system(ctx, store, true, flags))
            } else if OTHER_PHYSICAL.iter().any(|other| other.eq_ignore_ascii_case(physical)) {
                None
            } else {
                Some(super::fail(ctx, ERROR_FILE_NOT_FOUND))
            }
        }
        (Some(4), _) | (None, "reg") => {
            // (An HKEY: one of OTW's handles, or a predefined key.)
            let key = registry::handle_path(parameter as u32)?.join("\\");
            let store = super::crypt::open_empty(ctx);
            super::certctl::opened_system(ctx, store as u32, Some(key.clone()));
            let held = super::certreg::entries(&key);
            super::certstore::keep_in(ctx, store as u32, Some(key), held);
            Some(store)
        }
        _ => None,
    }
}
