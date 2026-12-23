//! The ciphers behind BCRYPT's symmetric keys (#1611): AES (the `aes`
//! crate rustls' provider already builds into OTW), DES and triple DES
//! (FIPS 46-3), RC2 (RFC 2268) and RC4; the block modes ECB, CBC and CFB
//! (a segment of one byte or of a block), GCM (SP 800-38D, also in
//! chained calls) and CCM (SP 800-38C); and (#1638) DESX, AES-CMAC (SP
//! 800-38B), GMAC, AES key wrap (RFC 3394) and XTS-AES (IEEE 1619).
//! `cng_keys` is the API over them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};

/// A block cipher with its key schedule.
#[derive(Clone)]
pub enum Block {
    Aes128(aes::Aes128),
    Aes192(aes::Aes192),
    Aes256(aes::Aes256),
    Des(Des),
    /// Encrypt with the first, decrypt with the second, encrypt with the third.
    Des3(Box<[Des; 3]>),
    /// DESX: the block XORed with the first whitening key, DES, XORed with
    /// the second (the key's bytes 8..16 and 16..24, as Windows takes them).
    Desx(Box<(Des, [u8; 8], [u8; 8])>),
    Rc2(Rc2),
}

impl core::fmt::Debug for Block {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Block")
    }
}

impl Block {
    /// DESX of a 24-byte key: the DES key, then the two whitening keys.
    pub fn desx(key: &[u8]) -> Self {
        let part = |at: usize| key[at..at + 8].try_into().unwrap_or([0; 8]);
        Block::Desx(Box::new((Des::new(&key[..8]), part(8), part(16))))
    }

    pub fn aes(key: &[u8]) -> Option<Self> {
        Some(match key.len() {
            16 => Block::Aes128(aes::Aes128::new(GenericArray::from_slice(key))),
            24 => Block::Aes192(aes::Aes192::new(GenericArray::from_slice(key))),
            32 => Block::Aes256(aes::Aes256::new(GenericArray::from_slice(key))),
            _ => return None,
        })
    }

    pub fn size(&self) -> usize {
        match self {
            Block::Aes128(_) | Block::Aes192(_) | Block::Aes256(_) => 16,
            _ => 8,
        }
    }

    pub fn encrypt(&self, block: &mut [u8]) {
        match self {
            Block::Aes128(c) => c.encrypt_block(GenericArray::from_mut_slice(block)),
            Block::Aes192(c) => c.encrypt_block(GenericArray::from_mut_slice(block)),
            Block::Aes256(c) => c.encrypt_block(GenericArray::from_mut_slice(block)),
            Block::Des(d) => d.crypt(block, false),
            Block::Des3(d) => {
                d[0].crypt(block, false);
                d[1].crypt(block, true);
                d[2].crypt(block, false);
            }
            Block::Desx(x) => {
                block.iter_mut().zip(&x.1).for_each(|(b, w)| *b ^= w);
                x.0.crypt(block, false);
                block.iter_mut().zip(&x.2).for_each(|(b, w)| *b ^= w);
            }
            Block::Rc2(r) => r.encrypt(block),
        }
    }

    pub fn decrypt(&self, block: &mut [u8]) {
        match self {
            Block::Aes128(c) => c.decrypt_block(GenericArray::from_mut_slice(block)),
            Block::Aes192(c) => c.decrypt_block(GenericArray::from_mut_slice(block)),
            Block::Aes256(c) => c.decrypt_block(GenericArray::from_mut_slice(block)),
            Block::Des(d) => d.crypt(block, true),
            Block::Des3(d) => {
                d[2].crypt(block, true);
                d[1].crypt(block, false);
                d[0].crypt(block, true);
            }
            Block::Desx(x) => {
                block.iter_mut().zip(&x.2).for_each(|(b, w)| *b ^= w);
                x.0.crypt(block, true);
                block.iter_mut().zip(&x.1).for_each(|(b, w)| *b ^= w);
            }
            Block::Rc2(r) => r.decrypt(block),
        }
    }
}

// ---- DES (FIPS 46-3) ----

