//! The cryptography a Bluetooth LE host needs to pair (the Security Manager
//! Protocol): AES-128, AES-CMAC and the SMP functions built from them.
//!
//! Byte order. `aes128` and `aes_cmac` are the plain primitives and use the
//! byte order of FIPS-197 and RFC 4493: byte 0 of the key, block and result is
//! the first byte those documents print.
//!
//! Every SMP function (`e`, `c1`, `s1`, `ah`, `f4`, `f5`, `f6`, `g2`) instead
//! takes and returns values the way SMP PDUs and HCI commands carry them:
//! little-endian, least significant byte first. The Core spec (Vol 3 Part H
//! 2.2) defines these functions on big-endian numbers, so its printed sample
//! data reads back to front compared with the arrays here; the reversal is
//! done inside. A value received in a PDU can be passed in as it is, and a
//! result can be put into a PDU or an HCI command as it is.
//!
//! Addresses. A 6-byte address is little-endian, as HCI and SMP carry it.
//! For `f5` and `f6` an address is 7 bytes: the 6 address bytes
//! (little-endian) followed by the address type at index 6 (0 public,
//! 1 random). Read as one little-endian 56-bit number that is the spec's
//! `type || address`. The helper `address7` builds it.

/// The AES S-box, computed from its definition (inverse in GF(2^8), then the
/// affine map) so that there is no hand-copied table to get wrong.
const SBOX: [u8; 256] = build_sbox();

const fn xtime(a: u8) -> u8 {
    (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 }
}

const fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    p
}

const fn build_sbox() -> [u8; 256] {
    let mut sbox = [0u8; 256];
    let mut x = 0usize;
    while x < 256 {
        // x^254 is the multiplicative inverse (and 0 maps to 0).
        let mut inv = 1u8;
        let mut i = 0;
        while i < 254 {
            inv = gmul(inv, x as u8);
            i += 1;
        }
        if x == 0 {
            inv = 0;
        }
        sbox[x] = inv
            ^ inv.rotate_left(1)
            ^ inv.rotate_left(2)
            ^ inv.rotate_left(3)
            ^ inv.rotate_left(4)
            ^ 0x63;
        x += 1;
    }
    sbox
}

/// The 11 round keys of AES-128, 16 bytes each.
fn expand_key(key: &[u8; 16]) -> [[u8; 16]; 11] {
    const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];
    let mut w = [[0u8; 4]; 44];
    for (i, word) in w.iter_mut().take(4).enumerate() {
        word.copy_from_slice(&key[i * 4..i * 4 + 4]);
    }
    for i in 4..44 {
        let mut t = w[i - 1];
        if i % 4 == 0 {
            t = [
                SBOX[t[1] as usize] ^ RCON[i / 4 - 1],
                SBOX[t[2] as usize],
                SBOX[t[3] as usize],
                SBOX[t[0] as usize],
            ];
        }
        for j in 0..4 {
            w[i][j] = w[i - 4][j] ^ t[j];
        }
    }
    let mut rk = [[0u8; 16]; 11];
    for (r, round) in rk.iter_mut().enumerate() {
        for c in 0..4 {
            round[c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
        }
    }
    rk
}

fn add_round_key(s: &mut [u8; 16], k: &[u8; 16]) {
    for (b, k) in s.iter_mut().zip(k) {
        *b ^= k;
    }
}

/// SubBytes and ShiftRows together; the state is column-major (byte r + 4c).
fn sub_shift(s: &mut [u8; 16]) {
    let old = *s;
    for c in 0..4 {
        for r in 0..4 {
            s[r + 4 * c] = SBOX[old[r + 4 * ((c + r) % 4)] as usize];
        }
    }
}

fn mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let a = [s[4 * c], s[4 * c + 1], s[4 * c + 2], s[4 * c + 3]];
        let all = a[0] ^ a[1] ^ a[2] ^ a[3];
        for r in 0..4 {
            // 2*a[r] ^ 3*a[r+1] ^ a[r+2] ^ a[r+3]
            s[4 * c + r] = a[r] ^ all ^ xtime(a[r] ^ a[(r + 1) % 4]);
        }
    }
}

/// AES-128 encryption of one block, in FIPS-197 byte order.
pub fn aes128(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let rk = expand_key(key);
    let mut s = *block;
    add_round_key(&mut s, &rk[0]);
    for round in rk.iter().take(10).skip(1) {
        sub_shift(&mut s);
        mix_columns(&mut s);
        add_round_key(&mut s, round);
    }
    sub_shift(&mut s);
    add_round_key(&mut s, &rk[10]);
    s
}

