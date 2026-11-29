//! ADVAPI32's CryptoAPI hashing: a provider context (any of the base
//! providers; no keys are kept) and hash objects for SHA-1, SHA-256 and
//! MD5. Installers check what they unpacked against the hashes in their
//! manifests this way (WiX's Burn: SHA-1).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{security::sha256::Sha256, ApiContext, ApiOutcome, GuestMemory};

const CALG_MD5: u32 = 0x8003;
const CALG_SHA1: u32 = 0x8004;
const CALG_SHA_256: u32 = 0x800C;

const HP_ALGID: u32 = 1;
const HP_HASHVAL: u32 = 2;
const HP_HASHSIZE: u32 = 4;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_MORE_DATA: u32 = 234;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const NTE_BAD_TYPE: u32 = 0x8009_000A;
const NTE_BAD_HASH_STATE: u32 = 0x8009_000B;

/// SHA-1 (FIPS 180-4).
#[derive(Clone, Debug)]
pub struct Sha1 {
    state: [u32; 5],
    buffer: Vec<u8>,
    length: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1 {
    pub fn new() -> Self {
        Self { state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0], buffer: Vec::new(), length: 0 }
    }

    fn block(&mut self, block: &[u8]) {
        let mut w = [0u32; 80];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.length += data.len() as u64;
        self.buffer.extend_from_slice(data);
        let full = self.buffer.len() / 64 * 64;
        let pending: Vec<u8> = self.buffer.drain(..full).collect();
        for block in pending.chunks_exact(64) {
            self.block(block);
        }
    }

    pub fn finish(mut self) -> [u8; 20] {
        let bits = self.length * 8;
        let mut tail = vec![0x80u8];
        while (self.buffer.len() + tail.len()) % 64 != 56 {
            tail.push(0);
        }
        tail.extend_from_slice(&bits.to_be_bytes());
        let length = self.length;
        self.update(&tail);
        self.length = length;
        let mut out = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut hash = Sha1::new();
    hash.update(data);
    hash.finish()
}

/// MD5 (RFC 1321).
#[derive(Clone, Debug, Default)]
pub struct Md5 {
    data: Vec<u8>,
}

impl Md5 {
    pub fn update(&mut self, data: &[u8]) {
        self.data.extend_from_slice(data);
    }

    pub fn finish(self) -> [u8; 16] {
        const S: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
            14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10,
            15, 21, 6, 10, 15, 21,
        ];
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8,
            0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340,
            0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87,
            0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
            0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039,
            0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92,
            0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
            0xeb86d391,
        ];
        let k = K;
        let mut message = self.data;
        let bits = (message.len() as u64).wrapping_mul(8);
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bits.to_le_bytes());
        let mut state = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
        for block in message.chunks_exact(64) {
            let m: Vec<u32> = block.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let [mut a, mut b, mut c, mut d] = state;
            for i in 0..64 {
                let (f, g) = match i {
                    0..=15 => ((b & c) | (!b & d), i),
                    16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                    32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                    _ => (c ^ (b | !d), (7 * i) % 16),
                };
                let rotated = a.wrapping_add(f).wrapping_add(k[i]).wrapping_add(m[g]).rotate_left(S[i]);
                a = d;
                d = c;
                c = b;
                b = b.wrapping_add(rotated);
            }
            for (s, v) in state.iter_mut().zip([a, b, c, d]) {
                *s = s.wrapping_add(v);
            }
        }
        let mut out = [0u8; 16];
        for (i, word) in state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

/// A hash being computed, or its value once it was read.
#[derive(Clone, Debug)]
enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
    Md5(Md5),
}

#[derive(Clone, Debug)]
struct Hash {
    algorithm: u32,
    hasher: Hasher,
    /// Set when the value was read: no more data may be added.
    value: Option<Vec<u8>>,
}

impl Hash {
    fn new(algorithm: u32) -> Option<Self> {
        let hasher = match algorithm {
            CALG_SHA1 => Hasher::Sha1(Sha1::new()),
            CALG_SHA_256 => Hasher::Sha256(Sha256::new()),
            CALG_MD5 => Hasher::Md5(Md5::default()),
            _ => return None,
        };
        Some(Self { algorithm, hasher, value: None })
    }

    fn size(&self) -> u32 {
        match self.algorithm {
            CALG_SHA1 => 20,
            CALG_SHA_256 => 32,
            _ => 16,
        }
    }

    fn update(&mut self, data: &[u8]) -> bool {
        if self.value.is_some() {
            return false;
        }
        match &mut self.hasher {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
        }
        true
    }

