//! BCRYPT's symmetric keys (#1611): the cipher and KDF providers (opened
//! by name or Windows 10's pseudo-handles), their properties and their
//! keys' (BCryptGetProperty, BCryptSetProperty), BCryptGenerateSymmetricKey,
//! BCryptImportKey, BCryptExportKey, BCryptDuplicateKey, BCryptDestroyKey,
//! BCryptKeyDerivation and BCryptDeriveKeyPBKDF2. The .NET runtime's
//! Aes, TripleDES, DES, RC2, AesGcm, AesCcm, Rfc2898DeriveBytes and
//! SP800108HmacCounterKdf go through them. Encryption is `cng_crypt`,
//! HMAC hash objects `cng_hmac`; the ciphers are `cng_cipher`, the KDFs
//! `cng_kdf`. #1638 added DESX, XTS-AES, the AES-CMAC and AES-GMAC
//! providers (their hash objects `cng_hmac`'s), BCRYPT_AES_WRAP_KEY_BLOB
//! and the TLS1_1, TLS1_2, SP800_56A_CONCAT and CAPI KDFs. Every status,
//! size and layout here is what Windows 11 answered in
//! scripts/windows-oracle/bcrypt1611.c (testdata bcrypt1611-windows-x86.txt
//! and -x64.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::cng_cipher::{self, Block, Des, Gcm, Rc2, Rc4};
use crate::win32::cng_kdf::{self, HashAlg};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub const STATUS_SUCCESS: u32 = 0;
pub const STATUS_UNSUCCESSFUL: u32 = 0xC000_0001;
pub const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
pub const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
pub const STATUS_DATA_ERROR: u32 = 0xC000_003E;
pub const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
pub const STATUS_INVALID_BUFFER_SIZE: u32 = 0xC000_0206;
pub const STATUS_AUTH_TAG_MISMATCH: u32 = 0xC000_A002;

/// BCRYPT_ALG_HANDLE_HMAC_FLAG, BCRYPT_HASH_REUSABLE_FLAG.
pub const HMAC_FLAG: u32 = 0x8;
pub const REUSABLE_FLAG: u32 = 0x20;

/// RC2's effective key lengths, in bits (9 refused, 16 taken: 10 to 15
/// not measured).
const RC2_EFFECTIVE: core::ops::RangeInclusive<u32> = 16..=1024;

/// BCRYPT_KEY_DATA_BLOB_HEADER's magic ('KDBM') and version.
const KEY_DATA_BLOB_MAGIC: u32 = 0x4D42_444B;

/// A symmetric algorithm or a KDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    Aes,
    Des,
    Des3,
    Des3_112,
    Rc2,
    Rc4,
    ChaCha,
    Pbkdf2,
    Hkdf,
    Sp800108,
    Desx,
    Xts,
    Tls11,
    Tls12,
    Concat,
    CapiKdf,
}

impl Cipher {
    /// BCryptOpenAlgorithmProvider's names.
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "AES" => Cipher::Aes,
            "DES" => Cipher::Des,
            "3DES" => Cipher::Des3,
            "3DES_112" => Cipher::Des3_112,
            "RC2" => Cipher::Rc2,
            "RC4" => Cipher::Rc4,
            "CHACHA20_POLY1305" => Cipher::ChaCha,
            "PBKDF2" => Cipher::Pbkdf2,
            "HKDF" => Cipher::Hkdf,
            "SP800_108_CTR_HMAC" => Cipher::Sp800108,
            "DESX" => Cipher::Desx,
            "XTS-AES" => Cipher::Xts,
            "TLS1_1_KDF" => Cipher::Tls11,
            "TLS1_2_KDF" => Cipher::Tls12,
            "SP800_56A_CONCAT" => Cipher::Concat,
            "CAPI_KDF" => Cipher::CapiKdf,
            _ => return None,
        })
    }

    /// Its AlgorithmName.
    pub fn name(self) -> &'static str {
        match self {
            Cipher::Aes => "AES",
            Cipher::Des => "DES",
            Cipher::Des3 => "3DES",
            Cipher::Des3_112 => "3DES_112",
            Cipher::Rc2 => "RC2",
            Cipher::Rc4 => "RC4",
            Cipher::ChaCha => "CHACHA20_POLY1305",
            Cipher::Pbkdf2 => "PBKDF2",
            Cipher::Hkdf => "HKDF",
            Cipher::Sp800108 => "SP800_108_CTR_HMAC",
            Cipher::Desx => "DESX",
            Cipher::Xts => "XTS-AES",
            Cipher::Tls11 => "TLS1_1_KDF",
            Cipher::Tls12 => "TLS1_2_KDF",
            Cipher::Concat => "SP800_56A_CONCAT",
            Cipher::CapiKdf => "CAPI_KDF",
        }
    }

    pub fn is_kdf(self) -> bool {
        matches!(self, Cipher::Pbkdf2 | Cipher::Hkdf | Cipher::Sp800108 | Cipher::Tls11 | Cipher::Tls12 | Cipher::Concat | Cipher::CapiKdf)
    }

    /// A block cipher (one with chaining modes).
    pub fn is_block(self) -> bool {
        matches!(self, Cipher::Aes | Cipher::Des | Cipher::Des3 | Cipher::Des3_112 | Cipher::Desx | Cipher::Rc2)
    }

    pub fn block_length(self) -> u32 {
        match self {
            Cipher::Aes | Cipher::Xts => 16,
            Cipher::Des | Cipher::Des3 | Cipher::Des3_112 | Cipher::Desx | Cipher::Rc2 => 8,
            _ => 1,
        }
    }

    /// KeyLengths: the smallest, the largest and the step, in bits.
    fn key_lengths(self) -> [u32; 3] {
        match self {
            Cipher::Aes => [128, 256, 64],
            Cipher::Des => [64, 64, 0],
            Cipher::Des3 | Cipher::Desx => [192, 192, 0],
            Cipher::Xts => [256, 512, 128],
            Cipher::Des3_112 => [128, 128, 0],
            Cipher::Rc2 => [16, 128, 8],
            Cipher::Rc4 => [8, 512, 8],
            Cipher::ChaCha => [256, 256, 0],
            _ => [0, 16384, 8],
        }
    }

    /// ObjectLength in a 32- and a 64-bit process (GCM's own for AES's).
    fn object_length(self, mode: Mode, x64: bool) -> u32 {
        let (x86, x64v) = match self {
            Cipher::Aes if mode == Mode::Gcm => (0xC92, 0xCBE),
            Cipher::Aes => (0x272, 0x28E),
            Cipher::Des => (0x202, 0x21E),
            Cipher::Des3 => (0x212, 0x22E),
            Cipher::Des3_112 => (0x20A, 0x21E),
            Cipher::Rc2 => (0x17A, 0x19E),
            Cipher::Rc4 => (0x27A, 0x28E),
            Cipher::ChaCha => (0x9A, 0xA6),
            Cipher::Desx => (0x222, 0x23E),
            Cipher::Xts => (0x46A, 0x49E),
            _ => (0x26A, 0x2BE),
        };
        if x64 { x64v } else { x86 }
    }
}

/// A chaining mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Ecb,
    Cbc,
    Cfb,
    Gcm,
    Ccm,
    /// A stream cipher's, a KDF's.
    None,
}

