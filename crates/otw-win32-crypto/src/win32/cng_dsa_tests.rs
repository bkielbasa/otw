//! ECDSA (#2867) replayed against Windows
//! (testdata/ecdsa2867-windows.txt): its signatures verify here, the
//! statuses and sizes of the two calls and of the imports are its own, and
//! a fixed private key's blobs come out byte for byte. Each replay runs for
//! a 32-bit program and for a 64-bit one with every pointer above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/ecdsa2867-windows.txt");

/// A program of one width and the places it keeps things.
struct Program {
    ctx: ApiContext,
    m: High,
    base: u64,
}

const NAME: u64 = 0;
const OUT: u64 = 0x100;
const SIZE: u64 = 0x110;
const HASH: u64 = 0x200;
const SIGNATURE: u64 = 0x400;
const BLOB: u64 = 0x600;
const DATA: u64 = 0x900;

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Program { ctx, m: High::new(), base: if x64 { 0x8_0000_0000 } else { 0x10_0000 } };
        // The probe's hash bytes: 0xA0, 0xA1, ...
        let hash: Vec<u8> = (0..128).map(|i| 0xA0u8.wrapping_add(i)).collect();
        p.put(HASH, &hash);
        p
    }

    fn at(&self, offset: u64) -> u64 {
        self.base + offset
    }

    fn put(&mut self, offset: u64, bytes: &[u8]) {
        let at = self.at(offset);
        self.m.write_bytes_at(at, bytes).unwrap();
    }

    fn get(&mut self, offset: u64, len: u32) -> Vec<u8> {
        let at = self.at(offset);
        self.m.read_bytes_at(at, len as usize).unwrap_or_default()
    }

    fn word(&mut self, offset: u64) -> u32 {
        u32::from_le_bytes(self.get(offset, 4).try_into().unwrap_or_default())
    }

    fn wide(&mut self, offset: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(offset, &bytes);
        self.at(offset)
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let x64 = self.ctx.shared.borrow().x64;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "bcrypt.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn open(&mut self, name: &str) -> (u32, u64) {
        let name = self.wide(NAME, name);
        self.put(OUT, &[0; 8]);
        let status = self.call("BCryptOpenAlgorithmProvider", &[self.at(OUT), name, 0, 0]);
        (status, u64::from(self.word(OUT)))
    }

    fn generate(&mut self, provider: u64, bits: u32) -> (u32, u64) {
        self.put(OUT, &[0; 8]);
        let status = self.call("BCryptGenerateKeyPair", &[provider, self.at(OUT), u64::from(bits), 0]);
        (status, u64::from(self.word(OUT)))
    }

    /// `parts` numbers of `size` bytes after the magic and size.
    fn import(&mut self, provider: u64, private: bool, magic: u32, size: u32, numbers: &[u8]) -> (u32, u64) {
        let kind = self.wide(NAME, if private { "ECCPRIVATEBLOB" } else { "ECCPUBLICBLOB" });
        let blob = [&magic.to_le_bytes()[..], &size.to_le_bytes(), numbers].concat();
        self.put(BLOB, &blob);
        self.put(OUT, &[0; 8]);
        let status = self.call("BCryptImportKeyPair", &[provider, 0, kind, self.at(OUT), self.at(BLOB), blob.len() as u64, 0]);
        (status, u64::from(self.word(OUT)))
    }

    fn export(&mut self, key: u64, private: bool) -> (u32, Vec<u8>) {
        let kind = self.wide(NAME, if private { "ECCPRIVATEBLOB" } else { "ECCPUBLICBLOB" });
        self.put(SIZE, &[0; 4]);
        let status = self.call("BCryptExportKey", &[key, 0, kind, self.at(BLOB), 0x300, self.at(SIZE), 0]);
        let size = self.word(SIZE);
        (status, if status == 0 { self.get(BLOB, size) } else { Vec::new() })
    }

    /// BCryptSignHash of the hash's first `len` bytes into `room` (None: a
    /// NULL output): the status and the size said (None: not written).
    fn sign(&mut self, key: u64, len: u32, room: Option<u32>, flags: u32, padding: bool) -> (u32, Option<u32>) {
        self.put(SIZE, &0xDEADu32.to_le_bytes());
        let out = if room.is_some() { self.at(SIGNATURE) } else { 0 };
        let padding = if padding { self.at(DATA) } else { 0 };
        let status = self.call("BCryptSignHash", &[key, padding, self.at(HASH), u64::from(len), out, u64::from(room.unwrap_or(0)), self.at(SIZE), u64::from(flags)]);
        let size = self.word(SIZE);
        (status, (size != 0xDEAD).then_some(size))
    }

    fn verify(&mut self, key: u64, len: u32, size: u32, flags: u32) -> u32 {
        self.call("BCryptVerifySignature", &[key, 0, self.at(HASH), u64::from(len), self.at(SIGNATURE), u64::from(size), u64::from(flags)])
    }

    fn property(&mut self, handle: u64, name: &str) -> (u32, Vec<u8>) {
        let name = self.wide(NAME, name);
        self.put(SIZE, &[0; 4]);
        let status = self.call("BCryptGetProperty", &[handle, name, self.at(DATA), 0x200, self.at(SIZE), 0]);
        let size = self.word(SIZE);
        (status, if status == 0 { self.get(DATA, size) } else { Vec::new() })
    }
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `name=value` of a line's words.
fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|w| w.strip_prefix(name)?.strip_prefix('='))
}

