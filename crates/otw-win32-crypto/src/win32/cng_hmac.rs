//! BCRYPT's keyed and reusable hash objects (#1611, #1638): BCryptCreateHash
//! and BCryptHash on an HMAC provider (BCRYPT_ALG_HANDLE_HMAC_FLAG, or the
//! BCRYPT_HMAC_*_ALG_HANDLE pseudo-handles) with its secret, a plain hash
//! made with BCRYPT_HASH_REUSABLE_FLAG, and AES-CMAC and AES-GMAC keyed
//! with an AES key (GMAC's nonce set as the hash object's IV property).
//! Windows starts all of them again after BCryptFinishHash (an HMAC also
//! without the flag; a GMAC then needs a new IV); .NET's HMAC classes and
//! IncrementalHash use them. Plain hashes without the flag stay
//! `cryptapi`'s. Statuses as Windows 11 gave them
//! (scripts/windows-oracle/bcrypt1611.c rounds i and j).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cng_cipher::{self, Block, Cmac};
use crate::win32::cng_kdf::{Digest, HashAlg, Hmac};
use crate::win32::cng_keys::{
    bytes_at, new_handle, provider, read_input, Alg, CngState, HashObject, MacAlg, Provider, REUSABLE_FLAG, STATUS_INVALID_BUFFER_SIZE,
    STATUS_INVALID_PARAMETER, STATUS_NOT_SUPPORTED, STATUS_SUCCESS,
};
use crate::win32::cryptkey::{CALG_MD5, CALG_SHA1, CALG_SHA_256, CALG_SHA_384, CALG_SHA_512};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// What Windows answers for a GMAC hash object used without its IV (one
/// set before the data; BCryptHash, which cannot set it, always).
pub const STATUS_GMAC_NO_IV: u32 = 0xC000_042A;

/// GMAC's nonce: 12 bytes only (8, 11, 16, 17 and 0:
/// STATUS_INVALID_BUFFER_SIZE).
const GMAC_IV: usize = 12;

/// An AES MAC being computed.
#[derive(Clone, Debug)]
pub enum MacState {
    Cmac(Cmac),
    /// GMAC's key, its IV once set, and the data since.
    Gmac { cipher: Block, iv: Option<Vec<u8>>, data: Vec<u8> },
}

impl MacState {
    pub fn alg(&self) -> MacAlg {
        match self {
            MacState::Cmac(_) => MacAlg::Cmac,
            MacState::Gmac { .. } => MacAlg::Gmac,
        }
    }

    /// A MAC of `secret`, or the status that refuses the key (CMAC's
    /// STATUS_INVALID_PARAMETER, GMAC's STATUS_INVALID_BUFFER_SIZE).
    fn new(alg: MacAlg, secret: &[u8]) -> Result<Self, u32> {
        match (alg, Block::aes(secret)) {
            (MacAlg::Cmac, Some(cipher)) => Ok(MacState::Cmac(Cmac::new(cipher))),
            (MacAlg::Gmac, Some(cipher)) => Ok(MacState::Gmac { cipher, iv: None, data: Vec::new() }),
            (MacAlg::Cmac, None) => Err(STATUS_INVALID_PARAMETER),
            (MacAlg::Gmac, None) => Err(STATUS_INVALID_BUFFER_SIZE),
        }
    }

    fn update(&mut self, input: &[u8]) -> u32 {
        if input.is_empty() {
            return STATUS_SUCCESS;
        }
        match self {
            MacState::Cmac(c) => c.update(input),
            MacState::Gmac { iv: None, .. } => return STATUS_GMAC_NO_IV,
            MacState::Gmac { data, .. } => data.extend_from_slice(input),
        }
        STATUS_SUCCESS
    }

    /// The tag; the MAC starts again (a GMAC with no IV).
    fn finish(&mut self) -> Result<[u8; 16], u32> {
        match self {
            MacState::Cmac(c) => Ok(c.finish()),
            MacState::Gmac { iv: None, .. } => Err(STATUS_GMAC_NO_IV),
            MacState::Gmac { cipher, iv, data } => {
                let tag = cng_cipher::gmac(cipher, iv.as_deref().unwrap_or_default(), data);
                *iv = None;
                data.clear();
                Ok(tag)
            }
        }
    }
}

