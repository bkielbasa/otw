//! HMAC (RFC 2104) on BCRYPT's hashes and the key derivations built on it:
//! PBKDF2 (RFC 8018), HKDF (RFC 5869) and SP 800-108's counter mode
//! (#1611); TLS 1.0's and 1.2's PRFs, SP 800-56A's concatenation KDF and
//! CryptDeriveKey's (#1638). `cng_keys` serves them as BCRYPT's HMAC hash
//! objects, BCryptKeyDerivation and BCryptDeriveKeyPBKDF2.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::hash::{Md5, Sha1};

/// A hash BCRYPT names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashAlg {
    Md5,
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl HashAlg {
    /// From a CNG algorithm name (`SHA256`; the case does not matter).
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "MD5" => HashAlg::Md5,
            "SHA1" => HashAlg::Sha1,
            "SHA256" => HashAlg::Sha256,
            "SHA384" => HashAlg::Sha384,
            "SHA512" => HashAlg::Sha512,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            HashAlg::Md5 => "MD5",
            HashAlg::Sha1 => "SHA1",
            HashAlg::Sha256 => "SHA256",
            HashAlg::Sha384 => "SHA384",
            HashAlg::Sha512 => "SHA512",
        }
    }

    pub fn size(self) -> usize {
        match self {
            HashAlg::Md5 => 16,
            HashAlg::Sha1 => 20,
            HashAlg::Sha256 => 32,
            HashAlg::Sha384 => 48,
            HashAlg::Sha512 => 64,
        }
    }

    pub fn block(self) -> usize {
        match self {
            HashAlg::Sha384 | HashAlg::Sha512 => 128,
            _ => 64,
        }
    }

    pub fn digest(self, data: &[u8]) -> Vec<u8> {
        let mut d = Digest::new(self);
        d.update(data);
        d.finish()
    }
}

/// A hash being computed.
#[derive(Clone, Debug)]
pub enum Digest {
    Md5(Md5),
    Sha1(Sha1),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
}