impl Mode {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "ChainingModeECB" => Mode::Ecb,
            "ChainingModeCBC" => Mode::Cbc,
            "ChainingModeCFB" => Mode::Cfb,
            "ChainingModeGCM" => Mode::Gcm,
            "ChainingModeCCM" => Mode::Ccm,
            "ChainingModeN/A" => Mode::None,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Ecb => "ChainingModeECB",
            Mode::Cbc => "ChainingModeCBC",
            Mode::Cfb => "ChainingModeCFB",
            Mode::Gcm => "ChainingModeGCM",
            Mode::Ccm => "ChainingModeCCM",
            Mode::None => "ChainingModeN/A",
        }
    }

    pub fn is_aead(self) -> bool {
        matches!(self, Mode::Gcm | Mode::Ccm)
    }
}

/// An algorithm provider: a cipher, a KDF or an HMAC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alg {
    Cipher(Cipher, Mode),
    Hmac(HashAlg),
    Mac(MacAlg),
}

/// The MACs on AES, hash providers keyed with an AES key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacAlg {
    Cmac,
    Gmac,
}

impl MacAlg {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "AES-CMAC" => Some(MacAlg::Cmac),
            "AES-GMAC" => Some(MacAlg::Gmac),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MacAlg::Cmac => "AES-CMAC",
            MacAlg::Gmac => "AES-GMAC",
        }
    }

    /// ObjectLength in a 32- and a 64-bit process.
    fn object_length(self, x64: bool) -> u32 {
        match (self, x64) {
            (MacAlg::Cmac, false) => 0x2D6,
            (MacAlg::Cmac, true) => 0x326,
            (MacAlg::Gmac, false) => 0xB46,
            (MacAlg::Gmac, true) => 0xB66,
        }
    }
}

/// A provider handle's algorithm; pseudo-handles cannot be changed.
#[derive(Clone, Copy, Debug)]
pub struct Provider {
    pub alg: Alg,
    pub pseudo: bool,
    /// RC2's effective key length for its keys, in bits.
    pub effective: u32,
}

/// The pseudo-handles of BCRYPT's ciphers, KDFs and HMACs (Windows 10's
/// BCRYPT_*_ALG_HANDLE: the hashes' own, 0x21 to 0x61, are `cryptapi`'s).
pub fn pseudo(handle: u32) -> Option<Alg> {
    use Cipher::*;
    let cipher = |c, m| Some(Alg::Cipher(c, m));
    match handle {
        0x71 => cipher(Rc4, Mode::None),
        0x91 => Some(Alg::Hmac(HashAlg::Md5)),
        0xA1 => Some(Alg::Hmac(HashAlg::Sha1)),
        0xB1 => Some(Alg::Hmac(HashAlg::Sha256)),
        0xC1 => Some(Alg::Hmac(HashAlg::Sha384)),
        0xD1 => Some(Alg::Hmac(HashAlg::Sha512)),
        0x101 => Some(Alg::Mac(MacAlg::Cmac)),
        0x111 => Some(Alg::Mac(MacAlg::Gmac)),
        0x141 => cipher(Des3, Mode::Cbc),
        0x151 => cipher(Des3, Mode::Ecb),
        0x161 => cipher(Des3, Mode::Cfb),
        0x171 => cipher(Des3_112, Mode::Cbc),
        0x181 => cipher(Des3_112, Mode::Ecb),
        0x191 => cipher(Des3_112, Mode::Cfb),
        0x1A1 => cipher(Aes, Mode::Cbc),
        0x1B1 => cipher(Aes, Mode::Ecb),
        0x1C1 => cipher(Aes, Mode::Cfb),
        0x1D1 => cipher(Aes, Mode::Ccm),
        0x1E1 => cipher(Aes, Mode::Gcm),
        0x1F1 => cipher(Des, Mode::Cbc),
        0x201 => cipher(Des, Mode::Ecb),
        0x211 => cipher(Des, Mode::Cfb),
        0x221 => cipher(Desx, Mode::Cbc),
        0x231 => cipher(Desx, Mode::Ecb),
        0x241 => cipher(Desx, Mode::Cfb),
        0x251 => cipher(Rc2, Mode::Cbc),
        0x261 => cipher(Rc2, Mode::Ecb),
        0x271 => cipher(Rc2, Mode::Cfb),
        0x321 => cipher(CapiKdf, Mode::None),
        0x331 => cipher(Pbkdf2, Mode::None),
        0x341 => cipher(Sp800108, Mode::None),
        0x351 => cipher(Concat, Mode::None),
        0x361 => cipher(Tls11, Mode::None),
        0x371 => cipher(Tls12, Mode::None),
        0x381 => cipher(Xts, Mode::None),
        0x391 => cipher(Hkdf, Mode::None),
        0x3A1 => cipher(ChaCha, Mode::None),
        _ => None,
    }
}

/// HKDF's state: its hash, and once finalized its pseudorandom key.
#[derive(Clone, Debug, Default)]
pub struct Hkdf {
    pub hash: Option<HashAlg>,
    pub prk: Option<Vec<u8>>,
}

/// GCM's chained calls under way.
#[derive(Clone, Debug)]
pub struct Chain {
    pub gcm: Gcm,
}

/// A symmetric key.
#[derive(Clone, Debug)]
pub struct Key {
    pub cipher: Cipher,
    pub mode: Mode,
    pub secret: Vec<u8>,
    /// The key's own IV (zeros at first): a call given no IV uses it and
    /// leaves it as a given one is left.
    pub iv: Vec<u8>,
    pub block: Option<Block>,
    /// XTS-AES's tweak key (the key's second half).
    pub tweak: Option<Block>,
    /// CFB's segment (MessageBlockLength): 1 or the block length; XTS-AES's
    /// data unit (0 until set).
    pub segment: u32,
    /// RC2's effective key length, in bits.
    pub effective: u32,
    pub rc4: Option<Rc4>,
    pub chain: Option<Chain>,
    pub hkdf: Hkdf,
}

impl Key {
    /// A key of `secret` (its size checked), None for a size the
    /// algorithm does not take.
    pub fn new(cipher: Cipher, mode: Mode, secret: &[u8], effective: u32) -> Option<Self> {
        // A longer secret than the largest key: its first bytes (AES's
        // only past 32 bytes; 17 to 31 bytes but 24 are refused).
        let n = secret.len();
        let secret = match cipher {
            Cipher::Aes if n == 16 || n == 24 || n >= 32 => secret[..n.min(32)].to_vec(),
            Cipher::Des if n >= 8 => secret[..8].to_vec(),
            Cipher::Des3 if n >= 24 => secret[..24].to_vec(),
            Cipher::Des3_112 if n >= 16 => secret[..16].to_vec(),
            Cipher::Desx if n >= 24 => secret[..24].to_vec(),
            // Two AES keys: 32 or 48 bytes, or the first 64 of more.
            Cipher::Xts if n == 32 || n == 48 || n >= 64 => secret[..n.min(64)].to_vec(),
            Cipher::Rc2 if n >= 2 => secret[..n.min(16)].to_vec(),
            Cipher::Rc4 if n >= 1 => secret[..n.min(64)].to_vec(),
            Cipher::ChaCha if n >= 32 => secret[..32].to_vec(),
            c if c.is_kdf() => secret.to_vec(),
            _ => return None,
        };
        let mut key = Key {
            cipher,
            mode,
            iv: vec![0; cipher.block_length() as usize],
            block: None,
            tweak: None,
            segment: 1,
            effective,
            rc4: None,
            chain: None,
            hkdf: Hkdf::default(),
            secret,
        };
        key.segment = default_segment(cipher, mode);
        key.schedule();
        Some(key)
    }

