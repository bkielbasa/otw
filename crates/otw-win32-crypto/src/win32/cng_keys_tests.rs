//! BCRYPT's symmetric side replayed against Windows: each test makes the
//! calls scripts/windows-oracle/bcrypt1611.c made, with the same
//! arguments, and prints its lines the probe's way; every line must be
//! one Windows 11 printed (testdata/bcrypt1611-windows-x86.txt from the
//! 32-bit probe, -x64.txt from the 64-bit one; run 51312970137 and the
//! round g run named in the notes).

use super::*;
use crate::win32::cng_cipher::tests::{hex, unhex};
use crate::win32::cryptapi::dispatch_for;
use crate::win32::nt6::testing::Sparse;

const X86: &str = include_str!("testdata/bcrypt1611-windows-x86.txt");
const X64: &str = include_str!("testdata/bcrypt1611-windows-x64.txt");

pub(crate) const GCM_P: &str = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
pub(crate) const GCM_C: &str = "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091";
const GCM_A: &str = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
const GCM_N: &str = "cafebabefacedbaddecaf888";
const GCM_T: &str = "5bc94fbc3221a5db94fae95ae7121a47";

/// The probe's calls on OTW: the lines they print.
pub(crate) struct Probe {
    pub ctx: ApiContext,
    pub mem: Sparse,
    next: u32,
    lines: Vec<String>,
    x64: bool,
    /// Round e's IV buffer for chained calls (none: 0).
    pub chain_iv_len: u32,
    chain_iv: u32,
}

impl Probe {
    pub fn new(x64: bool) -> Self {
        let mut p = Probe { ctx: ApiContext::default(), mem: Sparse::new(if x64 { 8 } else { 4 }), next: 0x10000, lines: Vec::new(), x64, chain_iv_len: 0, chain_iv: 0 };
        p.chain_iv = p.alloc(32);
        p
    }

    pub fn alloc(&mut self, n: u32) -> u32 {
        let va = self.next;
        self.next += (n.max(1) + 31) & !15;
        va
    }

    pub fn put(&mut self, bytes: &[u8]) -> u32 {
        let va = self.alloc(bytes.len() as u32);
        let _ = self.mem.write_bytes(va, bytes);
        va
    }

    pub fn fill(&mut self, n: u32, byte: u8) -> u32 {
        self.put(&vec![byte; n as usize])
    }

    pub fn wide(&mut self, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(&bytes)
    }

    pub fn dead(&mut self) -> u32 {
        self.put(&0xDEADu32.to_le_bytes())
    }

    pub fn read(&mut self, va: u32, n: u32) -> Vec<u8> {
        self.mem.read_bytes(va, n as usize).unwrap_or_default()
    }

    pub fn u32_at(&mut self, va: u32) -> u32 {
        self.mem.read_u32(va).unwrap_or(0)
    }

