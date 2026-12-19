//! Message signing ([MS-SMB2] 3.1.4.1): HMAC-SHA256 under the session
//! key for dialects 2.0.2 and 2.1, AES-128-CMAC under a key derived from
//! it (SP800-108 in counter mode with HMAC-SHA256, [MS-SMB2] 3.1.4.2)
//! for 3.0 and 3.0.2. A signature is over the whole message with the
//! header's Signature field zero, its first 16 bytes kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use sha2::{Digest, Sha256};

use super::proto::{FLAG_SIGNED, SMB_300};

/// HMAC-SHA256 (RFC 2104) of the parts, one after the other.
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// SP800-108's KDF in counter mode with HMAC-SHA256, one round (a
/// 128-bit key): HMAC(key, i=1 || label || 0 || context || L=128), as
/// [MS-SMB2] 3.1.4.2 derives SMB 3's keys. `label` and `context` are
/// given with the NUL [MS-SMB2] counts in them ("SMB2AESCMAC\0").
pub fn kdf(key: &[u8], label: &[u8], context: &[u8]) -> [u8; 16] {
    let out = hmac_sha256(key, &[&1u32.to_be_bytes(), label, &[0], context, &128u32.to_be_bytes()]);
    out[..16].try_into().unwrap()
}

fn aes_block(cipher: &aes::Aes128, block: [u8; 16]) -> [u8; 16] {
    let mut b = GenericArray::from(block);
    cipher.encrypt_block(&mut b);
    b.into()
}

/// One subkey step of CMAC (RFC 4493 2.3): shifted left, 0x87 folded in
/// when the top bit fell out.
fn double(block: [u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = block[i] << 1 | block.get(i + 1).map_or(0, |b| b >> 7);
    }
    if block[0] & 0x80 != 0 {
        out[15] ^= 0x87;
    }
    out
}

/// AES-128-CMAC (RFC 4493) of `message`.
pub fn aes_cmac(key: &[u8; 16], message: &[u8]) -> [u8; 16] {
    let cipher = aes::Aes128::new(GenericArray::from_slice(key));
    let k1 = double(aes_block(&cipher, [0; 16]));
    let k2 = double(k1);
    let blocks = message.len().div_ceil(16).max(1);
    let complete = !message.is_empty() && message.len() % 16 == 0;
    let mut x = [0u8; 16];
    for index in 0..blocks {
        let chunk = &message[index * 16..message.len().min(index * 16 + 16)];
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        if index == blocks - 1 {
            if complete {
                block.iter_mut().zip(k1).for_each(|(b, k)| *b ^= k);
            } else {
                block[chunk.len()] = 0x80;
                block.iter_mut().zip(k2).for_each(|(b, k)| *b ^= k);
            }
        }
        block.iter_mut().zip(x).for_each(|(b, k)| *b ^= k);
        x = aes_block(&cipher, block);
    }
    x
}

/// A session's signing: its algorithm and key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signer {
    /// 2.0.2 and 2.1: HMAC-SHA256 under the session key.
    HmacSha256([u8; 16]),
    /// 3.0 and 3.0.2: AES-128-CMAC under the derived signing key.
    AesCmac([u8; 16]),
}

impl Signer {
    /// The signing for a session of `dialect` whose session key (NTLM's
    /// exported session key) is `session_key`.
    pub fn new(dialect: u16, session_key: &[u8; 16]) -> Signer {
        if dialect >= SMB_300 {
            Signer::AesCmac(kdf(session_key, b"SMB2AESCMAC\0", b"SmbSign\0"))
        } else {
            Signer::HmacSha256(*session_key)
        }
    }

    /// The signature of `message` (its Signature field taken as zero).
    pub fn signature(&self, message: &[u8]) -> [u8; 16] {
        let mut zeroed = message.to_vec();
        if zeroed.len() >= 64 {
            zeroed[48..64].fill(0);
        }
        match self {
            Signer::HmacSha256(key) => hmac_sha256(key, &[&zeroed])[..16].try_into().unwrap(),
            Signer::AesCmac(key) => aes_cmac(key, &zeroed),
        }
    }

    /// Sign `message` in place: SMB2_FLAGS_SIGNED set, its signature in.
    pub fn sign(&self, message: &mut [u8]) {
        let flags = u32::from_le_bytes(message[16..20].try_into().unwrap()) | FLAG_SIGNED;
        message[16..20].copy_from_slice(&flags.to_le_bytes());
        let signature = self.signature(message);
        message[48..64].copy_from_slice(&signature);
    }

    /// Whether `message`'s signature is right.
    pub fn verify(&self, message: &[u8]) -> bool {
        message.len() >= 64 && self.signature(message) == message[48..64]
    }
}