    /// The cipher's key schedule (again after a change of RC2's
    /// effective key length), RC4's stream from its start.
    pub fn schedule(&mut self) {
        let s = &self.secret;
        self.block = match self.cipher {
            Cipher::Aes => Block::aes(s),
            Cipher::Des => Some(Block::Des(Des::new(s))),
            Cipher::Des3 => Some(Block::Des3(Box::new([Des::new(&s[..8]), Des::new(&s[8..16]), Des::new(&s[16..24])]))),
            Cipher::Des3_112 => Some(Block::Des3(Box::new([Des::new(&s[..8]), Des::new(&s[8..16]), Des::new(&s[..8])]))),
            Cipher::Desx => Some(Block::desx(s)),
            Cipher::Rc2 => Some(Block::Rc2(Rc2::new(s, self.effective))),
            Cipher::Xts => Block::aes(&s[..s.len() / 2]),
            _ => None,
        };
        self.tweak = if self.cipher == Cipher::Xts { Block::aes(&s[s.len() / 2..]) } else { None };
        self.rc4 = (self.cipher == Cipher::Rc4).then(|| Rc4::new(s));
    }

    /// KeyStrength: the bits that count (3DES's parity bits not; RC2's
    /// effective key length).
    fn strength(&self) -> u32 {
        match self.cipher {
            Cipher::Des3 => 168,
            Cipher::Des3_112 => 112,
            Cipher::Des => 56,
            // DES's 56 bits and the two whitening keys'.
            Cipher::Desx => 184,
            Cipher::Rc2 => self.effective,
            // One of the two AES keys.
            Cipher::Xts => self.secret.len() as u32 * 4,
            _ => self.hkdf.prk.as_ref().unwrap_or(&self.secret).len() as u32 * 8,
        }
    }
}

/// MessageBlockLength of a mode's keys at first: ECB's and CBC's the
/// block, CFB's 1 byte, XTS-AES's 0 (none: it must be set).
fn default_segment(cipher: Cipher, mode: Mode) -> u32 {
    match (cipher, mode) {
        (Cipher::Xts, _) => 0,
        (_, Mode::Ecb | Mode::Cbc) => cipher.block_length(),
        _ => 1,
    }
}

/// A hash object made here: an HMAC, a reusable plain hash or an AES MAC.
#[derive(Clone, Debug)]
pub struct HashObject {
    pub alg: HashAlg,
    /// None: a plain hash (no key).
    pub hmac: Option<cng_kdf::Hmac>,
    pub plain: Option<cng_kdf::Digest>,
    /// AES-CMAC's or AES-GMAC's state (`alg` unused).
    pub mac: Option<crate::win32::cng_hmac::MacState>,
}

impl HashObject {
    pub fn name(&self) -> &'static str {
        self.mac.as_ref().map_or(self.alg.name(), |m| m.alg().name())
    }

    /// HashDigestLength: the MACs' 16 bytes.
    pub fn size(&self) -> usize {
        if self.mac.is_some() {
            16
        } else {
            self.alg.size()
        }
    }
}

#[derive(Debug, Default)]
pub struct CngState {
    pub providers: HashMap<u32, Provider>,
    pub keys: HashMap<u32, Key>,
    pub hashes: HashMap<u32, HashObject>,
}

/// A handle for an object made here: none of the pseudo-handles' values.
pub fn new_handle(ctx: &ApiContext) -> u32 {
    loop {
        let handle = ctx.shared.borrow_mut().alloc_handle();
        if !(handle < 0x400 && handle & 0xF == 1) {
            return handle;
        }
    }
}

/// The provider behind `handle`: one opened here or a pseudo-handle.
pub fn provider(ctx: &ApiContext, handle: u32) -> Option<Provider> {
    if let Some(p) = ctx.shared.borrow().ext.get::<CngState>().providers.get(&handle) {
        return Some(*p);
    }
    pseudo(handle).map(|alg| Provider { alg, pseudo: true, effective: 128 })
}

pub fn with_key<T>(ctx: &ApiContext, handle: u32, f: impl FnOnce(&mut Key) -> T) -> Option<T> {
    ctx.shared.borrow_mut().ext.get_mut::<CngState>().keys.get_mut(&handle).map(f)
}

pub fn key(ctx: &ApiContext, handle: u32) -> Option<Key> {
    ctx.shared.borrow().ext.get::<CngState>().keys.get(&handle).cloned()
}

fn x64(memory: &dyn GuestMemory) -> bool {
    memory.ptr_size() == 8
}

pub fn bytes(memory: &mut dyn GuestMemory, va: u32, len: u32) -> Vec<u8> {
    if va == 0 || len == 0 {
        return Vec::new();
    }
    memory.read_bytes(va, len as usize).unwrap_or_default()
}

/// [`bytes`] at a whole address (a 64-bit program's, #2065).
pub fn bytes_at(memory: &mut dyn GuestMemory, va: u64, len: u32) -> Vec<u8> {
    if va == 0 || len == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(va, len as usize).unwrap_or_default()
}

/// Read `len` bytes of a caller's input buffer at `va`, or the address
/// where reading failed (`0` for NULL; the first unreadable byte when the
/// buffer is unmapped or crosses into an unmapped page). A zero-length
/// buffer is not read (#2992).
pub fn read_input(memory: &mut dyn GuestMemory, va: u64, len: u32) -> Result<Vec<u8>, u64> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if va == 0 {
        return Err(0);
    }
    const CHUNK: usize = 64 * 1024;
    let total = len as usize;
    if total <= CHUNK {
        if let Some(bytes) = memory.read_bytes_at(va, total) {
            return Ok(bytes);
        }
        return Err(first_unreadable(memory, va, total));
    }
    let mut out = crate::platform::sized::with_capacity(total).ok_or_else(|| first_unreadable(memory, va, total))?;
    let mut done = 0;
    while done < total {
        let at = va.checked_add(done as u64).ok_or(u64::MAX)?;
        let step = (total - done).min(CHUNK);
        let Some(piece) = memory.read_bytes_at(at, step) else {
            return Err(first_unreadable(memory, at, step));
        };
        out.extend_from_slice(&piece);
        done += step;
    }
    Ok(out)
}

fn first_unreadable(memory: &mut dyn GuestMemory, va: u64, len: usize) -> u64 {
    if memory.read_bytes_at(va, 1).is_none() {
        return va;
    }
    const STEP_64K: usize = 64 * 1024;
    const PAGE: u64 = 0x1000;
    let mut cur = va;
    let mut rem = len;
    while rem > STEP_64K {
        let Some(next) = cur.checked_add(STEP_64K as u64) else { break };
        if memory.read_bytes_at(cur, STEP_64K).is_none() {
            rem = STEP_64K;
            break;
        }
        cur = next;
        rem -= STEP_64K;
    }
    while rem > 0 {
        let page_rem = (PAGE - (cur & (PAGE - 1))) as usize;
        let step = rem.min(page_rem);
        if memory.read_bytes_at(cur, step).is_none() {
            for offset in 0..step {
                let Some(byte_va) = cur.checked_add(offset as u64) else { return u64::MAX };
                if memory.read_bytes_at(byte_va, 1).is_none() {
                    return byte_va;
                }
            }
            return cur;
        }
        let Some(next) = cur.checked_add(step as u64) else { return u64::MAX };
        cur = next;
        rem -= step;
    }
    va
}