const IP: [u8; 64] = [
    58, 50, 42, 34, 26, 18, 10, 2, 60, 52, 44, 36, 28, 20, 12, 4, 62, 54, 46, 38, 30, 22, 14, 6, 64, 56, 48, 40, 32, 24, 16, 8,
    57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3, 61, 53, 45, 37, 29, 21, 13, 5, 63, 55, 47, 39, 31, 23, 15, 7,
];
const FP: [u8; 64] = [
    40, 8, 48, 16, 56, 24, 64, 32, 39, 7, 47, 15, 55, 23, 63, 31, 38, 6, 46, 14, 54, 22, 62, 30, 37, 5, 45, 13, 53, 21, 61, 29,
    36, 4, 44, 12, 52, 20, 60, 28, 35, 3, 43, 11, 51, 19, 59, 27, 34, 2, 42, 10, 50, 18, 58, 26, 33, 1, 41, 9, 49, 17, 57, 25,
];
const E: [u8; 48] = [
    32, 1, 2, 3, 4, 5, 4, 5, 6, 7, 8, 9, 8, 9, 10, 11, 12, 13, 12, 13, 14, 15, 16, 17, 16, 17, 18, 19, 20, 21, 20, 21, 22, 23,
    24, 25, 24, 25, 26, 27, 28, 29, 28, 29, 30, 31, 32, 1,
];
const P: [u8; 32] = [16, 7, 20, 21, 29, 12, 28, 17, 1, 15, 23, 26, 5, 18, 31, 10, 2, 8, 24, 14, 32, 27, 3, 9, 19, 13, 30, 6, 22, 11, 4, 25];
const PC1: [u8; 56] = [
    57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2, 59, 51, 43, 35, 27, 19, 11, 3, 60, 52, 44, 36, 63, 55, 47, 39,
    31, 23, 15, 7, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 28, 20, 12, 4,
];
const PC2: [u8; 48] = [
    14, 17, 11, 24, 1, 5, 3, 28, 15, 6, 21, 10, 23, 19, 12, 4, 26, 8, 16, 7, 27, 20, 13, 2, 41, 52, 31, 37, 47, 55, 30, 40, 51,
    45, 33, 48, 44, 49, 39, 56, 34, 53, 46, 42, 50, 36, 29, 32,
];
const SHIFTS: [u8; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
const SBOX: [[u8; 64]; 8] = [
    [
        14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7, 0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12, 11, 9, 5, 3, 8, 4, 1, 14, 8,
        13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0, 15, 12, 8, 2, 4, 9, 1, 7, 5, 11, 3, 14, 10, 0, 6, 13,
    ],
    [
        15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10, 3, 13, 4, 7, 15, 2, 8, 14, 12, 0, 1, 10, 6, 9, 11, 5, 0, 14, 7, 11,
        10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15, 13, 8, 10, 1, 3, 15, 4, 2, 11, 6, 7, 12, 0, 5, 14, 9,
    ],
    [
        10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8, 13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5, 14, 12, 11, 15, 1, 13, 6, 4, 9,
        8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7, 1, 10, 13, 0, 6, 9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12,
    ],
    [
        7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15, 13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2, 12, 1, 10, 14, 9, 10, 6, 9, 0,
        12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4, 3, 15, 0, 6, 10, 1, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14,
    ],
    [
        2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9, 14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15, 10, 3, 9, 8, 6, 4, 2, 1, 11,
        10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14, 11, 8, 12, 7, 1, 14, 2, 13, 6, 15, 0, 9, 10, 4, 5, 3,
    ],
    [
        12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11, 10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13, 14, 0, 11, 3, 8, 9, 14, 15, 5,
        2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6, 4, 3, 2, 12, 9, 5, 15, 10, 11, 14, 1, 7, 6, 0, 8, 13,
    ],
    [
        4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1, 13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5, 12, 2, 15, 8, 6, 1, 4, 11, 13,
        12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2, 6, 11, 13, 8, 1, 4, 10, 7, 9, 5, 0, 15, 14, 2, 3, 12,
    ],
    [
        13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7, 1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6, 11, 0, 14, 9, 2, 7, 11, 4, 1,
        9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8, 2, 1, 14, 7, 4, 10, 8, 13, 15, 12, 9, 0, 3, 5, 6, 11,
    ],
];

/// `input`'s bits (of `width`, the first the most significant) in the
/// order `table` names them (1-based).
fn permute(input: u64, width: u32, table: &[u8]) -> u64 {
    table.iter().fold(0, |out, &bit| (out << 1) | ((input >> (width - u32::from(bit))) & 1))
}

/// A DES key's sixteen 48-bit round keys.
#[derive(Clone, Debug)]
pub struct Des([u64; 16]);

impl Des {
    pub fn new(key: &[u8]) -> Self {
        let key = u64::from_be_bytes(key[..8].try_into().unwrap_or([0; 8]));
        let cd = permute(key, 64, &PC1);
        let (mut c, mut d) = ((cd >> 28) as u32, (cd & 0x0FFF_FFFF) as u32);
        let mut rounds = [0u64; 16];
        for (round, &shift) in rounds.iter_mut().zip(SHIFTS.iter()) {
            c = ((c << shift) | (c >> (28 - shift))) & 0x0FFF_FFFF;
            d = ((d << shift) | (d >> (28 - shift))) & 0x0FFF_FFFF;
            *round = permute((u64::from(c) << 28) | u64::from(d), 56, &PC2);
        }
        Des(rounds)
    }

    fn crypt(&self, block: &mut [u8], decrypt: bool) {
        let bits = permute(u64::from_be_bytes(block[..8].try_into().unwrap_or([0; 8])), 64, &IP);
        let (mut l, mut r) = ((bits >> 32) as u32, bits as u32);
        for i in 0..16 {
            let k = self.0[if decrypt { 15 - i } else { i }];
            let x = permute(u64::from(r), 32, &E) ^ k;
            let s = (0..8).fold(0u64, |out, n| {
                let six = ((x >> (42 - 6 * n)) & 0x3F) as usize;
                let row = ((six & 0x20) >> 4) | (six & 1);
                let col = (six >> 1) & 0xF;
                (out << 4) | u64::from(SBOX[n][row * 16 + col])
            });
            let f = permute(s, 32, &P) as u32;
            (l, r) = (r, l ^ f);
        }
        let out = permute((u64::from(r) << 32) | u64::from(l), 64, &FP);
        block[..8].copy_from_slice(&out.to_be_bytes());
    }
}

// ---- RC2 (RFC 2268) ----

const PITABLE: [u8; 256] = [
    0xd9, 0x78, 0xf9, 0xc4, 0x19, 0xdd, 0xb5, 0xed, 0x28, 0xe9, 0xfd, 0x79, 0x4a, 0xa0, 0xd8, 0x9d, 0xc6, 0x7e, 0x37, 0x83, 0x2b,
    0x76, 0x53, 0x8e, 0x62, 0x4c, 0x64, 0x88, 0x44, 0x8b, 0xfb, 0xa2, 0x17, 0x9a, 0x59, 0xf5, 0x87, 0xb3, 0x4f, 0x13, 0x61, 0x45,
    0x6d, 0x8d, 0x09, 0x81, 0x7d, 0x32, 0xbd, 0x8f, 0x40, 0xeb, 0x86, 0xb7, 0x7b, 0x0b, 0xf0, 0x95, 0x21, 0x22, 0x5c, 0x6b, 0x4e,
    0x82, 0x54, 0xd6, 0x65, 0x93, 0xce, 0x60, 0xb2, 0x1c, 0x73, 0x56, 0xc0, 0x14, 0xa7, 0x8c, 0xf1, 0xdc, 0x12, 0x75, 0xca, 0x1f,
    0x3b, 0xbe, 0xe4, 0xd1, 0x42, 0x3d, 0xd4, 0x30, 0xa3, 0x3c, 0xb6, 0x26, 0x6f, 0xbf, 0x0e, 0xda, 0x46, 0x69, 0x07, 0x57, 0x27,
    0xf2, 0x1d, 0x9b, 0xbc, 0x94, 0x43, 0x03, 0xf8, 0x11, 0xc7, 0xf6, 0x90, 0xef, 0x3e, 0xe7, 0x06, 0xc3, 0xd5, 0x2f, 0xc8, 0x66,
    0x1e, 0xd7, 0x08, 0xe8, 0xea, 0xde, 0x80, 0x52, 0xee, 0xf7, 0x84, 0xaa, 0x72, 0xac, 0x35, 0x4d, 0x6a, 0x2a, 0x96, 0x1a, 0xd2,
    0x71, 0x5a, 0x15, 0x49, 0x74, 0x4b, 0x9f, 0xd0, 0x5e, 0x04, 0x18, 0xa4, 0xec, 0xc2, 0xe0, 0x41, 0x6e, 0x0f, 0x51, 0xcb, 0xcc,
    0x24, 0x91, 0xaf, 0x50, 0xa1, 0xf4, 0x70, 0x39, 0x99, 0x7c, 0x3a, 0x85, 0x23, 0xb8, 0xb4, 0x7a, 0xfc, 0x02, 0x36, 0x5b, 0x25,
    0x55, 0x97, 0x31, 0x2d, 0x5d, 0xfa, 0x98, 0xe3, 0x8a, 0x92, 0xae, 0x05, 0xdf, 0x29, 0x10, 0x67, 0x6c, 0xba, 0xc9, 0xd3, 0x00,
    0xe6, 0xcf, 0xe1, 0x9e, 0xa8, 0x2c, 0x63, 0x16, 0x01, 0x3f, 0x58, 0xe2, 0x89, 0xa9, 0x0d, 0x38, 0x34, 0x1b, 0xab, 0x33, 0xff,
    0xb0, 0xbb, 0x48, 0x0c, 0x5f, 0xb9, 0xb1, 0xcd, 0x2e, 0xc5, 0xf3, 0xdb, 0x47, 0xe5, 0xa5, 0x9c, 0x77, 0x0a, 0xa6, 0x20, 0x68,
    0xfe, 0x7f, 0xc1, 0xad,
];

/// An RC2 key's 64 expanded words.
#[derive(Clone, Debug)]
pub struct Rc2([u16; 64]);

impl Rc2 {
    /// `key` (1 to 128 bytes) with `effective` bits (1 to 1024).
    pub fn new(key: &[u8], effective: u32) -> Self {
        let mut l = [0u8; 128];
        let t = key.len().clamp(1, 128);
        l[..t].copy_from_slice(&key[..t]);
        for i in t..128 {
            l[i] = PITABLE[usize::from(l[i - 1].wrapping_add(l[i - t]))];
        }
        let t1 = effective.clamp(1, 1024) as usize;
        let t8 = t1.div_ceil(8);
        let tm = (0xFFu32 >> (8 * t8 - t1)) as u8;
        l[128 - t8] = PITABLE[usize::from(l[128 - t8] & tm)];
        for i in (0..128 - t8).rev() {
            l[i] = PITABLE[usize::from(l[i + 1] ^ l[i + t8])];
        }
        let mut k = [0u16; 64];
        for (i, word) in k.iter_mut().enumerate() {
            *word = u16::from_le_bytes([l[2 * i], l[2 * i + 1]]);
        }
        Rc2(k)
    }

    fn words(block: &[u8]) -> [u16; 4] {
        [0, 1, 2, 3].map(|i| u16::from_le_bytes([block[2 * i], block[2 * i + 1]]))
    }

    fn put(block: &mut [u8], r: [u16; 4]) {
        for (i, w) in r.iter().enumerate() {
            block[2 * i..2 * i + 2].copy_from_slice(&w.to_le_bytes());
        }
    }

    fn encrypt(&self, block: &mut [u8]) {
        const S: [u32; 4] = [1, 2, 3, 5];
        let k = &self.0;
        let mut r = Self::words(block);
        let mut j = 0;
        for round in 0..16 {
            for i in 0..4 {
                r[i] = r[i]
                    .wrapping_add(k[j])
                    .wrapping_add(r[(i + 3) % 4] & r[(i + 2) % 4])
                    .wrapping_add(!r[(i + 3) % 4] & r[(i + 1) % 4]);
                j += 1;
                r[i] = r[i].rotate_left(S[i]);
            }
            if round == 4 || round == 10 {
                for i in 0..4 {
                    r[i] = r[i].wrapping_add(k[usize::from(r[(i + 3) % 4] & 63)]);
                }
            }
        }
        Self::put(block, r);
    }

    fn decrypt(&self, block: &mut [u8]) {
        const S: [u32; 4] = [1, 2, 3, 5];
        let k = &self.0;
        let mut r = Self::words(block);
        let mut j = 64;
        for round in (0..16).rev() {
            for i in (0..4).rev() {
                j -= 1;
                r[i] = r[i]
                    .rotate_right(S[i])
                    .wrapping_sub(k[j])
                    .wrapping_sub(r[(i + 3) % 4] & r[(i + 2) % 4])
                    .wrapping_sub(!r[(i + 3) % 4] & r[(i + 1) % 4]);
            }
            if round == 5 || round == 11 {
                for i in (0..4).rev() {
                    r[i] = r[i].wrapping_sub(k[usize::from(r[(i + 3) % 4] & 63)]);
                }
            }
        }
        Self::put(block, r);
    }
}

// ---- RC4 ----

/// An RC4 key stream: it goes on across calls.
#[derive(Clone, Debug)]
pub struct Rc4 {
    s: Vec<u8>,
    i: u8,
    j: u8,
}

impl Rc4 {
    pub fn new(key: &[u8]) -> Self {
        let mut s: Vec<u8> = (0..=255).collect();
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len().max(1)]);
            s.swap(i, usize::from(j));
        }
        Rc4 { s, i: 0, j: 0 }
    }

    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
            *byte ^= self.s[usize::from(self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]))];
        }
    }
}