    pub fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch_for(&self.ctx, &mut self.mem, "bcrypt.dll", name, args).unwrap().value
    }

    pub fn emit(&mut self, line: String) {
        self.lines.push(line);
    }

    /// Every line printed must be one Windows printed.
    pub fn check(&self, at_least: usize) {
        let expected: Vec<&str> = (if self.x64 { X64 } else { X86 }).lines().collect();
        let wrong: Vec<&String> = self.lines.iter().filter(|l| !expected.contains(&l.as_str())).collect();
        assert!(wrong.is_empty(), "{} of {} lines not Windows' ({}-bit):\n{}", wrong.len(), self.lines.len(), if self.x64 { 64 } else { 32 }, wrong.iter().map(|l| l.as_str()).collect::<Vec<_>>().join("\n"));
        assert!(self.lines.len() >= at_least, "{} lines", self.lines.len());
    }

    pub fn prop1(&mut self, who: &str, h: u32, name: &str) {
        let n = self.wide(name);
        let cb = self.dead();
        let st = self.call("BCryptGetProperty", &[h, n, 0, 0, cb, 0]);
        let v = self.u32_at(cb);
        let mut line = format!("prop {who} {name} null st=0x{st:08x} cb=0x{v:x}");
        let buf = self.fill(512, 0xCC);
        let cb = self.dead();
        let st = self.call("BCryptGetProperty", &[h, n, buf, 512, cb, 0]);
        let v = self.u32_at(cb);
        line += &format!(" full st=0x{st:08x} cb=0x{v:x}");
        if st == 0 && v <= 512 {
            line += &format!(" data={}", hex(&self.read(buf, v)));
            if v > 0 {
                let cb2 = self.dead();
                let st = self.call("BCryptGetProperty", &[h, n, buf, v - 1, cb2, 0]);
                let v2 = self.u32_at(cb2);
                line += &format!(" small st=0x{st:08x} cb=0x{v2:x}");
            }
        }
        self.emit(line);
    }

    pub fn props(&mut self, who: &str, h: u32) {
        for name in [
            "ObjectLength", "BlockLength", "ChainingMode", "KeyLengths", "KeyLength", "AuthTagLength", "MessageBlockLength", "AlgorithmName",
            "KeyStrength", "BlockSizeList", "PaddingSchemes", "EffectiveKeyLength", "HashDigestLength", "HashBlockLength", "KeyObjectLength",
            "DHParameters", "Bogus",
        ] {
            self.prop1(who, h, name);
        }
    }

    pub fn mk(&mut self, tag: &str, alg: u32, key: &str) -> u32 {
        let key = unhex(key);
        let kva = self.put(&key);
        let out = self.alloc(8);
        let st = self.call("BCryptGenerateSymmetricKey", &[alg, out, 0, 0, kva, key.len() as u32, 0]);
        self.emit(format!("key {tag} len={} st=0x{st:08x}", key.len()));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    /// The probe's `run`: `cap` -1 for a NULL output.
    #[allow(clippy::too_many_arguments)]
    pub fn run(&mut self, tag: &str, decrypt: bool, k: u32, input: &str, pad: u32, iv: Option<&str>, cap: i64, flags: u32) {
        if k == 0 {
            self.emit(format!("{tag} nokey"));
            return;
        }
        let data = unhex(input);
        let inva = if data.is_empty() { 0 } else { self.put(&data) };
        let ivb = iv.map(unhex);
        let ivva = ivb.as_ref().map_or(0, |b| {
            let va = self.alloc(64);
            let _ = self.mem.write_bytes(va, b);
            va
        });
        let ivn = ivb.as_ref().map_or(0, |b| b.len() as u32);
        let out = self.fill(512, 0xCC);
        let cb = self.dead();
        let name = if decrypt { "BCryptDecrypt" } else { "BCryptEncrypt" };
        let (o, olen) = if cap < 0 { (0, 0) } else { (out, cap as u32) };
        let st = self.call(name, &[k, inva, data.len() as u32, pad, ivva, ivn, o, olen, cb, flags]);
        let v = self.u32_at(cb);
        let mut line = format!("{tag} st=0x{st:08x} cb=0x{v:x}");
        if cap >= 0 {
            let cap = cap as u32;
            let n = if st == 0 && v <= cap { v } else { cap.min(48) };
            line += &format!(" out={}", hex(&self.read(out, n)));
        }
        if iv.is_some() {
            line += &format!(" iv={}", hex(&self.read(ivva, ivn)));
        }
        self.emit(line);
    }

    pub fn setp(&mut self, tag: &str, h: u32, name: &str, value: Option<&[u8]>) {
        let n = self.wide(name);
        let (va, len) = value.map_or((0, 0), |v| (self.put(v), v.len() as u32));
        let st = self.call("BCryptSetProperty", &[h, n, va, len, 0]);
        self.emit(format!("set {tag} st=0x{st:08x}"));
    }

    pub fn setmode(&mut self, tag: &str, h: u32, mode: &str, nul: bool) {
        let mut bytes: Vec<u8> = mode.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if nul {
            bytes.extend_from_slice(&[0, 0]);
        }
        self.setp(tag, h, "ChainingMode", Some(&bytes));
    }

    fn layout(&self) -> [u32; 12] {
        // cbSize, version, nonce, cbNonce, aad, cbAad, tag, cbTag, mac,
        // cbMac, cbAAD, cbData, flags, size: the probe's "layout auth" line.
        if self.x64 { [0, 4, 8, 16, 24, 32, 40, 48, 56, 64, 68, 72] } else { [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48] }
    }

    fn info_size(&self) -> u32 {
        if self.x64 { 88 } else { 64 }
    }

    fn flags_at(&self) -> u32 {
        if self.x64 { 80 } else { 56 }
    }

    /// A BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO made as BCRYPT_INIT_AUTH_MODE_INFO does.
    fn info(&mut self, nonce: &str, aad: Option<&str>, tag: u32, version: u32, size: u32) -> (u32, u32) {
        let l = self.layout();
        let info = self.fill(self.info_size(), 0);
        let size = if size != 0 { size } else { self.info_size() };
        let _ = self.mem.write_u32(info + l[0], size);
        let _ = self.mem.write_u32(info + l[1], version);
        let nb = unhex(nonce);
        let nva = self.put(&nb);
        let _ = self.mem.write_ptr(info + l[2], u64::from(nva));
        let _ = self.mem.write_u32(info + l[3], nb.len() as u32);
        if let Some(aad) = aad {
            let ab = unhex(aad);
            let ava = self.put(&ab);
            let _ = self.mem.write_ptr(info + l[4], u64::from(ava));
            let _ = self.mem.write_u32(info + l[5], ab.len() as u32);
        }
        let t = self.fill(64, 0xCC);
        if tag != 0 {
            let _ = self.mem.write_ptr(info + l[6], u64::from(t));
        }
        let _ = self.mem.write_u32(info + l[7], tag);
        (info, t)
    }

    fn info_tail(&mut self, info: u32) -> String {
        let l = self.layout();
        let aad = self.u32_at(info + l[10]);
        let data = self.mem.read_u64(info + l[11]).unwrap_or(0);
        let flags = self.u32_at(info + self.flags_at());
        format!("cbAAD={aad} cbData={data} dwFlags=0x{flags:x}")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn auth_run(&mut self, tag: &str, decrypt: bool, k: u32, input: &str, nonce: &str, aad: Option<&str>, tagn: u32, taghex: Option<&str>, cap: i64, iv: Option<&str>, flags: u32, version: u32, size: u32) {
        let (info, t) = self.info(nonce, aad, tagn, version, size);
        if let Some(taghex) = taghex {
            let _ = self.mem.write_bytes(t, &unhex(taghex));
        }
        self.run(tag, decrypt, k, input, info, iv, cap, flags);
        let tail = self.info_tail(info);
        let tagv = hex(&self.read(t, tagn));
        self.emit(format!("{tag} tag={tagv} {tail}"));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn chained(&mut self, tag: &str, decrypt: bool, k: u32, input: &str, first: u32, second: u32, aad_each: bool, maclen: u32, taghex: Option<&str>) {
        let l = self.layout();
        let (info, t) = self.info(GCM_N, Some(GCM_A), 16, 1, 0);
        let _ = self.mem.write_bytes(t, &[0; 16]);
        if let Some(taghex) = taghex {
            let _ = self.mem.write_bytes(t, &unhex(taghex));
        }
        let mac = self.alloc(32);
        if maclen != 0 {
            let _ = self.mem.write_ptr(info + l[8], u64::from(mac));
        }
        let _ = self.mem.write_u32(info + l[9], maclen);
        let flags_at = info + self.flags_at();
        let _ = self.mem.write_u32(flags_at, 1);
        let data = unhex(input);
        let dva = self.put(&data);
        let out = self.fill(128, 0xCC);
        let sizes = [first, second, data.len() as u32 - first - second];
        let mut off = 0;
        let name = if decrypt { "BCryptDecrypt" } else { "BCryptEncrypt" };
        for (part, &size) in sizes.iter().enumerate() {
            if part == 2 {
                let f = self.u32_at(flags_at);
                let _ = self.mem.write_u32(flags_at, f & !1);
            }
            let cb = self.dead();
            let (civ, civn) = if self.chain_iv_len != 0 { (self.chain_iv, self.chain_iv_len) } else { (0, 0) };
            let st = self.call(name, &[k, dva + off, size, info, civ, civn, out + off, size, cb, 0]);
            let v = self.u32_at(cb);
            let tail = self.info_tail(info);
            let ivhex = hex(&self.read(self.chain_iv, self.chain_iv_len));
            self.emit(format!("{tag} part{part} st=0x{st:08x} cb=0x{v:x} {tail} iv={ivhex}"));
            if st != 0 {
                break;
            }
            off += size;
            if !aad_each {
                let _ = self.mem.write_ptr(info + l[4], 0);
                let _ = self.mem.write_u32(info + l[5], 0);
            }
        }
        let outv = hex(&self.read(out, off));
        let tagv = hex(&self.read(t, 16));
        self.emit(format!("{tag} out={outv} tag={tagv}"));
    }

    pub fn chain_iv_fill(&mut self, byte: u8) {
        let _ = self.mem.write_bytes(self.chain_iv, &[byte; 32]);
    }

    /// The probe's `kdf_run` with a parameter list of `buffers`.
    pub fn kdf_run(&mut self, tag: &str, k: u32, buffers: &[(u32, Vec<u8>)], outn: u32) {
        self.kdf(tag, k, Some(buffers), outn);
    }

    /// The probe's `kdf_run` with no parameter list.
    pub fn kdf_null(&mut self, tag: &str, k: u32, outn: u32) {
        self.kdf(tag, k, None, outn);
    }

    fn kdf(&mut self, tag: &str, k: u32, buffers: Option<&[(u32, Vec<u8>)]>, outn: u32) {
        if k == 0 {
            self.emit(format!("{tag} nokey"));
            return;
        }
        let ptr = if self.x64 { 8 } else { 4 };
        let desc = match buffers {
            None => 0,
            Some(list) => {
                let array = self.alloc((8 + ptr) * list.len() as u32 + 16);
                for (i, (kind, bytes)) in list.iter().enumerate() {
                    let va = self.put(bytes);
                    let at = array + i as u32 * (8 + ptr);
                    let _ = self.mem.write_u32(at, bytes.len() as u32);
                    let _ = self.mem.write_u32(at + 4, *kind);
                    let _ = self.mem.write_ptr(at + 8, u64::from(va));
                }
                let desc = self.fill(16, 0);
                let _ = self.mem.write_u32(desc + 4, list.len() as u32);
                let _ = self.mem.write_ptr(desc + 8, u64::from(array));
                desc
            }
        };
        let out = self.fill(256, 0xCC);
        let cb = self.dead();
        let st = self.call("BCryptKeyDerivation", &[k, desc, if outn != 0 { out } else { 0 }, outn, cb, 0]);
        let v = self.u32_at(cb);
        let shown = if st == 0 && v <= outn { hex(&self.read(out, v)) } else { String::new() };
        self.emit(format!("{tag} st=0x{st:08x} cb=0x{v:x} out={shown}"));
    }
}

pub(crate) fn both(test: impl Fn(&mut Probe), at_least: usize) {
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        test(&mut p);
        p.check(at_least);
    }
}

pub(crate) fn wide_bytes(text: &str, nul: bool) -> Vec<u8> {
    let mut b: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if nul {
        b.extend_from_slice(&[0, 0]);
    }
    b
}

#[test]
fn the_pseudo_handles_are_windows() {
    let handles: HashMap<&str, u32> = X86
        .lines()
        .filter_map(|l| l.strip_prefix("handle "))
        .filter_map(|l| l.split_once(" 0x"))
        .map(|(name, value)| (name, u32::from_str_radix(value, 16).unwrap()))
        .collect();
    use Cipher::*;
    let expected = [
        ("RC4", Alg::Cipher(Rc4, Mode::None)),
        ("HMAC_SHA256", Alg::Hmac(HashAlg::Sha256)),
        ("HMAC_SHA1", Alg::Hmac(HashAlg::Sha1)),
        ("3DES_ECB", Alg::Cipher(Des3, Mode::Ecb)),
        ("3DES_112_CFB", Alg::Cipher(Des3_112, Mode::Cfb)),
        ("AES_CBC", Alg::Cipher(Aes, Mode::Cbc)),
        ("AES_ECB", Alg::Cipher(Aes, Mode::Ecb)),
        ("AES_CFB", Alg::Cipher(Aes, Mode::Cfb)),
        ("AES_CCM", Alg::Cipher(Aes, Mode::Ccm)),
        ("AES_GCM", Alg::Cipher(Aes, Mode::Gcm)),
        ("DES_CBC", Alg::Cipher(Des, Mode::Cbc)),
        ("RC2_CFB", Alg::Cipher(Rc2, Mode::Cfb)),
        ("PBKDF2", Alg::Cipher(Pbkdf2, Mode::None)),
        ("SP800108_CTR_HMAC", Alg::Cipher(Sp800108, Mode::None)),
        ("HKDF", Alg::Cipher(Hkdf, Mode::None)),
        ("CHACHA20_POLY1305", Alg::Cipher(ChaCha, Mode::None)),
    ];
    for (name, alg) in expected {
        assert_eq!(pseudo(handles[name]), Some(alg), "{name}");
    }
    // The hashes' own are cryptapi's.
    assert_eq!(pseudo(handles["SHA256"]), None);
}

fn aes_open(p: &mut Probe) -> u32 {
    let name = p.wide("AES");
    let out = p.alloc(8);
    let st = p.call("BCryptOpenAlgorithmProvider", &[out, name, 0, 0]);
    p.emit(format!("open AES st=0x{st:08x}"));
    p.u32_at(out)
}

#[test]
fn aes_providers_keys_and_the_block_modes_are_windows() {
    both(
        |p| {
            let aes = aes_open(p);
            p.props("AES", aes);
            p.props("AES_GCM_H", 0x1E1);
            p.props("AES_CFB_H", 0x1C1);
            p.setmode("prov ECB", aes, "ChainingModeECB", true);
            p.prop1("AES-afterECB", aes, "ChainingMode");
            p.setmode("prov CBC nonul", aes, "ChainingModeCBC", false);
            p.prop1("AES-afterCBCnonul", aes, "ChainingMode");
            p.setmode("prov CFB", aes, "ChainingModeCFB", true);
            p.prop1("AES-afterCFB", aes, "MessageBlockLength");
            p.setmode("prov GCM", aes, "ChainingModeGCM", true);
            p.prop1("AES-afterGCM", aes, "AuthTagLength");
            p.prop1("AES-afterGCM", aes, "MessageBlockLength");
            p.setmode("prov CCM", aes, "ChainingModeCCM", true);
            p.prop1("AES-afterCCM", aes, "AuthTagLength");
            p.setmode("prov NA", aes, "ChainingModeN/A", true);
            p.setmode("prov bogus", aes, "ChainingModeXYZ", true);
            p.setmode("prov lower", aes, "chainingmodecbc", true);
            p.setmode("pseudo CBC", 0x1A1, "ChainingModeECB", true);
            p.setp("prov MBL1", aes, "MessageBlockLength", Some(&1u32.to_le_bytes()));
            p.setp("prov KeyLength", aes, "KeyLength", Some(&16u32.to_le_bytes()));
            p.setmode("prov CBC", aes, "ChainingModeCBC", true);
            p.mk("aes0", aes, "");
            p.mk("aes15", aes, "000102030405060708090a0b0c0d0e");
            p.mk("aes24", aes, "000102030405060708090a0b0c0d0e0f1011121314151617");
            p.mk("aes33", aes, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20");
            let key = [0u8; 16];
            let kva = p.put(&key);
            let obj = p.alloc(2048);
            let out = p.alloc(8);
            for (tag, alg, size, flags) in [("key objsmall", aes, 10, 0), ("key objbig", aes, 2048, 0), ("key flags1", aes, 0, 1), ("key pseudo objsmall", 0x1A1, 10, 0)] {
                let o = if tag == "key flags1" { 0 } else { obj };
                let st = p.call("BCryptGenerateSymmetricKey", &[alg, out, o, size, kva, 16, flags]);
                p.emit(format!("{tag} st=0x{st:08x}"));
            }

            let k = p.mk("aescbc", aes, "000102030405060708090a0b0c0d0e0f");
            p.props("AESkeyCBC", k);
            let iv = Some("0f0e0d0c0b0a09080706050403020100");
            let p16 = "00112233445566778899aabbccddeeff";
            let p15 = "00112233445566778899aabbccddee";
            let p32 = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
            p.run("cbc enc32", false, k, p32, 0, iv, 512, 0);
            p.run("cbc enc16a", false, k, p16, 0, iv, 512, 0);
            p.run("cbc enc15", false, k, p15, 0, iv, 512, 0);
            p.run("cbc enc15pad", false, k, p15, 0, iv, 512, 1);
            p.run("cbc enc16pad", false, k, p16, 0, iv, 512, 1);
            p.run("cbc enc0pad", false, k, "", 0, iv, 512, 1);
            p.run("cbc enc0", false, k, "", 0, iv, 512, 0);
            p.run("cbc q15", false, k, p15, 0, iv, -1, 0);
            p.run("cbc q15pad", false, k, p15, 0, iv, -1, 1);
            p.run("cbc q16pad", false, k, p16, 0, iv, -1, 1);
            p.run("cbc q32", false, k, p32, 0, iv, -1, 0);
            p.run("cbc small", false, k, p32, 0, iv, 16, 0);
            p.run("cbc smallpad", false, k, p16, 0, iv, 16, 1);
            // The key's own IV: zeros after enc16pad.
            p.run("cbc nulliv", false, k, p16, 0, None, 512, 0);
            p.run("cbc iv15", false, k, p16, 0, Some("0f0e0d0c0b0a090807060504030201"), 512, 0);
            p.run("cbc iv32", false, k, p16, 0, Some("0f0e0d0c0b0a090807060504030201000f0e0d0c0b0a09080706050403020100"), 512, 0);
            p.run("cbc flags", false, k, p16, 0, iv, 512, 0x10);
            let ct = "16628846f7334843bc7321cc796616803c8496300f84843ea35623041551f4f3";
            p.run("cbc decpad", true, k, ct, 0, iv, 512, 1);
            p.run("cbc decpad q", true, k, ct, 0, iv, -1, 1);
            p.run("cbc decpad small16", true, k, ct, 0, iv, 16, 1);
            p.run("cbc decpad small31", true, k, ct, 0, iv, 31, 1);
            p.run("cbc decnopad", true, k, ct, 0, iv, 512, 0);
            p.run("cbc decbadpad", true, k, "16628846f7334843bc7321cc796616803c8496300f84843ea35623041551f4f2", 0, iv, 512, 1);
            p.run("cbc dec15", true, k, p15, 0, iv, 512, 0);
            p.run("cbc dec0pad", true, k, "", 0, iv, 512, 1);
            // Padding bytes Windows refuses and takes, made by encrypting
            // them without padding.
            let block = Block::aes(&unhex("000102030405060708090a0b0c0d0e0f")).unwrap();
            for (tag, plain) in [
                ("cbc decpad00", [0u8; 16]),
                ("cbc decpad11", [0x11; 16]),
                ("cbc decpad0201", { let mut b = [1; 16]; b[14] = 2; b }),
                ("cbc decpad0102", { let mut b = [2; 16]; b[14] = 1; b }),
            ] {
                let mut data = plain.to_vec();
                let mut ivb = unhex(iv.unwrap());
                crate::win32::cng_cipher::cbc(&block, &mut data, &mut ivb, false);
                p.run(tag, true, k, &hex(&data), 0, iv, 512, 1);
            }
            p.setmode("key ECB", k, "ChainingModeECB", true);
            p.prop1("AESkey-afterECB", k, "ChainingMode");
            p.run("keyecb enc16", false, k, p16, 0, None, 512, 0);
            p.run("keyecb enc16iv", false, k, p16, 0, iv, 512, 0);
            p.run("keyecb enc15pad", false, k, p15, 0, None, 512, 1);
            p.setp("key MBL1 ecb", k, "MessageBlockLength", Some(&1u32.to_le_bytes()));
            p.setmode("key GCM", k, "ChainingModeGCM", true);
            p.setmode("key CFB", k, "ChainingModeCFB", true);
            p.prop1("AESkey-afterCFB", k, "MessageBlockLength");
            let p17 = "00112233445566778899aabbccddeeff00";
            p.run("keycfb enc17", false, k, p17, 0, iv, 512, 0);
            p.setp("key MBL16", k, "MessageBlockLength", Some(&16u32.to_le_bytes()));
            p.prop1("AESkey-afterMBL16", k, "MessageBlockLength");
            p.run("keycfb16 enc17", false, k, p17, 0, iv, 512, 0);
            p.run("keycfb16 enc32", false, k, p32, 0, iv, 512, 0);
            p.run("keycfb16 enc17pad", false, k, p17, 0, iv, 512, 1);
            for (tag, v, n) in [("key MBL8", 8u32, 4), ("key MBL2", 2, 4), ("key MBL0", 0, 4), ("key MBL1 2bytes", 1, 2), ("key MBL1", 1, 4)] {
                p.setp(tag, k, "MessageBlockLength", Some(&v.to_le_bytes()[..n]));
            }
            p.run("keycfb8 enc17", false, k, p17, 0, iv, 512, 0);
            p.run("keycfb8 dec17", true, k, p17, 0, iv, 512, 0);
            p.run("keycfb8 enc17pad", false, k, p17, 0, iv, 512, 1);

            // The pseudo-handles, SP 800-38A's vectors.
            let plain = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51";
            let iv38a = Some("000102030405060708090a0b0c0d0e0f");
            let k = p.mk("ecbh", 0x1B1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("ecbh enc", false, k, plain, 0, None, 512, 0);
            p.setp("ecbh MBL1", k, "MessageBlockLength", Some(&1u32.to_le_bytes()));
            p.setmode("ecbh key CBC", k, "ChainingModeCBC", true);
            let k = p.mk("cfbh", 0x1C1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.prop1("cfbhkey", k, "MessageBlockLength");
            p.run("cfbh enc", false, k, &plain[..36], 0, iv38a, 512, 0);
            p.setp("cfbh MBL16", k, "MessageBlockLength", Some(&16u32.to_le_bytes()));
            p.run("cfbh16 enc", false, k, plain, 0, iv38a, 512, 0);
            p.run("cfbh16 dec", true, k, "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b", 0, iv38a, 512, 0);
            let k = p.mk("cbch256", 0x1A1, "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
            p.run("cbch256 enc", false, k, plain, 0, iv38a, 512, 0);
            export_import_duplicate(p, k, plain, iv38a);
        },
        150,
    );
}

fn export_import_duplicate(p: &mut Probe, k: u32, plain: &str, iv: Option<&str>) {
    let kdb = p.wide("KeyDataBlob");
    let blob = p.alloc(512);
    for (tag, out, cap) in [("export kdb q", 0, 0), ("export kdb small", blob, 20), ("export kdb", blob, 512)] {
        let cb = p.dead();
        let st = p.call("BCryptExportKey", &[k, 0, kdb, out, cap, cb, 0]);
        let v = p.u32_at(cb);
        let data = if tag == "export kdb" { format!(" data={}", hex(&p.read(blob, v))) } else { String::new() };
        p.emit(format!("{tag} st=0x{st:08x} cb=0x{v:x}{data}"));
    }
    for (tag, kind) in [("export bogus", "Bogus"), ("export wrap nokey", "Rfc3565KeyWrapBlob")] {
        let kind = p.wide(kind);
        let cb = p.dead();
        let st = p.call("BCryptExportKey", &[k, 0, kind, 0, 0, cb, 0]);
        let v = p.u32_at(cb);
        p.emit(format!("{tag} st=0x{st:08x} cb=0x{v:x}"));
    }
    let blob_hex = "4b44424d01000000100000002b7e151628aed2a6abf7158809cf4f3c";
    let out = p.alloc(8);
    let import = |p: &mut Probe, tag: &str, bytes: &[u8], len: u32| {
        let va = p.put(bytes);
        let st = p.call("BCryptImportKey", &[0x1B1, 0, kdb, out, 0, 0, va, len, 0]);
        p.emit(format!("{tag} st=0x{st:08x}"));
        if st == 0 { p.u32_at(out) } else { 0 }
    };
    let mut b = unhex(blob_hex);
    b.extend_from_slice(&[0; 8]);
    let n = 28;
    let k2 = import(p, "import kdb", &b, n);
    p.run("import kdb enc", false, k2, &plain[..32], 0, None, 512, 0);
    import(p, "import kdb short", &b, n - 1);
    b[4] = 2;
    import(p, "import kdb ver2", &b, n);
    b[4] = 1;
    b[0] = b'X';
    import(p, "import kdb magic", &b, n);
    b[0] = b'K';
    b[8] = 15;
    import(p, "import kdb 15", &b, n - 1);
    b[8] = 16;
    import(p, "import kdb long", &b, n + 4);
    // OTW's opaque blob goes back into a key (its size is OTW's).
    let opaque = p.wide("OpaqueKeyBlob");
    let cb = p.dead();
    let ob = p.alloc(1024);
    assert_eq!(p.call("BCryptExportKey", &[k, 0, opaque, ob, 1024, cb, 0]), 0);
    let on = p.u32_at(cb);
    assert_eq!(p.call("BCryptImportKey", &[0x1A1, 0, opaque, out, 0, 0, ob, on, 0]), 0);
    p.emit("import opaque st=0x00000000".into());
    let k3 = p.u32_at(out);
    p.run("import opaque enc", false, k3, plain, 0, iv, 512, 0);
    let st = p.call("BCryptDuplicateKey", &[k, out, 0, 0, 0]);
    p.emit(format!("dup st=0x{st:08x}"));
    let k4 = p.u32_at(out);
    p.run("dup enc", false, k4, plain, 0, iv, 512, 0);
    let st = p.call("BCryptDestroyKey", &[k4]);
    p.emit(format!("destroy dup st=0x{st:08x}"));
    let obj = p.alloc(16);
    let st = p.call("BCryptDuplicateKey", &[k, out, obj, 4, 0]);
    p.emit(format!("dup objsmall st=0x{st:08x}"));
    let st = p.call("BCryptDestroyKey", &[k]);
    p.emit(format!("destroy st=0x{st:08x}"));
    let st = p.call("BCryptDestroyKey", &[0]);
    p.emit(format!("destroy null st=0x{st:08x}"));
    let cb = p.dead();
    let st = p.call("BCryptEncrypt", &[0, obj, 16, 0, 0, 0, obj, 16, cb, 0]);
    p.emit(format!("encrypt nullkey st=0x{st:08x}"));
}

#[test]
fn gcm_and_ccm_are_windows() {
    both(
        |p| {
            let k = p.mk("gcm0", 0x1E1, "00000000000000000000000000000000");
            p.props("AESkeyGCM", k);
            let z = "000000000000000000000000";
            p.auth_run("gcm tc2", false, k, "00000000000000000000000000000000", z, None, 16, None, 512, None, 0, 1, 0);
            p.auth_run("gcm tc1", false, k, "", z, None, 16, None, 512, None, 0, 1, 0);
            let k = p.mk("gcm", 0x1E1, "feffe9928665731c6d6a8f9467308308");
            let a = Some(GCM_A);
            p.auth_run("gcm tc4", false, k, GCM_P, GCM_N, a, 16, None, 512, None, 0, 1, 0);
            p.auth_run("gcm tc4 q", false, k, GCM_P, GCM_N, a, 16, None, -1, None, 0, 1, 0);
            p.auth_run("gcm tc4 small", false, k, GCM_P, GCM_N, a, 16, None, 32, None, 0, 1, 0);
            for (tag, n) in [("gcm tc4 tag12", 12), ("gcm tc4 tag4", 4), ("gcm tc4 tag11", 11), ("gcm tc4 tag17", 17), ("gcm tc4 tag0", 0)] {
                p.auth_run(tag, false, k, GCM_P, GCM_N, a, n, None, 512, None, 0, 1, 0);
            }
            p.auth_run("gcm tc4 nonce8", false, k, GCM_P, "cafebabefacedbad", a, 16, None, 512, None, 0, 1, 0);
            p.auth_run("gcm tc4 nonce16", false, k, GCM_P, "cafebabefacedbaddecaf88800000000", a, 16, None, 512, None, 0, 1, 0);
            p.auth_run("gcm tc4 iv", false, k, GCM_P, GCM_N, a, 16, None, 512, Some("00000000000000000000000000000000"), 0, 1, 0);
            p.auth_run("gcm tc4 pad", false, k, GCM_P, GCM_N, a, 16, None, 512, None, 1, 1, 0);
            p.auth_run("gcm tc4 ver2", false, k, GCM_P, GCM_N, a, 16, None, 512, None, 0, 2, 0);
            p.auth_run("gcm tc4 size8", false, k, GCM_P, GCM_N, a, 16, None, 512, None, 0, 1, 8);
            p.run("gcm noinfo", false, k, GCM_P, 0, None, 512, 0);
            p.auth_run("gcm dec", true, k, GCM_C, GCM_N, a, 16, Some(GCM_T), 512, None, 0, 1, 0);
            p.auth_run("gcm dec q", true, k, GCM_C, GCM_N, a, 16, Some(GCM_T), -1, None, 0, 1, 0);
            p.auth_run("gcm dec badtag", true, k, GCM_C, GCM_N, a, 16, Some("5bc94fbc3221a5db94fae95ae7121a48"), 512, None, 0, 1, 0);
            p.auth_run("gcm dec tag12", true, k, GCM_C, GCM_N, a, 12, Some("5bc94fbc3221a5db94fae95a"), 512, None, 0, 1, 0);
            p.auth_run("gcm dec badtag12", true, k, GCM_C, GCM_N, a, 12, Some("5bc94fbc3221a5db94fae95b"), 512, None, 0, 1, 0);
            // Chained calls given no IV buffer: refused.
            p.chained("gcm chain 16+32", false, k, GCM_P, 16, 32, false, 16, None);
            p.chained("gcm chain mac0", false, k, GCM_P, 16, 32, false, 0, None);
            p.setp("gcm key AuthTagLength", k, "AuthTagLength", Some(&12u32.to_le_bytes()));
            let k = p.mk("gcm256", 0x1E1, "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
            p.auth_run("gcm tc16", false, k, GCM_P, GCM_N, a, 16, None, 512, None, 0, 1, 0);

            let k = p.mk("ccm", 0x1D1, "404142434445464748494a4b4c4d4e4f");
            p.props("AESkeyCCM", k);
            let ccm_p = "202122232425262728292a2b2c2d2e2f";
            let ccm_a = Some("000102030405060708090a0b0c0d0e0f");
            p.auth_run("ccm ex1", false, k, "20212223", "10111213141516", Some("0001020304050607"), 4, None, 512, None, 0, 1, 0);
            p.auth_run("ccm ex2", false, k, ccm_p, "1011121314151617", ccm_a, 6, None, 512, None, 0, 1, 0);
            p.auth_run("ccm ex2 tag5", false, k, ccm_p, "1011121314151617", ccm_a, 5, None, 512, None, 0, 1, 0);
            p.auth_run("ccm ex2 nonce6", false, k, ccm_p, "101112131415", ccm_a, 6, None, 512, None, 0, 1, 0);
            p.auth_run("ccm ex2 nonce13", false, k, ccm_p, "101112131415161718191a1b1c", ccm_a, 6, None, 512, None, 0, 1, 0);
            p.auth_run("ccm ex2 nonce14", false, k, ccm_p, "101112131415161718191a1b1c1d", ccm_a, 6, None, 512, None, 0, 1, 0);
            let ccm_c = "d2a1f0e051ea5f62081a7792073d593d";
            p.auth_run("ccm ex2 dec", true, k, ccm_c, "1011121314151617", ccm_a, 6, Some("1fc64fbfaccd"), 512, None, 0, 1, 0);
            p.auth_run("ccm ex2 decbad", true, k, ccm_c, "1011121314151617", ccm_a, 6, Some("1fc64fbfacce"), 512, None, 0, 1, 0);
        },
        100,
    );
}

#[test]
fn gcm_chained_calls_are_windows() {
    both(
        |p| {
            let k = p.mk("e gcm", 0x1E1, "feffe9928665731c6d6a8f9467308308");
            p.chain_iv_len = 16;
            for (tag, decrypt, input, first, second, each, mac, tagv, fill) in [
                ("e chain 16+32", false, GCM_P, 16, 32, false, 16, None, 0u8),
                ("e chain each", false, GCM_P, 16, 32, true, 16, None, 0),
                ("e chain 16+20", false, GCM_P, 16, 20, false, 16, None, 0),
                ("e chain 0+16", false, GCM_P, 0, 16, false, 16, None, 0),
                ("e chain 60+0", false, GCM_P, 60, 0, false, 16, None, 0),
                ("e chain mac0", false, GCM_P, 16, 32, false, 0, None, 0),
                ("e chain mac8", false, GCM_P, 16, 32, false, 8, None, 0),
                ("e chain mac32", false, GCM_P, 16, 32, false, 32, None, 0),
                ("e chain ivAB", false, GCM_P, 16, 32, false, 16, None, 0xAB),
                ("e chain dec", true, GCM_C, 16, 32, false, 16, Some(GCM_T), 0),
                ("e chain decbad", true, GCM_C, 16, 32, false, 16, Some("5bc94fbc3221a5db94fae95ae7121a48"), 0),
            ] {
                p.chain_iv_fill(fill);
                p.chained(tag, decrypt, k, input, first, second, each, mac, tagv);
            }
            p.chain_iv_len = 12;
            p.chain_iv_fill(0);
            p.chained("e chain iv12", false, k, GCM_P, 16, 32, false, 16, None);
            p.chain_iv_len = 32;
            p.chain_iv_fill(0);
            p.chained("e chain iv32", false, k, GCM_P, 16, 32, false, 16, None);
            p.chain_iv_len = 0;
            // CCM has no chained calls.
            let k = p.mk("e ccm", 0x1D1, "404142434445464748494a4b4c4d4e4f");
            let (info, _) = p.info("1011121314151617", Some("000102030405060708090a0b0c0d0e0f"), 6, 1, 0);
            let l = p.layout();
            let mac = p.alloc(16);
            let _ = p.mem.write_ptr(info + l[8], u64::from(mac));
            let _ = p.mem.write_u32(info + l[9], 16);
            let flags_at = info + p.flags_at();
            let _ = p.mem.write_u32(flags_at, 1);
            let data = p.put(&unhex("202122232425262728292a2b2c2d2e2f"));
            let iv = p.alloc(16);
            let out = p.alloc(16);
            let cb = p.dead();
            let st = p.call("BCryptEncrypt", &[k, data, 16, info, iv, 16, out, 16, cb, 0]);
            let v = p.u32_at(cb);
            p.emit(format!("e ccm chain st=0x{st:08x} cb=0x{v:x}"));
            // ChaCha20-Poly1305: RFC 8439 2.8.2.
            let k = p.mk("e chacha", 0x3A1, "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
            let plain = hex(b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.");
            let n = "070000004041424344454647";
            let aad = Some("50515253c0c1c2c3c4c5c6c7");
            p.auth_run("e chacha enc", false, k, &plain, n, aad, 16, None, 512, None, 0, 1, 0);
            p.auth_run("e chacha nonce8", false, k, &plain, "4041424344454647", aad, 16, None, 512, None, 0, 1, 0);
            p.auth_run("e chacha tag12", false, k, &plain, n, aad, 12, None, 512, None, 0, 1, 0);
            p.auth_run("e chacha q", false, k, &plain, n, aad, 16, None, -1, None, 0, 1, 0);
            let ct = "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116";
            p.auth_run("e chacha decbad", true, k, ct, n, aad, 16, Some("1ae10b594f09e26a7e902ecbd0600692"), 512, None, 0, 1, 0);
            p.mk("e chacha16", 0x3A1, "808182838485868788898a8b8c8d8e8f");
        },
        60,
    );
}

#[test]
fn des_3des_rc2_and_rc4_are_windows() {
    both(
        |p| {
            for name in ["3DES", "3DES_112", "DES", "RC2", "RC4", "ChaCha20_Poly1305"] {
                let w = p.wide(name);
                let out = p.alloc(8);
                let st = p.call("BCryptOpenAlgorithmProvider", &[out, w, 0, 0]);
                p.emit(format!("open {name} st=0x{st:08x}"));
                if st == 0 {
                    let h = p.u32_at(out);
                    p.props(name, h);
                }
            }
            p.props("CHACHA_H", 0x3A1);
            let k = p.mk("des", 0x201, "133457799bbcdff1");
            p.run("des enc", false, k, "0123456789abcdef", 0, None, 512, 0);
            p.run("des enc7pad", false, k, "0123456789abcd", 0, None, 512, 1);
            p.mk("des7", 0x201, "133457799bbcdf");
            p.mk("des16", 0x201, "133457799bbcdff1133457799bbcdff1");
            let k3 = "0123456789abcdef23456789abcdef01456789abcdef0123";
            let fox = "54686520717566636b2062726f776e20666f78206a756d70";
            let k = p.mk("3des", 0x151, k3);
            p.run("3des enc24", false, k, fox, 0, None, 512, 0);
            let k = p.mk("3des16", 0x151, &k3[..32]);
            p.run("3des16 enc", false, k, &fox[..32], 0, None, 512, 0);
            let k = p.mk("3des112", 0x181, &k3[..32]);
            p.run("3des112 enc", false, k, &fox[..32], 0, None, 512, 0);
            p.mk("3des112_24", 0x181, k3);
            let k = p.mk("3descbc", 0x141, k3);
            p.props("3DESkeyCBC", k);
            p.run("3descbc enc", false, k, fox, 0, Some("1234567890abcdef"), 512, 0);
            p.run("3descbc enc5pad", false, k, "5468652071", 0, Some("1234567890abcdef"), 512, 1);
            let k = p.mk("3descfb", 0x161, k3);
            p.prop1("3descfbkey", k, "MessageBlockLength");
            p.run("3descfb enc", false, k, &fox[..18], 0, Some("1234567890abcdef"), 512, 0);
            p.setp("3descfb MBL8", k, "MessageBlockLength", Some(&8u32.to_le_bytes()));
            p.run("3descfb8 enc", false, k, &fox[..32], 0, Some("1234567890abcdef"), 512, 0);
            let k = p.mk("rc2", 0x261, "88bca90e90875a7f0f79c384627bafb2");
            p.props("RC2key", k);
            p.run("rc2 enc", false, k, "0000000000000000", 0, None, 512, 0);
            p.setp("rc2 EKL128", k, "EffectiveKeyLength", Some(&128u32.to_le_bytes()));
            p.run("rc2 enc128", false, k, "0000000000000000", 0, None, 512, 0);
            let k = p.mk("rc2b", 0x261, "3000000000000000");
            p.setp("rc2b EKL64", k, "EffectiveKeyLength", Some(&64u32.to_le_bytes()));
            p.run("rc2b enc", false, k, "1000000000000001", 0, None, 512, 0);
            let k = p.mk("rc2c", 0x261, "ffffffffffffffff");
            p.setp("rc2c EKL64", k, "EffectiveKeyLength", Some(&64u32.to_le_bytes()));
            p.run("rc2c enc", false, k, "ffffffffffffffff", 0, None, 512, 0);
            for (tag, v) in [("rc2c EKL40", 40u32), ("rc2c EKL0", 0), ("rc2c EKL1025", 1025)] {
                p.setp(tag, k, "EffectiveKeyLength", Some(&v.to_le_bytes()));
            }
            p.mk("rc2d", 0x261, "88");
            p.mk("rc2e", 0x261, "8888888888");
            let k = p.mk("rc4", 0x71, "4b6579");
            p.props("RC4key", k);
            let text = "506c61696e74657874";
            p.run("rc4 enc", false, k, text, 0, None, 512, 0);
            p.run("rc4 enc again", false, k, text, 0, None, 512, 0);
            p.run("rc4 enc pad", false, k, text, 0, None, 512, 1);
            p.run("rc4 enc iv", false, k, text, 0, Some("00"), 512, 0);
            p.run("rc4 q", false, k, text, 0, None, -1, 0);
            p.mk("rc4_0", 0x71, "");
            p.mk("rc4_1", 0x71, "4b");
            p.mk("rc4_300", 0x71, &"4b6579".repeat(91));
        },
        150,
    );
}

#[test]
fn hmac_hash_objects_are_windows() {
    both(
        |p| {
            let key = p.put(&[0x0B; 20]);
            let data = p.put(b"Hi There");
            let out = p.alloc(64);
            for (tag, h, k, kn, n) in [
                ("hmac sha256", 0xB1, key, 20, 32),
                ("hmac sha256 short", 0xB1, key, 20, 16),
                ("hmac sha512", 0xD1, key, 20, 64),
                ("hmac sha1", 0xA1, key, 20, 20),
                ("hmac md5", 0x91, key, 16, 16),
                ("hmac sha256 nokey", 0xB1, 0, 0, 32),
                ("hash sha256 withkey", 0x41, key, 20, 32),
            ] {
                let st = p.call("BCryptHash", &[h, k, kn, data, 8, out, n]);
                let shown = if st == 0 { format!(" out={}", hex(&p.read(out, n))) } else { String::new() };
                p.emit(format!("{tag} st=0x{st:08x}{shown}"));
            }
            let long = p.put(&[0xAA; 131]);
            let text = b"Test Using Larger Than Block-Size Key - Hash Key First";
            let tva = p.put(text);
            let st = p.call("BCryptHash", &[0xB1, long, 131, tva, text.len() as u32, out, 32]);
            let shown = hex(&p.read(out, 32));
            p.emit(format!("hmac sha256 longkey st=0x{st:08x} out={shown}"));
            let hva = p.alloc(8);
            let st = p.call("BCryptCreateHash", &[0xB1, hva, 0, 0, key, 20, REUSABLE_FLAG]);
            p.emit(format!("hmac create reusable st=0x{st:08x}"));
            let h = p.u32_at(hva);
            p.call("BCryptHashData", &[h, data, 8, 0]);
            let st = p.call("BCryptFinishHash", &[h, out, 32, 0]);
            let shown = hex(&p.read(out, 32));
            p.emit(format!("hmac finish1 st=0x{st:08x} out={shown}"));
            let st = p.call("BCryptHashData", &[h, data, 8, 0]);
            p.emit(format!("hmac again st=0x{st:08x}"));
            let st = p.call("BCryptFinishHash", &[h, out, 32, 0]);
            let shown = hex(&p.read(out, 32));
            p.emit(format!("hmac finish2 st=0x{st:08x} out={shown}"));
            let st = p.call("BCryptCreateHash", &[0xB1, hva, 0, 0, key, 20, 0]);
            p.emit(format!("hmac create st=0x{st:08x}"));
            let h = p.u32_at(hva);
            p.call("BCryptHashData", &[h, data, 8, 0]);
            for tag in ["hmac nr finish1", "hmac nr again", "hmac nr finish2"] {
                let st = if tag.ends_with("again") { p.call("BCryptHashData", &[h, data, 8, 0]) } else { p.call("BCryptFinishHash", &[h, out, 32, 0]) };
                p.emit(format!("{tag} st=0x{st:08x}"));
            }
            let st = p.call("BCryptCreateHash", &[0x41, hva, 0, 0, 0, 0, REUSABLE_FLAG]);
            p.emit(format!("hash create reusable st=0x{st:08x}"));
            let h = p.u32_at(hva);
            p.call("BCryptHashData", &[h, data, 8, 0]);
            p.call("BCryptFinishHash", &[h, out, 32, 0]);
            let st = p.call("BCryptHashData", &[h, data, 8, 0]);
            p.emit(format!("hash reusable again st=0x{st:08x}"));
            let st = p.call("BCryptFinishHash", &[h, out, 32, 0]);
            let shown = hex(&p.read(out, 32));
            p.emit(format!("hash reusable finish2 st=0x{st:08x} out={shown}"));
            let st = p.call("BCryptCreateHash", &[0x41, hva, 0, 0, key, 20, 0]);
            p.emit(format!("hash create withkey st=0x{st:08x}"));
            let name = p.wide("SHA256");
            let ava = p.alloc(8);
            let st = p.call("BCryptOpenAlgorithmProvider", &[ava, name, 0, HMAC_FLAG]);
            p.emit(format!("open sha256 hmac st=0x{st:08x}"));
            let a = p.u32_at(ava);
            p.props("SHA256hmac", a);
            p.call("BCryptCreateHash", &[a, hva, 0, 0, key, 20, 0]);
            let h = p.u32_at(hva);
            p.call("BCryptHashData", &[h, data, 8, 0]);
            let st = p.call("BCryptFinishHash", &[h, out, 32, 0]);
            let shown = hex(&p.read(out, 32));
            p.emit(format!("hmac prov st=0x{st:08x} out={shown}"));
            p.props("SHA256hmachash", h);
            let st = p.call("BCryptHash", &[a, key, 20, data, 8, out, 32]);
            p.emit(format!("hmac prov hash st=0x{st:08x}"));
            assert_eq!(p.call("BCryptCloseAlgorithmProvider", &[a, 0]), 0);
            let st = p.call("BCryptOpenAlgorithmProvider", &[ava, name, 0, REUSABLE_FLAG]);
            p.emit(format!("open sha256 reusable st=0x{st:08x}"));
            p.props("HMAC_SHA256_H", 0xB1);
        },
        40,
    );
}

pub(crate) fn hash_param(name: &str, nul: bool) -> (u32, Vec<u8>) {
    (0, wide_bytes(name, nul))
}

#[test]
fn the_kdfs_are_windows() {
    both(
        |p| {
            p.props("PBKDF2_H", 0x331);
            let k = p.mk("pbkdf2", 0x331, "70617373776f7264");
            p.props("PBKDF2key", k);
            let salt = (15, b"salt".to_vec());
            let two = (16, 2u64.to_le_bytes().to_vec());
            let sha1 = hash_param("SHA1", true);
            let full = [sha1.clone(), salt.clone(), two.clone()];
            p.kdf_run("pbkdf2 sha1", k, &full, 20);
            p.kdf_run("pbkdf2 sha1 25", k, &full, 25);
            p.kdf_run("pbkdf2 sha1 q", k, &full, 0);
            p.kdf_null("pbkdf2 noparams", k, 20);
            p.kdf_run("pbkdf2 nohash", k, &full[1..], 20);
            p.kdf_run("pbkdf2 nosalt", k, &full[..1], 20);
            p.kdf_run("pbkdf2 iter4", k, &[sha1, salt.clone(), (16, 2u32.to_le_bytes().to_vec())], 20);
            let one = (16, 1u64.to_le_bytes().to_vec());
            p.kdf_run("pbkdf2 sha256 c1", k, &[hash_param("SHA256", true), salt.clone(), one.clone()], 32);
            p.kdf_run("pbkdf2 sha256 nonul", k, &[hash_param("SHA256", false), salt.clone(), one.clone()], 32);
            p.kdf_run("pbkdf2 lowercase", k, &[hash_param("sha256", true), salt.clone(), one.clone()], 32);
            p.kdf_run("pbkdf2 aes", k, &[hash_param("AES", true), salt.clone(), one], 32);
            p.mk("pbkdf2 empty", 0x331, "");
            // BCryptDeriveKeyPBKDF2 (the iterations two slots).
            let name = p.wide("SHA1");
            let ava = p.alloc(8);
            assert_eq!(p.call("BCryptOpenAlgorithmProvider", &[ava, name, 0, HMAC_FLAG]), 0);
            let a = p.u32_at(ava);
            let pass = p.put(b"password");
            let s = p.put(b"salt");
            let out = p.alloc(32);
            let st = p.call("BCryptDeriveKeyPBKDF2", &[a, pass, 8, s, 4, 2, 0, out, 20, 0]);
            let shown = hex(&p.read(out, 20));
            p.emit(format!("derivepbkdf2 st=0x{st:08x} out={shown}"));
            let st = p.call("BCryptDeriveKeyPBKDF2", &[a, pass, 8, s, 4, 0, 0, out, 20, 0]);
            p.emit(format!("derivepbkdf2 c0 st=0x{st:08x}"));
            let st = p.call("BCryptDeriveKeyPBKDF2", &[a, pass, 8, s, 4, 2, 0, out, 20, 1]);
            p.emit(format!("derivepbkdf2 flags st=0x{st:08x}"));
            let st = p.call("BCryptDeriveKeyPBKDF2", &[0xA1, pass, 8, s, 4, 2, 0, out, 20, 0]);
            let shown = hex(&p.read(out, 20));
            p.emit(format!("derivepbkdf2 pseudo st=0x{st:08x} out={shown}"));
            assert_eq!(p.call("BCryptOpenAlgorithmProvider", &[ava, name, 0, 0]), 0);
            let a = p.u32_at(ava);
            let st = p.call("BCryptDeriveKeyPBKDF2", &[a, pass, 8, s, 4, 2, 0, out, 20, 0]);
            p.emit(format!("derivepbkdf2 nohmac st=0x{st:08x}"));

            // HKDF: RFC 5869's test 1.
            p.props("HKDF_H", 0x391);
            let ikm = "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b";
            let salt = unhex("000102030405060708090a0b0c");
            let info = [(20, unhex("f0f1f2f3f4f5f6f7f8f9"))];
            let sha256 = wide_bytes("SHA256", true);
            let k = p.mk("hkdf", 0x391, ikm);
            p.kdf_run("hkdf nofinal", k, &info, 42);
            p.setp("hkdf hash", k, "HkdfHashAlgorithm", Some(&sha256));
            p.kdf_run("hkdf nosalt", k, &info, 42);
            p.setp("hkdf salt", k, "HkdfSaltAndFinalize", Some(&salt));
            p.setp("hkdf hash again", k, "HkdfHashAlgorithm", Some(&sha256));
            p.setp("hkdf salt again", k, "HkdfSaltAndFinalize", Some(&salt));
            p.kdf_run("hkdf okm", k, &info, 42);
            p.kdf_run("hkdf noinfo", k, &[], 42);
            p.kdf_null("hkdf nullparams", k, 42);
            p.kdf_run("hkdf q", k, &info, 0);
            let big = p.alloc(255 * 32 + 16);
            let desc_cb = p.dead();
            // (Over 255 blocks: STATUS_UNSUCCESSFUL, the size left.)
            let ib = p.put(&info[0].1);
            let array = p.fill(32, 0);
            let _ = p.mem.write_u32(array, 10);
            let _ = p.mem.write_u32(array + 4, 20);
            let _ = p.mem.write_ptr(array + 8, u64::from(ib));
            let desc = p.fill(16, 0);
            let _ = p.mem.write_u32(desc + 4, 1);
            let _ = p.mem.write_ptr(desc + 8, u64::from(array));
            let st = p.call("BCryptKeyDerivation", &[k, desc, big, 255 * 32 + 1, desc_cb, 0]);
            let v = p.u32_at(desc_cb);
            p.emit(format!("hkdf over st=0x{st:08x} cb=0x{v:x}"));
            let st = p.call("BCryptKeyDerivation", &[k, desc, big, 255 * 32, desc_cb, 0]);
            let v = p.u32_at(desc_cb);
            p.emit(format!("hkdf max st=0x{st:08x} cb=0x{v:x}"));
            p.props("HKDFkey", k);
            let k = p.mk("hkdf2", 0x391, ikm);
            p.setp("hkdf2 hash", k, "HkdfHashAlgorithm", Some(&sha256));
            p.setp("hkdf2 nosalt", k, "HkdfSaltAndFinalize", None);
            p.kdf_run("hkdf2 okm", k, &info, 42);
            let k = p.mk("hkdf3", 0x391, "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
            p.setp("hkdf3 hash", k, "HkdfHashAlgorithm", Some(&sha256));
            p.setp("hkdf3 prk", k, "HkdfPrkAndFinalize", None);
            p.kdf_run("hkdf3 okm", k, &info, 42);
            // (Windows faults on a salt before the hash: no line.)
            let k = p.mk("hkdf4", 0x391, ikm);
            p.setp("hkdf4 hash bogus", k, "HkdfHashAlgorithm", Some(&wide_bytes("AES", true)));

            // SP 800-108, counter mode with HMAC.
            p.props("SP800108_H", 0x341);
            let k = p.mk("sp800108", 0x341, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
            let label = (13, b"label".to_vec());
            let context = (14, b"context".to_vec());
            let list = [hash_param("SHA256", true), label.clone(), context.clone()];
            p.kdf_run("sp800108 32", k, &list, 32);
            p.kdf_run("sp800108 42", k, &list, 42);
            p.kdf_run("sp800108 nolabel", k, &list[..1], 32);
            p.kdf_run("sp800108 nohash", k, &list[1..], 32);
            p.kdf_run("sp800108 q", k, &list, 0);
            p.kdf_run("sp800108 sha512 80", k, &[hash_param("SHA512", true), label, context], 80);
            let k = p.mk("aes for kdf", 0x1B1, "000102030405060708090a0b0c0d0e0f");
            p.kdf_run("kdf on aes", k, &list, 32);
        },
        70,
    );
}

#[test]
fn round_e_and_f_are_windows() {
    both(
        |p| {
            let plain = "00112233445566778899aabbccddeeff";
            for (tag, key) in [
                ("aes33", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20"),
                ("aes64", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f"),
                ("aes17", "000102030405060708090a0b0c0d0e0f10"),
                ("aes20", "000102030405060708090a0b0c0d0e0f10111213"),
                ("aes25", "000102030405060708090a0b0c0d0e0f101112131415161718"),
            ] {
                let k = p.mk(tag, 0x1B1, key);
                p.prop1(&format!("e {tag}"), k, "KeyLength");
                p.run(&format!("e {tag} enc"), false, k, plain, 0, None, 512, 0);
            }
            let k = p.mk("e des16", 0x201, "133457799bbcdff10000000000000000");
            p.prop1("e des16", k, "KeyLength");
            p.run("e des16 enc", false, k, "0123456789abcdef", 0, None, 512, 0);
            p.mk("e des9", 0x201, "133457799bbcdff100");
            let k = p.mk("e 3des112_24", 0x181, "0123456789abcdef23456789abcdef01456789abcdef0123");
            p.prop1("e 3des112_24", k, "KeyLength");
            p.run("e 3des112_24 enc", false, k, "54686520717566636b2062726f776e20", 0, None, 512, 0);
            p.mk("e 3des112_17", 0x181, "0123456789abcdef23456789abcdef0145");
            let k = p.mk("e 3des25", 0x151, "0123456789abcdef23456789abcdef01456789abcdef012300");
            p.prop1("e 3des25", k, "KeyLength");
            let bytes64: String = (0u8..64).map(|b| format!("{b:02x}")).collect();
            let k = p.mk("e rc4_65", 0x71, &(bytes64.clone() + "40"));
            p.prop1("e rc4_65", k, "KeyLength");
            p.run("e rc4_65 enc", false, k, "0000000000000000", 0, None, 512, 0);
            let k = p.mk("e rc4_64", 0x71, &bytes64);
            p.run("e rc4_64 enc", false, k, "0000000000000000", 0, None, 512, 0);
            let k = p.mk("e rc2_17", 0x261, "88bca90e90875a7f0f79c384627bafb200");
            p.prop1("e rc2_17", k, "KeyLength");
            p.run("e rc2_17 enc", false, k, "0000000000000000", 0, None, 512, 0);
            let k = p.mk("e rc2_8", 0x261, "3000000000000000");
            p.prop1("e rc2_8", k, "EffectiveKeyLength");
            p.prop1("e rc2_8", k, "KeyStrength");
            p.run("e rc2_8 enc", false, k, "1000000000000001", 0, None, 512, 0);
            for v in [1u32, 7, 8, 39, 40, 41, 127, 128, 129, 1024, 63] {
                p.setp(&format!("e rc2_8 EKL{v}"), k, "EffectiveKeyLength", Some(&v.to_le_bytes()));
            }
            p.prop1("e rc2_8 after63", k, "KeyStrength");
            p.run("e rc2_8 enc63", false, k, "1000000000000001", 0, None, 512, 0);
            p.setp("e rc2_8 EKL64 2", k, "EffectiveKeyLength", Some(&64u32.to_le_bytes()[..2]));
            let ava = p.alloc(8);
            for name in ["CHACHA20_POLY1305", "aes", "sha256", "PBKDF2", "HKDF", "SP800_108_CTR_HMAC"] {
                let w = p.wide(name);
                let st = p.call("BCryptOpenAlgorithmProvider", &[ava, w, 0, 0]);
                p.emit(format!("e open {name} st=0x{st:08x}"));
            }
            let w = p.wide("AES");
            let st = p.call("BCryptOpenAlgorithmProvider", &[ava, w, 0, HMAC_FLAG]);
            p.emit(format!("e open AES hmac st=0x{st:08x}"));
            let st = p.call("BCryptCloseAlgorithmProvider", &[0x1A1, 0]);
            p.emit(format!("e close pseudo st=0x{st:08x}"));
            let w = p.wide("RC2");
            p.call("BCryptOpenAlgorithmProvider", &[ava, w, 0, 0]);
            let a = p.u32_at(ava);
            p.setp("e rc2 prov EKL40", a, "EffectiveKeyLength", Some(&40u32.to_le_bytes()));
            p.prop1("e rc2 prov", a, "EffectiveKeyLength");

            // A CBC key's own IV.
            let k = p.mk("e cbc", 0x1A1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("e cbc nulliv32", false, k, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", 0, None, 512, 0);
            p.run("e cbc nulliv32 dec", true, k, "3ad77bb40d7a3660a89ecaf32466ef97f5d3d58503b9699de785895a96fdbaaf", 0, None, 512, 0);
            p.run("e cbc iv0", false, k, "6bc1bee22e409f96e93d7e117393172a", 0, Some(""), 512, 0);
            let input = p.alloc(16);
            let iv = p.fill(16, 0);
            let out = p.alloc(64);
            for (tag, name, inva, inlen, o, flags) in [
                ("e cbc enc0ptr", "BCryptEncrypt", input, 0, out, 0),
                ("e cbc dec0ptr", "BCryptDecrypt", input, 0, out, 0),
                ("e cbc q0pad", "BCryptEncrypt", 0, 0, 0, 1),
                ("e cbc nullin16", "BCryptEncrypt", 0, 16, out, 0),
            ] {
                let cb = p.dead();
                let st = p.call(name, &[k, inva, inlen, 0, iv, 16, o, if o != 0 { 64 } else { 0 }, cb, flags]);
                let v = p.u32_at(cb);
                p.emit(format!("{tag} st=0x{st:08x} cb=0x{v:x}"));
            }
            let st = p.call("BCryptEncrypt", &[k, input, 16, 0, iv, 16, out, 64, 0, 0]);
            p.emit(format!("e cbc nullcb st=0x{st:08x}"));
            // A padded block decrypted into too little room.
            let block = Block::aes(&unhex("2b7e151628aed2a6abf7158809cf4f3c")).unwrap();
            let mut ct = [0x41u8; 16].to_vec();
            ct.extend_from_slice(&[16; 16]);
            crate::win32::cng_cipher::cbc(&block, &mut ct, &mut [0u8; 16], false);
            let zero = Some("00000000000000000000000000000000");
            p.run("e cbc decpad small15", true, k, &hex(&ct), 0, zero, 15, 1);
            p.run("e cbc decpad small0", true, k, &hex(&ct), 0, zero, 0, 1);
            let mut ct = [0x41u8; 16].to_vec();
            ct[15] = 1;
            crate::win32::cng_cipher::cbc(&block, &mut ct, &mut [0u8; 16], false);
            p.run("e cbc decpad15 small14", true, k, &hex(&ct), 0, zero, 14, 1);
            p.run("e cbc decpad15 small15", true, k, &hex(&ct), 0, zero, 15, 1);

            let k = p.mk("e cbc2", 0x1A1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.prop1("e cbc2", k, "IV");
            let name = p.wide("BlockLength");
            let buf = p.alloc(16);
            let cb = p.dead();
            let st = p.call("BCryptGetProperty", &[k, name, buf, 4, cb, 0]);
            p.emit(format!("e cbc2 getprop flags0 st=0x{st:08x}"));
            let st = p.call("BCryptGetProperty", &[k, name, buf, 4, cb, 1]);
            p.emit(format!("e cbc2 getprop flags1 st=0x{st:08x}"));
            let mode = p.wide("ChainingModeGCM");
            let mname = p.wide("ChainingMode");
            let st = p.call("BCryptSetProperty", &[k, mname, mode, 32, 1]);
            p.emit(format!("e cbc2 setprop flags1 st=0x{st:08x}"));
            p.setp("e cbc2 bogus", k, "Bogus", Some(&[0; 4]));
            p.setp("e cbc2 KeyLength", k, "KeyLength", Some(&[0; 4]));

            // Round f.
            let k = p.mk("f rc2", 0x261, "3000000000000000");
            for v in [9u32, 16, 32, 38] {
                p.setp(&format!("f rc2 EKL{v}"), k, "EffectiveKeyLength", Some(&v.to_le_bytes()));
            }
            let w = p.wide("RC2");
            p.call("BCryptOpenAlgorithmProvider", &[ava, w, 0, 0]);
            let a = p.u32_at(ava);
            p.setp("f rc2 prov EKL64", a, "EffectiveKeyLength", Some(&64u32.to_le_bytes()));
            p.setmode("f rc2 prov ECB", a, "ChainingModeECB", true);
            let k = p.mk("f rc2 provkey", a, "3000000000000000");
            p.prop1("f rc2 provkey", k, "KeyStrength");
            p.run("f rc2 provkey enc", false, k, "1000000000000001", 0, None, 512, 0);
            let k = p.mk("f cbc", 0x1A1, "2b7e151628aed2a6abf7158809cf4f3c");
            let block1 = "6bc1bee22e409f96e93d7e117393172a";
            p.run("f cbc enc iv", false, k, block1, 0, Some("000102030405060708090a0b0c0d0e0f"), 512, 0);
            p.prop1("f cbc after iv", k, "IV");
            p.run("f cbc enc nulliv", false, k, block1, 0, None, 512, 0);
            p.prop1("f cbc after nulliv", k, "IV");
            p.setp("f cbc set IV", k, "IV", Some(&unhex("000102030405060708090a0b0c0d0e0f")));
            p.prop1("f cbc after set", k, "IV");
            p.run("f cbc dec nulliv", true, k, "7649abac8119b246cee98e9b12e9197d", 0, None, 512, 0);
            p.prop1("f cbc after dec", k, "IV");
            let k = p.mk("f ecb", 0x1B1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.prop1("f ecb", k, "IV");
            let k = p.mk("f cfb", 0x1C1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("f cfb enc nulliv", false, k, "6bc1", 0, None, 512, 0);
            p.prop1("f cfb after", k, "IV");
            let k = p.mk("f gcm", 0x1E1, "feffe9928665731c6d6a8f9467308308");
            p.prop1("f gcm", k, "IV");
        },
        100,
    );
}

#[test]
fn a_keys_own_iv_is_windows() {
    // Rounds g and h: every call leaves the key the IV it ends with, a
    // padded one zeros; queries and refused calls leave it.
    both(
        |p| {
            let plain = "6bc1bee22e409f96e93d7e117393172a";
            let iv = Some("000102030405060708090a0b0c0d0e0f");
            let k = p.mk("g q", 0x1A1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("g q enc", false, k, plain, 0, iv, 512, 0);
            p.prop1("g q after enc", k, "IV");
            p.run("g q query", false, k, plain, 0, iv, -1, 0);
            p.prop1("g q after query", k, "IV");
            p.run("g q small", false, k, plain, 0, iv, 8, 0);
            p.prop1("g q after small", k, "IV");
            p.run("g q enc2", false, k, plain, 0, iv, 512, 0);
            p.run("g q nullin", false, k, "", 0, iv, 512, 0);
            p.prop1("g q after nullin", k, "IV");
            p.run("g q enc3", false, k, plain, 0, iv, 512, 0);
            p.run("g q len15", false, k, &plain[..30], 0, iv, 512, 0);
            p.prop1("g q after len15", k, "IV");
            p.run("g q enc4", false, k, plain, 0, iv, 512, 0);
            p.run("g q pad", false, k, plain, 0, iv, 512, 1);
            p.prop1("g q after pad", k, "IV");
            p.run("g q nulliv", false, k, plain, 0, None, 512, 0);
            let aes = aes_open(p);
            let k = p.mk("g named", aes, "2b7e151628aed2a6abf7158809cf4f3c");
            p.prop1("g named", k, "IV");
            p.run("g named enc", false, k, plain, 0, iv, 512, 0);
            p.prop1("g named after enc", k, "IV");
            p.run("g named nulliv", false, k, plain, 0, None, 512, 0);
            p.prop1("g named after nulliv", k, "IV");

            let ct = "7649abac8119b246cee98e9b12e9197d8964e0b149c10b7b682e6e39aaeb731c";
            let k = p.mk("h cbc", 0x1A1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("h enc", false, k, plain, 0, iv, 512, 0);
            p.run("h decpad", true, k, ct, 0, iv, 512, 1);
            p.prop1("h after decpad", k, "IV");
            p.run("h enc2", false, k, plain, 0, iv, 512, 0);
            p.run("h qpad", false, k, plain, 0, iv, -1, 1);
            p.prop1("h after qpad", k, "IV");
            p.run("h enc3", false, k, plain, 0, iv, 512, 0);
            p.run("h badpad", true, k, plain, 0, iv, 512, 1);
            p.prop1("h after badpad", k, "IV");
            p.run("h enc4", false, k, plain, 0, iv, 512, 0);
            p.run("h smallpad", false, k, plain, 0, iv, 16, 1);
            p.prop1("h after smallpad", k, "IV");
            p.run("h enc5", false, k, plain, 0, None, 512, 0);
            p.run("h padnulliv", false, k, plain, 0, None, 512, 1);
            p.prop1("h after padnulliv", k, "IV");
            let k = p.mk("h cfb", 0x1C1, "2b7e151628aed2a6abf7158809cf4f3c");
            p.run("h cfb enc", false, k, plain, 0, iv, 512, 0);
            p.run("h cfb pad", false, k, plain, 0, iv, 512, 1);
            p.prop1("h cfb after pad", k, "IV");
        },
        40,
    );
}

// ---- #1638: the new providers' names and properties, the AES key wrap
// blob (bcrypt1611.c rounds i and j, run 51344212567) ----

impl Probe {
    /// The probe's `exp1`: `cap` -1 for a NULL output.
    pub fn exp1(&mut self, tag: &str, k: u32, ek: u32, kind: &str, cap: i64) {
        if k == 0 {
            self.emit(format!("{tag} nokey"));
            return;
        }
        let n = self.wide(kind);
        let out = self.fill(512, 0xCC);
        let cb = self.dead();
        let (o, olen) = if cap < 0 { (0, 0) } else { (out, cap as u32) };
        let st = self.call("BCryptExportKey", &[k, ek, n, o, olen, cb, 0]);
        let v = self.u32_at(cb);
        let mut line = format!("{tag} st=0x{st:08x} cb=0x{v:x}");
        if cap >= 0 {
            let shown = if st == 0 && v <= cap as u32 { v } else { 0 };
            line += &format!(" out={}", hex(&self.read(out, shown)));
        }
        self.emit(line);
    }

    /// The probe's `imp1`: the key imported, shown as a KeyDataBlob.
    pub fn imp1(&mut self, tag: &str, alg: u32, ik: u32, kind: &str, blob: &str) -> u32 {
        let blob = unhex(blob);
        let n = self.wide(kind);
        let bva = self.put(&blob);
        let out = self.alloc(8);
        let st = self.call("BCryptImportKey", &[alg, ik, n, out, 0, 0, bva, blob.len() as u32, 0]);
        self.emit(format!("import {tag} len={} st=0x{st:08x}", blob.len()));
        if st != 0 {
            return 0;
        }
        let k = self.u32_at(out);
        self.exp1(&format!("import {tag} kdb"), k, 0, "KeyDataBlob", 512);
        k
    }
}

#[test]
fn the_new_pseudo_handles_are_windows() {
    let handles: HashMap<&str, u32> = X64
        .lines()
        .filter_map(|l| l.strip_prefix("handle "))
        .filter_map(|l| l.split_once(" 0x"))
        .map(|(name, value)| (name, u32::from_str_radix(value, 16).unwrap()))
        .collect();
    use Cipher::*;
    for (name, alg) in [
        ("AES_CMAC", Alg::Mac(MacAlg::Cmac)),
        ("AES_GMAC", Alg::Mac(MacAlg::Gmac)),
        ("SP80056A_CONCAT", Alg::Cipher(Concat, Mode::None)),
        ("CAPI_KDF", Alg::Cipher(CapiKdf, Mode::None)),
        ("TLS1_1_KDF", Alg::Cipher(Tls11, Mode::None)),
        ("TLS1_2_KDF", Alg::Cipher(Tls12, Mode::None)),
        ("XTS_AES", Alg::Cipher(Xts, Mode::None)),
    ] {
        assert_eq!(pseudo(handles[name]), Some(alg), "{name}");
    }
    // DESX's (no BCRYPT_DESX_*_ALG_HANDLE in bcrypt.h): 0x221, 0x231, 0x241.
    assert_eq!(pseudo(0x231), Some(Alg::Cipher(Desx, Mode::Ecb)));
}

#[test]
fn the_new_providers_are_windows() {
    both(
        |p| {
            for name in ["AES-CMAC", "AES-GMAC", "TLS1_1_KDF", "TLS1_2_KDF", "SP800_56A_CONCAT", "CAPI_KDF", "aes-cmac", "Aes-Gmac", "tls1_2_kdf"] {
                let n = p.wide(name);
                let out = p.alloc(8);
                let st = p.call("BCryptOpenAlgorithmProvider", &[out, n, 0, 0]);
                p.emit(format!("open {name} st=0x{st:08x}"));
                if st == 0 && !name.chars().any(|c| c.is_ascii_lowercase()) {
                    let a = p.u32_at(out);
                    p.props(name, a);
                }
            }
            let n = p.wide("AES-CMAC");
            let out = p.alloc(8);
            let st = p.call("BCryptOpenAlgorithmProvider", &[out, n, 0, HMAC_FLAG]);
            p.emit(format!("open AES-CMAC hmacflag st=0x{st:08x}"));
        },
        100,
    );
}

const WRAPPED: &str = "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5";

#[test]
fn an_ecb_key_cannot_wrap() {
    // Round i: its key-encryption keys are ECB keys.
    both(
        |p| {
            let kek = p.mk("i kek128", 0x1B1, "000102030405060708090a0b0c0d0e0f");
            let kek256 = p.mk("i kek256", 0x1B1, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
            let k = p.mk("i wk16", 0x1A1, "00112233445566778899aabbccddeeff");
            let k24 = p.mk("i wk24", 0x1A1, "00112233445566778899aabbccddeeff0001020304050607");
            let k32 = p.mk("i wk32", 0x1A1, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
            p.exp1("i wrap q", k, kek, "Rfc3565KeyWrapBlob", -1);
            p.exp1("i wrap", k, kek, "Rfc3565KeyWrapBlob", 512);
            p.exp1("i wrap short", k, kek, "Rfc3565KeyWrapBlob", 23);
            p.exp1("i wrap 16by256", k, kek256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("i wrap 24by256", k24, kek256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("i wrap 32by256", k32, kek256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("i wrap self", kek, kek, "Rfc3565KeyWrapBlob", 512);
            // KeyDataBlob takes no export key: one given is not used.
            p.exp1("i wrap kdb withkey", k, kek, "KeyDataBlob", 512);
            let gcm = p.mk("i kekgcm", 0x1E1, "000102030405060708090a0b0c0d0e0f");
            p.exp1("i wrap kekgcm", k, gcm, "Rfc3565KeyWrapBlob", 512);
            let des3 = p.mk("i kek3des", 0x151, "0123456789abcdef23456789abcdef01456789abcdef0123");
            p.exp1("i wrap kek3des", k, des3, "Rfc3565KeyWrapBlob", 512);
            let des = p.mk("i wkdes", 0x1F1, "133457799bbcdff1");
            p.exp1("i wrap des", des, kek, "Rfc3565KeyWrapBlob", 512);
            let rc4 = p.mk("i wkrc4", 0x71, "4b65794b65");
            p.exp1("i wrap rc4", rc4, kek, "Rfc3565KeyWrapBlob", 512);
            p.exp1("i wrap rc4 kdb", rc4, 0, "KeyDataBlob", 512);
            p.imp1("i unwrap", 0x1B1, kek, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("i unwrap nokek", 0x1B1, 0, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("i unwrap kek3des", 0x1B1, des3, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("i unwrap 23", 0x1B1, kek, "Rfc3565KeyWrapBlob", &WRAPPED[..46]);
            p.imp1("i kdb withkey", 0x1B1, kek, "KeyDataBlob", "4b44424d010000001000000000112233445566778899aabbccddeeff");
        },
        25,
    );
}

#[test]
fn a_cbc_or_cfb_key_wraps_through_its_mode() {
    // Round j: a CBC key wraps as RFC 3394 does (its steps' IV zeros),
    // a CFB key through CFB8; the KEK is left the last step's IV.
    both(
        |p| {
            let cbc = p.mk("j kekcbc", 0x1A1, "000102030405060708090a0b0c0d0e0f");
            let cfb = p.mk("j kekcfb", 0x1C1, "000102030405060708090a0b0c0d0e0f");
            let a = p.open("AES");
            let named = p.mk("j keknamed", a, "000102030405060708090a0b0c0d0e0f");
            let b = p.open("AES");
            p.setmode("j named ECB", b, "ChainingModeECB", true);
            let ecbn = p.mk("j kekecbnamed", b, "000102030405060708090a0b0c0d0e0f");
            let cbc256 = p.mk("j kekcbc256", 0x1A1, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
            let k = p.mk("j wk16", 0x1B1, "00112233445566778899aabbccddeeff");
            let k24 = p.mk("j wk24", 0x1A1, "00112233445566778899aabbccddeeff0001020304050607");
            let k32 = p.mk("j wk32", 0x1E1, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
            p.exp1("j wrap cfb", k, cfb, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap named", k, named, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap ecbnamed", k, ecbn, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap q", k, cbc, "Rfc3565KeyWrapBlob", -1);
            p.exp1("j wrap", k, cbc, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap exact", k, cbc, "Rfc3565KeyWrapBlob", 24);
            p.exp1("j wrap short", k, cbc, "Rfc3565KeyWrapBlob", 23);
            p.exp1("j wrap 16by256", k, cbc256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap 24by256", k24, cbc256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap 32by256", k32, cbc256, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap self", cbc, cbc, "Rfc3565KeyWrapBlob", 512);
            p.prop1("j kekcbc after", cbc, "IV");
            for (tag, alg, key) in [
                ("j wkdes", 0x1F1, "133457799bbcdff1"),
                ("j wk3des", 0x141, "0123456789abcdef23456789abcdef01456789abcdef0123"),
                ("j wk3des112", 0x171, "0123456789abcdef23456789abcdef01"),
                ("j wkrc2", 0x251, "88bca90e90875a7f0f79c384627bafb2"),
                ("j wkchacha", 0x3A1, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f"),
                ("j wkhkdf", 0x391, "00112233445566778899aabbccddeeff"),
            ] {
                let w = p.mk(tag, alg, key);
                let what = &tag[4..];
                p.exp1(&format!("j wrap {what}"), w, cbc, "Rfc3565KeyWrapBlob", 512);
            }
            let xts = p.mk("j wkxts", 0x381, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
            p.exp1("j wrap xts", xts, cbc, "Rfc3565KeyWrapBlob", 512);
            p.exp1("j wrap by xts", k, xts, "Rfc3565KeyWrapBlob", 512);
            let w = p.imp1("j unwrap", 0x1B1, cbc, "Rfc3565KeyWrapBlob", WRAPPED);
            p.props("j unwrapped", w);
            p.imp1("j unwrap cfb", 0x1A1, cfb, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("j unwrap ecbnamed", 0x1A1, ecbn, "Rfc3565KeyWrapBlob", WRAPPED);
            let w = p.imp1("j unwrap gcm", 0x1E1, cbc, "Rfc3565KeyWrapBlob", WRAPPED);
            p.prop1("j unwrap gcm", w, "ChainingMode");
            p.imp1("j unwrap bad", 0x1B1, cbc, "Rfc3565KeyWrapBlob", "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe6");
            p.imp1("j unwrap badiv", 0x1B1, cbc, "Rfc3565KeyWrapBlob", "1fa68b0a8112b448aef34bd8fb5a7b829d3e862371d2cfe5");
            p.imp1("j unwrap wrongkek", 0x1B1, cbc256, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("j unwrap 16", 0x1B1, cbc, "Rfc3565KeyWrapBlob", &WRAPPED[..32]);
            p.imp1("j unwrap 23", 0x1B1, cbc, "Rfc3565KeyWrapBlob", &WRAPPED[..46]);
            p.imp1("j unwrap 25", 0x1B1, cbc, "Rfc3565KeyWrapBlob", &format!("{WRAPPED}00"));
            p.imp1("j unwrap 0", 0x1B1, cbc, "Rfc3565KeyWrapBlob", "");
            p.imp1("j unwrap 32", 0x1B1, cbc256, "Rfc3565KeyWrapBlob", "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21");
            p.imp1("j unwrap 24", 0x1B1, cbc256, "Rfc3565KeyWrapBlob", "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1");
            p.imp1("j unwrap 16by256", 0x1B1, cbc256, "Rfc3565KeyWrapBlob", "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7");
            for (what, alg) in [("des", 0x201), ("3des112", 0x181), ("rc4", 0x71), ("xts", 0x381), ("hkdf", 0x391)] {
                p.imp1(&format!("j unwrap into {what}"), alg, cbc, "Rfc3565KeyWrapBlob", WRAPPED);
            }
            p.imp1("j unwrap named", a, cbc, "Rfc3565KeyWrapBlob", WRAPPED);
            p.imp1("j opaque withkey", 0x1B1, cbc, "OpaqueKeyBlob", "00");
            p.prop1("j kekcbc after unwrap", cbc, "IV");
        },
        70,
    );
}