/// A NUL-ended UTF-16 string at a whole address (a 64-bit program's may
/// be above 4 GiB with a low half of 0, no NULL, #2028); NULL: empty.
pub(crate) fn wide_z_at(memory: &mut dyn GuestMemory, va: u64) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
}

/// Argument `index` whole (`x64::whole_arg`): the helpers here take the
/// call's narrow list, and its pointers are a 64-bit program's (#2028).
fn whole(ctx: &ApiContext, args: &[u32], index: usize) -> u64 {
    crate::win32::x64::whole_arg(ctx, args, index)
}

/// UTF-16 of `len` bytes, up to a NUL.
fn wide_n(memory: &mut dyn GuestMemory, va: u64, len: u32) -> String {
    let raw = bytes_at(memory, va, len);
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

pub(crate) fn wide_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

pub(crate) fn dwords(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The functions served here, with their argument counts (32-bit slots).
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BCryptDestroyKey" => 1,
        "BCryptSetProperty" | "BCryptDuplicateKey" => 5,
        "BCryptKeyDerivation" => 6,
        "BCryptGenerateSymmetricKey" | "BCryptExportKey" | "BCryptVerifySignature" => 7,
        "BCryptImportKey" => 9,
        "BCryptEncrypt" | "BCryptDecrypt" => 10,
        // cIterations a ULONGLONG: two slots (x64.rs splits it).
        "BCryptDeriveKeyPBKDF2" => 10,
        // Key agreement (#1701).
        _ => return crate::win32::cng_agree::arg_count(name),
    })
}

/// A BCRYPT function `cryptapi` hands over: Some(Ok(status)) when it is
/// served here (its own functions always; the shared ones for the
/// handles and arguments that are this module's), or Some(Err(va)) when a
/// buffer read faults at `va` (#2992).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<Result<u32, u64>> {
    if let Some(res) = crate::win32::cng_hmac::call(ctx, memory, name, args) {
        return Some(res);
    }
    if let Some(status) = crate::win32::cng_agree::call(ctx, memory, name, args) {
        return Some(Ok(status));
    }
    Some(Ok(match name {
        "BCryptOpenAlgorithmProvider" => return open(ctx, memory, args).map(Ok),
        "BCryptCloseAlgorithmProvider" => {
            if pseudo(args[0]).is_some() && !ctx.shared.borrow().ext.get::<CngState>().providers.contains_key(&args[0]) {
                return Some(Ok(STATUS_INVALID_HANDLE));
            }
            ctx.shared.borrow_mut().ext.get_mut::<CngState>().providers.remove(&args[0])?;
            STATUS_SUCCESS
        }
        "BCryptGetProperty" => return get_property(ctx, memory, args).map(Ok),
        "BCryptSetProperty" => set_property(ctx, memory, args),
        "BCryptGenerateSymmetricKey" => generate(ctx, memory, args),
        "BCryptImportKey" => import(ctx, memory, args),
        "BCryptExportKey" => export(ctx, memory, args),
        "BCryptDuplicateKey" => duplicate(ctx, memory, args),
        "BCryptDestroyKey" => match ctx.shared.borrow_mut().ext.get_mut::<CngState>().keys.remove(&args[0]) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        "BCryptEncrypt" => crate::win32::cng_crypt::crypt(ctx, memory, args, false),
        "BCryptDecrypt" => crate::win32::cng_crypt::crypt(ctx, memory, args, true),
        "BCryptKeyDerivation" => key_derivation(ctx, memory, args),
        "BCryptDeriveKeyPBKDF2" => derive_pbkdf2(ctx, memory, args),
        // (key, padding, hash, its size, signature, its size, flags)
        // (#2152, `fib2152.c bcrypt`): a symmetric key signs nothing,
        // STATUS_NOT_SUPPORTED (with no hash or signature,
        // STATUS_INVALID_PARAMETER); OTW has no signing keys (RSA, ECDSA,
        // DSA) for any other handle: STATUS_INVALID_HANDLE.
        "BCryptVerifySignature" => match key(ctx, args[0]) {
            Some(_) if whole(ctx, args, 2) == 0 || whole(ctx, args, 4) == 0 => STATUS_INVALID_PARAMETER,
            Some(_) => STATUS_NOT_SUPPORTED,
            None => STATUS_INVALID_HANDLE,
        },
        _ => return None,
    }))
}

/// (&algorithm, id, implementation, flags): the ciphers and KDFs, and a
/// hash with BCRYPT_ALG_HANDLE_HMAC_FLAG; other names are `cryptapi`'s.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    // (The name and the out whole: a 64-bit program's name above 4 GiB
    // was read at its low half, found no cipher, KDF or HMAC, and opened
    // a plain hash in `cryptapi`, #2094.)
    let (name_at, out) = (crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 0));
    let name = if name_at == 0 { String::new() } else { String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, name_at)) };
    // The names' case matters ("aes", "sha256", "aes-cmac": STATUS_NOT_SUPPORTED).
    let upper = name.to_ascii_uppercase();
    if upper != name && (Cipher::from_name(&upper).is_some() || MacAlg::from_name(&upper).is_some() || HashAlg::from_name(&name).is_some()) {
        return Some(STATUS_NOT_SUPPORTED);
    }
    let alg = match (Cipher::from_name(&name), MacAlg::from_name(&name), HashAlg::from_name(&name)) {
        (Some(c), _, _) => Alg::Cipher(c, if c.is_block() { Mode::Cbc } else { Mode::None }),
        // BCRYPT_ALG_HANDLE_HMAC_FLAG or not.
        (None, Some(m), _) => Alg::Mac(m),
        (None, None, Some(h)) if args[3] & HMAC_FLAG != 0 => Alg::Hmac(h),
        _ => return None,
    };
    if out == 0 {
        return Some(STATUS_INVALID_PARAMETER);
    }
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<CngState>().providers.insert(handle, Provider { alg, pseudo: false, effective: 128 });
    let _ = memory.write_ptr_at(out, u64::from(handle));
    Some(STATUS_SUCCESS)
}