// ---- The modes ----

/// ECB, a whole number of blocks.
pub fn ecb(cipher: &Block, data: &mut [u8], decrypt: bool) {
    for block in data.chunks_exact_mut(cipher.size()) {
        if decrypt {
            cipher.decrypt(block)
        } else {
            cipher.encrypt(block)
        }
    }
}

/// CBC, a whole number of blocks; `iv` is left the last ciphertext block.
pub fn cbc(cipher: &Block, data: &mut [u8], iv: &mut [u8], decrypt: bool) {
    let size = cipher.size();
    for block in data.chunks_exact_mut(size) {
        if decrypt {
            let next: Vec<u8> = block.to_vec();
            cipher.decrypt(block);
            block.iter_mut().zip(iv.iter()).for_each(|(b, v)| *b ^= v);
            iv[..size].copy_from_slice(&next);
        } else {
            block.iter_mut().zip(iv.iter()).for_each(|(b, v)| *b ^= v);
            cipher.encrypt(block);
            iv[..size].copy_from_slice(block);
        }
    }
}

/// CFB with segments of `segment` bytes (1 or the block size), a whole
/// number of them; `iv` is left the shift register.
pub fn cfb(cipher: &Block, data: &mut [u8], iv: &mut [u8], segment: usize, decrypt: bool) {
    let size = cipher.size();
    for chunk in data.chunks_exact_mut(segment) {
        let mut stream = iv[..size].to_vec();
        cipher.encrypt(&mut stream);
        let cipher_text: Vec<u8> = if decrypt { chunk.to_vec() } else { Vec::new() };
        chunk.iter_mut().zip(stream.iter()).for_each(|(b, s)| *b ^= s);
        let fed = if decrypt { cipher_text } else { chunk.to_vec() };
        iv.copy_within(segment..size, 0);
        iv[size - segment..size].copy_from_slice(&fed);
    }
}