impl Digest {
    pub fn new(alg: HashAlg) -> Self {
        use sha2::Digest as _;
        match alg {
            HashAlg::Md5 => Digest::Md5(Md5::default()),
            HashAlg::Sha1 => Digest::Sha1(Sha1::new()),
            HashAlg::Sha256 => Digest::Sha256(sha2::Sha256::new()),
            HashAlg::Sha384 => Digest::Sha384(sha2::Sha384::new()),
            HashAlg::Sha512 => Digest::Sha512(sha2::Sha512::new()),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        use sha2::Digest as _;
        match self {
            Digest::Md5(h) => h.update(data),
            Digest::Sha1(h) => h.update(data),
            Digest::Sha256(h) => h.update(data),
            Digest::Sha384(h) => h.update(data),
            Digest::Sha512(h) => h.update(data),
        }
    }

    pub fn finish(self) -> Vec<u8> {
        use sha2::Digest as _;
        match self {
            Digest::Md5(h) => h.finish().to_vec(),
            Digest::Sha1(h) => h.finish().to_vec(),
            Digest::Sha256(h) => h.finalize().to_vec(),
            Digest::Sha384(h) => h.finalize().to_vec(),
            Digest::Sha512(h) => h.finalize().to_vec(),
        }
    }
}

/// An HMAC being computed; `fresh` is its state before any data, which a
/// reusable hash object goes back to after each finish.
#[derive(Clone, Debug)]
pub struct Hmac {
    pub alg: HashAlg,
    inner: Digest,
    fresh: Digest,
    outer_key: Vec<u8>,
}

impl Hmac {
    pub fn new(alg: HashAlg, key: &[u8]) -> Self {
        let mut block = if key.len() > alg.block() { alg.digest(key) } else { key.to_vec() };
        block.resize(alg.block(), 0);
        let mut inner = Digest::new(alg);
        inner.update(&block.iter().map(|b| b ^ 0x36).collect::<Vec<u8>>());
        Hmac { alg, fresh: inner.clone(), inner, outer_key: block.iter().map(|b| b ^ 0x5C).collect() }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    /// The value; the object starts again with no data.
    pub fn finish(&mut self) -> Vec<u8> {
        let inner = core::mem::replace(&mut self.inner, self.fresh.clone()).finish();
        let mut outer = Digest::new(self.alg);
        outer.update(&self.outer_key);
        outer.update(&inner);
        outer.finish()
    }

    pub fn mac(alg: HashAlg, key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let mut h = Hmac::new(alg, key);
        parts.iter().for_each(|p| h.update(p));
        h.finish()
    }
}

/// PBKDF2 with HMAC-`alg`.
pub fn pbkdf2(alg: HashAlg, password: &[u8], salt: &[u8], iterations: u64, length: usize) -> Vec<u8> {
    let prf = Hmac::new(alg, password);
    let mut out = Vec::with_capacity(length);
    let mut block = 1u32;
    while out.len() < length {
        let mut h = prf.clone();
        h.update(salt);
        h.update(&block.to_be_bytes());
        let mut u = h.finish();
        let mut t = u.clone();
        for _ in 1..iterations {
            let mut h = prf.clone();
            h.update(&u);
            u = h.finish();
            t.iter_mut().zip(&u).for_each(|(a, b)| *a ^= b);
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(length);
    out
}

/// HKDF's extract: the pseudorandom key (no salt: zeros of the hash's size).
pub fn hkdf_extract(alg: HashAlg, salt: &[u8], ikm: &[u8]) -> Vec<u8> {
    let zeros = vec![0u8; alg.size()];
    Hmac::mac(alg, if salt.is_empty() { &zeros } else { salt }, &[ikm])
}

/// HKDF's expand; None over 255 blocks.
pub fn hkdf_expand(alg: HashAlg, prk: &[u8], info: &[u8], length: usize) -> Option<Vec<u8>> {
    if length > 255 * alg.size() {
        return None;
    }
    let mut out = Vec::with_capacity(length);
    let mut t = Vec::new();
    let mut i = 1u8;
    while out.len() < length {
        t = Hmac::mac(alg, prk, &[&t, info, &[i]]);
        out.extend_from_slice(&t);
        i = i.wrapping_add(1);
    }
    out.truncate(length);
    Some(out)
}

/// SP 800-108's KDF in counter mode with HMAC-`alg`: each block the HMAC
/// of [i]32 || label || 0x00 || context || [L]32 (L in bits).
pub fn sp800_108(alg: HashAlg, key: &[u8], label: &[u8], context: &[u8], length: usize) -> Vec<u8> {
    let bits = ((length as u64) * 8) as u32;
    let mut out = Vec::with_capacity(length);
    let mut i = 1u32;
    while out.len() < length {
        out.extend_from_slice(&Hmac::mac(alg, key, &[&i.to_be_bytes(), label, &[0], context, &bits.to_be_bytes()]));
        i += 1;
    }
    out.truncate(length);
    out
}

/// TLS's P_hash (RFC 5246 5): HMAC(secret, A(i) || seed), A(0) the seed,
/// A(i) HMAC(secret, A(i-1)).
pub fn p_hash(alg: HashAlg, secret: &[u8], seed: &[u8], length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length);
    let mut a = Hmac::mac(alg, secret, &[seed]);
    while out.len() < length {
        out.extend_from_slice(&Hmac::mac(alg, secret, &[&a, seed]));
        a = Hmac::mac(alg, secret, &[&a]);
    }
    out.truncate(length);
    out
}

/// TLS 1.0 and 1.1's PRF (RFC 2246 5): P_MD5 of the secret's first half
/// XOR P_SHA1 of its second (the halves share the middle byte of an odd
/// secret), of label || seed.
pub fn tls1_prf(secret: &[u8], label: &[u8], seed: &[u8], length: usize) -> Vec<u8> {
    let half = secret.len().div_ceil(2);
    let joined = [label, seed].concat();
    let md5 = p_hash(HashAlg::Md5, &secret[..half], &joined, length);
    let sha1 = p_hash(HashAlg::Sha1, &secret[secret.len() - half..], &joined, length);
    md5.iter().zip(&sha1).map(|(a, b)| a ^ b).collect()
}

/// TLS 1.2's PRF (RFC 5246 5): P_hash of label || seed.
pub fn tls12_prf(alg: HashAlg, secret: &[u8], label: &[u8], seed: &[u8], length: usize) -> Vec<u8> {
    p_hash(alg, secret, &[label, seed].concat(), length)
}

/// SP 800-56A's concatenation KDF (5.8.1): each block the hash of
/// [i]32 || Z || OtherInfo.
pub fn concat_kdf(alg: HashAlg, z: &[u8], other: &[u8], length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length);
    let mut i = 1u32;
    while out.len() < length {
        let mut d = Digest::new(alg);
        d.update(&i.to_be_bytes());
        d.update(z);
        d.update(other);
        out.extend_from_slice(&d.finish());
        i += 1;
    }
    out.truncate(length);
    out
}

/// CryptDeriveKey's derivation (CAPI_KDF): the hash of the secret, or for
/// more bytes than a hash the hashes of it XORed into 64 bytes of 0x36
/// and of 0x5C, one after the other; None past those two.
pub fn capi_kdf(alg: HashAlg, secret: &[u8], length: usize) -> Option<Vec<u8>> {
    let h = alg.digest(secret);
    if length <= h.len() {
        return Some(h[..length].to_vec());
    }
    if length > 2 * h.len() {
        return None;
    }
    let pad = |byte: u8| -> Vec<u8> {
        let mut buffer = vec![byte; 64];
        buffer.iter_mut().zip(&h).for_each(|(b, x)| *b ^= x);
        alg.digest(&buffer)
    };
    let mut out = pad(0x36);
    out.extend_from_slice(&pad(0x5C));
    out.truncate(length);
    Some(out)
}

#[cfg(test)]
#[path = "cng_kdf_tests.rs"]
mod tests;