/// The HMAC a provider handle makes.
fn hmac_of(ctx: &ApiContext, handle: u32) -> Option<HashAlg> {
    match provider(ctx, handle)? {
        Provider { alg: Alg::Hmac(h), .. } => Some(h),
        _ => None,
    }
}

/// The AES MAC a provider handle makes.
fn mac_of(ctx: &ApiContext, handle: u32) -> Option<MacAlg> {
    match provider(ctx, handle)? {
        Provider { alg: Alg::Mac(m), .. } => Some(m),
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

fn put_object(ctx: &ApiContext, handle: u32, hash: HashObject) {
    ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.insert(handle, hash);
}

fn store(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, hash: HashObject) -> u32 {
    if out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let handle = new_handle(ctx);
    put_object(ctx, handle, hash);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    STATUS_SUCCESS
}

impl HashObject {
    fn update(&mut self, data: &[u8]) -> u32 {
        match (&mut self.hmac, &mut self.plain, &mut self.mac) {
            (Some(h), _, _) => h.update(data),
            (None, Some(d), _) => d.update(data),
            (None, None, Some(m)) => return m.update(data),
            _ => {}
        }
        STATUS_SUCCESS
    }

    /// The value; the object starts again.
    fn finish(&mut self) -> Result<Vec<u8>, u32> {
        Ok(match (&mut self.hmac, &mut self.plain, &mut self.mac) {
            (Some(h), _, _) => h.finish(),
            (None, Some(d), _) => core::mem::replace(d, Digest::new(self.alg)).finish(),
            (None, None, Some(m)) => m.finish()?.to_vec(),
            _ => Vec::new(),
        })
    }
}

/// BCryptSetProperty on a hash object made here: a GMAC's IV (12 bytes,
/// before any data). Other properties and objects: None (`cng_keys`'s).
pub fn set_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, name: &str, va: u64, len: u32) -> Option<u32> {
    let mut hash = object(ctx, handle)?;
    let Some(MacState::Gmac { iv, data, .. }) = hash.mac.as_mut() else {
        return None;
    };
    if name != "IV" {
        return Some(STATUS_NOT_SUPPORTED);
    }
    if len as usize != GMAC_IV {
        return Some(STATUS_INVALID_BUFFER_SIZE);
    }
    if !data.is_empty() {
        return Some(STATUS_GMAC_NO_IV);
    }
    *iv = Some(bytes_at(memory, va, len));
    put_object(ctx, handle, hash);
    Some(STATUS_SUCCESS)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<Result<u32, u64>> {
    // A 64-bit program's buffers and outs whole: they may be above 4 GiB
    // (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    Some(Ok(match name {
        // (algorithm, &hash, object, object size, secret, secret size, flags)
        "BCryptCreateHash" => {
            let hash = if let Some(alg) = hmac_of(ctx, args[0]) {
                HashObject { alg, hmac: Some(Hmac::new(alg, &bytes_at(memory, arg(4), args[5]))), plain: None, mac: None }
            } else if let Some(alg) = mac_of(ctx, args[0]) {
                // Flags other than BCRYPT_HASH_REUSABLE_FLAG refused.
                if args[6] & !REUSABLE_FLAG != 0 {
                    return Some(Ok(STATUS_INVALID_PARAMETER));
                }
                match MacState::new(alg, &bytes_at(memory, arg(4), args[5])) {
                    Ok(mac) => HashObject { alg: HashAlg::Md5, hmac: None, plain: None, mac: Some(mac) },
                    Err(status) => return Some(Ok(status)),
                }
            } else {
                let alg = plain_of(ctx, args[0]).filter(|_| args[6] & REUSABLE_FLAG != 0 && args[5] == 0)?;
                HashObject { alg, hmac: None, plain: Some(Digest::new(alg)), mac: None }
            };
            store(ctx, memory, arg(1), hash)
        }
        // (algorithm, secret, secret size, input, input size, out, out size)
        "BCryptHash" => {
            if let Some(alg) = mac_of(ctx, args[0]) {
                let whole: Vec<u64> = (0..7).map(arg).collect();
                return Some(one_shot_mac(memory, alg, &whole));
            }
            let alg = hmac_of(ctx, args[0])?;
            let whole: Vec<u64> = (0..7).map(arg).collect();
            return Some(one_shot_hmac(memory, alg, &whole));
        }
        // (hash, data, size, flags)
        "BCryptHashData" => {
            let mut hash = object(ctx, args[0])?;
            if args[3] != 0 {
                return Some(Ok(STATUS_INVALID_PARAMETER));
            }
            if args[2] == 0 {
                return Some(Ok(STATUS_SUCCESS));
            }
            if matches!(hash.mac, Some(MacState::Gmac { iv: None, .. })) {
                return Some(Ok(STATUS_GMAC_NO_IV));
            }
            let data = match read_input(memory, arg(1), args[2]) {
                Ok(data) => data,
                Err(at) => return Some(Err(at)),
            };
            let status = hash.update(&data);
            put_object(ctx, args[0], hash);
            status
        }
        // (hash, out, size, flags): the size is the digest's (a wrong one
        // leaves the object as it was).
        "BCryptFinishHash" => {
            let mut hash = object(ctx, args[0])?;
            if args[2] as usize != hash.size() {
                return Some(Ok(STATUS_INVALID_PARAMETER));
            }
            let value = match hash.finish() {
                Ok(value) => value,
                Err(status) => return Some(Ok(status)),
            };
            put_object(ctx, args[0], hash);
            let _ = memory.write_bytes_at(arg(1), &value);
            STATUS_SUCCESS
        }
        // (hash, &copy, object, object size, flags)
        "BCryptDuplicateHash" => {
            let hash = object(ctx, args[0])?;
            store(ctx, memory, arg(1), hash)
        }
        "BCryptDestroyHash" => {
            ctx.shared.borrow_mut().ext.get_mut::<CngState>().hashes.remove(&args[0])?;
            STATUS_SUCCESS
        }
        _ => return None,
    }))
}

