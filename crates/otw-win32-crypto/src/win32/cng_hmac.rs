//! BCRYPT's keyed and reusable hash objects (#1611): BCryptCreateHash and
//! BCryptHash on an HMAC provider (BCRYPT_ALG_HANDLE_HMAC_FLAG, or the
//! BCRYPT_HMAC_*_ALG_HANDLE pseudo-handles) with its secret, and a plain
//! hash made with BCRYPT_HASH_REUSABLE_FLAG. Windows starts both again
//! after BCryptFinishHash (an HMAC also without the flag); .NET's HMAC
//! classes and IncrementalHash use them. Plain hashes without the flag
//! stay `cryptapi`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cng_kdf::{Digest, HashAlg, Hmac};
use crate::win32::cng_keys::{
    bytes, new_handle, provider, Alg, CngState, HashObject, Provider, REUSABLE_FLAG, STATUS_INVALID_PARAMETER,
    STATUS_SUCCESS,
};
use crate::win32::cryptkey::{CALG_MD5, CALG_SHA1, CALG_SHA_256, CALG_SHA_384, CALG_SHA_512};
use crate::win32::{ApiContext, GuestMemory};

/// The HMAC a provider handle makes.
fn hmac_of(ctx: &ApiContext, handle: u32) -> Option<HashAlg> {
    match provider(ctx, handle)? {
        Provider { alg: Alg::Hmac(h), .. } => Some(h),
        _ => None,
    }
}

/// The hash of one of `cryptapi`'s providers (or its pseudo-handles).
fn plain_of(ctx: &ApiContext, handle: u32) -> Option<HashAlg> {
    Some(match crate::win32::cryptapi::provider_algorithm(ctx, handle)? {
        CALG_MD5 => HashAlg::Md5,
        CALG_SHA1 => HashAlg::Sha1,
        CALG_SHA_256 => HashAlg::Sha256,
        CALG_SHA_384 => HashAlg::Sha384,
        CALG_SHA_512 => HashAlg::Sha512,
        _ => return None,
    })
}

fn object(ctx: &ApiContext, handle: u32) -> Option<HashObject> {
    ctx.shared.borrow().ext.get::<CngState>().hashes.get(&handle).cloned()
}

fn store(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, hash: HashObject) -> u32 {
    if out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.insert(handle, hash);
    let _ = memory.write_ptr(out, u64::from(handle));
    STATUS_SUCCESS
}

impl HashObject {
    fn update(&mut self, data: &[u8]) {
        match (&mut self.hmac, &mut self.plain) {
            (Some(h), _) => h.update(data),
            (None, Some(d)) => d.update(data),
            _ => {}
        }
    }

    /// The value; the object starts again.
    fn finish(&mut self) -> Vec<u8> {
        match (&mut self.hmac, &mut self.plain) {
            (Some(h), _) => h.finish(),
            (None, Some(d)) => core::mem::replace(d, Digest::new(self.alg)).finish(),
            _ => Vec::new(),
        }
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        // (algorithm, &hash, object, object size, secret, secret size, flags)
        "BCryptCreateHash" => {
            let hash = if let Some(alg) = hmac_of(ctx, args[0]) {
                HashObject { alg, hmac: Some(Hmac::new(alg, &bytes(memory, args[4], args[5]))), plain: None }
            } else {
                let alg = plain_of(ctx, args[0]).filter(|_| args[6] & REUSABLE_FLAG != 0 && args[5] == 0)?;
                HashObject { alg, hmac: None, plain: Some(Digest::new(alg)) }
            };
            store(ctx, memory, args[1], hash)
        }
        // (algorithm, secret, secret size, input, input size, out, out size)
        "BCryptHash" => {
            let alg = hmac_of(ctx, args[0])?;
            if args[6] as usize != alg.size() {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let value = Hmac::mac(alg, &bytes(memory, args[1], args[2]), &[&bytes(memory, args[3], args[4])]);
            let _ = memory.write_bytes(args[5], &value);
            STATUS_SUCCESS
        }
        // (hash, data, size, flags)
        "BCryptHashData" => {
            let mut hash = object(ctx, args[0])?;
            hash.update(&bytes(memory, args[1], args[2]));
            ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.insert(args[0], hash);
            STATUS_SUCCESS
        }
        // (hash, out, size, flags): the size is the digest's.
        "BCryptFinishHash" => {
            let mut hash = object(ctx, args[0])?;
            if args[2] as usize != hash.alg.size() {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let value = hash.finish();
            ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.insert(args[0], hash);
            let _ = memory.write_bytes(args[1], &value);
            STATUS_SUCCESS
        }
        // (hash, &copy, object, object size, flags)
        "BCryptDuplicateHash" => {
            let hash = object(ctx, args[0])?;
            store(ctx, memory, args[1], hash)
        }
        "BCryptDestroyHash" => {
            ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.remove(&args[0])?;
            STATUS_SUCCESS
        }
        _ => return None,
    })
}
