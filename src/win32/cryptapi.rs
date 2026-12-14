//! ADVAPI32's CryptoAPI: a provider context (any of the base providers),
//! hash objects for SHA-1, SHA-256, SHA-384, SHA-512 and MD5, and RSA
//! public keys that check signatures (`cryptkey`). Installers check what
//! they unpacked against the hashes in their manifests this way (WiX's
//! Burn: SHA-1); Firefox's updater checks an update's signature (#148):
//! CRYPT32's `CryptImportPublicKeyInfo` makes a key of its certificate,
//! SHA-384 hashes the archive, `CryptVerifySignature` checks.
//!
//! BCRYPT's hashing (CNG: an algorithm provider, hash objects) on the same
//! hashes, and CRYPT32's `CryptBinaryToString` (Base64, hex): Firefox
//! hashes a UserChoice with them when it makes itself the default browser.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    cryptkey::{self, Key, CALG_MD5, CALG_SHA1, CALG_SHA_256, CALG_SHA_384, CALG_SHA_512},
    security::sha256::Sha256,
    ApiContext, ApiOutcome, GuestMemory,
};

const HP_ALGID: u32 = 1;
const HP_HASHVAL: u32 = 2;
const HP_HASHSIZE: u32 = 4;

/// CryptGetKeyParam's parameters.
const KP_ALGID: u32 = 7;
const KP_BLOCKLEN: u32 = 8;
const KP_KEYLEN: u32 = 9;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const NTE_BAD_TYPE: u32 = 0x8009_000A;
const NTE_BAD_HASH_STATE: u32 = 0x8009_000B;
/// CRYPT_E_BAD_ENCODE: an encoding other than X.509's.
const CRYPT_E_BAD_ENCODE: u32 = 0x8009_2002;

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
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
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
        use sha2::Digest;
        let hasher = match algorithm {
            CALG_SHA1 => Hasher::Sha1(Sha1::new()),
            CALG_SHA_256 => Hasher::Sha256(Sha256::new()),
            CALG_SHA_384 => Hasher::Sha384(sha2::Sha384::new()),
            CALG_SHA_512 => Hasher::Sha512(sha2::Sha512::new()),
            CALG_MD5 => Hasher::Md5(Md5::default()),
            _ => return None,
        };
        Some(Self { algorithm, hasher, value: None })
    }

    fn size(&self) -> u32 {
        match self.algorithm {
            CALG_SHA1 => 20,
            CALG_SHA_256 => 32,
            CALG_SHA_384 => 48,
            CALG_SHA_512 => 64,
            _ => 16,
        }
    }

    fn update(&mut self, data: &[u8]) -> bool {
        use sha2::Digest;
        if self.value.is_some() {
            return false;
        }
        match &mut self.hasher {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha384(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
        }
        true
    }

    fn value(&mut self) -> Vec<u8> {
        use sha2::Digest;
        if self.value.is_none() {
            self.value = Some(match self.hasher.clone() {
                Hasher::Sha1(h) => h.finish().to_vec(),
                Hasher::Sha256(h) => h.finish().to_vec(),
                Hasher::Sha384(h) => h.finalize().to_vec(),
                Hasher::Sha512(h) => h.finalize().to_vec(),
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
    /// RSA public keys (CryptImportPublicKeyInfo).
    keys: HashMap<u32, Key>,
    /// CNG algorithm providers: their algorithm (a CALG).
    algorithms: HashMap<u32, u32>,
}

/// CRYPT32's functions served here, with their argument counts.
fn crypt32_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptBinaryToStringA" | "CryptBinaryToStringW" => 5,
        "CryptImportPublicKeyInfo" => 4,
        "CryptImportPublicKeyInfoEx" => 7,
        _ => return None,
    })
}

/// The functions of `dll` served here, with their argument counts.
pub fn serves(dll: &str, name: &str) -> Option<usize> {
    // On the stack: looked at on every system call (#390).
    match crate::win32::AsciiLower::new(dll).as_str() {
        "advapi32.dll" => arg_count(name),
        "bcrypt.dll" => cng_arg_count(name),
        "crypt32.dll" => crypt32_arg_count(name),
        _ => None,
    }
}

fn cng_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BCryptDestroyHash" => 1,
        "BCryptCloseAlgorithmProvider" => 2,
        "BCryptOpenAlgorithmProvider" | "BCryptHashData" | "BCryptFinishHash" => 4,
        "BCryptDuplicateHash" => 5,
        "BCryptGetProperty" => 6,
        "BCryptCreateHash" => 7,
        _ => return None,
    })
}

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;

