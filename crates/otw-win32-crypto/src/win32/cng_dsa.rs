//! BCRYPT's ECDSA (#2867, Inno Setup's signatures): the signatures of the
//! ECDSA keys (BCryptSignHash, BCryptVerifySignature) and their blob
//! magics. Their providers, pairs, blobs and properties are `cng_agree`'s,
//! shared with ECDH. Every status and size is what Windows answered in
//! scripts/windows-oracle/ecdsa2867.c (testdata ecdsa2867-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use hmac::Mac;
use p256::ecdsa::signature::hazmat::{PrehashVerifier, RandomizedPrehashSigner};
use p256::elliptic_curve::rand_core::{CryptoRng, Error, RngCore};

use crate::win32::cng_agree::EcKey;
use crate::win32::cng_curve::Curve;
use crate::win32::cng_keys::{bytes_at, STATUS_BUFFER_TOO_SMALL, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER, STATUS_NOT_SUPPORTED, STATUS_SUCCESS};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_INVALID_SIGNATURE: u32 = 0xC000_A000;
/// The flags the two calls took: none, BCRYPT_PAD_PKCS1 and BCRYPT_PAD_PSS
/// (both without padding information). BCRYPT_PAD_NONE was refused.
const TAKEN_FLAGS: [u32; 3] = [0, 2, 8];
/// BCRYPT_ECDSA_PUBLIC_GENERIC_MAGIC ('ECDP') and the private ('ECDV').
pub const GENERIC_PUBLIC: u32 = 0x5044_4345;
pub const GENERIC_PRIVATE: u32 = 0x5644_4345;

/// BCRYPT_ECDSA_PUBLIC_P256_MAGIC ('ECS1') and the private ('ECS2'),
/// 'ECS3'/'ECS4' for P-384, 'ECS5'/'ECS6' for P-521.
pub fn magic(curve: Curve, private: bool) -> u32 {
    let base = match curve {
        Curve::P256 => 0x3153_4345,
        Curve::P384 => 0x3353_4345,
        Curve::P521 => 0x3553_4345,
    };
    base + if private { 0x0100_0000 } else { 0 }
}

/// The number a hash stands for, as many bytes as the curve's order has:
/// a shorter hash is the number itself, a longer one its leftmost bits (521
/// of them for P-521).
fn hash_number(curve: Curve, hash: &[u8]) -> Vec<u8> {
    let n = curve.size();
    if hash.len() < n {
        let mut z = vec![0; n - hash.len()];
        z.extend_from_slice(hash);
        return z;
    }
    let mut z = hash[..n].to_vec();
    if curve == Curve::P521 {
        let mut carry = 0;
        for byte in &mut z {
            (*byte, carry) = ((carry << 1) | (*byte >> 7), *byte & 0x7F);
        }
    }
    z
}

/// The randomness of a signature's nonce: HMAC-SHA-512, keyed with the
/// private key, of the hash, fresh random bytes of the system and a counter,
/// so that a weak random source alone gives nothing away. (P-256 and P-384
/// put it into RFC 6979's derivation as the additional data.)
struct Nonces {
    key: Vec<u8>,
    hash: Vec<u8>,
    counter: u64,
}

impl RngCore for Nonces {
    fn next_u32(&mut self) -> u32 {
        let mut bytes = [0; 4];
        self.fill_bytes(&mut bytes);
        u32::from_le_bytes(bytes)
    }