fn status(line: &str) -> u32 {
    u32::from_str_radix(field(line, "st").unwrap(), 16).unwrap()
}

/// The lines of one curve's round.
fn round(curve: &str) -> impl Iterator<Item = &'static str> + '_ {
    let start = format!("curve {curve}");
    WINDOWS.lines().skip_while(move |l| *l != start).skip(1).take_while(|l| !l.starts_with("curve "))
}

fn line(curve: &str, start: &str) -> &'static str {
    round(curve).find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{curve}: {start}"))
}

/// The last word of a line, hex.
fn bytes_of(line: &str) -> Vec<u8> {
    hex(line.split_whitespace().last().unwrap())
}

const CURVES: [(&str, u32, u32); 3] = [("P256", 256, 32), ("P384", 384, 48), ("P521", 521, 66)];

/// Windows' own signatures of a fixed key, over hashes of 1 to 128 bytes,
/// verify against its public blob; the blobs of the private key, whose
/// public point is computed here, are Windows' byte for byte.
#[test]
fn windows_signatures_verify_and_its_blobs_come_out_the_same() {
    for x64 in [false, true] {
        for (curve, _, n) in CURVES {
            let mut p = Program::new(x64);
            let (opened, provider) = p.open(&format!("ECDSA_{curve}"));
            assert_eq!(opened, 0);
            let public = bytes_of(line(curve, "export fixed ECCPUBLICBLOB"));
            let private = bytes_of(line(curve, "export fixed ECCPRIVATEBLOB"));
            // The private number alone, X and Y zero.
            let mut numbers = vec![0; 3 * n as usize];
            numbers[2 * n as usize..].copy_from_slice(&private[private.len() - n as usize..]);
            let magic = |blob: &[u8]| u32::from_le_bytes(blob[..4].try_into().unwrap());
            let (imported, secret) = p.import(provider, true, magic(&private), n, &numbers);
            assert_eq!(imported, 0, "{curve}");
            assert_eq!(p.export(secret, false), (0, public.clone()), "{curve}");
            assert_eq!(p.export(secret, true), (0, private.clone()), "{curve}");
            let (imported, key) = p.import(provider, false, magic(&public), n, &public[8..]);
            assert_eq!(imported, 0, "{curve}");
            let mut verified = 0;
            let mut signing = 0;
            for l in round(curve).filter(|l| l.starts_with("sign fixed")) {
                let len: u32 = field(l, "hash").unwrap().parse().unwrap();
                if status(l) != 0 {
                    assert_eq!(p.sign(secret, len, Some(256), 0, false), (status(l), None), "{curve}: {l}");
                    continue;
                }
                signing = len;
                p.put(SIGNATURE, &bytes_of(l));
                for k in [key, secret] {
                    assert_eq!(p.verify(k, len, 2 * n, 0), 0, "{curve}: {l}");
                }
                verified += 1;
            }
            assert_eq!(verified, 10, "{curve}: every hash length the probe signed");
            assert_eq!(signing, 128);
        }
    }
}