/// Doubling in GF(2^128) as CMAC's subkey generation uses it.
fn cmac_double(v: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = (v[i] << 1) | if i < 15 { v[i + 1] >> 7 } else { 0 };
    }
    if v[0] & 0x80 != 0 {
        out[15] ^= 0x87;
    }
    out
}

/// AES-CMAC (RFC 4493) of `message` under `key`, in RFC byte order.
pub fn aes_cmac(key: &[u8; 16], message: &[u8]) -> [u8; 16] {
    let k1 = cmac_double(&aes128(key, &[0; 16]));
    let k2 = cmac_double(&k1);
    let blocks = message.len().div_ceil(16).max(1);
    let complete = !message.is_empty() && message.len() % 16 == 0;
    let mut x = [0u8; 16];
    for chunk in message.chunks(16).take(blocks - 1) {
        for (x, m) in x.iter_mut().zip(chunk) {
            *x ^= m;
        }
        x = aes128(key, &x);
    }
    let tail = &message[(blocks - 1) * 16..];
    let mut last = [0u8; 16];
    last[..tail.len()].copy_from_slice(tail);
    let subkey = if complete {
        &k1
    } else {
        last[tail.len()] = 0x80;
        &k2
    };
    for i in 0..16 {
        x[i] ^= last[i] ^ subkey[i];
    }
    aes128(key, &x)
}

fn reversed16(v: &[u8; 16]) -> [u8; 16] {
    let mut out = *v;
    out.reverse();
    out
}

/// AES-CMAC with key, message and result all little-endian, as the SMP
/// functions f4, f5, f6 and g2 use it. Their messages are at most 80 bytes.
fn cmac_le(key: &[u8; 16], message_le: &[u8]) -> [u8; 16] {
    let mut msg = [0u8; 80];
    let msg = &mut msg[..message_le.len()];
    msg.copy_from_slice(message_le);
    msg.reverse();
    reversed16(&aes_cmac(&reversed16(key), msg))
}

/// Builds the 7-byte address `f5` and `f6` take: the little-endian address
/// followed by its type (0 public, 1 random).
pub fn address7(addr_type: u8, address: &[u8; 6]) -> [u8; 7] {
    let mut a = [0u8; 7];
    a[..6].copy_from_slice(address);
    a[6] = addr_type;
    a
}

/// The security function e: AES-128 of `plaintext` under `key`, both and the
/// result little-endian (what LE Encrypt and SMP use).
pub fn e(key: &[u8; 16], plaintext: &[u8; 16]) -> [u8; 16] {
    reversed16(&aes128(&reversed16(key), &reversed16(plaintext)))
}

/// Legacy pairing's confirm value c1. `preq` and `pres` are the Pairing
/// Request and Pairing Response PDUs (opcode first, as sent); `iat`/`rat` are
/// the initiator's and responder's address types (0 public, 1 random) and
/// `ia`/`ra` their little-endian addresses.
#[allow(clippy::too_many_arguments)]
pub fn c1(
    k: &[u8; 16],
    r: &[u8; 16],
    preq: &[u8; 7],
    pres: &[u8; 7],
    iat: u8,
    rat: u8,
    ia: &[u8; 6],
    ra: &[u8; 6],
) -> [u8; 16] {
    // p1 = pres || preq || rat' || iat', least significant byte first.
    let mut p1 = [0u8; 16];
    p1[0] = iat;
    p1[1] = rat;
    p1[2..9].copy_from_slice(preq);
    p1[9..16].copy_from_slice(pres);
    // p2 = padding || ia || ra.
    let mut p2 = [0u8; 16];
    p2[..6].copy_from_slice(ra);
    p2[6..12].copy_from_slice(ia);
    let mut x = *r;
    for i in 0..16 {
        x[i] ^= p1[i];
    }
    let mut x = e(k, &x);
    for i in 0..16 {
        x[i] ^= p2[i];
    }
    e(k, &x)
}

/// Legacy pairing's key generation s1: the STK from the TK `k` and the two
/// random values (only their low 8 bytes count).
pub fn s1(k: &[u8; 16], r1: &[u8; 16], r2: &[u8; 16]) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[..8].copy_from_slice(&r2[..8]);
    r[8..].copy_from_slice(&r1[..8]);
    e(k, &r)
}

/// The random address hash ah: the 24-bit hash of a resolvable private
/// address's `prand` part under the identity resolving key `irk`.
pub fn ah(irk: &[u8; 16], r: &[u8; 3]) -> [u8; 3] {
    let mut p = [0u8; 16];
    p[..3].copy_from_slice(r);
    let out = e(irk, &p);
    [out[0], out[1], out[2]]
}