/// A property's value: of a provider, a key or a hash object made here.
fn property(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32, name: &str) -> Option<Result<Vec<u8>, u32>> {
    let x64 = x64(memory);
    if let Some(value) = crate::win32::cng_agree::property(ctx, handle, name) {
        return Some(value);
    }
    if let Some(key) = key(ctx, handle) {
        let c = key.cipher;
        let value = match name {
            "BlockLength" if !c.is_kdf() => dwords(&[c.block_length()]),
            "ChainingMode" if !c.is_kdf() => wide_bytes(if c.is_block() { key.mode.name() } else { Mode::None.name() }),
            // A finalized HKDF key's is its pseudorandom key's.
            "KeyLength" => dwords(&[key.hkdf.prk.as_ref().unwrap_or(&key.secret).len() as u32 * 8]),
            "KeyStrength" => dwords(&[key.strength()]),
            "MessageBlockLength" if !c.is_kdf() => dwords(&[key.segment]),
            "AlgorithmName" => wide_bytes(c.name()),
            "IV" if c.is_block() || c == Cipher::Xts => key.iv.clone(),
            _ => return Some(Err(STATUS_NOT_SUPPORTED)),
        };
        return Some(Ok(value));
    }
    if let Some(hash) = ctx.shared.borrow().ext.get::<CngState>().hashes.get(&handle) {
        return Some(match name {
            "AlgorithmName" => Ok(wide_bytes(hash.name())),
            "HashDigestLength" => Ok(dwords(&[hash.size() as u32])),
            _ => Err(STATUS_NOT_SUPPORTED),
        });
    }
    let p = provider(ctx, handle)?;
    Some(Ok(match p.alg {
        Alg::Mac(m) => match name {
            "ObjectLength" => dwords(&[m.object_length(x64)]),
            "AlgorithmName" => wide_bytes(m.name()),
            "HashDigestLength" | "HashBlockLength" => dwords(&[16]),
            _ => return Some(Err(STATUS_NOT_SUPPORTED)),
        },
        Alg::Hmac(h) => match name {
            "ObjectLength" => dwords(&[if x64 { 0x1A6 } else { 0x16E }]),
            "AlgorithmName" => wide_bytes(h.name()),
            "HashDigestLength" => dwords(&[h.size() as u32]),
            "HashBlockLength" => dwords(&[h.block() as u32]),
            _ => return Some(Err(STATUS_NOT_SUPPORTED)),
        },
        Alg::Cipher(c, mode) => match name {
            "ObjectLength" => dwords(&[c.object_length(mode, x64)]),
            "KeyLengths" => dwords(&c.key_lengths()),
            "AlgorithmName" => wide_bytes(c.name()),
            _ if c.is_kdf() => return Some(Err(STATUS_NOT_SUPPORTED)),
            "BlockLength" | "BlockSizeList" => dwords(&[c.block_length()]),
            "ChainingMode" => wide_bytes(mode.name()),
            "MessageBlockLength" => dwords(&[default_segment(c, mode)]),
            "AuthTagLength" => match (c, mode) {
                (Cipher::Aes, Mode::Gcm) => dwords(&[12, 16, 1]),
                (Cipher::Aes, Mode::Ccm) => dwords(&[4, 16, 2]),
                (Cipher::ChaCha, _) => dwords(&[16, 16, 0]),
                _ => return Some(Err(STATUS_NOT_SUPPORTED)),
            },
            "EffectiveKeyLength" if c == Cipher::Rc2 => dwords(&[p.effective]),
            _ => return Some(Err(STATUS_NOT_SUPPORTED)),
        },
    }))
}

/// (object, property, out, out size, &size, flags): the size is written
/// for a NULL buffer (and success), a short one STATUS_BUFFER_TOO_SMALL.
fn get_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    // (The name, the buffer and &size whole.)
    let (out, size_at) = (whole(ctx, args, 2), whole(ctx, args, 4));
    let name = wide_z_at(memory, whole(ctx, args, 1));
    let value = match property(ctx, memory, args[0], &name)? {
        _ if args[5] != 0 => return Some(STATUS_INVALID_PARAMETER),
        Ok(value) => value,
        Err(status) => return Some(status),
    };
    if size_at == 0 {
        return Some(STATUS_INVALID_PARAMETER);
    }
    let _ = memory.write_u32_at(size_at, value.len() as u32);
    if out == 0 {
        return Some(STATUS_SUCCESS);
    }
    if (args[3] as usize) < value.len() {
        return Some(STATUS_BUFFER_TOO_SMALL);
    }
    let _ = memory.write_bytes_at(out, &value);
    Some(STATUS_SUCCESS)
}

/// (object, property, value, size, flags)
fn set_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    if args[4] != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let name = wide_z_at(memory, whole(ctx, args, 1));
    let (va, len) = (whole(ctx, args, 2), args[3]);
    if let Some(status) = crate::win32::cng_agree::set_property(ctx, memory, args[0], &name, va, len) {
        return status;
    }
    let dword = |memory: &mut dyn GuestMemory| if len == 4 { memory.read_u32_at(va) } else { None };
    if let Some(mut k) = key(ctx, args[0]) {
        let status = match name.as_str() {
            "ChainingMode" if k.cipher.is_block() => match Mode::from_name(&wide_n(memory, va, len)) {
                Some(Mode::None) => STATUS_NOT_SUPPORTED,
                Some(mode) if mode.is_aead() && k.cipher != Cipher::Aes => STATUS_NOT_SUPPORTED,
                Some(mode) => {
                    k.mode = mode;
                    k.segment = default_segment(k.cipher, mode);
                    k.chain = None;
                    STATUS_SUCCESS
                }
                None => STATUS_INVALID_PARAMETER,
            },
            "MessageBlockLength" if k.cipher.is_block() && k.mode == Mode::Cfb => match dword(memory) {
                Some(v) if v == 1 || v == k.cipher.block_length() => {
                    k.segment = v;
                    STATUS_SUCCESS
                }
                _ => STATUS_INVALID_PARAMETER,
            },
            // XTS-AES's data unit: whole blocks (16, 32, 4096 and 16 MiB
            // taken; 0, 15, 17 and 20 refused).
            "MessageBlockLength" if k.cipher == Cipher::Xts => match dword(memory) {
                Some(v) if v >= 16 && v % 16 == 0 => {
                    k.segment = v;
                    STATUS_SUCCESS
                }
                _ => STATUS_INVALID_PARAMETER,
            },
            "EffectiveKeyLength" if k.cipher == Cipher::Rc2 => match dword(memory) {
                Some(v) if RC2_EFFECTIVE.contains(&v) => {
                    k.effective = v;
                    k.schedule();
                    STATUS_SUCCESS
                }
                _ => STATUS_INVALID_PARAMETER,
            },
            // The key's own IV, of its block's size.
            "IV" if k.cipher.is_block() => {
                if len != k.cipher.block_length() {
                    STATUS_INVALID_PARAMETER
                } else {
                    k.iv = bytes_at(memory, va, len);
                    STATUS_SUCCESS
                }
            }
            "HkdfHashAlgorithm" if k.cipher == Cipher::Hkdf => {
                if k.hkdf.prk.is_some() {
                    STATUS_INVALID_PARAMETER
                } else {
                    match hash_named(&bytes_at(memory, va, len)) {
                        Some(h) => {
                            k.hkdf.hash = Some(h);
                            STATUS_SUCCESS
                        }
                        None => STATUS_NOT_SUPPORTED,
                    }
                }
            }
            "HkdfSaltAndFinalize" | "HkdfPrkAndFinalize" if k.cipher == Cipher::Hkdf => match (k.hkdf.hash, &k.hkdf.prk) {
                // Windows faults on a salt before the hash; OTW refuses it.
                (Some(h), None) => {
                    let prk = if name == "HkdfPrkAndFinalize" {
                        k.secret.clone()
                    } else {
                        cng_kdf::hkdf_extract(h, &bytes_at(memory, va, len), &k.secret)
                    };
                    k.hkdf.prk = Some(prk);
                    STATUS_SUCCESS
                }
                _ => STATUS_INVALID_PARAMETER,
            },
            _ => STATUS_NOT_SUPPORTED,
        };
        if status == STATUS_SUCCESS {
            with_key(ctx, args[0], |slot| *slot = k);
        }
        return status;
    }
    if let Some(status) = crate::win32::cng_hmac::set_property(ctx, memory, args[0], &name, va, len) {
        return status;
    }
    let Some(p) = provider(ctx, args[0]) else {
        // A hash provider's (`cryptapi`'s) or no object.
        return if ctx.shared.borrow().ext.get::<CngState>().hashes.contains_key(&args[0]) || crate::win32::cryptapi::provider_algorithm(ctx, args[0]).is_some() {
            STATUS_NOT_SUPPORTED
        } else {
            STATUS_INVALID_HANDLE
        };
    };
    if p.pseudo {
        return STATUS_ACCESS_DENIED;
    }
    let Alg::Cipher(c, _) = p.alg else {
        return STATUS_NOT_SUPPORTED;
    };
    let mut p = p;
    let status = match name.as_str() {
        "ChainingMode" if c.is_block() => match Mode::from_name(&wide_n(memory, va, len)) {
            Some(Mode::None) => STATUS_NOT_SUPPORTED,
            Some(mode) if mode.is_aead() && c != Cipher::Aes => STATUS_NOT_SUPPORTED,
            Some(mode) => {
                p.alg = Alg::Cipher(c, mode);
                STATUS_SUCCESS
            }
            None => STATUS_INVALID_PARAMETER,
        },
        "EffectiveKeyLength" if c == Cipher::Rc2 => match dword(memory) {
            Some(v) if RC2_EFFECTIVE.contains(&v) => {
                p.effective = v;
                STATUS_SUCCESS
            }
            _ => STATUS_INVALID_PARAMETER,
        },
        _ => STATUS_NOT_SUPPORTED,
    };
    if status == STATUS_SUCCESS {
        ctx.shared.borrow_mut().ext.get_mut::<CngState>().providers.insert(args[0], p);
    }
    status
}