// ---- GCM (SP 800-38D) ----

fn gf_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 {
            z ^= v;
        }
        v = if v & 1 == 1 { (v >> 1) ^ (0xE1u128 << 120) } else { v >> 1 };
    }
    z
}

fn block128(bytes: &[u8]) -> u128 {
    let mut b = [0u8; 16];
    b[..bytes.len().min(16)].copy_from_slice(&bytes[..bytes.len().min(16)]);
    u128::from_be_bytes(b)
}

/// A GCM computation, which chained calls carry from one to the next.
#[derive(Clone, Debug)]
pub struct Gcm {
    h: u128,
    pub j0: [u8; 16],
    /// The counter block's last 32 bits, last used.
    pub counter: u32,
    /// GHASH so far.
    pub y: u128,
    pub aad_len: u64,
    pub data_len: u64,
}

impl Gcm {
    pub fn new(cipher: &Block, nonce: &[u8]) -> Self {
        let mut h = [0u8; 16];
        cipher.encrypt(&mut h);
        let h = u128::from_be_bytes(h);
        let j0 = if nonce.len() == 12 {
            let mut j = [0u8; 16];
            j[..12].copy_from_slice(nonce);
            j[15] = 1;
            j
        } else {
            let mut y = 0u128;
            for chunk in nonce.chunks(16) {
                y = gf_mul(y ^ block128(chunk), h);
            }
            y = gf_mul(y ^ u128::from((nonce.len() as u64) * 8), h);
            y.to_be_bytes()
        };
        let counter = u32::from_be_bytes([j0[12], j0[13], j0[14], j0[15]]);
        Gcm { h, j0, counter, y: 0, aad_len: 0, data_len: 0 }
    }