    fn value(&mut self) -> Vec<u8> {
        if self.value.is_none() {
            self.value = Some(match self.hasher.clone() {
                Hasher::Sha1(h) => h.finish().to_vec(),
                Hasher::Sha256(h) => h.finish().to_vec(),
                Hasher::Md5(h) => h.finish().to_vec(),
            });
        }
        self.value.clone().unwrap_or_default()
    }
}

#[derive(Debug, Default)]
pub struct CryptState {
    providers: HashMap<u32, ()>,
    hashes: HashMap<u32, Hash>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptAcquireContextW" | "CryptAcquireContextA" | "CryptCreateHash" | "CryptGetHashParam" => 5,
        "CryptHashData" | "CryptDuplicateHash" => 4,
        "CryptReleaseContext" => 2,
        "CryptDestroyHash" => 1,
        _ => return None,
    })
}

fn new_handle(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow_mut().alloc_handle()
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(0, count))
    };
    match name {
        // (&provider, container, provider name, type, flags): any type of
        // provider hashes; CRYPT_DELETEKEYSET (0x10) deletes nothing.
        "CryptAcquireContextW" | "CryptAcquireContextA" => {
            if args[4] & 0x10 != 0 {
                return ok(1);
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().crypt.providers.insert(handle, ());
            let _ = memory.write_ptr(args[0], u64::from(handle));
            ok(1)
        }
        "CryptReleaseContext" => {
            if ctx.shared.borrow_mut().crypt.providers.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        // (provider, algorithm, key, flags, &hash)
        "CryptCreateHash" => {
            if !ctx.shared.borrow().crypt.providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            let Some(hash) = Hash::new(args[1]) else {
                return fail(NTE_BAD_ALGID);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().crypt.hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[4], u64::from(handle));
            ok(1)
        }
        // (hash, reserved, flags, &copy)
        "CryptDuplicateHash" => {
            let Some(hash) = ctx.shared.borrow().crypt.hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().crypt.hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[3], u64::from(handle));
            ok(1)
        }
        // (hash, data, length, flags)
        "CryptHashData" => {
            let data = memory.read_bytes(args[1], args[2] as usize).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let Some(hash) = shared.crypt.hashes.get_mut(&args[0]) else {
                drop(shared);
                return fail(ERROR_INVALID_HANDLE);
            };
            if !hash.update(&data) {
                drop(shared);
                return fail(NTE_BAD_HASH_STATE);
            }
            ok(1)
        }
        // (hash, parameter, data, &length, flags)
        "CryptGetHashParam" => {
            let Some(mut hash) = ctx.shared.borrow().crypt.hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let bytes = match args[1] {
                HP_ALGID => hash.algorithm.to_le_bytes().to_vec(),
                HP_HASHSIZE => hash.size().to_le_bytes().to_vec(),
                HP_HASHVAL => hash.value(),
                _ => return fail(NTE_BAD_TYPE),
            };
            ctx.shared.borrow_mut().crypt.hashes.insert(args[0], hash);
            let room = memory.read_u32(args[3]).unwrap_or(0) as usize;
            let _ = memory.write_u32(args[3], bytes.len() as u32);
            if args[2] == 0 {
                return ok(1);
            }
            if room < bytes.len() {
                return fail(ERROR_MORE_DATA);
            }
            let _ = memory.write_bytes(args[2], &bytes);
            ok(1)
        }
        "CryptDestroyHash" => {
            if ctx.shared.borrow_mut().crypt.hashes.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha1_and_md5_match_their_test_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha1(long)), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        // In pieces that do not line up with the blocks.
        let mut pieces = Sha1::new();
        for chunk in vec![b'a'; 1000].chunks(37) {
            pieces.update(chunk);
        }
        assert_eq!(hex(&pieces.finish()), hex(&sha1(&[b'a'; 1000])));
        let mut md5 = Md5::default();
        md5.update(b"The quick brown fox jumps over the lazy dog");
        assert_eq!(hex(&md5.finish()), "9e107d9d372bb6826bd81d3542a419d6");
    }

    #[test]
    fn hashes_through_the_api() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 24, 0xF000_0000]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, CALG_SHA1, 0, 0, 0x104]), 1);
        let hash = memory.read_u32(0x104).unwrap();
        let _ = memory.write_bytes(0x200, b"abc");
        assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 3, 0]), 1);
        let _ = memory.write_u32(0x108, 20);
        assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHVAL, 0x300, 0x108, 0]), 1);
        assert_eq!(hex(&memory.read_bytes(0x300, 20).unwrap()), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // Finished: no more data.
        assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 3, 0]), 0);
        assert_eq!(call(&mut memory, "CryptDestroyHash", &[hash]), 1);
        assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, 0x1234, 0, 0, 0x104]), 0);
        assert_eq!(call(&mut memory, "CryptReleaseContext", &[provider, 0]), 1);
    }
}