/// The key's handle into `out` (whole), a BCRYPT_KEY_HANDLE: 8 bytes in a
/// 64-bit program.
fn store_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, key: Key) -> u32 {
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<CngState>().keys.insert(handle, key);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    STATUS_SUCCESS
}

/// A cipher provider's algorithm and mode, and its RC2 effective length.
fn cipher_of(ctx: &ApiContext, handle: u32) -> Option<(Cipher, Mode, u32, bool)> {
    match provider(ctx, handle)? {
        Provider { alg: Alg::Cipher(c, m), effective, pseudo } => Some((c, m, effective, pseudo)),
        _ => None,
    }
}

/// The key object buffer the caller gave: none, or one of ObjectLength.
fn object_fits(memory: &dyn GuestMemory, c: Cipher, m: Mode, object: u64, size: u32) -> bool {
    object == 0 || size >= c.object_length(m, x64(memory))
}

/// (algorithm, &key, object, object size, secret, secret size, flags)
fn generate(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some((c, m, effective, _)) = cipher_of(ctx, args[0]) else {
        // A MAC's key is its hash object's secret.
        if let Some(Provider { alg: Alg::Mac(_), .. }) = provider(ctx, args[0]) {
            return STATUS_NOT_SUPPORTED;
        }
        return STATUS_INVALID_HANDLE;
    };
    // (&key, the object and the secret whole: a 64-bit program's may be
    // above 4 GiB with a low half of 0, no NULL.)
    let out = whole(ctx, args, 1);
    if args[6] != 0 || out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if !object_fits(memory, c, m, whole(ctx, args, 2), args[3]) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let secret = bytes_at(memory, whole(ctx, args, 4), args[5]);
    match Key::new(c, m, &secret, effective) {
        Some(key) => store_key(ctx, memory, out, key),
        None => STATUS_INVALID_PARAMETER,
    }
}

/// OTW's own opaque blob: 'OTWK', the algorithm, the mode, the effective
/// length, the CFB segment and the key (Windows' is its own too: only the
/// process that made it reads it back).
fn opaque_blob(key: &Key) -> Vec<u8> {
    let mut blob = b"OTWK".to_vec();
    blob.extend_from_slice(&dwords(&[key.cipher as u32, key.mode as u32, key.effective, key.segment, key.secret.len() as u32]));
    blob.extend_from_slice(&key.secret);
    blob
}

/// The ciphers in their order in `Cipher` (an opaque blob's numbers).
const CIPHERS: [Cipher; 16] = [
    Cipher::Aes,
    Cipher::Des,
    Cipher::Des3,
    Cipher::Des3_112,
    Cipher::Rc2,
    Cipher::Rc4,
    Cipher::ChaCha,
    Cipher::Pbkdf2,
    Cipher::Hkdf,
    Cipher::Sp800108,
    Cipher::Desx,
    Cipher::Xts,
    Cipher::Tls11,
    Cipher::Tls12,
    Cipher::Concat,
    Cipher::CapiKdf,
];

/// The key-encryption key of BCRYPT_AES_WRAP_KEY_BLOB: an AES or XTS-AES
/// key (others STATUS_INVALID_HANDLE).
fn kek(ctx: &ApiContext, handle: u32) -> Option<Key> {
    key(ctx, handle).filter(|k| matches!(k.cipher, Cipher::Aes | Cipher::Xts))
}

/// Each of the wrap's 16-byte steps through the key-encryption key's own
/// mode from a zero IV, as Windows does it: CBC (RFC 3394's AES) or CFB;
/// ECB, GCM, CCM and XTS-AES keys STATUS_INVALID_PARAMETER.
fn wrap_mode(kek: &Key) -> Option<(&Block, Mode, usize)> {
    match (kek.cipher, kek.mode) {
        (Cipher::Aes, m @ (Mode::Cbc | Mode::Cfb)) => Some((kek.block.as_ref()?, m, kek.segment.max(1) as usize)),
        _ => None,
    }
}

fn wrap_step(cipher: &Block, mode: Mode, segment: usize, block: &mut [u8; 16], decrypt: bool) {
    let mut iv = [0u8; 16];
    crate::win32::cng_crypt::run_mode(cipher, mode, segment, block, &mut iv, decrypt);
}

/// The key a BCRYPT_AES_WRAP_KEY_BLOB unwraps to; the DES ciphers take only
/// their own size (DES refused 16 bytes).
fn unwrapped_key(c: Cipher, m: Mode, secret: &[u8], effective: u32) -> Option<Key> {
    let exact = match c {
        Cipher::Des => Some(8),
        Cipher::Des3 | Cipher::Desx => Some(24),
        Cipher::Des3_112 => Some(16),
        _ => None,
    };
    if exact.is_some_and(|n| n != secret.len()) {
        return None;
    }
    Key::new(c, m, secret, effective)
}

/// BCryptImportKey of a BCRYPT_AES_WRAP_KEY_BLOB with (KEK handle, blob):
/// the status, the key; the KEK left the IV its last step took.
fn import_wrapped(ctx: &ApiContext, c: Cipher, m: Mode, effective: u32, kek_handle: u32, blob: &[u8]) -> Result<Key, u32> {
    let Some(kek) = kek(ctx, kek_handle) else {
        return Err(STATUS_INVALID_HANDLE);
    };
    if c.is_kdf() {
        return Err(STATUS_NOT_SUPPORTED);
    }
    let Some((cipher, mode, segment)) = wrap_mode(&kek) else {
        return Err(STATUS_INVALID_PARAMETER);
    };
    let Some(done) = cng_cipher::unwrap(|b| wrap_step(cipher, mode, segment, b, true), blob) else {
        return Err(STATUS_INVALID_PARAMETER);
    };
    with_key(ctx, kek_handle, |k| k.iv = done.last.to_vec());
    if done.data.is_empty() {
        return Err(STATUS_AUTH_TAG_MISMATCH);
    }
    unwrapped_key(c, m, &done.data, effective).ok_or(STATUS_INVALID_PARAMETER)
}
const MODES: [Mode; 6] = [Mode::Ecb, Mode::Cbc, Mode::Cfb, Mode::Gcm, Mode::Ccm, Mode::None];