    /// The additional data: before any of the data.
    pub fn aad(&mut self, aad: &[u8]) {
        for chunk in aad.chunks(16) {
            self.y = gf_mul(self.y ^ block128(chunk), self.h);
        }
        self.aad_len += aad.len() as u64;
    }

    /// Encrypt or decrypt `data` in place; only the last call's may end
    /// inside a block.
    pub fn crypt(&mut self, cipher: &Block, data: &mut [u8], decrypt: bool) {
        for chunk in data.chunks_mut(16) {
            if decrypt {
                self.y = gf_mul(self.y ^ block128(chunk), self.h);
            }
            self.counter = self.counter.wrapping_add(1);
            let mut stream = self.j0;
            stream[12..].copy_from_slice(&self.counter.to_be_bytes());
            cipher.encrypt(&mut stream);
            chunk.iter_mut().zip(stream.iter()).for_each(|(b, s)| *b ^= s);
            if !decrypt {
                self.y = gf_mul(self.y ^ block128(chunk), self.h);
            }
        }
        self.data_len += data.len() as u64;
    }

    /// The full 16-byte tag.
    pub fn tag(&self, cipher: &Block) -> [u8; 16] {
        let lengths = (u128::from(self.aad_len * 8) << 64) | u128::from(self.data_len * 8);
        let s = gf_mul(self.y ^ lengths, self.h);
        let mut tag = self.j0;
        cipher.encrypt(&mut tag);
        (u128::from_be_bytes(tag) ^ s).to_be_bytes()
    }
}