/// The generic provider's key, its curve set afterwards, whose pair Windows
/// made: its signature verifies.
#[test]
fn a_generic_providers_windows_signature_verifies() {
    let public = bytes_of(WINDOWS.lines().find(|l| l.starts_with("export generic ECCPUBLICBLOB")).unwrap());
    let signature = bytes_of(WINDOWS.lines().find(|l| l.starts_with("sign generic")).unwrap());
    let mut p = Program::new(true);
    let (opened, provider) = p.open("ECDSA");
    assert_eq!(opened, 0);
    // ('ECS1' names the curve.)
    let (imported, key) = p.import(provider, false, 0x3153_4345, 32, &public[8..]);
    assert_eq!(imported, 0);
    p.put(SIGNATURE, &signature);
    assert_eq!(p.verify(key, 32, 64, 0), 0);
    assert_eq!(p.export(key, false), (0, public));
}

/// RFC 6979 A.2.5's P-256 signature of SHA-256("sample").
#[test]
fn the_rfc_6979_p256_signature_verifies() {
    let numbers = hex("60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299");
    let mut p = Program::new(false);
    let (_, provider) = p.open("ECDSA_P256");
    let (imported, key) = p.import(provider, false, 0x3153_4345, 32, &numbers);
    assert_eq!(imported, 0);
    p.put(HASH, &hex("af2bdbe1aa9b6ec1e2ade1d694f41fc71a831d0268e9891562113d8a62add1bf"));
    p.put(SIGNATURE, &hex("efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"));
    assert_eq!(p.verify(key, 32, 64, 0), 0);
}