/// A CNG algorithm name's CALG (`MD5`, `SHA1`, `SHA256`, `SHA384`, `SHA512`).
fn cng_algorithm(name: &str) -> Option<u32> {
    match name.to_ascii_uppercase().as_str() {
        "MD5" => Some(CALG_MD5),
        "SHA1" => Some(CALG_SHA1),
        "SHA256" => Some(CALG_SHA_256),
        "SHA384" => Some(CALG_SHA_384),
        "SHA512" => Some(CALG_SHA_512),
        _ => None,
    }
}

fn wide_text<M: GuestMemory + ?Sized>(memory: &mut M, va: u32) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
}

/// BCRYPT's hashing. Every function returns an NTSTATUS.
fn cng<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
    match name {
        // (&algorithm, id, implementation, flags): no HMAC, no others.
        "BCryptOpenAlgorithmProvider" => {
            let Some(algorithm) = cng_algorithm(&wide_text(memory, args[1])) else {
                return STATUS_NOT_FOUND;
            };
            if args[3] & 0x8 != 0 {
                return STATUS_NOT_SUPPORTED; // BCRYPT_ALG_HANDLE_HMAC_FLAG
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().algorithms.insert(handle, algorithm);
            let _ = memory.write_ptr(args[0], u64::from(handle));
            STATUS_SUCCESS
        }
        "BCryptCloseAlgorithmProvider" => match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().algorithms.remove(&args[0]) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        // (object, property, out, out size, &size, flags): of a provider
        // or of a hash.
        "BCryptGetProperty" => {
            let algorithm = {
                let shared = ctx.shared.borrow();
                shared.ext.get::<CryptState>().algorithms.get(&args[0]).copied().or_else(|| shared.ext.get::<CryptState>().hashes.get(&args[0]).map(|h| h.algorithm))
            };
            let Some(algorithm) = algorithm else {
                return STATUS_INVALID_HANDLE;
            };
            let value: u32 = match wide_text(memory, args[1]).as_str() {
                "HashDigestLength" => Hash::new(algorithm).map_or(0, |h| h.size()),
                // The caller's buffer for the hash object (not used).
                "ObjectLength" | "BlockLength" | "HashBlockLength" => 64,
                _ => return STATUS_NOT_SUPPORTED,
            };
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], 4);
            }
            if args[2] == 0 {
                return STATUS_SUCCESS;
            }
            if args[3] < 4 {
                return STATUS_BUFFER_TOO_SMALL;
            }
            let _ = memory.write_u32(args[2], value);
            STATUS_SUCCESS
        }
        // (algorithm, &hash, object, object size, secret, secret size,
        // flags): a keyed hash (HMAC) is not served.
        "BCryptCreateHash" => {
            let Some(algorithm) = ctx.shared.borrow().ext.get::<CryptState>().algorithms.get(&args[0]).copied() else {
                return STATUS_INVALID_HANDLE;
            };
            if args[5] != 0 {
                return STATUS_NOT_SUPPORTED;
            }
            let Some(hash) = Hash::new(algorithm) else {
                return STATUS_NOT_SUPPORTED;
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[1], u64::from(handle));
            STATUS_SUCCESS
        }
        // (hash, &copy, object, object size, flags)
        "BCryptDuplicateHash" => {
            let Some(hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return STATUS_INVALID_HANDLE;
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[1], u64::from(handle));
            STATUS_SUCCESS
        }
        // (hash, data, size, flags)
        "BCryptHashData" => {
            let data = memory.read_bytes(args[1], args[2] as usize).unwrap_or_default();
            match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.get_mut(&args[0]).map(|hash| hash.update(&data)) {
                Some(true) => STATUS_SUCCESS,
                Some(false) => STATUS_INVALID_PARAMETER,
                None => STATUS_INVALID_HANDLE,
            }
        }
        // (hash, out, size, flags): the size is the digest's.
        "BCryptFinishHash" => {
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return STATUS_INVALID_HANDLE;
            };
            if args[2] != hash.size() {
                return STATUS_INVALID_PARAMETER;
            }
            let value = hash.value();
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            let _ = memory.write_bytes(args[1], &value);
            STATUS_SUCCESS
        }
        "BCryptDestroyHash" => match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.remove(&args[0]) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        _ => STATUS_NOT_SUPPORTED,
    }
}

/// Base64 (RFC 4648, with padding).
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

const CRYPT_STRING_BASE64: u32 = 0x1;
const CRYPT_STRING_HEX: u32 = 0x4;
const CRYPT_STRING_HEXRAW: u32 = 0xC;
const CRYPT_STRING_NOCR: u32 = 0x8000_0000;
const CRYPT_STRING_NOCRLF: u32 = 0x4000_0000;