/// LE Secure Connections confirm value f4. `u` and `v` are public key X
/// coordinates, `x` the key (a nonce), `z` the extra byte (0 except in
/// passkey entry).
pub fn f4(u: &[u8; 32], v: &[u8; 32], x: &[u8; 16], z: u8) -> [u8; 16] {
    let mut m = [0u8; 65];
    m[0] = z;
    m[1..33].copy_from_slice(v);
    m[33..].copy_from_slice(u);
    cmac_le(x, &m)
}

/// LE Secure Connections key generation f5: returns `(mackey, ltk)` from the
/// DHKey `w`, the nonces and the two 7-byte addresses (see `address7`).
pub fn f5(
    w: &[u8; 32],
    n1: &[u8; 16],
    n2: &[u8; 16],
    a1: &[u8; 7],
    a2: &[u8; 7],
) -> ([u8; 16], [u8; 16]) {
    // The spec's SALT, keyID "btle" and length 256, little-endian.
    const SALT: [u8; 16] = [
        0xbe, 0x83, 0x60, 0x5a, 0xdb, 0x0b, 0x37, 0x60, 0x38, 0xa5, 0xf5, 0xaa, 0x91, 0x83,
        0x88, 0x6c,
    ];
    const BTLE: [u8; 4] = [0x65, 0x6c, 0x74, 0x62];
    let t = cmac_le(&SALT, w);
    let mut m = [0u8; 53];
    m[..2].copy_from_slice(&[0x00, 0x01]);
    m[2..9].copy_from_slice(a2);
    m[9..16].copy_from_slice(a1);
    m[16..32].copy_from_slice(n2);
    m[32..48].copy_from_slice(n1);
    m[48..52].copy_from_slice(&BTLE);
    m[52] = 0;
    let mackey = cmac_le(&t, &m);
    m[52] = 1;
    let ltk = cmac_le(&t, &m);
    (mackey, ltk)
}

/// LE Secure Connections check value f6 (the DHKey check). `w` is the
/// MacKey, `io_cap` the 3 bytes AuthReq, OOB flag, IO capability as the spec
/// composes them least significant first, i.e. `[io_capability, oob, auth_req]`.
#[allow(clippy::too_many_arguments)]
pub fn f6(
    w: &[u8; 16],
    n1: &[u8; 16],
    n2: &[u8; 16],
    r: &[u8; 16],
    io_cap: &[u8; 3],
    a1: &[u8; 7],
    a2: &[u8; 7],
) -> [u8; 16] {
    let mut m = [0u8; 65];
    m[..7].copy_from_slice(a2);
    m[7..14].copy_from_slice(a1);
    m[14..17].copy_from_slice(io_cap);
    m[17..33].copy_from_slice(r);
    m[33..49].copy_from_slice(n2);
    m[49..].copy_from_slice(n1);
    cmac_le(w, &m)
}