/// Sizes, buffers, flags and refusals of both calls, line by line as
/// Windows answered them; what OTW signs verifies here, and no two
/// signatures of a hash are the same.
#[test]
fn signing_and_verifying_answer_as_windows() {
    for x64 in [false, true] {
        for (curve, bits, n) in CURVES {
            let mut p = Program::new(x64);
            let (_, provider) = p.open(&format!("ECDSA_{curve}"));
            let (made, key) = p.generate(provider, bits);
            assert_eq!(made, 0);
            // Before BCryptFinalizeKeyPair.
            assert_eq!(p.export(key, false).0, status(line(curve, "export unfinished")));
            assert_eq!(p.sign(key, 32, Some(256), 0, false).0, status(line(curve, "sign unfinished")));
            assert_eq!(p.verify(key, 32, 2 * n, 0), status(line(curve, "verify unfinished")));
            assert_eq!(p.call("BCryptFinalizeKeyPair", &[key, 0]), 0);
            assert_eq!(p.generate(provider, 0).0, 0);
            assert_eq!(p.generate(provider, bits - 1).0, status(line(curve, "generatebad")));
            let (_, public) = p.export(key, false);
            let magic = u32::from_le_bytes(public[..4].try_into().unwrap());
            let (_, public_key) = p.import(provider, false, magic, n, &public[8..]);

            assert_eq!(p.sign(key, 32, Some(256), 0, false), (0, Some(2 * n)));
            let first = p.get(SIGNATURE, 2 * n);
            assert_eq!(p.sign(key, 32, Some(256), 0, false), (0, Some(2 * n)));
            assert_ne!(p.get(SIGNATURE, 2 * n), first, "a nonce of its own each time");
            // Hashes of every length the probe signed: ours verify.
            for len in [1, 20, 48, 64, 66, 100, 128] {
                assert_eq!(p.sign(key, len, Some(256), 0, false), (0, Some(2 * n)), "{curve} {len}");
                assert_eq!(p.verify(public_key, len, 2 * n, 0), 0, "{curve} {len}");
            }

            let size = |l: &str| field(l, "cb").and_then(|v| u32::from_str_radix(v, 16).ok()).filter(|&v| v != 0xDEAD);
            for (tag, room, flags, padding, secret) in [
                ("sign query ", None, 0, false, key),
                ("sign query99", None, 0, false, key),
                ("sign short", Some(2 * n - 1), 0, false, key),
                ("sign exact", Some(2 * n), 0, false, key),
                ("sign flag1", Some(256), 1, false, key),
                ("sign flag2", Some(256), 2, false, key),
                ("sign flag8", Some(256), 8, false, key),
                ("sign padinfo ", Some(256), 0, true, key),
                ("sign padinfo2", Some(256), 2, true, key),
                ("sign public hash", Some(256), 0, false, public_key),
                ("sign public query", None, 0, false, public_key),
            ] {
                let l = line(curve, tag);
                assert_eq!(p.sign(secret, 32, room, flags, padding), (status(l), size(l)), "{curve}: {l}");
            }
            // NULL size and NULL hash.
            let (hash, out, at) = (p.at(HASH), p.at(SIGNATURE), p.at(SIZE));
            assert_eq!(p.call("BCryptSignHash", &[key, 0, hash, 32, out, 256, 0, 0]), status(line(curve, "sign nullpcb")));
            assert_eq!(p.call("BCryptSignHash", &[key, 0, 0, 32, out, 256, at, 0]), status(line(curve, "sign nullhash")));
            assert_eq!(p.call("BCryptVerifySignature", &[public_key, 0, 0, 32, out, u64::from(2 * n), 0]), status(line(curve, "verify nullhash")));
            assert_eq!(p.call("BCryptVerifySignature", &[public_key, 0, hash, 32, 0, u64::from(2 * n), 0]), status(line(curve, "verify nullsig")));

            assert_eq!(p.sign(key, 32, Some(256), 0, false).0, 0);
            let good = p.get(SIGNATURE, 2 * n);
            for (tag, len, size, flags) in [
                ("verify short", 32, 2 * n - 1, 0),
                ("verify long", 32, 2 * n + 1, 0),
                ("verify zero hash", 32, 0, 0),
                ("verify flag1", 32, 2 * n, 1),
                ("verify flag2", 32, 2 * n, 2),
                ("verify flag8", 32, 2 * n, 8),
                ("verify otherlen", 20, 2 * n, 0),
            ] {
                assert_eq!(p.verify(public_key, len, size, flags), status(line(curve, tag)), "{curve}: {tag}");
            }
            let mut tampered = good.clone();
            *tampered.last_mut().unwrap() ^= 1;
            for (tag, signature) in [("verify tampered", tampered), ("verify zeros", vec![0; 2 * n as usize]), ("verify ones", vec![0xFF; 2 * n as usize])] {
                p.put(SIGNATURE, &signature);
                assert_eq!(p.verify(public_key, 32, 2 * n, 0), status(line(curve, tag)), "{curve}: {tag}");
            }
        }
    }
}