fn one_shot_hmac(memory: &mut dyn GuestMemory, alg: HashAlg, args: &[u64]) -> Result<u32, u64> {
    let secret = read_input(memory, args[1], args[2] as u32)?;
    let input = read_input(memory, args[3], args[4] as u32)?;
    if args[6] as usize != alg.size() || args[5] == 0 {
        return Ok(STATUS_INVALID_PARAMETER);
    }
    let value = Hmac::mac(alg, &secret, &[&input]);
    let _ = memory.write_bytes_at(args[5], &value);
    Ok(STATUS_SUCCESS)
}

/// BCryptHash on AES-CMAC (16 bytes out, an AES key) or AES-GMAC (no IV
/// can be given: always STATUS_GMAC_NO_IV). `args` whole.
fn one_shot_mac(memory: &mut dyn GuestMemory, alg: MacAlg, args: &[u64]) -> Result<u32, u64> {
    if alg == MacAlg::Gmac {
        return Ok(STATUS_GMAC_NO_IV);
    }
    let secret = read_input(memory, args[1], args[2] as u32)?;
    let mut mac = match MacState::new(alg, &secret) {
        Ok(mac) => mac,
        Err(status) => return Ok(status),
    };
    let input = read_input(memory, args[3], args[4] as u32)?;
    mac.update(&input);
    if args[6] as u32 != 16 || args[5] == 0 {
        return Ok(STATUS_INVALID_PARAMETER);
    }
    match mac.finish() {
        Ok(tag) => {
            let _ = memory.write_bytes_at(args[5], &tag);
            Ok(STATUS_SUCCESS)
        }
        Err(status) => Ok(status),
    }
}

#[cfg(test)]
#[path = "cng_hmac_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "cng_hmac/high_tests.rs"]
mod high_tests;