/// What `CryptBinaryToString` makes of `bytes` with `flags`, or None for
/// a format not served.
pub fn binary_to_string(bytes: &[u8], flags: u32) -> Option<String> {
    let eol = if flags & CRYPT_STRING_NOCRLF != 0 {
        ""
    } else if flags & CRYPT_STRING_NOCR != 0 {
        "\n"
    } else {
        "\r\n"
    };
    let mut out = String::new();
    match flags & 0xFFFF {
        // In lines of 64 characters, each ended.
        CRYPT_STRING_BASE64 => {
            for line in base64(bytes).as_bytes().chunks(64) {
                out.push_str(core::str::from_utf8(line).unwrap_or_default());
                out.push_str(eol);
            }
        }
        CRYPT_STRING_HEXRAW => {
            out.extend(bytes.iter().map(|b| format!("{b:02x}")));
            out.push_str(eol);
        }
        // Bytes separated by spaces, 16 to a line.
        CRYPT_STRING_HEX => {
            for line in bytes.chunks(16) {
                out.push_str(&line.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
                out.push_str(eol);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// CryptBinaryToString(bytes, size, flags, out, &length): without `out`,
/// the length needed with the terminator; with it, the length written
/// without.
fn binary_to_string_api<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, wide: bool, args: &[u32]) -> u32 {
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    if args[4] == 0 {
        return fail(87); // ERROR_INVALID_PARAMETER
    }
    let bytes = memory.read_bytes(args[0], args[1] as usize).unwrap_or_default();
    let Some(text) = binary_to_string(&bytes, args[2]) else {
        return fail(87);
    };
    let needed = text.len() as u32 + 1;
    if args[3] == 0 {
        let _ = memory.write_u32(args[4], needed);
        return 1;
    }
    if memory.read_u32(args[4]).unwrap_or(0) < needed {
        let _ = memory.write_u32(args[4], needed);
        return fail(234); // ERROR_MORE_DATA
    }
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(memory, args[3], &units, true);
    } else {
        let _ = memory.write_bytes(args[3], &[text.as_bytes(), b"\0"].concat());
    }
    let _ = memory.write_u32(args[4], needed - 1);
    1
}

/// CRYPT32's CryptImportPublicKeyInfo(provider, encoding, &info, &key)
/// and CryptImportPublicKeyInfoEx(provider, encoding, &info, algorithm,
/// flags, aux, &key): a key of a CERT_PUBLIC_KEY_INFO (an algorithm
/// identifier, then the key's bits), as a certificate's CERT_INFO holds
/// it. RSA keys only.
fn import_public_key_info<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, args: &[u32], ex: bool) -> u32 {
    let (provider, encoding, info) = (args[0], args[1], args[2]);
    let (algorithm, out) = if ex { (args[3], args[6]) } else { (0, args[3]) };
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&provider) {
        return fail(ERROR_INVALID_HANDLE);
    }
    // X509_ASN_ENCODING, with or without PKCS_7_ASN_ENCODING.
    if encoding & 0xFFFF != 1 {
        return fail(CRYPT_E_BAD_ENCODE);
    }
    if info == 0 || out == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    // { LPSTR pszObjId; CRYPT_OBJID_BLOB Parameters { cbData, pbData } }
    // Algorithm, then CRYPT_BIT_STRING PublicKey { cbData, pbData,
    // cUnusedBits }; pointers of the process's size (their low halves:
    // its addresses fit in 32 bits).
    let p = memory.ptr_size();
    let oid_at = memory.read_u32(info).unwrap_or(0);
    let oid = read_ansi(memory, oid_at);
    let size = memory.read_u32(info + 3 * p).unwrap_or(0);
    let bits_at = memory.read_u32(info + 4 * p).unwrap_or(0);
    if bits_at == 0 || size > 0x1_0000 {
        return fail(cryptkey::CRYPT_E_ASN1_BADTAG);
    }
    let bits = memory.read_bytes(bits_at, size as usize).unwrap_or_default();
    let key = match cryptkey::import_public_key_info(&oid, &bits, algorithm) {
        Ok(key) => key,
        Err(code) => return fail(code),
    };
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<CryptState>().keys.insert(handle, key);
    let _ = memory.write_ptr(out, u64::from(handle));
    1
}

/// A terminated ANSI string (an OID's dotted text).
fn read_ansi<M: GuestMemory + ?Sized>(memory: &mut M, at: u32) -> String {
    let mut text = Vec::new();
    while at != 0 && text.len() < 256 {
        match memory.read_bytes(at + text.len() as u32, 1).and_then(|b| b.first().copied()) {
            Some(0) | None => break,
            Some(byte) => text.push(byte),
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// A function `serves` names for `dll`.
pub fn dispatch_for<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = serves(dll, name)?;
    if args.len() < count {
        return None;
    }
    if cng_arg_count(name).is_some() {
        return Some(ApiOutcome::new(cng(ctx, memory, name, args), count));
    }
    match name {
        "CryptBinaryToStringA" => Some(ApiOutcome::new(binary_to_string_api(ctx, memory, false, args), count)),
        "CryptBinaryToStringW" => Some(ApiOutcome::new(binary_to_string_api(ctx, memory, true, args), count)),
        "CryptImportPublicKeyInfo" => Some(ApiOutcome::new(import_public_key_info(ctx, memory, args, false), count)),
        "CryptImportPublicKeyInfoEx" => Some(ApiOutcome::new(import_public_key_info(ctx, memory, args, true), count)),
        _ => dispatch(ctx, memory, name, args),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptVerifySignatureA" | "CryptVerifySignatureW" => 6,
        "CryptAcquireContextW" | "CryptAcquireContextA" | "CryptCreateHash" | "CryptGetHashParam" | "CryptGetKeyParam" => 5,
        "CryptHashData" | "CryptDuplicateHash" => 4,
        "CryptGenRandom" => 3,
        "CryptReleaseContext" => 2,
        "CryptDestroyHash" | "CryptDestroyKey" => 1,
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
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().providers.insert(handle, ());
            let _ = memory.write_ptr(args[0], u64::from(handle));
            ok(1)
        }
        "CryptReleaseContext" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().providers.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        // (provider, length, buffer): the system's random bytes (VLC's
        // vlc_rand_bytes, for its random play order and its keys).
        "CryptGenRandom" => {
            if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            if crate::win32::nt::write_random(memory, u64::from(args[2]), u64::from(args[1])).is_none() {
                return fail(87); // ERROR_INVALID_PARAMETER
            }
            ok(1)
        }
        // (provider, algorithm, key, flags, &hash)
        "CryptCreateHash" => {
            if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            let Some(hash) = Hash::new(args[1]) else {
                return fail(NTE_BAD_ALGID);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[4], u64::from(handle));
            ok(1)
        }
        // (hash, reserved, flags, &copy)
        "CryptDuplicateHash" => {
            let Some(hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr(args[3], u64::from(handle));
            ok(1)
        }
        // (hash, data, length, flags)
        "CryptHashData" => {
            let data = memory.read_bytes(args[1], args[2] as usize).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let Some(hash) = shared.ext.get_mut::<CryptState>().hashes.get_mut(&args[0]) else {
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
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let bytes = match args[1] {
                HP_ALGID => hash.algorithm.to_le_bytes().to_vec(),
                HP_HASHSIZE => hash.size().to_le_bytes().to_vec(),
                HP_HASHVAL => hash.value(),
                _ => return fail(NTE_BAD_TYPE),
            };
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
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
        // (hash, signature, length, key, description, flags): the
        // signature, little-endian, is the key's RSA PKCS#1 v1.5 signature
        // of the hash's value. The hash is finished by it.
        "CryptVerifySignatureA" | "CryptVerifySignatureW" => {
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let Some(key) = ctx.shared.borrow().ext.get::<CryptState>().keys.get(&args[3]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            if args[1] == 0 || args[2] > 0x1_0000 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let signature = memory.read_bytes(args[1], args[2] as usize).unwrap_or_default();
            let digest = hash.value();
            let algorithm = hash.algorithm;
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            match cryptkey::verify_signature(&key, algorithm, &digest, &signature, args[5]) {
                Ok(()) => ok(1),
                Err(code) => fail(code),
            }
        }
        // (key, parameter, data, &length, flags)
        "CryptGetKeyParam" => {
            let Some(key) = ctx.shared.borrow().ext.get::<CryptState>().keys.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let value = match args[1] {
                KP_ALGID => key.algorithm,
                KP_KEYLEN | KP_BLOCKLEN => key.bits(),
                _ => return fail(NTE_BAD_TYPE),
            };
            let room = memory.read_u32(args[3]).unwrap_or(0);
            let _ = memory.write_u32(args[3], 4);
            if args[2] == 0 {
                return ok(1);
            }
            if room < 4 {
                return fail(ERROR_MORE_DATA);
            }
            let _ = memory.write_u32(args[2], value);
            ok(1)
        }
        "CryptDestroyKey" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().keys.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        "CryptDestroyHash" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        _ => None,
    }
}

/// Cryptography (#401): CryptoAPI and CNG by name (ADVAPI32, BCRYPT,
/// CRYPT32), and `nt6`'s WinTrust and newer CRYPT32 functions,
/// registered with the core; Authenticode for the elevation prompt.
pub struct Crypto;

/// What `leaves` registers.
pub static DLL: Crypto = Crypto;

impl crate::win32::dlls::Dll for Crypto {
    fn name(&self) -> &'static str {
        "crypto"
    }

    fn order(&self) -> u8 {
        80
    }

    fn arg_count32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        serves(dll, name).map(Some)
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        serves(dll, name).map(|_| dispatch_for(ctx, memory, dll, name, args))
    }

    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        use crate::win32::nt6::{crypt, wintrust};
        wintrust::arg_count(name).or_else(|| crypt::arg_count(name))
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        use crate::win32::nt6::{crypt, wintrust};
        wintrust::call(ctx, memory, name, a).or_else(|| crypt::call(ctx, memory, name, a))
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        crate::win32::nt6::wintrust::FUNCTIONS.contains(&name)
    }

    fn publisher(&self, file: &[u8]) -> Option<String> {
        crate::win32::trust::publisher(file)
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

    #[test]
    fn cryptography_reaches_it_through_the_dll_registry() {
        // CryptoAPI registers with the core (#401): ADVAPI32's, BCRYPT's
        // and CRYPT32's functions by name, `nt6`'s WinTrust for 32-bit
        // programs too; the providers in the leaf's state.
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        assert_eq!(crate::win32::arg_count("ADVAPI32.dll", &ImportName::ByName("CryptAcquireContextA".into())), Some(5));
        assert_eq!(crate::win32::arg_count("crypt32.dll", &ImportName::ByName("CryptBinaryToStringA".into())), Some(5));
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "CryptAcquireContextA", &[0x100, 0, 0, 1, 0xF000_0000]), 1);
        assert_ne!(m.read_u32(0x100), Some(0));
        assert!(ctx.shared.borrow().ext.find::<CryptState>().is_some(), "the provider, in the leaf's state");
        assert_eq!(crate::win32::arg_count("wintrust.dll", &ImportName::ByName("WinVerifyTrust".into())), Some(3));
        assert!(crate::win32::dlls::registry::nt6_for_32_bit("WinVerifyTrust"));
        assert!(crate::win32::dlls::registry::nt6_arg_count("CertOpenStore").is_some());
        // Not a signed file: no publisher.
        assert_eq!(crate::win32::dlls::registry::publisher(b"MZ"), None);
    }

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

    #[test]
    fn crypt_gen_random_fills_the_buffer_from_a_provider() {
        // VLC's vlc_rand_bytes: CryptAcquireContext(CRYPT_VERIFYCONTEXT),
        // CryptGenRandom, CryptReleaseContext.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "ADVAPI32.dll", name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 1, 0xF000_0040]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        let _ = memory.write_bytes(0x200, &[0; 64]);
        assert_eq!(call(&mut memory, "CryptGenRandom", &[provider, 64, 0x200]), 1);
        let first = memory.read_bytes(0x200, 64).unwrap();
        assert_ne!(first, vec![0; 64], "random bytes, not zeros");
        assert_eq!(call(&mut memory, "CryptGenRandom", &[provider, 64, 0x200]), 1);
        assert_ne!(memory.read_bytes(0x200, 64).unwrap(), first, "different each time");
        // Not a provider: ERROR_INVALID_HANDLE.
        assert_eq!(call(&mut memory, "CryptGenRandom", &[0x1234, 8, 0x200]), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
        assert_eq!(call(&mut memory, "CryptReleaseContext", &[provider, 0]), 1);
    }

    fn put_wide(memory: &mut Sparse, at: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(memory, at, &units, true);
    }

    #[test]
    fn cng_hashes_md5_as_firefox_asks() {
        // Firefox's UserChoice hash: open MD5, make a hash, hash the
        // bytes, finish into 16 bytes.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "bcrypt.dll", name, args).unwrap().value;
        put_wide(&mut memory, 0x400, "MD5");
        assert_eq!(call(&mut memory, "BCryptOpenAlgorithmProvider", &[0x100, 0x400, 0, 0]), 0);
        let algorithm = memory.read_u32(0x100).unwrap();
        put_wide(&mut memory, 0x500, "HashDigestLength");
        assert_eq!(call(&mut memory, "BCryptGetProperty", &[algorithm, 0x500, 0x108, 4, 0x10C, 0]), 0);
        assert_eq!(memory.read_u32(0x108), Some(16));
        assert_eq!(call(&mut memory, "BCryptCreateHash", &[algorithm, 0x104, 0, 0, 0, 0, 0]), 0);
        let hash = memory.read_u32(0x104).unwrap();
        let text = b"The quick brown fox jumps over the lazy dog";
        let _ = memory.write_bytes(0x200, &text[..10]);
        let _ = memory.write_bytes(0x240, &text[10..]);
        assert_eq!(call(&mut memory, "BCryptHashData", &[hash, 0x200, 10, 0]), 0);
        assert_eq!(call(&mut memory, "BCryptHashData", &[hash, 0x240, text.len() as u32 - 10, 0]), 0);
        // The size must be the digest's.
        assert_eq!(call(&mut memory, "BCryptFinishHash", &[hash, 0x300, 20, 0]), STATUS_INVALID_PARAMETER);
        assert_eq!(call(&mut memory, "BCryptFinishHash", &[hash, 0x300, 16, 0]), 0);
        assert_eq!(hex(&memory.read_bytes(0x300, 16).unwrap()), "9e107d9d372bb6826bd81d3542a419d6");
        assert_eq!(call(&mut memory, "BCryptDestroyHash", &[hash]), 0);
        assert_eq!(call(&mut memory, "BCryptDestroyHash", &[hash]), STATUS_INVALID_HANDLE);
        assert_eq!(call(&mut memory, "BCryptCloseAlgorithmProvider", &[algorithm, 0]), 0);
        put_wide(&mut memory, 0x400, "RC4");
        assert_eq!(call(&mut memory, "BCryptOpenAlgorithmProvider", &[0x100, 0x400, 0, 0]), STATUS_NOT_FOUND);
        // Each DLL's own: CryptoAPI's names stay ADVAPI32's.
        assert!(serves("bcrypt.dll", "CryptCreateHash").is_none());
        assert!(serves("advapi32.dll", "BCryptCreateHash").is_none());
    }

    #[test]
    fn binary_to_string_writes_base64_as_crypt32_does() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // Lines end in CR LF, unless told otherwise.
        assert_eq!(binary_to_string(b"foo", CRYPT_STRING_BASE64).unwrap(), "Zm9v\r\n");
        assert_eq!(binary_to_string(b"foo", CRYPT_STRING_BASE64 | CRYPT_STRING_NOCR).unwrap(), "Zm9v\n");
        assert_eq!(binary_to_string(&[0xAB; 8], CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF).unwrap(), "q6urq6urq6s=");
        assert_eq!(binary_to_string(&[1, 0xFE], CRYPT_STRING_HEXRAW | CRYPT_STRING_NOCRLF).unwrap(), "01fe");
        assert!(binary_to_string(b"x", 0x7).is_none());

        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "crypt32.dll", name, args).unwrap().value;
        let _ = memory.write_bytes(0x200, &[0xAB; 8]);
        let flags = CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF;
        // Asked for the length: with the terminator.
        let _ = memory.write_u32(0x100, 0);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0, 0x100]), 1);
        assert_eq!(memory.read_u32(0x100), Some(13));
        // Too small a buffer.
        let _ = memory.write_u32(0x100, 12);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0x300, 0x100]), 0);
        // Written: the length without it.
        let _ = memory.write_u32(0x100, 13);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0x300, 0x100]), 1);
        assert_eq!(memory.read_u32(0x100), Some(12));
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x300)), "q6urq6urq6s=");
    }

    #[test]
    fn sha_384_and_512_through_the_api() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 24, 0xF000_0000]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        let _ = memory.write_bytes(0x200, b"abc");
        for (algorithm, size, expected) in [
            (CALG_SHA_384, 48, "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"),
            (
                CALG_SHA_512,
                64,
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
        ] {
            assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, algorithm, 0, 0, 0x104]), 1);
            let hash = memory.read_u32(0x104).unwrap();
            // In two pieces.
            assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 1, 0]), 1);
            assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x201, 2, 0]), 1);
            let _ = memory.write_u32(0x108, 4);
            assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHSIZE, 0x300, 0x108, 0]), 1);
            assert_eq!(memory.read_u32(0x300), Some(size));
            let _ = memory.write_u32(0x108, size);
            assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHVAL, 0x300, 0x108, 0]), 1);
            assert_eq!(hex(&memory.read_bytes(0x300, size as usize).unwrap()), expected);
            assert_eq!(call(&mut memory, "CryptDestroyHash", &[hash]), 1);
        }
    }

    /// The test signer's certificate and a MAR it signed
    /// (trust/testdata/mkmar.py; the key was not kept).
    const MAR_CERTIFICATE: &[u8] = include_bytes!("trust/testdata/test-mar.der");
    const SIGNED_MAR: &[u8] = include_bytes!("trust/testdata/signed.mar");

    /// A process calling as Firefox's updater does, 64-bit (`x64::call`,
    /// the path a 64-bit import takes) or 32-bit (`call32`).
    struct Updater {
        ctx: ApiContext,
        memory: Sparse,
    }

    const PROVIDER_OUT: u32 = 0x100;
    const PROVIDER_NAME: u32 = 0x180;
    const OUT: u32 = 0x110;
    const CERT_BLOB: u32 = 0x200;
    const CERT_BYTES: u32 = 0x1000;
    const BUFFER: u32 = 0x4000;
    const SIGNATURE: u32 = 0x8000;

    impl Updater {
        fn new(wide: bool) -> Self {
            let (ctx, memory) = if wide { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
            Self { ctx, memory }
        }

        fn wide(&self) -> bool {
            self.memory.1 == 8
        }

        fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
            if self.wide() {
                let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
                let import = crate::kernel::pe::ImportName::ByName(name.into());
                let outcome = crate::win32::x64::call(&self.ctx, &mut self.memory, dll, &import, &args, 0);
                let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
                outcome.wide.unwrap_or(u64::from(outcome.value))
            } else {
                let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                crate::win32::nt6::testing::call32(&self.ctx, &mut self.memory, dll, name, &narrow)
            }
        }

        fn pointer(&mut self, at: u32) -> u64 {
            if self.wide() {
                u64::from_le_bytes(self.memory.read_bytes(at, 8).unwrap().try_into().unwrap())
            } else {
                u64::from(self.memory.read_u32(at).unwrap())
            }
        }

        fn last_error(&self) -> u32 {
            self.ctx.shared.borrow().last_error
        }

        /// The certificate's CERT_CONTEXT, from CryptQueryObject
        /// (CERT_QUERY_OBJECT_BLOB, CERT_QUERY_CONTENT_FLAG_CERT,
        /// CERT_QUERY_FORMAT_FLAG_BINARY, ..., &context).
        fn certificate_context(&mut self, certificate: &[u8]) -> u64 {
            let p = self.memory.1;
            let _ = self.memory.write_bytes(CERT_BYTES, certificate);
            let _ = self.memory.write_u32(CERT_BLOB, certificate.len() as u32);
            let _ = self.memory.write_u32(CERT_BLOB + p, CERT_BYTES);
            assert_eq!(self.call("CRYPT32.dll", "CryptQueryObject", &[2, u64::from(CERT_BLOB), 2, 2, 0, 0, 0, 0, 0, 0, u64::from(OUT)]), 1);
            self.pointer(OUT)
        }

        /// &context->pCertInfo->SubjectPublicKeyInfo.
        fn public_key_info(&mut self, context: u64) -> u64 {
            let info = self.pointer(context as u32 + if self.wide() { 24 } else { 12 });
            info + if self.wide() { 96 } else { 56 }
        }

        /// cryptox.c's CryptoAPI_InitCryptoContext and
        /// CryptoAPI_LoadPublicKey: a provider, the certificate through
        /// CryptQueryObject, a key of its SubjectPublicKeyInfo.
        fn load_public_key(&mut self, certificate: &[u8]) -> (u64, u64) {
            let _ = self.memory.write_bytes(PROVIDER_NAME, b"Microsoft Enhanced RSA and AES Cryptographic Provider\0");
            // PROV_RSA_AES, CRYPT_VERIFYCONTEXT.
            let args = [u64::from(PROVIDER_OUT), 0, u64::from(PROVIDER_NAME), 24, 0xF000_0000];
            assert_eq!(self.call("ADVAPI32.dll", "CryptAcquireContextA", &args), 1);
            let provider = self.pointer(PROVIDER_OUT);
            let context = self.certificate_context(certificate);
            let public_key_info = self.public_key_info(context);
            let encoding = 0x0001_0001; // PKCS_7_ASN_ENCODING | X509_ASN_ENCODING
            let imported = self.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, encoding, public_key_info, u64::from(OUT)]);
            assert_eq!(imported, 1, "error {:#x}", self.last_error());
            let key = self.pointer(OUT);
            assert_eq!(self.call("CRYPT32.dll", "CertFreeCertificateContext", &[context]), 1);
            (provider, key)
        }

        fn hash_data(&mut self, hash: u64, data: &[u8]) {
            let _ = self.memory.write_bytes(BUFFER, data);
            assert_eq!(self.call("ADVAPI32.dll", "CryptHashData", &[hash, u64::from(BUFFER), data.len() as u64, 0]), 1);
        }

        /// mar_verify.c's mar_verify_extracted_signatures with cryptox.c's
        /// CryptoAPI functions: SHA-384 of the MAR without its
        /// signatures' bytes, read as it reads them, and each signature,
        /// turned little-endian, checked with CryptVerifySignatureA.
        fn verify_mar(&mut self, provider: u64, key: u64, mar: &[u8]) -> bool {
            let be = |at: usize| u32::from_be_bytes(mar[at..at + 4].try_into().unwrap()) as usize;
            let count = be(16);
            assert_eq!(self.call("ADVAPI32.dll", "CryptCreateHash", &[provider, u64::from(CALG_SHA_384), 0, 0, u64::from(OUT)]), 1);
            let hash = self.pointer(OUT);
            // "MAR1", the index's offset, the file's size, the number of signatures.
            self.hash_data(hash, &mar[..20]);
            let mut at = 20;
            let mut signatures = Vec::new();
            for _ in 0..count {
                self.hash_data(hash, &mar[at..at + 4]); // algorithm
                self.hash_data(hash, &mar[at + 4..at + 8]); // length
                let length = be(at + 4);
                signatures.push(mar[at + 8..at + 8 + length].to_vec());
                at += 8 + length;
            }
            for block in mar[at..].chunks(256) {
                self.hash_data(hash, block);
            }
            let mut verified = true;
            for signature in signatures {
                let reversed: Vec<u8> = signature.iter().rev().copied().collect();
                let _ = self.memory.write_bytes(SIGNATURE, &reversed);
                let args = [hash, u64::from(SIGNATURE), reversed.len() as u64, key, 0, 0];
                verified &= self.call("ADVAPI32.dll", "CryptVerifySignatureA", &args) == 1;
            }
            assert_eq!(self.call("ADVAPI32.dll", "CryptDestroyHash", &[hash]), 1);
            verified
        }

        fn key_param(&mut self, key: u64, parameter: u32) -> Option<u32> {
            let _ = self.memory.write_u32(OUT + 8, 4);
            let args = [key, u64::from(parameter), u64::from(OUT), u64::from(OUT + 8), 0];
            (self.call("ADVAPI32.dll", "CryptGetKeyParam", &args) == 1).then(|| self.memory.read_u32(OUT).unwrap())
        }
    }

    #[test]
    fn firefoxs_updater_verifies_a_signed_mar_and_refuses_a_changed_one() {
        for wide in [true, false] {
            let mut updater = Updater::new(wide);
            let (provider, key) = updater.load_public_key(MAR_CERTIFICATE);
            assert!(updater.verify_mar(provider, key, SIGNED_MAR), "64-bit: {wide}, error {:#x}", updater.last_error());
            // A byte of a file in it, of the index, of the header (the
            // index's offset), or of the signature itself.
            for at in [SIGNED_MAR.len() - 60, SIGNED_MAR.len() - 1, 5, 300] {
                let mut changed = SIGNED_MAR.to_vec();
                changed[at] ^= 0x01;
                assert!(!updater.verify_mar(provider, key, &changed), "changed at {at}, 64-bit: {wide}");
                assert_eq!(updater.last_error(), cryptkey::NTE_BAD_SIGNATURE);
            }
            // The key: RSA, 4096 bits.
            assert_eq!(updater.key_param(key, KP_KEYLEN), Some(4096));
            assert_eq!(updater.key_param(key, KP_ALGID), Some(cryptkey::CALG_RSA_KEYX));
            assert_eq!(updater.call("ADVAPI32.dll", "CryptDestroyKey", &[key]), 1);
            // Gone.
            assert_eq!(updater.call("ADVAPI32.dll", "CryptDestroyKey", &[key]), 0);
            assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
            assert_eq!(updater.call("ADVAPI32.dll", "CryptReleaseContext", &[provider, 0]), 1);
        }
    }

    #[test]
    fn import_public_key_info_ex_and_its_failures() {
        let mut updater = Updater::new(true);
        let (provider, _) = updater.load_public_key(MAR_CERTIFICATE);
        let context = updater.certificate_context(MAR_CERTIFICATE);
        let info = updater.public_key_info(context);
        // The Ex form, asking for a signature key.
        let args = [provider, 0x0001_0001, info, u64::from(cryptkey::CALG_RSA_SIGN), 0, 0, u64::from(OUT)];
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfoEx", &args), 1);
        let key = updater.pointer(OUT);
        assert_eq!(updater.key_param(key, KP_ALGID), Some(cryptkey::CALG_RSA_SIGN));
        assert_eq!(updater.key_param(key, 99), None);
        assert_eq!(updater.last_error(), NTE_BAD_TYPE);
        // Not a provider; not X.509's encoding.
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[0x4321, 0x0001_0001, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, 0x0001_0000, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), CRYPT_E_BAD_ENCODE);
        // A key that is not RSA: the OID made id-ecPublicKey's.
        let _ = updater.memory.write_bytes(0x7000, b"1.2.840.10045.2.1\0");
        let _ = updater.memory.write_bytes(info as u32, &0x7000u64.to_le_bytes());
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, 0x0001_0001, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), cryptkey::NTE_BAD_ALGID);
        // A signature check with a hash that is not one.
        assert_eq!(updater.call("ADVAPI32.dll", "CryptVerifySignatureA", &[0x4321, u64::from(SIGNATURE), 512, key, 0, 0]), 0);
        assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
    }
}