/// Names, pseudo-handles, properties, the magics each family takes, and
/// what ECDSA's keys do not do.
#[test]
fn providers_keys_and_imports_answer_as_windows() {
    let mut p = Program::new(true);
    for l in WINDOWS.lines().filter(|l| l.starts_with("name ")) {
        let name = l.split_whitespace().nth(1).unwrap();
        // (ECDSA_P192 goes on to `cryptapi`'s providers: not found.)
        assert_eq!(p.open(name).0, status(l), "{l}");
    }
    // The pseudo-handles of BCRYPT_ECDSA_*_ALG_HANDLE, as the probe's
    // header has them; they make key pairs, the generic one not without a
    // curve.
    for (handle, bits) in [(0x2E1u64, 256), (0x2F1, 384), (0x301, 521), (0xF1, 256)] {
        let start = format!("pseudo {handle:x}");
        let next = |l: &&str| l.starts_with("flags open") || l.starts_with("pseudo ") && l.split_whitespace().count() == 2;
        let mut checked = 0;
        for l in WINDOWS.lines().skip_while(|l| *l != start).skip(1).take_while(|l| !next(l)) {
            let words: Vec<&str> = l.split_whitespace().collect();
            if words[..2] == ["prop", "pseudo"] && words[2] != "key" {
                let (answered, value) = p.property(handle, words[2]);
                assert_eq!(answered, status(l), "{start}: {l}");
                if answered == 0 {
                    assert_eq!(text(&value), *words.last().unwrap(), "{start}: {l}");
                }
                checked += 1;
            } else if l.starts_with("pseudo generate") {
                assert_eq!(p.generate(handle, bits).0, status(l), "{start}: {l}");
                checked += 1;
            }
        }
        assert!(checked >= 9, "{start}: {checked}");
    }
    for (curve, bits, n) in CURVES {
        let (_, provider) = p.open(&format!("ECDSA_{curve}"));
        for l in round(curve).filter(|l| l.starts_with("prop alg")) {
            let name = l.split_whitespace().nth(2).unwrap();
            let (answered, value) = p.property(provider, name);
            assert_eq!(answered, status(l), "{curve}: {l}");
            if answered == 0 {
                assert_eq!(text(&value), l.split_whitespace().last().unwrap(), "{curve}: {l}");
            }
        }
        let (_, key) = p.generate(provider, bits);
        for (tag, finalized) in [("prop unfinished", false), ("prop key", true)] {
            if finalized {
                assert_eq!(p.call("BCryptFinalizeKeyPair", &[key, 0]), 0);
            }
            for l in round(curve).filter(|l| l.starts_with(tag)) {
                let name = l.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_uppercase())).unwrap();
                let (answered, value) = p.property(key, name);
                assert_eq!(answered, status(l), "{curve}: {l}");
                if answered == 0 {
                    assert_eq!(text(&value), l.split_whitespace().last().unwrap(), "{curve}: {l}");
                }
            }
        }
        let (_, public) = p.export(key, false);
        let (_, ecdh) = p.open(&format!("ECDH_P{bits}"));
        for l in round(curve).filter(|l| l.starts_with("import ") && !l.starts_with("import private") && !l.starts_with("import public")) {
            let magic = u32::from_str_radix(field(l, "magic").unwrap(), 16).unwrap();
            let private = l.contains("magic private");
            let provider = if l.contains("on ecdh") { ecdh } else { provider };
            let mut numbers = public[8..].to_vec();
            if private {
                numbers.resize(3 * n as usize, 1);
            }
            assert_eq!(p.import(provider, private, magic, n, &numbers).0, status(l), "{curve}: {l}");
        }
        // No agreement and no encryption with ECDSA's keys.
        p.put(OUT, &[0; 8]);
        let out = p.at(OUT);
        assert_eq!(p.call("BCryptSecretAgreement", &[key, key, out, 0]), status(line(curve, "agree with")));
        let (hash, size) = (p.at(HASH), p.at(SIZE));
        assert_eq!(p.call("BCryptEncrypt", &[key, hash, 32, 0, 0, 0, out, 8, size, 0]), status(line(curve, "encrypt")));
        assert_eq!(p.call("BCryptDestroyKey", &[key]), 0);
        assert_eq!(p.sign(key, 32, Some(256), 0, false).0, 0xC000_0008, "a destroyed key");
    }
}

/// Every function Inno Setup 6.7's ECDSA.pas asks GetProcAddress for.
#[test]
fn inno_setups_nine_functions_are_all_there() {
    for name in [
        "BCryptCloseAlgorithmProvider", "BCryptDestroyKey", "BCryptExportKey", "BCryptFinalizeKeyPair", "BCryptGenerateKeyPair",
        "BCryptImportKeyPair", "BCryptOpenAlgorithmProvider", "BCryptSignHash", "BCryptVerifySignature",
    ] {
        assert!(crate::win32::arg_count("bcrypt.dll", &ImportName::ByName(name.into())).is_some(), "{name}");
    }
}
