//! WINTRUST's catalog administration (#1610): CryptCATAdminAcquireContext
//! (and ...2, with a hash algorithm), CryptCATAdminCalcHashFromFileHandle
//! (and ...2), CryptCATAdminEnumCatalogFromHash,
//! CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext and
//! CryptCATCatalogInfoFromContext, as installers use them to ask whether a
//! file is signed through a catalog (vc_redist, Firefox). OTW has no
//! catalogs, so no catalog holds any hash: the answers are the ones Windows
//! gives for a file no catalog holds (`scripts/windows-oracle/chain1610.c`).
//! A file's hash is its Authenticode digest if it is a PE image, else the
//! hash of its bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::fail;
use crate::win32::trust::{authenticode, pkcs7::Hash};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NOT_FOUND: u32 = 1168;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptCATAdminReleaseContext" => 2,
        "CryptCATAdminAcquireContext" | "CryptCATAdminReleaseCatalogContext" | "CryptCATCatalogInfoFromContext" => 3,
        "CryptCATAdminCalcHashFromFileHandle" => 4,
        "CryptCATAdminAcquireContext2" | "CryptCATAdminCalcHashFromFileHandle2" | "CryptCATAdminEnumCatalogFromHash" => 5,
        _ => return None,
    })
}

/// The catalog administrators open: handle to their hash.
#[derive(Debug, Default)]
pub struct State {
    admins: HashMap<u32, Hash>,
}

/// The hash a catalog keeps of `file`.
pub fn file_hash(file: &[u8], hash: Hash) -> Vec<u8> {
    match authenticode::layout(file) {
        Some(layout) => authenticode::image_digest(file, &layout, hash),
        None => hash.digest(file),
    }
}

/// The whole file behind `handle`, its position kept.
fn read_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Vec<u8>> {
    if handle == 0 || handle == u32::MAX || !ctx.shared.borrow().files.contains_key(&handle) {
        return None;
    }
    let at = crate::win32::crt::seek_file(ctx, handle, 0, 1)?;
    let end = crate::win32::crt::seek_file(ctx, handle, 0, 2)?;
    crate::win32::crt::seek_file(ctx, handle, 0, 0)?;
    let bytes = crate::win32::crt::read_file(ctx, memory, handle, end as usize);
    crate::win32::crt::seek_file(ctx, handle, at as i64, 0);
    bytes
}

/// (file, &size, hash, flags) with `hash`.
/// The size and hash at their whole addresses (#2157); the file is one of
/// OTW's handles.
fn calc_hash(ctx: &ApiContext, memory: &mut dyn GuestMemory, hash: Hash, file: u32, size: u64, out: u64) -> u64 {
    if size == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let Some(bytes) = read_whole(ctx, memory, file) else { return fail(ctx, ERROR_INVALID_PARAMETER) };
    let digest = file_hash(&bytes, hash);
    let room = memory.read_u32_at(size).unwrap_or(0) as usize;
    let _ = memory.write_u32_at(size, digest.len() as u32);
    if out == 0 {
        return 1;
    }
    if room < digest.len() {
        return fail(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes_at(out, &digest);
    1
}

fn acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, hash: Hash) -> u64 {
    if out == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let handle = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().ext.get_mut::<State>().admins.insert(handle, hash);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    1
}

fn admin(ctx: &ApiContext, handle: u32) -> Option<Hash> {
    ctx.shared.borrow().ext.get::<State>().admins.get(&handle).copied()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    // Handles (admins, files) are OTW's: their keys.
    let a: Vec<u32> = args.iter().map(|&v| super::wintrust::own(v)).collect();
    Some(match name {
        // (&admin, subsystem, flags)
        "CryptCATAdminAcquireContext" => acquire(ctx, memory, args[0], Hash::Sha1),
        // (&admin, subsystem, hash algorithm, strong hash policy, flags):
        // SHA-1 (none named) or SHA-256.
        "CryptCATAdminAcquireContext2" => {
            let hash = match super::read_text_at(memory, args[2], true).to_ascii_uppercase().as_str() {
                "" | "SHA1" => Hash::Sha1,
                "SHA256" => Hash::Sha256,
                _ => return Some(fail(ctx, ERROR_INVALID_PARAMETER)),
            };
            acquire(ctx, memory, args[0], hash)
        }
        // (file, &size, hash, flags): SHA-1.
        "CryptCATAdminCalcHashFromFileHandle" => calc_hash(ctx, memory, Hash::Sha1, a[0], args[1], args[2]),
        // (admin, file, &size, hash, flags): the admin's hash.
        "CryptCATAdminCalcHashFromFileHandle2" => match admin(ctx, a[0]) {
            Some(hash) => calc_hash(ctx, memory, hash, a[1], args[2], args[3]),
            None => fail(ctx, ERROR_INVALID_PARAMETER),
        },
        // (admin, hash, size, flags, &previous): no catalog holds it.
        "CryptCATAdminEnumCatalogFromHash" => match admin(ctx, a[0]) {
            Some(_) => fail(ctx, ERROR_NOT_FOUND),
            None => fail(ctx, ERROR_INVALID_PARAMETER),
        },
        // There are no catalog contexts to release or read.
        "CryptCATAdminReleaseCatalogContext" | "CryptCATCatalogInfoFromContext" => fail(ctx, ERROR_INVALID_PARAMETER),
        "CryptCATAdminReleaseContext" => {
            if ctx.shared.borrow_mut().ext.get_mut::<State>().admins.remove(&a[0]).is_none() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            ctx.shared.borrow_mut().heap.free(a[0]);
            1
        }
        _ => return None,
    })
}