    fn next_u64(&mut self) -> u64 {
        let mut bytes = [0; 8];
        self.fill_bytes(&mut bytes);
        u64::from_le_bytes(bytes)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(64) {
            let mut random = [0u8; 64];
            crate::win32::nt::fill_random(&mut random, 0xECD5A);
            self.counter += 1;
            let mut mac = <hmac::Hmac<sha2::Sha512> as Mac>::new_from_slice(&self.key).expect("HMAC takes any key");
            mac.update(&self.hash);
            mac.update(&random);
            mac.update(&self.counter.to_le_bytes());
            chunk.copy_from_slice(&mac.finalize().into_bytes()[..chunk.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

impl CryptoRng for Nonces {}

/// r and s of `hash` signed with the private key `d`, each the curve's size;
/// None for a `d` not of the curve.
pub fn sign(curve: Curve, d: &[u8], hash: &[u8]) -> Option<Vec<u8>> {
    let z = hash_number(curve, hash);
    let mut rng = Nonces { key: d.to_vec(), hash: z.clone(), counter: 0 };
    macro_rules! with {
        ($curve:ident) => {{
            let key = $curve::ecdsa::SigningKey::from_slice(d).ok()?;
            let signature: $curve::ecdsa::Signature = key.sign_prehash_with_rng(&mut rng, &z).ok()?;
            Some(signature.to_bytes().to_vec())
        }};
    }
    match curve {
        Curve::P256 => with!(p256),
        Curve::P384 => with!(p384),
        Curve::P521 => with!(p521),
    }
}

/// Whether `signature` (r and s) is `hash`'s by the public point (x, y).
pub fn verify(curve: Curve, x: &[u8], y: &[u8], hash: &[u8], signature: &[u8]) -> bool {
    let z = hash_number(curve, hash);
    let point = [&[4u8][..], x, y].concat();
    macro_rules! with {
        ($curve:ident) => {{
            let Ok(key) = $curve::ecdsa::VerifyingKey::from_sec1_bytes(&point) else { return false };
            let Ok(signature) = $curve::ecdsa::Signature::from_slice(signature) else { return false };
            key.verify_prehash(&z, &signature).is_ok()
        }};
    }
    match curve {
        Curve::P256 => with!(p256),
        Curve::P384 => with!(p384),
        Curve::P521 => with!(p521),
    }
}

/// (key, padding, hash, its size, signature, room, &size, flags): the
/// signature, r then s. A NULL signature gives the size.
pub fn sign_hash(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let Some(key) = crate::win32::cng_agree::key(ctx, args[0]) else {
        return match crate::win32::cng_keys::key(ctx, args[0]) {
            Some(_) => STATUS_NOT_SUPPORTED,
            None => STATUS_INVALID_HANDLE,
        };
    };
    if !key.dsa {
        return STATUS_NOT_SUPPORTED;
    }
    let (padding, hash, out, size_at) = (whole(1), whole(2), whole(4), whole(6));
    let (Some(curve), Some(d)) = (key.curve, key.d.as_ref().filter(|_| key.finalized)) else {
        return STATUS_INVALID_PARAMETER;
    };
    if padding != 0 || !TAKEN_FLAGS.contains(&args[7]) || hash == 0 || args[3] == 0 || size_at == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let size = 2 * curve.size() as u32;
    let _ = memory.write_u32_at(size_at, size);
    if out == 0 {
        return STATUS_SUCCESS;
    }
    if args[5] < size {
        return STATUS_BUFFER_TOO_SMALL;
    }
    // Only the leftmost bytes of a longer hash count.
    let hash = bytes_at(memory, hash, args[3].min(curve.size() as u32 + 1));
    let Some(signature) = sign(curve, d, &hash) else {
        return STATUS_INVALID_PARAMETER;
    };
    let _ = memory.write_bytes_at(out, &signature);
    STATUS_SUCCESS
}

/// (key, padding, hash, its size, signature, its size, flags) of an ECDSA
/// key `key`; its private half verifies too.
pub fn verify_signature(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &EcKey, args: &[u32]) -> u32 {
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let Some(curve) = key.curve.filter(|_| key.finalized) else {
        return STATUS_INVALID_HANDLE;
    };
    let (padding, hash, signature) = (whole(1), whole(2), whole(4));
    if padding != 0 || !TAKEN_FLAGS.contains(&args[6]) || hash == 0 || args[3] == 0 || signature == 0 || args[5] as usize != 2 * curve.size() {
        return STATUS_INVALID_PARAMETER;
    }
    let hash = bytes_at(memory, hash, args[3].min(curve.size() as u32 + 1));
    let signature = bytes_at(memory, signature, args[5]);
    if verify(curve, &key.x, &key.y, &hash, &signature) {
        STATUS_SUCCESS
    } else {
        STATUS_INVALID_SIGNATURE
    }
}

#[cfg(test)]
#[path = "cng_dsa_tests.rs"]
mod tests;