/// (algorithm, import key, blob type, &key, object, object size, blob,
/// blob size, flags): BCRYPT_KEY_DATA_BLOB and OTW's opaque blob.
fn import(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some((c, m, effective, _)) = cipher_of(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    // (The blob's type, &key, the object and the blob whole.)
    let kind = wide_z_at(memory, whole(ctx, args, 2));
    let out = whole(ctx, args, 3);
    if out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if !object_fits(memory, c, m, whole(ctx, args, 4), args[5]) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let blob = bytes_at(memory, whole(ctx, args, 6), args[7]);
    let dword = |at: usize| blob.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let key = match kind.as_str() {
        "KeyDataBlob" => {
            let (Some(KEY_DATA_BLOB_MAGIC), Some(1), Some(size)) = (dword(0), dword(4), dword(8)) else {
                return STATUS_INVALID_PARAMETER;
            };
            let Some(secret) = blob.get(12..12 + size as usize) else {
                return STATUS_INVALID_PARAMETER;
            };
            Key::new(c, m, secret, effective)
        }
        "OpaqueKeyBlob" => {
            if blob.get(..4) != Some(b"OTWK".as_slice()) {
                return STATUS_INVALID_PARAMETER;
            }
            let fields: Vec<u32> = (0..5).filter_map(|i| dword(4 + 4 * i)).collect();
            let (Some(&cipher), Some(&mode), Some(secret)) = (
                fields.first().and_then(|&i| CIPHERS.get(i as usize)),
                fields.get(1).and_then(|&i| MODES.get(i as usize)),
                fields.get(4).and_then(|&n| blob.get(24..24 + n as usize)),
            ) else {
                return STATUS_INVALID_PARAMETER;
            };
            if cipher != c {
                return STATUS_INVALID_PARAMETER;
            }
            Key::new(cipher, mode, secret, fields[2]).map(|mut k| {
                k.segment = fields[3];
                k
            })
        }
        "Rfc3565KeyWrapBlob" => match import_wrapped(ctx, c, m, effective, args[1], &blob) {
            Ok(key) => Some(key),
            Err(status) => return status,
        },
        _ => return STATUS_NOT_SUPPORTED,
    };
    match key {
        Some(key) => store_key(ctx, memory, out, key),
        None => STATUS_INVALID_PARAMETER,
    }
}

/// (key, export key, blob type, out, out size, &size, flags)
fn export(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(key) = key(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    // (The blob's type, the buffer and &size whole.)
    let kind = wide_z_at(memory, whole(ctx, args, 2));
    let (out, size_at) = (whole(ctx, args, 3), whole(ctx, args, 5));
    if kind == "Rfc3565KeyWrapBlob" {
        return export_wrapped(ctx, memory, &key, args, out, size_at);
    }
    // The other blobs take no export key (one given is not used).
    let blob = match kind.as_str() {
        "KeyDataBlob" => {
            let mut blob = dwords(&[KEY_DATA_BLOB_MAGIC, 1, key.secret.len() as u32]);
            blob.extend_from_slice(&key.secret);
            blob
        }
        "OpaqueKeyBlob" => opaque_blob(&key),
        _ => {
            if size_at != 0 {
                let _ = memory.write_u32_at(size_at, 0);
            }
            return STATUS_NOT_SUPPORTED;
        }
    };
    if size_at == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let _ = memory.write_u32_at(size_at, blob.len() as u32);
    if out == 0 {
        return STATUS_SUCCESS;
    }
    if (args[4] as usize) < blob.len() {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let _ = memory.write_bytes_at(out, &blob);
    STATUS_SUCCESS
}

/// BCRYPT_AES_WRAP_KEY_BLOB: the key wrapped by the export key (RFC 3394
/// through the KEK's mode), its size written first; the KEK left the IV
/// its last step gave.
fn export_wrapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &Key, args: &[u32], out: u64, size_at: u64) -> u32 {
    let fail = |memory: &mut dyn GuestMemory, status: u32| {
        if size_at != 0 {
            let _ = memory.write_u32_at(size_at, 0);
        }
        status
    };
    let Some(kek) = kek(ctx, args[1]) else {
        return fail(memory, STATUS_INVALID_HANDLE);
    };
    if key.cipher.is_kdf() {
        return fail(memory, STATUS_NOT_SUPPORTED);
    }
    // A 5-byte RC4 key: STATUS_INVALID_HANDLE (OTW: any key not whole
    // 8-byte blocks).
    if key.secret.len() % 8 != 0 {
        return fail(memory, STATUS_INVALID_HANDLE);
    }
    if size_at == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let size = key.secret.len() as u32 + 8;
    let _ = memory.write_u32_at(size_at, size);
    if out == 0 {
        return STATUS_SUCCESS;
    }
    if args[4] < size {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let Some((cipher, mode, segment)) = wrap_mode(&kek) else {
        return STATUS_INVALID_PARAMETER;
    };
    let Some(done) = cng_cipher::wrap(|b| wrap_step(cipher, mode, segment, b, false), &key.secret) else {
        return STATUS_INVALID_PARAMETER;
    };
    with_key(ctx, args[1], |k| k.iv = done.last.to_vec());
    let _ = memory.write_bytes_at(out, &done.data);
    STATUS_SUCCESS
}

/// (key, &copy, object, object size, flags): its state too.
fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(key) = key(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    if !object_fits(memory, key.cipher, key.mode, whole(ctx, args, 2), args[3]) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let out = whole(ctx, args, 1);
    if out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    store_key(ctx, memory, out, key)
}

/// KDF_* parameter types.
const KDF_HASH_ALGORITHM: u32 = 0;
const KDF_TLS_PRF_LABEL: u32 = 4;
const KDF_TLS_PRF_SEED: u32 = 5;
const KDF_ALGORITHMID: u32 = 8;
const KDF_PARTYUINFO: u32 = 9;
const KDF_PARTYVINFO: u32 = 10;
const KDF_SUPPPUBINFO: u32 = 11;
const KDF_SUPPPRIVINFO: u32 = 12;
const KDF_LABEL: u32 = 13;
const KDF_CONTEXT: u32 = 14;
const KDF_SALT: u32 = 15;
const KDF_ITERATION_COUNT: u32 = 16;
const KDF_HKDF_INFO: u32 = 20;

/// A BCryptBufferDesc's buffers: (type, bytes). The descriptor, its list
/// and each buffer whole: a 64-bit program's may be above 4 GiB (#2028).
/// The SDK's x64 layouts: BCryptBufferDesc { ulVersion 0, cBuffers 4,
/// pBuffers 8 }; BCryptBuffer { cbBuffer 0, BufferType 4, pvBuffer 8 },
/// 16 bytes (12 in a 32-bit program, pvBuffer at 8 there too).
pub(crate) fn parameters(memory: &mut dyn GuestMemory, desc: u64) -> Vec<(u32, Vec<u8>)> {
    if desc == 0 {
        return Vec::new();
    }
    let ptr = u64::from(memory.ptr_size());
    let count = memory.read_u32_at(desc + 4).unwrap_or(0).min(64);
    let list = memory.read_ptr_at(desc + 8).unwrap_or(0);
    let size = 8 + ptr;
    (0..u64::from(count))
        .map(|i| {
            let at = list + i * size;
            let len = memory.read_u32_at(at).unwrap_or(0);
            let kind = memory.read_u32_at(at + 4).unwrap_or(0);
            let va = memory.read_ptr_at(at + 8).unwrap_or(0);
            (kind, bytes_at(memory, va, len))
        })
        .collect()
}

/// A hash named by a KDF parameter (UTF-16, its NUL optional; the case
/// matters).
fn hash_named(raw: &[u8]) -> Option<HashAlg> {
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    let name = String::from_utf16_lossy(&units);
    HashAlg::from_name(&name).filter(|h| h.name() == name)
}

/// (key, parameters, out, out size, &size, flags)
fn key_derivation(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(key) = key(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    if !key.cipher.is_kdf() {
        return STATUS_NOT_SUPPORTED;
    }
    // (The parameters, the buffer and &size whole.)
    let (desc, buffer, size_at) = (whole(ctx, args, 1), whole(ctx, args, 2), whole(ctx, args, 4));
    if buffer == 0 || args[3] == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let length = args[3] as usize;
    let params = parameters(memory, desc);
    let find = |kind: u32| params.iter().find(|(k, _)| *k == kind).map(|(_, v)| v.clone());
    let fail = |memory: &mut dyn GuestMemory, status: u32| {
        let _ = memory.write_u32_at(size_at, 0);
        status
    };
    let out = match key.cipher {
        Cipher::Pbkdf2 => {
            if desc == 0 {
                return STATUS_INVALID_PARAMETER;
            }
            let Some(name) = find(KDF_HASH_ALGORITHM) else {
                return fail(memory, STATUS_INVALID_PARAMETER);
            };
            let Some(hash) = hash_named(&name) else {
                return fail(memory, STATUS_NOT_SUPPORTED);
            };
            let iterations = match find(KDF_ITERATION_COUNT) {
                None => 10_000,
                Some(v) if v.len() == 8 => u64::from_le_bytes(v[..8].try_into().unwrap_or([0; 8])),
                Some(_) => return fail(memory, STATUS_INVALID_PARAMETER),
            };
            cng_kdf::pbkdf2(hash, &key.secret, &find(KDF_SALT).unwrap_or_default(), iterations.max(1), length)
        }
        Cipher::Hkdf => {
            let (Some(hash), Some(prk)) = (key.hkdf.hash, key.hkdf.prk.as_ref()) else {
                return STATUS_INVALID_PARAMETER;
            };
            match cng_kdf::hkdf_expand(hash, prk, &find(KDF_HKDF_INFO).unwrap_or_default(), length) {
                Some(out) => out,
                None => return STATUS_UNSUCCESSFUL,
            }
        }
        // The TLS PRFs: label and seed required (either may be empty);
        // TLS 1.2's hash too (SHA256, SHA384 or SHA512), TLS 1.0's is
        // MD5 and SHA1 (a hash or KDF_TLS_PRF_PROTOCOL not used).
        Cipher::Tls11 | Cipher::Tls12 => {
            let (Some(label), Some(seed)) = (find(KDF_TLS_PRF_LABEL), find(KDF_TLS_PRF_SEED)) else {
                return STATUS_INVALID_PARAMETER;
            };
            if key.cipher == Cipher::Tls11 {
                cng_kdf::tls1_prf(&key.secret, &label, &seed, length)
            } else {
                let Some(name) = find(KDF_HASH_ALGORITHM) else {
                    return STATUS_INVALID_PARAMETER;
                };
                match hash_named(&name) {
                    Some(h @ (HashAlg::Sha256 | HashAlg::Sha384 | HashAlg::Sha512)) => cng_kdf::tls12_prf(h, &key.secret, &label, &seed, length),
                    _ => return STATUS_NOT_SUPPORTED,
                }
            }
        }
        // SP 800-56A: the hash (any), AlgorithmID, PartyUInfo and PartyVInfo
        // required (OTW: Windows refused the hash alone and the rest
        // without the hash), SuppPubInfo and SuppPrivInfo optional; the
        // OtherInfo their concatenation in that order.
        Cipher::Concat => {
            let (Some(name), Some(id), Some(u), Some(v)) = (find(KDF_HASH_ALGORITHM), find(KDF_ALGORITHMID), find(KDF_PARTYUINFO), find(KDF_PARTYVINFO)) else {
                return STATUS_INVALID_PARAMETER;
            };
            let Some(hash) = hash_named(&name) else {
                return STATUS_NOT_SUPPORTED;
            };
            let other = [id, u, v, find(KDF_SUPPPUBINFO).unwrap_or_default(), find(KDF_SUPPPRIVINFO).unwrap_or_default()].concat();
            cng_kdf::concat_kdf(hash, &key.secret, &other, length)
        }
        // CryptDeriveKey's: the hash required; at most two hashes' bytes
        // (more: STATUS_INVALID_PARAMETER, the size 0).
        Cipher::CapiKdf => {
            let Some(name) = find(KDF_HASH_ALGORITHM) else {
                return STATUS_INVALID_PARAMETER;
            };
            let Some(hash) = hash_named(&name) else {
                return STATUS_NOT_SUPPORTED;
            };
            match cng_kdf::capi_kdf(hash, &key.secret, length) {
                Some(out) => out,
                None => return fail(memory, STATUS_INVALID_PARAMETER),
            }
        }
        _ => {
            let hash = match find(KDF_HASH_ALGORITHM) {
                None => HashAlg::Sha256,
                Some(name) => match hash_named(&name) {
                    Some(h) => h,
                    None => return fail(memory, STATUS_NOT_SUPPORTED),
                },
            };
            cng_kdf::sp800_108(hash, &key.secret, &find(KDF_LABEL).unwrap_or_default(), &find(KDF_CONTEXT).unwrap_or_default(), length)
        }
    };
    let _ = memory.write_bytes_at(buffer, &out);
    let _ = memory.write_u32_at(size_at, out.len() as u32);
    STATUS_SUCCESS
}

/// (HMAC provider, password, size, salt, size, iterations (two slots),
/// out, out size, flags)
fn derive_pbkdf2(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let hash = match provider(ctx, args[0]) {
        Some(Provider { alg: Alg::Hmac(h), .. }) => h,
        _ => return STATUS_INVALID_HANDLE,
    };
    // (cIterations, a ULONGLONG, is two halves here; the password, salt
    // and key buffers whole, a 64-bit program's above 4 GiB, #2094.)
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let iterations = u64::from(args[5]) | (u64::from(args[6]) << 32);
    let key = w(7);
    if iterations == 0 || args[9] != 0 || key == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let password = bytes_at(memory, w(1), args[2]);
    let salt = bytes_at(memory, w(3), args[4]);
    let out = cng_kdf::pbkdf2(hash, &password, &salt, iterations, args[8] as usize);
    let _ = memory.write_bytes_at(key, &out);
    STATUS_SUCCESS
}

#[cfg(test)]
#[path = "cng_keys_tests.rs"]
pub(crate) mod tests;
#[cfg(test)]
#[path = "cng_keys/high_tests.rs"]
mod high_tests;