// ---- CCM (SP 800-38C) ----

fn ccm_counter(nonce: &[u8], i: u64) -> [u8; 16] {
    let q = 15 - nonce.len();
    let mut a = [0u8; 16];
    a[0] = (q - 1) as u8;
    a[1..1 + nonce.len()].copy_from_slice(nonce);
    let be = i.to_be_bytes();
    a[16 - q.min(8)..].copy_from_slice(&be[8 - q.min(8)..]);
    a
}

/// The CBC-MAC of the formatted nonce, data and plaintext, `tag_len` bytes.
fn ccm_mac(cipher: &Block, nonce: &[u8], aad: &[u8], plain: &[u8], tag_len: usize) -> Vec<u8> {
    let q = 15 - nonce.len();
    let mut b0 = [0u8; 16];
    b0[0] = (if aad.is_empty() { 0 } else { 0x40 }) | ((((tag_len - 2) / 2) as u8) << 3) | (q - 1) as u8;
    b0[1..1 + nonce.len()].copy_from_slice(nonce);
    let len = (plain.len() as u64).to_be_bytes();
    b0[16 - q.min(8)..].copy_from_slice(&len[8 - q.min(8)..]);
    let mut formatted = b0.to_vec();
    if !aad.is_empty() {
        if aad.len() < 0xFF00 {
            formatted.extend_from_slice(&(aad.len() as u16).to_be_bytes());
        } else {
            formatted.extend_from_slice(&[0xFF, 0xFE]);
            formatted.extend_from_slice(&(aad.len() as u32).to_be_bytes());
        }
        formatted.extend_from_slice(aad);
        formatted.resize(formatted.len().div_ceil(16) * 16, 0);
    }
    formatted.extend_from_slice(plain);
    formatted.resize(formatted.len().div_ceil(16) * 16, 0);
    let mut x = [0u8; 16];
    for chunk in formatted.chunks(16) {
        x.iter_mut().zip(chunk).for_each(|(a, b)| *a ^= b);
        cipher.encrypt(&mut x);
    }
    x[..tag_len].to_vec()
}

fn ccm_ctr(cipher: &Block, nonce: &[u8], data: &mut [u8]) {
    for (i, chunk) in data.chunks_mut(16).enumerate() {
        let mut s = ccm_counter(nonce, i as u64 + 1);
        cipher.encrypt(&mut s);
        chunk.iter_mut().zip(s.iter()).for_each(|(b, s)| *b ^= s);
    }
}

fn ccm_tag_mask(cipher: &Block, nonce: &[u8], mac: &mut [u8]) {
    let mut s0 = ccm_counter(nonce, 0);
    cipher.encrypt(&mut s0);
    mac.iter_mut().zip(s0.iter()).for_each(|(b, s)| *b ^= s);
}

