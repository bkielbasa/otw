//! AES-CMAC and AES-GMAC hash objects replayed against Windows: the calls
//! of scripts/windows-oracle/bcrypt1611.c rounds i and j (`round_i_cmac`,
//! `round_i_gmac`, round j's GMAC lines), every line one Windows 11
//! printed (testdata/bcrypt1611-windows-x86.txt and -x64.txt, run
//! 51344212567).

use crate::win32::cng_cipher::tests::{hex, unhex};
use crate::win32::cng_keys::tests::{both, Probe};

impl Probe {
    /// The probe's `mkhash`: a hash object of `alg` keyed with `key`.
    pub fn mkhash(&mut self, tag: &str, alg: u32, key: &str, flags: u32) -> u32 {
        let key = unhex(key);
        let kva = if key.is_empty() { 0 } else { self.put(&key) };
        let out = self.alloc(8);
        let st = self.call("BCryptCreateHash", &[alg, out, 0, 0, kva, key.len() as u32, flags]);
        self.emit(format!("hash {tag} len={} st=0x{st:08x}", key.len()));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    pub fn hdata(&mut self, tag: &str, h: u32, data: &str) {
        if h == 0 {
            self.emit(format!("{tag} nohash"));
            return;
        }
        let data = unhex(data);
        let va = if data.is_empty() { 0 } else { self.put(&data) };
        let st = self.call("BCryptHashData", &[h, va, data.len() as u32, 0]);
        self.emit(format!("{tag} st=0x{st:08x}"));
    }

    pub fn hfin(&mut self, tag: &str, h: u32, outn: u32) {
        if h == 0 {
            self.emit(format!("{tag} nohash"));
            return;
        }
        let out = self.fill(128, 0xCC);
        let st = self.call("BCryptFinishHash", &[h, out, outn, 0]);
        let shown = if st == 0 { hex(&self.read(out, outn)) } else { String::new() };
        self.emit(format!("{tag} st=0x{st:08x} out={shown}"));
    }

    /// The probe's `hone`: BCryptHash.
    pub fn hone(&mut self, tag: &str, alg: u32, key: &str, data: &str, outn: u32) {
        let (key, data) = (unhex(key), unhex(data));
        let kva = if key.is_empty() { 0 } else { self.put(&key) };
        let dva = if data.is_empty() { 0 } else { self.put(&data) };
        let out = self.fill(128, 0xCC);
        let st = self.call("BCryptHash", &[alg, kva, key.len() as u32, dva, data.len() as u32, out, outn]);
        let shown = if st == 0 { hex(&self.read(out, outn)) } else { String::new() };
        self.emit(format!("{tag} st=0x{st:08x} out={shown}"));
    }

    pub fn open(&mut self, name: &str) -> u32 {
        let n = self.wide(name);
        let out = self.alloc(8);
        let _ = self.call("BCryptOpenAlgorithmProvider", &[out, n, 0, 0]);
        self.u32_at(out)
    }
}

const CMAC: u32 = 0x101;
const GMAC: u32 = 0x111;
const K128: &str = "2b7e151628aed2a6abf7158809cf4f3c";
const K192: &str = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
const K256: &str = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
const M16: &str = "6bc1bee22e409f96e93d7e117393172a";
const M40: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411";
const M64: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";

#[test]
fn aes_cmac_is_windows() {
    both(
        |p| {
            for (tag, key, data) in [
                ("i cmac128 empty", K128, ""),
                ("i cmac128 m16", K128, M16),
                ("i cmac128 m40", K128, M40),
                ("i cmac128 m64", K128, M64),
                ("i cmac192 empty", K192, ""),
                ("i cmac192 m40", K192, M40),
                ("i cmac256 empty", K256, ""),
                ("i cmac256 m64", K256, M64),
            ] {
                p.hone(tag, CMAC, key, data, 16);
            }
            p.hone("i cmac out8", CMAC, K128, M16, 8);
            p.hone("i cmac out17", CMAC, K128, M16, 17);
            p.hone("i cmac key15", CMAC, "2b7e151628aed2a6abf7158809cf4f", M16, 16);
            p.hone("i cmac key20", CMAC, "2b7e151628aed2a6abf7158809cf4f3c00000000", M16, 16);
            p.hone("i cmac key33", CMAC, "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff400", "", 16);
            p.hone("i cmac nokey", CMAC, "", M16, 16);
            let h = p.mkhash("i cmac", CMAC, K128, 0);
            p.props("CMAChash", h);
            p.hdata("i cmac d1", h, "6bc1bee22e");
            p.hdata("i cmac d2", h, "409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
            p.hdata("i cmac d0", h, "");
            p.hdata("i cmac d3", h, "30c81c46a35ce411");
            let d = p.alloc(8);
            let st = p.call("BCryptDuplicateHash", &[h, d, 0, 0, 0]);
            p.emit(format!("i cmac dup st=0x{st:08x}"));
            let d = p.u32_at(d);
            p.hfin("i cmac dup fin", d, 16);
            p.hfin("i cmac fin15", h, 15);
            p.hfin("i cmac fin", h, 16);
            p.hdata("i cmac again", h, M16);
            p.hfin("i cmac fin2", h, 16);
            p.hfin("i cmac fin3", h, 16);
            let h = p.mkhash("i cmac reuse", CMAC, K128, 0x20);
            p.hdata("i cmac reuse d", h, M16);
            p.hfin("i cmac reuse fin", h, 16);
            p.hdata("i cmac reuse d2", h, M16);
            p.hfin("i cmac reuse fin2", h, 16);
            p.mkhash("i cmac key24", CMAC, K192, 0);
            p.mkhash("i cmac key15", CMAC, "2b7e151628aed2a6abf7158809cf4f", 0);
            p.mkhash("i cmac nokey", CMAC, "", 0);
            p.mkhash("i cmac badflag", CMAC, K128, 1);
            // A provider opened by name; a key on it is refused.
            let a = p.open("AES-CMAC");
            p.hone("i cmac named", a, K128, M16, 16);
            let h = p.mkhash("i cmac named", a, K128, 0);
            p.hdata("i cmac named d", h, M40);
            p.hfin("i cmac named fin", h, 16);
            p.mk("i cmac genkey", a, K128);
            p.props("CMAC_H", CMAC);
            p.setmode("i CMAC_H set", CMAC, "ChainingModeECB", true);
            let st = p.call("BCryptCloseAlgorithmProvider", &[CMAC, 0]);
            p.emit(format!("close CMAC_H st=0x{st:08x}"));
        },
        50,
    );
}

#[test]
fn aes_gmac_is_windows() {
    const K: &str = "77be63708971c4e240d1cb79e8d77feb";
    const AAD: &str = "7a43ec1d9c0a5a78a0b16533a6213cab";
    const IV: &str = "e0e00f19fed7ba0136a797f3";
    both(
        |p| {
            p.hone("i gmac oneshot", GMAC, K, AAD, 16);
            let h = p.mkhash("i gmac", GMAC, K, 0);
            p.props("GMAChash", h);
            p.prop1("i gmac", h, "IV");
            p.hdata("i gmac noiv d", h, AAD);
            p.hfin("i gmac noiv fin", h, 16);
            let iv = unhex(IV);
            p.setp("i gmac iv12", h, "IV", Some(&iv));
            p.prop1("i gmac after iv", h, "IV");
            p.hdata("i gmac d", h, AAD);
            p.hfin("i gmac fin", h, 16);
            // The IV is used up by a finish.
            p.hdata("i gmac d again", h, AAD);
            p.hfin("i gmac fin again", h, 16);
            p.setp("i gmac iv12b", h, "IV", Some(&iv));
            p.hdata("i gmac d split1", h, "7a43ec1d9c");
            p.hdata("i gmac d split2", h, "0a5a78a0b16533a6213cab");
            p.hfin("i gmac fin split", h, 16);
            p.setp("i gmac iv12c", h, "IV", Some(&iv));
            p.hdata("i gmac d c", h, AAD);
            p.hfin("i gmac fin12", h, 12);
            p.hfin("i gmac fin17", h, 17);
            p.hfin("i gmac fin16", h, 16);
            // An IV after data is refused, the data kept.
            p.setp("i gmac iv12d", h, "IV", Some(&iv));
            p.hdata("i gmac d d", h, AAD);
            p.setp("i gmac iv mid", h, "IV", Some(&iv));
            p.hfin("i gmac fin mid", h, 16);
            p.setp("i gmac iv8", h, "IV", Some(&unhex("cafebabefacedbad")));
            p.hdata("i gmac d8", h, AAD);
            p.hfin("i gmac fin8", h, 16);
            p.setp("i gmac iv16", h, "IV", Some(&unhex("cafebabefacedbaddecaf88812345678")));
            p.hdata("i gmac d16", h, AAD);
            p.hfin("i gmac fin16b", h, 16);
            p.setp("i gmac iv11", h, "IV", Some(&unhex("cafebabefacedbaddecaf8")));
            p.setp("i gmac iv17", h, "IV", Some(&unhex("cafebabefacedbaddecaf88812345678aa")));
            p.setp("i gmac iv0", h, "IV", Some(&[]));
            // GCM test case 4's key, nonce and AAD with no plaintext; AES-256.
            let tc4 = unhex("cafebabefacedbaddecaf888");
            let h = p.mkhash("i gmac tc4", GMAC, "feffe9928665731c6d6a8f9467308308", 0);
            p.setp("i gmac tc4 iv", h, "IV", Some(&tc4));
            p.hdata("i gmac tc4 d", h, "feedfacedeadbeeffeedfacedeadbeefabaddad2");
            p.hfin("i gmac tc4 fin", h, 16);
            let h = p.mkhash("i gmac key32", GMAC, &"feffe9928665731c6d6a8f9467308308".repeat(2), 0);
            p.setp("i gmac key32 iv", h, "IV", Some(&tc4));
            p.hdata("i gmac key32 d", h, "feedfacedeadbeeffeedfacedeadbeefabaddad2");
            p.hfin("i gmac key32 fin", h, 16);
            p.mkhash("i gmac key15", GMAC, "feffe9928665731c6d6a8f94673083", 0);
            let h = p.mkhash("i gmac reuse", GMAC, K, 0x20);
            p.setp("i gmac reuse iv", h, "IV", Some(&iv));
            p.hdata("i gmac reuse d", h, AAD);
            p.hfin("i gmac reuse fin", h, 16);
            p.hdata("i gmac reuse d2", h, AAD);
            p.hfin("i gmac reuse fin2", h, 16);
            // Round j: a provider opened by name; an empty GMAC.
            let a = p.open("AES-GMAC");
            p.hone("j gmac named oneshot", a, K, AAD, 16);
            let h = p.mkhash("j gmac named", a, K, 0);
            p.setp("j gmac named iv", h, "IV", Some(&iv));
            p.hfin("j gmac named empty", h, 16);
            p.setp("j gmac named key", h, "KeyLength", Some(&128u32.to_le_bytes()));
            p.props("GMAC_H", GMAC);
        },
        60,
    );
}