/// LE Secure Connections numeric comparison value g2. Returns the full
/// 32-bit value; the six digits shown to the user are `g2(..) % 1_000_000`.
pub fn g2(u: &[u8; 32], v: &[u8; 32], x: &[u8; 16], y: &[u8; 16]) -> u32 {
    let mut m = [0u8; 80];
    m[..16].copy_from_slice(y);
    m[16..48].copy_from_slice(v);
    m[48..].copy_from_slice(u);
    let t = cmac_le(x, &m);
    u32::from_le_bytes([t[0], t[1], t[2], t[3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn hex(s: &str) -> Vec<u8> {
        let s: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        s.chunks(2)
            .map(|p| u8::from_str_radix(core::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }

    fn hex16(s: &str) -> [u8; 16] {
        hex(s).try_into().unwrap()
    }

    // The P-256 X coordinates and nonces of the Core spec's sample data
    // (Vol 3 Part H Appendix D), little-endian as Linux's smp.c selftest has them.
    const U: [u8; 32] = [
        0xe6, 0x9d, 0x35, 0x0e, 0x48, 0x01, 0x03, 0xcc, 0xdb, 0xfd, 0xf4, 0xac, 0x11, 0x91, 0xf4,
        0xef, 0xb9, 0xa5, 0xf9, 0xe9, 0xa7, 0x83, 0x2c, 0x5e, 0x2c, 0xbe, 0x97, 0xf2, 0xd2, 0x03,
        0xb0, 0x20,
    ];
    const V: [u8; 32] = [
        0xfd, 0xc5, 0x7f, 0xf4, 0x49, 0xdd, 0x4f, 0x6b, 0xfb, 0x7c, 0x9d, 0xf1, 0xc2, 0x9a, 0xcb,
        0x59, 0x2a, 0xe7, 0xd4, 0xee, 0xfb, 0xfc, 0x0a, 0x90, 0x9a, 0xbb, 0xf6, 0x32, 0x3d, 0x8b,
        0x18, 0x55,
    ];
    const N1: [u8; 16] = [
        0xab, 0xae, 0x2b, 0x71, 0xec, 0xb2, 0xff, 0xff, 0x3e, 0x73, 0x77, 0xd1, 0x54, 0x84, 0xcb,
        0xd5,
    ];
    const N2: [u8; 16] = [
        0xcf, 0xc4, 0x3d, 0xff, 0xf7, 0x83, 0x65, 0x21, 0x6e, 0x5f, 0xa7, 0x25, 0xcc, 0xe7, 0xe8,
        0xa6,
    ];
    const A1: [u8; 7] = [0xce, 0xbf, 0x37, 0x37, 0x12, 0x56, 0x00];
    const A2: [u8; 7] = [0xc1, 0xcf, 0x2d, 0x70, 0x13, 0xa7, 0x00];
    const MACKEY: [u8; 16] = [
        0x20, 0x6e, 0x63, 0xce, 0x20, 0x6a, 0x3f, 0xfd, 0x02, 0x4a, 0x08, 0xa1, 0x76, 0xf1, 0x65,
        0x29,
    ];

    #[test]
    fn sbox_matches_known_entries() {
        assert_eq!(SBOX[0x00], 0x63);
        assert_eq!(SBOX[0x01], 0x7c);
        assert_eq!(SBOX[0x53], 0xed);
        assert_eq!(SBOX[0xff], 0x16);
    }

    #[test]
    fn aes128_fips197_c1() {
        let key = hex16("000102030405060708090a0b0c0d0e0f");
        let pt = hex16("00112233445566778899aabbccddeeff");
        assert_eq!(aes128(&key, &pt), hex16("69c4e0d86a7b0430d8cdb78070b4c55a"));
    }

    #[test]
    fn aes128_fips197_appendix_b() {
        let key = hex16("2b7e151628aed2a6abf7158809cf4f3c");
        let pt = hex16("3243f6a8885a308d313198a2e0370734");
        assert_eq!(aes128(&key, &pt), hex16("3925841d02dc09fbdc118597196a0b32"));
    }

    const CMAC_KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const CMAC_MSG: &str = "6bc1bee22e409f96e93d7e117393172a ae2d8a571e03ac9c9eb76fac45af8e51
                            30c81c46a35ce411e5fbc1191a0a52ef f69f2445df4f9b17ad2b417be66c3710";

    #[test]
    fn cmac_rfc4493_example1_empty() {
        let mac = aes_cmac(&hex16(CMAC_KEY), &[]);
        assert_eq!(mac, hex16("bb1d6929e95937287fa37d129b756746"));
    }

    #[test]
    fn cmac_rfc4493_example2_16_bytes() {
        let mac = aes_cmac(&hex16(CMAC_KEY), &hex(CMAC_MSG)[..16]);
        assert_eq!(mac, hex16("070a16b46b4d4144f79bdd9dd04a287c"));
    }

    #[test]
    fn cmac_rfc4493_example3_40_bytes() {
        let mac = aes_cmac(&hex16(CMAC_KEY), &hex(CMAC_MSG)[..40]);
        assert_eq!(mac, hex16("dfa66747de9ae63030ca32611497c827"));
    }

    #[test]
    fn cmac_rfc4493_example4_64_bytes() {
        let mac = aes_cmac(&hex16(CMAC_KEY), &hex(CMAC_MSG));
        assert_eq!(mac, hex16("51f0bebf7e3b9d92fc49741779363cfe"));
    }

    #[test]
    fn e_reverses_around_aes() {
        let mut key = hex16("000102030405060708090a0b0c0d0e0f");
        let mut pt = hex16("00112233445566778899aabbccddeeff");
        key.reverse();
        pt.reverse();
        let mut want = hex16("69c4e0d86a7b0430d8cdb78070b4c55a");
        want.reverse();
        assert_eq!(e(&key, &pt), want);
    }

    #[test]
    fn ah_spec_sample() {
        let irk = [
            0x9b, 0x7d, 0x39, 0x0a, 0xa6, 0x10, 0x10, 0x34, 0x05, 0xad, 0xc8, 0x57, 0xa3, 0x34,
            0x02, 0xec,
        ];
        assert_eq!(ah(&irk, &[0x94, 0x81, 0x70]), [0xaa, 0xfb, 0x0d]);
    }

    #[test]
    fn c1_spec_sample() {
        let r = [
            0xe0, 0x2e, 0x70, 0xc6, 0x4e, 0x27, 0x88, 0x63, 0x0e, 0x6f, 0xad, 0x56, 0x21, 0xd5,
            0x83, 0x57,
        ];
        let preq = [0x01, 0x01, 0x00, 0x00, 0x10, 0x07, 0x07];
        let pres = [0x02, 0x03, 0x00, 0x00, 0x08, 0x00, 0x05];
        let ia = [0xa6, 0xa5, 0xa4, 0xa3, 0xa2, 0xa1];
        let ra = [0xb6, 0xb5, 0xb4, 0xb3, 0xb2, 0xb1];
        let want = [
            0x86, 0x3b, 0xf1, 0xbe, 0xc5, 0x4d, 0xa7, 0xd2, 0xea, 0x88, 0x89, 0x87, 0xef, 0x3f,
            0x1e, 0x1e,
        ];
        assert_eq!(c1(&[0; 16], &r, &preq, &pres, 1, 0, &ia, &ra), want);
    }

    #[test]
    fn s1_spec_sample() {
        let mut r1 = [0u8; 16];
        r1[..8].copy_from_slice(&[0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
        let mut r2 = [0u8; 16];
        r2[..8].copy_from_slice(&[0x00, 0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa, 0x99]);
        let want = [
            0x62, 0xa0, 0x6d, 0x79, 0xae, 0x16, 0x42, 0x5b, 0x9b, 0xf4, 0xb0, 0xe8, 0xf0, 0xe1,
            0x1f, 0x9a,
        ];
        assert_eq!(s1(&[0; 16], &r1, &r2), want);
    }

    #[test]
    fn f4_spec_sample() {
        let want = [
            0x2d, 0x87, 0x74, 0xa9, 0xbe, 0xa1, 0xed, 0xf1, 0x1c, 0xbd, 0xa9, 0x07, 0xf1, 0x16,
            0xc9, 0xf2,
        ];
        assert_eq!(f4(&U, &V, &N1, 0), want);
    }

    #[test]
    fn f5_spec_sample() {
        let w = [
            0x98, 0xa6, 0xbf, 0x73, 0xf3, 0x34, 0x8d, 0x86, 0xf1, 0x66, 0xf8, 0xb4, 0x13, 0x6b,
            0x79, 0x99, 0x9b, 0x7d, 0x39, 0x0a, 0xa6, 0x10, 0x10, 0x34, 0x05, 0xad, 0xc8, 0x57,
            0xa3, 0x34, 0x02, 0xec,
        ];
        let ltk = [
            0x38, 0x0a, 0x75, 0x94, 0xb5, 0x22, 0x05, 0x98, 0x23, 0xcd, 0xd7, 0x69, 0x11, 0x79,
            0x86, 0x69,
        ];
        assert_eq!(f5(&w, &N1, &N2, &A1, &A2), (MACKEY, ltk));
    }

    #[test]
    fn f6_spec_sample() {
        let r = [
            0xc8, 0x0f, 0x2d, 0x0c, 0xd2, 0x42, 0xda, 0x08, 0x54, 0xbb, 0x53, 0xb4, 0x3b, 0x34,
            0xa3, 0x12,
        ];
        let want = [
            0x61, 0x8f, 0x95, 0xda, 0x09, 0x0b, 0x6c, 0xd2, 0xc5, 0xe8, 0xd0, 0x9c, 0x98, 0x73,
            0xc4, 0xe3,
        ];
        assert_eq!(f6(&MACKEY, &N1, &N2, &r, &[0x02, 0x01, 0x01], &A1, &A2), want);
    }

    #[test]
    fn g2_spec_sample() {
        let val = g2(&U, &V, &N1, &N2);
        assert_eq!(val, 0x2f9e_d5ba);
        assert_eq!(val % 1_000_000, 0x2f9e_d5ba % 1_000_000);
    }

    #[test]
    fn address7_puts_type_last() {
        let a = address7(0, &[0xce, 0xbf, 0x37, 0x37, 0x12, 0x56]);
        assert_eq!(a, A1);
        assert_eq!(address7(1, &[0; 6])[6], 1);
    }
}