/// CCM encryption in place: the tag.
pub fn ccm_encrypt(cipher: &Block, nonce: &[u8], aad: &[u8], data: &mut [u8], tag_len: usize) -> Vec<u8> {
    let mut tag = ccm_mac(cipher, nonce, aad, data, tag_len);
    ccm_ctr(cipher, nonce, data);
    ccm_tag_mask(cipher, nonce, &mut tag);
    tag
}

/// CCM decryption in place: the tag the plaintext makes.
pub fn ccm_decrypt(cipher: &Block, nonce: &[u8], aad: &[u8], data: &mut [u8], tag_len: usize) -> Vec<u8> {
    ccm_ctr(cipher, nonce, data);
    let mut tag = ccm_mac(cipher, nonce, aad, data, tag_len);
    ccm_tag_mask(cipher, nonce, &mut tag);
    tag
}

// ---- CMAC (SP 800-38B, RFC 4493) and GMAC (SP 800-38D) ----

/// One doubling in GF(2^128) as CMAC's subkeys are made (big-endian).
fn dbl(block: &[u8; 16]) -> [u8; 16] {
    let v = u128::from_be_bytes(*block);
    ((v << 1) ^ if v >> 127 == 1 { 0x87 } else { 0 }).to_be_bytes()
}

/// An AES-CMAC being computed; it starts again after each finish.
#[derive(Clone, Debug)]
pub struct Cmac {
    cipher: Block,
    k1: [u8; 16],
    k2: [u8; 16],
    x: [u8; 16],
    /// The last block seen, not yet chained (up to 16 bytes).
    pending: Vec<u8>,
}

impl Cmac {
    pub fn new(cipher: Block) -> Self {
        let mut l = [0u8; 16];
        cipher.encrypt(&mut l);
        let k1 = dbl(&l);
        let k2 = dbl(&k1);
        Cmac { cipher, k1, k2, x: [0; 16], pending: Vec::new() }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            if self.pending.len() == 16 {
                self.x.iter_mut().zip(&self.pending).for_each(|(a, b)| *a ^= b);
                self.cipher.encrypt(&mut self.x);
                self.pending.clear();
            }
            let take = (16 - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
    }

    /// The 16-byte tag; the object starts again.
    pub fn finish(&mut self) -> [u8; 16] {
        let mut last = [0u8; 16];
        let n = self.pending.len();
        last[..n].copy_from_slice(&self.pending);
        let sub = if n == 16 {
            self.k1
        } else {
            last[n] = 0x80;
            self.k2
        };
        let mut x = self.x;
        x.iter_mut().zip(last.iter().zip(&sub)).for_each(|(a, (b, k))| *a ^= b ^ k);
        self.cipher.encrypt(&mut x);
        self.x = [0; 16];
        self.pending.clear();
        x
    }
}

/// GMAC: GCM's tag of additional data alone, under a nonce.
pub fn gmac(cipher: &Block, nonce: &[u8], data: &[u8]) -> [u8; 16] {
    let mut state = Gcm::new(cipher, nonce);
    state.aad(data);
    state.tag(cipher)
}

// ---- AES key wrap (RFC 3394) ----

const WRAP_IV: [u8; 8] = [0xA6; 8];

/// The wrapping's state after a wrap or unwrap: the result and the last
/// 16-byte block the cipher gave (wrap) or took (unwrap).
pub struct Wrapped {
    pub data: Vec<u8>,
    pub last: [u8; 16],
}

/// A key of whole 8-byte blocks wrapped (8 bytes longer), each 16-byte
/// step through `encrypt`: RFC 3394's AES-ECB, or as Windows does it the
/// key-encryption key's own mode from a zero IV. One block (an 8-byte
/// key) goes through the same six rounds.
pub fn wrap(mut encrypt: impl FnMut(&mut [u8; 16]), key: &[u8]) -> Option<Wrapped> {
    if key.len() % 8 != 0 || key.is_empty() {
        return None;
    }
    let n = key.len() / 8;
    let mut a = WRAP_IV;
    let mut last = [0u8; 16];
    let mut r: Vec<[u8; 8]> = key.chunks_exact(8).map(|c| c.try_into().unwrap_or([0; 8])).collect();
    for j in 0..6 {
        for (i, ri) in r.iter_mut().enumerate() {
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&a);
            b[8..].copy_from_slice(ri);
            encrypt(&mut b);
            last = b;
            let t = (n * j + i + 1) as u64;
            a = (u64::from_be_bytes(b[..8].try_into().unwrap_or([0; 8])) ^ t).to_be_bytes();
            ri.copy_from_slice(&b[8..]);
        }
    }
    let mut data = a.to_vec();
    r.iter().for_each(|ri| data.extend_from_slice(ri));
    Some(Wrapped { data, last })
}

/// A wrapped key (16 bytes or more, whole 8-byte blocks) unwrapped;
/// `data` empty unless its integrity check holds. None for a length that
/// is no wrapped key's.
pub fn unwrap(mut decrypt: impl FnMut(&mut [u8; 16]), blob: &[u8]) -> Option<Wrapped> {
    if blob.len() % 8 != 0 || blob.len() < 16 {
        return None;
    }
    let n = blob.len() / 8 - 1;
    let mut a: [u8; 8] = blob[..8].try_into().ok()?;
    let mut last = [0u8; 16];
    let mut r: Vec<[u8; 8]> = blob[8..].chunks_exact(8).map(|c| c.try_into().unwrap_or([0; 8])).collect();
    for j in (0..6).rev() {
        for i in (0..n).rev() {
            let t = (n * j + i + 1) as u64;
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&(u64::from_be_bytes(a) ^ t).to_be_bytes());
            b[8..].copy_from_slice(&r[i]);
            last = b;
            decrypt(&mut b);
            a.copy_from_slice(&b[..8]);
            r[i].copy_from_slice(&b[8..]);
        }
    }
    let data = if same(&a, &WRAP_IV) { r.concat() } else { Vec::new() };
    Some(Wrapped { data, last })
}

// ---- XTS-AES (IEEE 1619, SP 800-38E) ----

/// The tweak times x in GF(2^128), little-endian as IEEE 1619 has it.
fn xts_next(t: &mut [u8; 16]) {
    let v = u128::from_le_bytes(*t);
    *t = ((v << 1) ^ if v >> 127 == 1 { 0x87 } else { 0 }).to_le_bytes();
}

fn xts_block(cipher: &Block, block: &mut [u8], t: &[u8; 16], decrypt: bool) {
    block.iter_mut().zip(t).for_each(|(b, t)| *b ^= t);
    if decrypt {
        cipher.decrypt(block)
    } else {
        cipher.encrypt(block)
    }
    block.iter_mut().zip(t).for_each(|(b, t)| *b ^= t);
}

/// One data unit (16 bytes or more; a last partial block by ciphertext
/// stealing) in place, `unit` its number.
pub fn xts(data_key: &Block, tweak_key: &Block, data: &mut [u8], unit: u128, decrypt: bool) {
    let mut t = unit.to_le_bytes();
    tweak_key.encrypt(&mut t);
    let full = data.len() / 16;
    let rest = data.len() % 16;
    // With stealing, the last whole block is done after the partial one.
    let plain_blocks = if rest != 0 { full - 1 } else { full };
    for block in data[..plain_blocks * 16].chunks_exact_mut(16) {
        xts_block(data_key, block, &t, decrypt);
        xts_next(&mut t);
    }
    if rest == 0 || full == 0 {
        return;
    }
    let at = plain_blocks * 16;
    let mut later = t;
    xts_next(&mut later);
    // Encryption: the whole block with this tweak, the partial with the
    // next; decryption the other way round.
    let (first, second) = if decrypt { (later, t) } else { (t, later) };
    let mut cc: [u8; 16] = data[at..at + 16].try_into().unwrap_or([0; 16]);
    xts_block(data_key, &mut cc, &first, decrypt);
    let tail: Vec<u8> = data[at + 16..].to_vec();
    let mut pp = cc;
    pp[..rest].copy_from_slice(&tail);
    data[at + 16..].copy_from_slice(&cc[..rest]);
    xts_block(data_key, &mut pp, &second, decrypt);
    data[at..at + 16].copy_from_slice(&pp);
}

/// Whether two tags are the same, in time that does not depend on where
/// they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
#[path = "cng_cipher_tests.rs"]
pub(crate) mod tests;
