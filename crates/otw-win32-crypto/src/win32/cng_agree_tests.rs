//! BCRYPT's key agreement replayed against Windows: each test makes the
//! calls of scripts/windows-oracle/bcrypt1611.c rounds k, l and m (#1701,
//! run 51351659642) with the same arguments and prints its lines the
//! probe's way; every line must be one Windows printed (32- and 64-bit).
//! RFC 5903's keys are the fixed ones, so the shared secrets are its
//! vectors too. Left out: Windows' Curve25519 and Brainpool curves, two
//! public keys agreed (Windows faults) and a point off the curve imported
//! unvalidated and agreed with (Windows multiplies it; OTW refuses).

use super::*;
use crate::win32::cng_cipher::tests::{hex, unhex};
use crate::win32::cng_keys::tests::{both, wide_bytes, Probe};

const V256_I: &str = "c88f01f510d9ac3f70a292daa2316de544e9aab8afe84049c62a9c57862d1433";
const V256_GIX: &str = "dad0b65394221cf9b051e1feca5787d098dfe637fc90b9ef945d0c3772581180";
const V256_GIY: &str = "5271a0461cdb8252d61f1c456fa3e59ab1f45b33accf5f58389e0577b8990bb3";
const V256_R: &str = "c6ef9c5d78ae012a011164acb397ce2088685d8f06bf9be0b283ab46476bee53";
const V256_GRX: &str = "d12dfb5289c8d4f81208b70270398c342296970a0bccb74c736fc7554494bf63";
const V256_GRY: &str = "56fbf3ca366cc23e8157854c13c58d6aac23f046ada30f8353e74f33039872ab";
const V256_GIRX: &str = "d6840f6b42f6edafd13116e0e12565202fef8e9ece7dce03812464d04b9442de";
const V384_I: &str = "099f3c7034d4a2c699884d73a375a67f7624ef7c6b3c0f160647b67414dce655e35b538041e649ee3faef896783ab194";
const V384_GIX: &str = "667842d7d180ac2cde6f74f37551f55755c7645c20ef73e31634fe72b4c55ee6de3ac808acb4bdb4c88732aee95f41aa";
const V384_GIY: &str = "9482ed1fc0eeb9cafc4984625ccfc23f65032149e0e144ada024181535a0f38eeb9fcff3c2c947dae69b4c634573a81c";
const V384_R: &str = "41cb0779b4bdb85d47846725fbec3c9430fab46cc8dc5060855cc9bda0aa2942e0308312916b8ed2960e4bd55a7448fc";
const V384_GRX: &str = "e558dbef53eecde3d3fccfc1aea08a89a987475d12fd950d83cfa41732bc509d0d1ac43a0336def96fda41d0774a3571";
const V384_GRY: &str = "dcfbec7aacf3196472169e838430367f66eebe3c6e70c416dd5f0c68759dd1fff83fa40142209dff5eaad96db9e6386c";
const V384_GIRX: &str = "11187331c279962d93d604243fd592cb9d0a926f422e47187521287e7156c5c4d603135569b9e9d09cf5d4a270f59746";
const V521_I: &str = "0037ade9319a89f4dabdb3ef411aaccca5123c61acab57b5393dce47608172a095aa85a30fe1c2952c6771d937ba9777f5957b2639bab072462f68c27a57382d4a52";
const V521_GIX: &str = "0015417e84dbf28c0ad3c278713349dc7df153c897a1891bd98bab4357c9ecbee1e3bf42e00b8e380aeae57c2d107564941885942af5a7f4601723c4195d176ced3e";
const V521_GIY: &str = "017cae20b6641d2eeb695786d8c946146239d099e18e1d5a514c739d7cb4a10ad8a788015ac405d7799dc75e7b7d5b6cf2261a6a7f1507438bf01beb6ca3926f9582";
const V521_R: &str = "0145ba99a847af43793fdd0e872e7cdfa16be30fdc780f97bccc3f078380201e9c677d600b343757a3bdbf2a3163e4c2f869cca7458aa4a4effc311f5cb151685eb9";
const V521_GRX: &str = "00d0b3975ac4b799f5bea16d5e13e9af971d5e9b984c9f39728b5e5739735a219b97c356436adc6e95bb0352f6be64a6c2912d4ef2d0433ced2b6171640012d9460f";
const V521_GRY: &str = "015c68226383956e3bd066e797b623c27ce0eac2f551a10c2c724d9852077b87220b6536c5c408a1d2aebb8e86d678ae49cb57091f4732296579ab44fcd17f0fc56a";
const V521_GIRX: &str = "01144c7d79ae6956bc8edb8e7c787c4521cb086fa64407f97894e5e6b2d79b04d1427e73ca4baa240a34786859810c06b3c715a3a8cc3151f2bee417996d19f3ddea";

const PUB256: &str = "45434b3120000000";
const PRV256: &str = "45434b3220000000";
const PUB384: &str = "45434b3330000000";
const PRV384: &str = "45434b3430000000";
const PUB521: &str = "45434b3542000000";
const PRV521: &str = "45434b3642000000";
const ZERO32: &str = "0000000000000000000000000000000000000000000000000000000000000000";

const ECDH: u32 = 0x291;
const P256: u32 = 0x2A1;
const P384: u32 = 0x2B1;
const P521: u32 = 0x2C1;

fn i256() -> String {
    format!("{PRV256}{V256_GIX}{V256_GIY}{V256_I}")
}

fn rpub256() -> String {
    format!("{PUB256}{V256_GRX}{V256_GRY}")
}

/// A parameter list: (type, bytes).
type List = Vec<(u32, Vec<u8>)>;

fn name(hash: &str) -> (u32, Vec<u8>) {
    (KDF_HASH_ALGORITHM, wide_bytes(hash, true))
}

fn buf(kind: u32, bytes: &[u8]) -> (u32, Vec<u8>) {
    (kind, bytes.to_vec())
}

impl Probe {
    fn kopen(&mut self, tag: &str, alg: &str, flags: u32) -> u32 {
        let n = self.wide(alg);
        let out = self.alloc(8);
        let st = self.call("BCryptOpenAlgorithmProvider", &[out, n, 0, flags]);
        self.emit(format!("k open {tag} st=0x{st:08x}"));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    fn kprops(&mut self, who: &str, h: u32) {
        if h == 0 {
            self.emit(format!("{who} nokey"));
            return;
        }
        for name in [
            "ObjectLength", "KeyLengths", "KeyLength", "KeyStrength", "AlgorithmName", "ECCCurveName", "ECCParameters", "BlockLength",
            "ChainingMode", "PaddingSchemes", "DHParameters", "KeyObjectLength", "Bogus",
        ] {
            self.prop1(who, h, name);
        }
    }

    fn kgen(&mut self, tag: &str, alg: u32, bits: u32, flags: u32) -> u32 {
        let out = self.alloc(8);
        let st = self.call("BCryptGenerateKeyPair", &[alg, out, bits, flags]);
        self.emit(format!("k gen {tag} st=0x{st:08x}"));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    fn kfin(&mut self, tag: &str, k: u32, flags: u32) {
        let st = self.call("BCryptFinalizeKeyPair", &[k, flags]);
        self.emit(format!("k fin {tag} st=0x{st:08x}"));
    }

    /// The probe's `kexp`: `cap` -1 a NULL output, `head` bytes shown (0: all).
    fn kexp(&mut self, tag: &str, k: u32, kind: &str, cap: i64, head: u32, flags: u32) {
        let n = self.wide(kind);
        let out = self.fill(2048, 0xCC);
        let cb = self.dead();
        let (o, olen) = if cap < 0 { (0, 0) } else { (out, cap as u32) };
        let st = self.call("BCryptExportKey", &[k, 0, n, o, olen, cb, flags]);
        let v = self.u32_at(cb);
        let mut line = format!("k {tag} st=0x{st:08x} cb=0x{v:x}");
        if cap >= 0 {
            let shown = if st == 0 && v <= cap as u32 { v } else { 0 };
            let shown = if head != 0 && head < shown { head } else { shown };
            line += &format!(" out={}", hex(&self.read(out, shown)));
        }
        self.emit(line);
    }

    fn kimpb(&mut self, tag: &str, alg: u32, kind: &str, blob: &[u8], flags: u32) -> u32 {
        let n = self.wide(kind);
        let bva = self.put(blob);
        let out = self.alloc(8);
        let st = self.call("BCryptImportKeyPair", &[alg, 0, n, out, bva, blob.len() as u32, flags]);
        self.emit(format!("k import {tag} len={} st=0x{st:08x}", blob.len()));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    fn kimp(&mut self, tag: &str, alg: u32, kind: &str, blob: &str, flags: u32) -> u32 {
        self.kimpb(tag, alg, kind, &unhex(blob), flags)
    }

    /// The blob with byte `at` xored with `x`, its length changed by `grow`.
    #[allow(clippy::too_many_arguments)]
    fn kimpx(&mut self, tag: &str, alg: u32, kind: &str, blob: &str, at: usize, x: u8, grow: i32, flags: u32) -> u32 {
        let mut b = unhex(blob);
        b.push(0);
        b[at] ^= x;
        let n = (b.len() as i32 - 1 + grow) as usize;
        self.kimpb(tag, alg, kind, &b[..n], flags)
    }

    fn kagree(&mut self, tag: &str, a: u32, b: u32, flags: u32) -> u32 {
        let out = self.alloc(8);
        let st = self.call("BCryptSecretAgreement", &[a, b, out, flags]);
        self.emit(format!("k agree {tag} st=0x{st:08x}"));
        if st == 0 { self.u32_at(out) } else { 0 }
    }

    fn list(&mut self, list: &List) -> u32 {
        let ptr = if self.mem.ptr_size() == 8 { 8 } else { 4 };
        let array = self.alloc((8 + ptr) * list.len() as u32 + 16);
        for (i, (kind, bytes)) in list.iter().enumerate() {
            let va = if bytes.is_empty() { 0 } else { self.put(bytes) };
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

    /// The probe's `kdk`: no list (None), `cap` -1 a NULL output.
    fn kdk(&mut self, tag: &str, s: u32, kdf: Option<&str>, list: Option<List>, cap: i64, flags: u32) {
        let kva = kdf.map_or(0, |k| self.wide(k));
        let desc = list.map_or(0, |l| self.list(&l));
        let out = self.fill(1024, 0xCC);
        let cb = self.dead();
        let (o, olen) = if cap < 0 { (0, 0) } else { (out, cap as u32) };
        let st = self.call("BCryptDeriveKey", &[s, kva, desc, o, olen, cb, flags]);
        let v = self.u32_at(cb);
        let shown = if st == 0 && cap >= 0 && v <= cap as u32 { hex(&self.read(out, v)) } else { String::new() };
        self.emit(format!("k {tag} st=0x{st:08x} cb=0x{v:x} out={shown}"));
    }

    fn raw(&mut self, s: u32) -> (u32, Vec<u8>) {
        let kva = self.wide("TRUNCATE");
        let out = self.alloc(256);
        let cb = self.alloc(4);
        let st = self.call("BCryptDeriveKey", &[s, kva, 0, out, 256, cb, 0]);
        let n = self.u32_at(cb);
        (st, self.read(out, n))
    }

    fn ksame(&mut self, tag: &str, s1: u32, s2: u32) {
        if s1 == 0 || s2 == 0 {
            self.emit(format!("k same {tag} nosecret"));
            return;
        }
        let ((a, o1), (b, o2)) = (self.raw(s1), self.raw(s2));
        self.emit(format!("k same {tag} st=0x{a:08x}/0x{b:08x} cb=0x{:x} same={}", o1.len(), u8::from(o1 == o2)));
    }

    fn kcurve(&mut self, tag: &str, h: u32, curve: &str, nul: bool) {
        self.setp(tag, h, "ECCCurveName", Some(&wide_bytes(curve, nul)));
    }

    fn status(&mut self, line: &str, st: u32) {
        self.emit(format!("{line} st=0x{st:08x}"));
    }
}

#[test]
fn the_ecdh_pseudo_handles_are_windows() {
    let x64 = include_str!("testdata/bcrypt1611-windows-x64.txt");
    for (name, value) in [("ECDH_P256", P256), ("ECDH_P384", P384), ("ECDH_P521", P521), ("ECDH", ECDH)] {
        assert!(x64.contains(&format!("k const BCRYPT_{name}_ALG_HANDLE 0x{value:x}\n")), "{name}");
        assert!(pseudo(value).is_some());
    }
    for (c, public, private) in [(Curve::P256, "P256", "P256"), (Curve::P384, "P384", "P384"), (Curve::P521, "P521", "P521")] {
        assert!(x64.contains(&format!("k const BCRYPT_ECDH_PUBLIC_{public}_MAGIC 0x{:x}\n", c.magic(false))));
        assert!(x64.contains(&format!("k const BCRYPT_ECDH_PRIVATE_{private}_MAGIC 0x{:x}\n", c.magic(true))));
    }
    assert!(x64.contains(&format!("k const BCRYPT_ECDH_PUBLIC_GENERIC_MAGIC 0x{GENERIC_PUBLIC:x}\n")));
    assert!(x64.contains(&format!("k const BCRYPT_ECDH_PRIVATE_GENERIC_MAGIC 0x{GENERIC_PRIVATE:x}\n")));
}

/// RFC 5903's ECDH vectors on the curves alone: each side's public key
/// from its private key, the same shared value both ways.
#[test]
fn rfc5903_vectors() {
    for (c, i, gix, giy, r, grx, gry, z) in [
        (Curve::P256, V256_I, V256_GIX, V256_GIY, V256_R, V256_GRX, V256_GRY, V256_GIRX),
        (Curve::P384, V384_I, V384_GIX, V384_GIY, V384_R, V384_GRX, V384_GRY, V384_GIRX),
        (Curve::P521, V521_I, V521_GIX, V521_GIY, V521_R, V521_GRX, V521_GRY, V521_GIRX),
    ] {
        assert_eq!(c.public_of(&unhex(i)), Some((unhex(gix), unhex(giy))), "{c:?}");
        assert_eq!(c.public_of(&unhex(r)), Some((unhex(grx), unhex(gry))));
        assert_eq!(c.agree(&unhex(i), &unhex(grx), &unhex(gry)), Some(unhex(z)));
        assert_eq!(c.agree(&unhex(r), &unhex(gix), &unhex(giy)), Some(unhex(z)));
        assert!(c.on_curve(&unhex(gix), &unhex(giy)));
        let mut y = unhex(giy);
        y[c.size() - 1] ^= 1;
        assert!(!c.on_curve(&unhex(gix), &y));
        assert_eq!(c.public_of(&vec![0; c.size()]), None);
    }
}

#[test]
fn the_providers_and_generated_keys_are_windows() {
    both(
        |p| {
            let p256 = p.kopen("ECDH_P256", "ECDH_P256", 0);
            let p384 = p.kopen("ECDH_P384", "ECDH_P384", 0);
            let p521 = p.kopen("ECDH_P521", "ECDH_P521", 0);
            let gen = p.kopen("ECDH", "ECDH", 0);
            p.kopen("ecdh_p256", "ecdh_p256", 0);
            p.kopen("Ecdh", "Ecdh", 0);
            p.kopen("ECDH_P256 hmacflag", "ECDH_P256", 8);
            p.kopen("ECDH_P256 flag2", "ECDH_P256", 2);
            p.kopen("ECDH_P192", "ECDH_P192", 0);
            for (who, h) in [("k P256", p256), ("k P384", p384), ("k P521", p521), ("k ECDH", gen), ("k pseudo P256", P256), ("k pseudo ECDH", ECDH)] {
                p.kprops(who, h);
            }
            let nist = wide_bytes("nistP256", true);
            p.setp("k P256 curve", p256, "ECCCurveName", Some(&nist));
            p.setp("k pseudo ECDH curve", ECDH, "ECCCurveName", Some(&nist));
            p.setp("k pseudo P256 curve", P256, "ECCCurveName", Some(&nist));
            p.kgen("p256 0", p256, 0, 0);
            p.kgen("p256 384", p256, 384, 0);
            p.kgen("p256 255", p256, 255, 0);
            p.kgen("p256 flag", p256, 256, 1);
            p.kgen("p384 256", p384, 256, 0);
            p.kgen("p521 512", p521, 512, 0);
            let k = p.kgen("p256", p256, 256, 0);
            p.kprops("k p256 genkey", k);
            p.kexp("p256 unfinished pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            p.kfin("p256 flag", k, 1);
            p.kfin("p256", k, 0);
            p.kfin("p256 again", k, 0);
            p.kfin("null", 0, 0);
            p.kprops("k p256 finkey", k);
            p.kcurve("k p256 key curve", k, "nistP256", true);
            p.kexp("p256 pub null", k, "ECCPUBLICBLOB", -1, 0, 0);
            p.kexp("p256 pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            p.kexp("p256 priv", k, "ECCPRIVATEBLOB", 512, 8, 0);
            p.kexp("p256 genpub", k, "PUBLICBLOB", 512, 8, 0);
            p.kexp("p256 genpriv", k, "PRIVATEBLOB", 512, 8, 0);
            let k2 = p.kgen("p256 pseudo", P256, 256, 0);
            p.kfin("p256 pseudo", k2, 0);
            let s = p.kagree("gen ab", k, k2, 0);
            let s2 = p.kagree("gen ba", k2, k, 0);
            p.ksame("gen p256", s, s2);
            let k3 = p.kgen("p384", p384, 384, 0);
            p.kfin("p384", k3, 0);
            p.kprops("k p384 key", k3);
            p.kexp("p384 pub", k3, "ECCPUBLICBLOB", 512, 8, 0);
            p.kexp("p384 priv", k3, "ECCPRIVATEBLOB", 512, 8, 0);
            p.kagree("p256 p384", k, k3, 0);
            let k3 = p.kgen("p521", p521, 521, 0);
            p.kfin("p521", k3, 0);
            p.kprops("k p521 key", k3);
            p.kexp("p521 pub", k3, "ECCPUBLICBLOB", 512, 8, 0);
            p.kexp("p521 priv", k3, "ECCPRIVATEBLOB", 512, 8, 0);
            // The generic provider: a curve on the key or the provider.
            let k = p.kgen("ecdh 0", gen, 0, 0);
            p.kfin("ecdh nocurve", k, 0);
            let k = p.kgen("ecdh 256", gen, 256, 0);
            p.kprops("k ecdh 256 key", k);
            p.kfin("ecdh 256 nocurve", k, 0);
            let k = p.kgen("ecdh 0 b", gen, 0, 0);
            p.kcurve("k ecdh key bogus", k, "nistP999", true);
            p.kcurve("k ecdh key upper", k, "NISTP256", true);
            p.kcurve("k ecdh key nonul", k, "nistP256", false);
            p.kcurve("k ecdh key nistP256", k, "nistP256", true);
            p.kprops("k ecdh curvekey", k);
            p.kfin("ecdh p256", k, 0);
            p.kcurve("k ecdh finkey nistP384", k, "nistP384", true);
            p.kprops("k ecdh finkey", k);
            p.kexp("ecdh pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            p.kexp("ecdh priv", k, "ECCPRIVATEBLOB", 512, 8, 0);
            let k = p.kgen("ecdh 0 c", gen, 0, 0);
            p.kcurve("k ecdh key secP256r1", k, "secP256r1", true);
            p.kfin("ecdh secP256r1", k, 0);
            p.prop1("k ecdh secP256r1", k, "ECCCurveName");
            p.kexp("ecdh secP256r1 pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            let k = p.kgen("ecdh 0 d", gen, 0, 0);
            p.kcurve("k ecdh key nistP521", k, "nistP521", true);
            p.kfin("ecdh nistP521", k, 0);
            p.kexp("ecdh nistP521 pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            let a = p.kopen("ECDH b", "ECDH", 0);
            p.kcurve("k ecdh prov nistP384", a, "nistP384", true);
            p.kprops("k ECDH curveprov", a);
            let k = p.kgen("ecdhprov 0", a, 0, 0);
            p.kfin("ecdhprov 0", k, 0);
            p.prop1("k ecdhprov key", k, "ECCCurveName");
            p.prop1("k ecdhprov key", k, "KeyLength");
            p.kexp("ecdhprov pub", k, "ECCPUBLICBLOB", 512, 8, 0);
            p.kgen("ecdhprov 256", a, 256, 0);
            let k = p.kgen("ecdhprov 384", a, 384, 0);
            p.kcurve("k ecdhprov key p256", k, "nistP256", true);
            p.kfin("ecdhprov 384", k, 0);
            p.prop1("k ecdhprov key2", k, "ECCCurveName");
            // Round m: a generic key before its curve.
            let k = p.kgen("m ecdh 0", ECDH, 0, 0);
            p.kprops("m ecdh nocurve", k);
            p.kexp("m ecdh nocurve pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            // Round l: a curve name without its NUL, an empty one.
            let k = p.kgen("l ecdh 0", ECDH, 0, 0);
            p.kcurve("l ecdh key nonul", k, "nistP256", false);
            p.kfin("l ecdh nonul", k, 0);
            p.prop1("l ecdh nonul", k, "ECCCurveName");
            let k = p.kgen("l ecdh 0 b", ECDH, 0, 0);
            p.kcurve("l ecdh key empty", k, "", true);
        },
        265,
    );
}

#[test]
fn imported_keys_and_their_blobs_are_windows() {
    both(
        |p| {
            let p256 = p.kopen("ECDH_P256", "ECDH_P256", 0);
            let p384 = p.kopen("ECDH_P384", "ECDH_P384", 0);
            let gen = p.kopen("ECDH", "ECDH", 0);
            let a = p.kopen("ECDH b", "ECDH", 0);
            p.kcurve("k ecdh prov nistP384", a, "nistP384", true);
            let ki = p.kimp("p256 i", p256, "ECCPRIVATEBLOB", &i256(), 0);
            p.kimp("p256 r", p256, "ECCPRIVATEBLOB", &format!("{PRV256}{V256_GRX}{V256_GRY}{V256_R}"), 0);
            let pr = p.kimp("p256 rpub", p256, "ECCPUBLICBLOB", &rpub256(), 0);
            p.kimp("p256 ipub", P256, "ECCPUBLICBLOB", &format!("{PUB256}{V256_GIX}{V256_GIY}"), 0);
            p.kprops("k p256 ikey", ki);
            p.kprops("k p256 rpubkey", pr);
            p.kexp("p256 i pub", ki, "ECCPUBLICBLOB", 512, 0, 0);
            p.kexp("p256 i pub 71", ki, "ECCPUBLICBLOB", 71, 0, 0);
            p.kexp("p256 i pub flag", ki, "ECCPUBLICBLOB", 512, 0, 1);
            p.kexp("p256 i priv", ki, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kexp("p256 i priv null", ki, "ECCPRIVATEBLOB", -1, 0, 0);
            p.kexp("p256 i priv 103", ki, "ECCPRIVATEBLOB", 103, 0, 0);
            p.kexp("p256 i genpub", ki, "PUBLICBLOB", 512, 0, 0);
            p.kexp("p256 i genpriv", ki, "PRIVATEBLOB", 512, 0, 0);
            p.kexp("p256 i fullpub", ki, "ECCFULLPUBLICBLOB", 512, 0, 0);
            p.kexp("p256 i fullpriv", ki, "ECCFULLPRIVATEBLOB", 512, 0, 0);
            p.kexp("p256 i fullpriv null", ki, "ECCFULLPRIVATEBLOB", -1, 0, 0);
            p.kexp("p256 i kdb", ki, "KeyDataBlob", 512, 0, 0);
            p.kexp("p256 i opaque null", ki, "OpaqueKeyBlob", -1, 0, 0);
            p.kexp("p256 i bogus", ki, "Bogus", 512, 0, 0);
            p.kexp("p256 i dhpub", ki, "DHPUBLICBLOB", 512, 0, 0);
            p.kexp("p256 rpub pub", pr, "ECCPUBLICBLOB", 512, 0, 0);
            p.kexp("p256 rpub priv", pr, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kexp("p256 rpub genpriv", pr, "PRIVATEBLOB", 512, 0, 0);
            p.kexp("p256 rpub fullpub", pr, "ECCFULLPUBLICBLOB", 512, 0, 0);
            p.kexp("p256 rpub fullpriv", pr, "ECCFULLPRIVATEBLOB", 512, 0, 0);
            p.kexp("null pub", 0, "ECCPUBLICBLOB", 512, 0, 0);
            p.kfin("p256 imported", ki, 0);
            // Wrong blobs.
            let i = i256();
            let r = rpub256();
            p.kimp("p256 i as pub", p256, "ECCPUBLICBLOB", &i, 0);
            p.kimp("p256 rpub as priv", p256, "ECCPRIVATEBLOB", &r, 0);
            p.kimp("p256 i genpriv", p256, "PRIVATEBLOB", &i, 0);
            p.kimp("p256 rpub genpub", p256, "PUBLICBLOB", &r, 0);
            p.kimp("p256 rpub genpriv", p256, "PRIVATEBLOB", &r, 0);
            p.kimp("p256 i into p384", p384, "ECCPRIVATEBLOB", &i, 0);
            p.kimp("p256 i into ecdh", gen, "ECCPRIVATEBLOB", &i, 0);
            let gi = format!("45434b5620000000{V256_GIX}{V256_GIY}{V256_I}");
            let gr = format!("45434b5020000000{V256_GRX}{V256_GRY}");
            p.kimp("p256 i generic magic", p256, "ECCPRIVATEBLOB", &gi, 0);
            p.kimp("p256 i generic into ecdh", gen, "ECCPRIVATEBLOB", &gi, 0);
            p.kimp("p256 rpub generic into ecdh", gen, "ECCPUBLICBLOB", &gr, 0);
            p.kimp("p256 rpub generic into ecdh384", a, "ECCPUBLICBLOB", &gr, 0);
            p.kimp("p384 rpub generic into ecdh384", a, "ECCPUBLICBLOB", &format!("45434b5030000000{V384_GRX}{V384_GRY}"), 0);
            p.kimp("p256 i cb31", p256, "ECCPRIVATEBLOB", &format!("45434b321f000000{V256_GIX}{V256_GIY}{V256_I}"), 0);
            p.kimpx("p256 i short", p256, "ECCPRIVATEBLOB", &i, 0, 0, -1, 0);
            p.kimpx("p256 i long", p256, "ECCPRIVATEBLOB", &i, 0, 0, 1, 0);
            p.kimpx("p256 i y wrong", p256, "ECCPRIVATEBLOB", &i, 71, 1, 0, 0);
            p.kimpx("p256 i y wrong novalid", p256, "ECCPRIVATEBLOB", &i, 71, 1, 0, 8);
            p.kimpx("p256 i d wrong", p256, "ECCPRIVATEBLOB", &i, 103, 1, 0, 0);
            p.kimpx("p256 i d wrong novalid", p256, "ECCPRIVATEBLOB", &i, 103, 1, 0, 8);
            p.kimpx("p256 rpub y wrong", p256, "ECCPUBLICBLOB", &r, 71, 1, 0, 0);
            p.kimpx("p256 rpub y wrong novalid", p256, "ECCPUBLICBLOB", &r, 71, 1, 0, 8);
            p.kimp("p256 rpub zero", p256, "ECCPUBLICBLOB", &format!("{PUB256}{ZERO32}{ZERO32}"), 0);
            p.kimp("p256 i zero xy", p256, "ECCPRIVATEBLOB", &format!("{PRV256}{ZERO32}{ZERO32}{V256_I}"), 0);
            p.kimp("p256 d zero", p256, "ECCPRIVATEBLOB", &format!("{PRV256}{V256_GIX}{V256_GIY}{ZERO32}"), 0);
            let order = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";
            p.kimp("p256 d order", p256, "ECCPRIVATEBLOB", &format!("{PRV256}{V256_GIX}{V256_GIY}{order}"), 0);
            p.kimp("p256 i flag1", p256, "ECCPRIVATEBLOB", &i, 1);
            p.kimp("p256 i opaque", p256, "OpaqueKeyBlob", &i, 0);
            p.kimp("p256 i bogus", p256, "Bogus", &i, 0);
            p.kimp("p256 i null alg", 0, "ECCPRIVATEBLOB", &i, 0);
            // The symmetric calls on ECDH handles.
            let blob = unhex(&i);
            let (bva, kind, out, v) = (p.put(&blob), p.wide("ECCPRIVATEBLOB"), p.alloc(8), p.dead());
            let st = p.call("BCryptImportKey", &[p256, 0, kind, out, 0, 0, bva, blob.len() as u32, 0]);
            p.status("k symimport p256", st);
            let st = p.call("BCryptGenerateSymmetricKey", &[p256, out, 0, 0, bva, 32, 0]);
            p.status("k symgen p256", st);
            let st = p.call("BCryptEncrypt", &[ki, bva, 16, 0, 0, 0, 0, 0, v, 0]);
            let cb = p.u32_at(v);
            p.emit(format!("k encrypt p256 st=0x{st:08x} cb=0x{cb:x}"));
            let st = p.call("BCryptImportKeyPair", &[p256, 0, kind, 0, bva, blob.len() as u32, 0]);
            p.status("k import p256 nullout", st);
            let st = p.call("BCryptGenerateKeyPair", &[p256, 0, 256, 0]);
            p.status("k gen p256 nullout", st);
            let st = p.call("BCryptGenerateKeyPair", &[0x1A1, out, 256, 0]);
            p.status("k gen aes", st);
            let st = p.call("BCryptImportKeyPair", &[0x1A1, 0, kind, out, bva, blob.len() as u32, 0]);
            p.status("k import aes", st);
            let st = p.call("BCryptDuplicateKey", &[ki, out, 0, 0, 0]);
            p.status("k duplicate p256", st);
            // Generic-provider keys of RFC 5903's values.
            let k = p.kimp("ecdh i", gen, "ECCPRIVATEBLOB", &gi, 0);
            p.kprops("k ecdh ikey", k);
            p.kexp("ecdh i pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            p.kexp("ecdh i priv", k, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kexp("ecdh i fullpub", k, "ECCFULLPUBLICBLOB", 512, 0, 0);
            let s = p.kagree("ecdh i r", k, pr, 0);
            p.kdk("raw ecdh i r", s, Some("TRUNCATE"), None, 64, 0);
            let k = p.kimp("ecdh i named", gen, "ECCPRIVATEBLOB", &i, 0);
            p.kexp("ecdh i named pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            let k = p.kimp("ecdh384 i generic", a, "ECCPRIVATEBLOB", &format!("45434b5630000000{V384_GIX}{V384_GIY}{V384_I}"), 0);
            p.kexp("ecdh384 i pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            p.prop1("k ecdh384 ikey", k, "ECCCurveName");
            // The full blobs back in.
            let kind = p.wide("ECCFULLPRIVATEBLOB");
            let (out, cb) = (p.alloc(1024), p.alloc(4));
            assert_eq!(p.call("BCryptExportKey", &[ki, 0, kind, out, 1024, cb, 0]), 0);
            let n = p.u32_at(cb);
            let full = p.read(out, n);
            let kk = p.kimpb("p256 fullpriv", p256, "ECCFULLPRIVATEBLOB", &full, 0);
            p.kexp("p256 fullpriv back", kk, "ECCPRIVATEBLOB", 512, 0, 0);
            let kk = p.kimpb("ecdh fullpriv", gen, "ECCFULLPRIVATEBLOB", &full, 0);
            p.kexp("ecdh fullpriv back", kk, "ECCPRIVATEBLOB", 512, 0, 0);
            p.prop1("k ecdh fullkey", kk, "ECCCurveName");
            p.kimpb("p256 fullpriv as priv", p256, "ECCPRIVATEBLOB", &full, 0);
            // Round l: zero X and Y computed from the private key.
            let k = p.kimp("l p256 zero xy", P256, "ECCPRIVATEBLOB", &format!("{PRV256}{ZERO32}{ZERO32}{V256_I}"), 0);
            p.kexp("l p256 zero xy pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            let k = p.kimp("l p256 zero x", P256, "ECCPRIVATEBLOB", &format!("{PRV256}{ZERO32}{V256_GIY}{V256_I}"), 0);
            p.kexp("l p256 zero x pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            let k = p.kimp("l p256 zero xy novalid", P256, "ECCPRIVATEBLOB", &format!("{PRV256}{ZERO32}{ZERO32}{V256_I}"), 8);
            p.kexp("l p256 zero xy novalid pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            // Round m: unvalidated keys, a private blob as a public one.
            let k = p.kimpx("m p256 rpub y wrong novalid", P256, "ECCPUBLICBLOB", &r, 71, 1, 0, 8);
            p.kimp("m p256 i", P256, "ECCPRIVATEBLOB", &i, 0);
            p.kexp("m offcurve pub", k, "ECCPUBLICBLOB", 512, 0, 0);
            let k = p.kimpx("m p256 i d wrong novalid", P256, "ECCPRIVATEBLOB", &i, 103, 1, 0, 8);
            let pr2 = p.kimp("m p256 rpub", P256, "ECCPUBLICBLOB", &r, 0);
            let s = p.kagree("m p256 dwrong r", k, pr2, 0);
            p.kdk("m dwrong raw", s, Some("TRUNCATE"), None, 64, 0);
            p.kexp("m dwrong priv", k, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kimp("m p256 i as genpub", P256, "PUBLICBLOB", &i, 0);
            p.kimp("m p256 rpub generic magic", P256, "ECCPUBLICBLOB", &gr, 0);
        },
        125,
    );
}

/// The probe's `kkdfs`: every KDF on one secret, in its order (round k's
/// concat uses the secret up: every later line STATUS_INVALID_PARAMETER).
fn kdfs(p: &mut Probe, s: u32) {
    let (pre, app, hkey) = (b"prepend".as_slice(), b"append!".as_slice(), b"hmac key 0123456789".as_slice());
    let (label, id, u, v) = (b"master secret".as_slice(), b"A256GCM".as_slice(), b"Alice".as_slice(), b"Bob".as_slice());
    let (seed, seed63) = (vec![0x5E; 64], vec![0x5E; 63]);
    let h = name;
    let raw = Some("TRUNCATE");
    p.kdk("raw null", s, raw, None, -1, 0);
    p.kdk("raw 32", s, raw, None, 32, 0);
    p.kdk("raw 31", s, raw, None, 31, 0);
    p.kdk("raw 64", s, raw, None, 64, 0);
    p.kdk("raw 0", s, raw, None, 0, 0);
    p.kdk("raw empty list", s, raw, Some(vec![]), 64, 0);
    p.kdk("raw hash", s, raw, Some(vec![h("SHA256")]), 64, 0);
    p.kdk("raw flag", s, raw, None, 64, 1);
    p.kdk("raw flag2", s, raw, None, 64, 2);
    let hash = Some("HASH");
    p.kdk("hash nolist null", s, hash, None, -1, 0);
    p.kdk("hash nolist", s, hash, None, 64, 0);
    p.kdk("hash nolist 10", s, hash, None, 10, 0);
    p.kdk("hash nolist 0", s, hash, None, 0, 0);
    p.kdk("hash null name", s, None, None, 64, 0);
    p.kdk("hash bogus name", s, Some("Bogus"), None, 64, 0);
    p.kdk("hash lower name", s, Some("hash"), None, 64, 0);
    p.kdk("hash sha256", s, hash, Some(vec![h("SHA256")]), 64, 0);
    p.kdk("hash sha256 null", s, hash, Some(vec![h("SHA256")]), -1, 0);
    p.kdk("hash sha256 16", s, hash, Some(vec![h("SHA256")]), 16, 0);
    for (tag, alg) in [("hash sha384", "SHA384"), ("hash sha512", "SHA512"), ("hash md5", "MD5"), ("hash sha1", "SHA1"), ("hash lower sha256", "sha256"), ("hash aes", "AES")] {
        p.kdk(tag, s, hash, Some(vec![h(alg)]), 64, 0);
    }
    p.kdk("hash sha256 nonul", s, hash, Some(vec![(KDF_HASH_ALGORITHM, wide_bytes("SHA256", false))]), 64, 0);
    let (hp, ha) = (buf(KDF_SECRET_PREPEND, pre), buf(KDF_SECRET_APPEND, app));
    p.kdk("hash pre app", s, hash, Some(vec![h("SHA256"), hp.clone(), ha.clone()]), 64, 0);
    p.kdk("hash pre", s, hash, Some(vec![h("SHA256"), hp.clone()]), 64, 0);
    p.kdk("hash app", s, hash, Some(vec![hp.clone(), ha.clone()]), 64, 0);
    p.kdk("hash pre twice", s, hash, Some(vec![h("SHA256"), hp.clone(), ha.clone(), buf(KDF_SECRET_PREPEND, app)]), 64, 0);
    p.kdk("hash hmackey", s, hash, Some(vec![h("SHA256"), buf(KDF_HMAC_KEY, hkey)]), 64, 0);
    p.kdk("hash label", s, hash, Some(vec![h("SHA256"), buf(KDF_TLS_PRF_LABEL, label)]), 64, 0);
    p.kdk("hash type99", s, hash, Some(vec![h("SHA256"), buf(0x99, label)]), 64, 0);
    p.kdk("hash flag", s, hash, Some(vec![h("SHA256")]), 64, 1);
    p.kdk("hash pre empty", s, hash, Some(vec![h("SHA256"), buf(KDF_SECRET_PREPEND, b"")]), 64, 0);
    let hmac = Some("HMAC");
    let k = buf(KDF_HMAC_KEY, hkey);
    p.kdk("hmac nolist", s, hmac, None, 64, 0);
    p.kdk("hmac nolist flag", s, hmac, None, 64, 1);
    p.kdk("hmac sha256", s, hmac, Some(vec![h("SHA256")]), 64, 0);
    p.kdk("hmac sha256 flag", s, hmac, Some(vec![h("SHA256")]), 64, 1);
    p.kdk("hmac sha256 null", s, hmac, Some(vec![h("SHA256")]), -1, 0);
    p.kdk("hmac sha256 16", s, hmac, Some(vec![h("SHA256")]), 16, 0);
    p.kdk("hmac key", s, hmac, Some(vec![h("SHA256"), k.clone()]), 64, 0);
    p.kdk("hmac key flag", s, hmac, Some(vec![h("SHA256"), k.clone()]), 64, 1);
    p.kdk("hmac key pre app", s, hmac, Some(vec![h("SHA256"), k.clone(), hp.clone(), ha.clone()]), 64, 0);
    p.kdk("hmac key pre app flag", s, hmac, Some(vec![h("SHA256"), k.clone(), hp.clone(), ha.clone()]), 64, 1);
    p.kdk("hmac pre app flag", s, hmac, Some(vec![h("SHA256"), hp.clone(), ha.clone()]), 64, 1);
    p.kdk("hmac pre app", s, hmac, Some(vec![h("SHA256"), hp.clone(), ha.clone()]), 64, 0);
    p.kdk("hmac key empty", s, hmac, Some(vec![h("SHA256"), buf(KDF_HMAC_KEY, b"")]), 64, 0);
    p.kdk("hmac sha512 key", s, hmac, Some(vec![h("SHA512"), k.clone()]), 64, 0);
    p.kdk("hmac md5 key", s, hmac, Some(vec![h("MD5"), k.clone()]), 64, 0);
    p.kdk("hmac flag2", s, hmac, Some(vec![h("MD5"), k.clone()]), 64, 2);
    let tls = Some("TLS_PRF");
    let (l, sd) = (buf(KDF_TLS_PRF_LABEL, label), buf(KDF_TLS_PRF_SEED, &seed));
    p.kdk("tls nolist", s, tls, None, 48, 0);
    p.kdk("tls default", s, tls, Some(vec![l.clone(), sd.clone()]), 48, 0);
    p.kdk("tls default null", s, tls, Some(vec![l.clone(), sd.clone()]), -1, 0);
    p.kdk("tls default 32", s, tls, Some(vec![l.clone(), sd.clone()]), 32, 0);
    p.kdk("tls default 64", s, tls, Some(vec![l.clone(), sd.clone()]), 64, 0);
    p.kdk("tls nolabel", s, tls, Some(vec![sd.clone()]), 48, 0);
    p.kdk("tls noseed", s, tls, Some(vec![l.clone()]), 48, 0);
    p.kdk("tls seed63", s, tls, Some(vec![l.clone(), buf(KDF_TLS_PRF_SEED, &seed63)]), 48, 0);
    let proto = |v: u32| buf(KDF_TLS_PRF_PROTOCOL, &v.to_le_bytes());
    for v in [0x300, 0x301, 0x302, 0x303, 0xFEFF, 0xFEFD, 0x304, 0] {
        p.kdk(&format!("tls proto {v:x}"), s, tls, Some(vec![l.clone(), sd.clone(), proto(v)]), 48, 0);
        p.kdk(&format!("tls proto {v:x} sha384"), s, tls, Some(vec![l.clone(), sd.clone(), proto(v), h("SHA384")]), 48, 0);
    }
    for alg in ["SHA256", "SHA512", "SHA1"] {
        p.kdk(&format!("tls proto 303 {}", alg.to_lowercase()), s, tls, Some(vec![l.clone(), sd.clone(), proto(0x303), h(alg)]), 48, 0);
    }
    p.kdk("tls proto short", s, tls, Some(vec![l.clone(), sd.clone(), buf(KDF_TLS_PRF_PROTOCOL, &[3, 3])]), 48, 0);
    let concat = Some("SP800_56A_CONCAT");
    let all: List = vec![h("SHA256"), buf(KDF_ALGORITHMID, id), buf(KDF_PARTYUINFO, u), buf(KDF_PARTYVINFO, v), buf(KDF_SUPPPUBINFO, &[0, 0, 0, 0x80]), buf(KDF_SUPPPRIVINFO, b"priv")];
    p.kdk("concat nolist", s, concat, None, 32, 0);
    p.kdk("concat all", s, concat, Some(all.clone()), 32, 0);
    p.kdk("concat all null", s, concat, Some(all.clone()), -1, 0);
    p.kdk("concat all 100", s, concat, Some(all.clone()), 100, 0);
    p.kdk("concat all 16", s, concat, Some(all.clone()), 16, 0);
    p.kdk("concat four", s, concat, Some(all[..4].to_vec()), 32, 0);
    p.kdk("concat three", s, concat, Some(all[..3].to_vec()), 32, 0);
    p.kdk("concat hash only", s, concat, Some(all[..1].to_vec()), 32, 0);
    p.kdk("concat nohash", s, concat, Some(all[1..4].to_vec()), 32, 0);
    p.kdk("concat nohash all", s, concat, Some(all[1..6].to_vec()), 32, 0);
    let mut four = all[..4].to_vec();
    four[0] = h("SHA512");
    p.kdk("concat sha512", s, concat, Some(four.clone()), 70, 0);
    p.kdk("concat flag", s, concat, Some(four.clone()), 32, 1);
    p.kdk("concat 0", s, concat, Some(four), 0, 0);
    let hkdf = Some("HKDF");
    let hk: List = vec![h("SHA256"), (19, vec![0x5A; 16]), (20, vec![0x1F; 10])];
    p.kdk("hkdf nolist", s, hkdf, None, 42, 0);
    p.kdk("hkdf all", s, hkdf, Some(hk.clone()), 42, 0);
    p.kdk("hkdf all null", s, hkdf, Some(hk.clone()), -1, 0);
    p.kdk("hkdf nosalt", s, hkdf, Some(hk[..1].to_vec()), 42, 0);
    p.kdk("hkdf noinfo", s, hkdf, Some(hk[..2].to_vec()), 42, 0);
    p.kdk("hkdf nohash", s, hkdf, Some(hk[1..].to_vec()), 42, 0);
    let mut hk384 = hk.clone();
    hk384[0] = h("SHA384");
    p.kdk("hkdf sha384", s, hkdf, Some(hk384.clone()), 42, 0);
    p.kdk("hkdf flag", s, hkdf, Some(hk384), 42, 1);
}

#[test]
fn agreement_and_the_kdfs_are_windows() {
    both(
        |p| {
            let p256 = p.kopen("ECDH_P256", "ECDH_P256", 0);
            let p384 = p.kopen("ECDH_P384", "ECDH_P384", 0);
            let p521 = p.kopen("ECDH_P521", "ECDH_P521", 0);
            let ki = p.kimp("p256 i", p256, "ECCPRIVATEBLOB", &i256(), 0);
            let kr = p.kimp("p256 r", p256, "ECCPRIVATEBLOB", &format!("{PRV256}{V256_GRX}{V256_GRY}{V256_R}"), 0);
            let pr = p.kimp("p256 rpub", p256, "ECCPUBLICBLOB", &rpub256(), 0);
            let pi = p.kimp("p256 ipub", P256, "ECCPUBLICBLOB", &format!("{PUB256}{V256_GIX}{V256_GIY}"), 0);
            let s = p.kagree("p256 i r", ki, pr, 0);
            let s2 = p.kagree("p256 r i", kr, pi, 0);
            p.ksame("p256 rfc", s, s2);
            p.kagree("p256 i r flag", ki, pr, 1);
            p.kagree("p256 i i", ki, ki, 0);
            p.kagree("p256 i null", ki, 0, 0);
            p.kagree("p256 null r", 0, pr, 0);
            let aes = p.mk("k aes", 0x1B1, "000102030405060708090a0b0c0d0e0f");
            p.kagree("p256 i aes", ki, aes, 0);
            let st = p.call("BCryptSecretAgreement", &[ki, pr, 0, 0]);
            p.status("k agree p256 nullout", st);
            p.kprops("k p256 secret", s);
            kdfs(p, s);
            p.kdk("raw s2", s2, Some("TRUNCATE"), None, 64, 0);
            p.kdk("raw null secret", 0, Some("TRUNCATE"), None, 64, 0);
            p.kdk("raw key as secret", ki, Some("TRUNCATE"), None, 64, 0);
            let kva = p.wide("TRUNCATE");
            let st = p.call("BCryptDeriveKey", &[s, kva, 0, 0, 0, 0, 0]);
            p.status("k raw nullcb", st);
            let st = p.call("BCryptDestroySecret", &[0]);
            p.status("k destroy null", st);
            let st = p.call("BCryptDestroySecret", &[ki]);
            p.status("k destroy key", st);
            let st = p.call("BCryptDestroyKey", &[s2]);
            p.status("k destroykey secret", st);
            let st = p.call("BCryptDestroySecret", &[s2]);
            p.status("k destroy s2", st);
            // The secret outlives its key.
            let k = p.kimp("p256 i2", p256, "ECCPRIVATEBLOB", &i256(), 0);
            let s2 = p.kagree("p256 i2 r", k, pr, 0);
            let st = p.call("BCryptDestroyKey", &[k]);
            p.status("k destroy i2", st);
            p.kdk("raw after destroy", s2, Some("TRUNCATE"), None, 64, 0);
            // P-384 and P-521.
            let ki = p.kimp("p384 i", p384, "ECCPRIVATEBLOB", &format!("{PRV384}{V384_GIX}{V384_GIY}{V384_I}"), 0);
            let pr = p.kimp("p384 rpub", p384, "ECCPUBLICBLOB", &format!("{PUB384}{V384_GRX}{V384_GRY}"), 0);
            p.kprops("k p384 ikey", ki);
            p.kexp("p384 i pub", ki, "ECCPUBLICBLOB", 512, 0, 0);
            p.kexp("p384 i priv", ki, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kexp("p384 i fullpub", ki, "ECCFULLPUBLICBLOB", 512, 0, 0);
            let s = p.kagree("p384 i r", ki, pr, 0);
            p.kdk("p384 raw", s, Some("TRUNCATE"), None, 128, 0);
            p.kdk("p384 hash", s, Some("HASH"), None, 64, 0);
            p.kdk("p384 hmac", s, Some("HMAC"), Some(vec![name("SHA384"), buf(KDF_HMAC_KEY, b"key")]), 64, 0);
            let party: List = vec![name("SHA384"), buf(KDF_ALGORITHMID, b"id"), buf(KDF_PARTYUINFO, b"u"), buf(KDF_PARTYVINFO, b"v")];
            p.kdk("p384 concat", s, Some("SP800_56A_CONCAT"), Some(party), 48, 0);
            let ki = p.kimp("p521 i", p521, "ECCPRIVATEBLOB", &format!("{PRV521}{V521_GIX}{V521_GIY}{V521_I}"), 0);
            let pr = p.kimp("p521 rpub", p521, "ECCPUBLICBLOB", &format!("{PUB521}{V521_GRX}{V521_GRY}"), 0);
            p.kimp("p521 i cb65", p521, "ECCPRIVATEBLOB", &format!("45434b3641000000{V521_GIX}{V521_GIY}{V521_I}"), 0);
            p.kprops("k p521 ikey", ki);
            p.kexp("p521 i pub", ki, "ECCPUBLICBLOB", 512, 0, 0);
            p.kexp("p521 i priv", ki, "ECCPRIVATEBLOB", 512, 0, 0);
            p.kexp("p521 i fullpub", ki, "ECCFULLPUBLICBLOB", 512, 0, 0);
            p.kexp("p521 i fullpriv null", ki, "ECCFULLPRIVATEBLOB", -1, 0, 0);
            let s = p.kagree("p521 i r", ki, pr, 0);
            p.kdk("p521 raw", s, Some("TRUNCATE"), None, 128, 0);
            p.kdk("p521 hash", s, Some("HASH"), None, 64, 0);
            p.kdk("p521 hmac", s, Some("HMAC"), Some(vec![name("SHA512"), buf(KDF_HMAC_KEY, b"key")]), 64, 0);
        },
        185,
    );
}

impl Probe {
    /// The probe's `kdkf`: a fresh secret of (i, r) for one derivation,
    /// then the secret again.
    #[allow(clippy::too_many_arguments)]
    fn kdkf(&mut self, tag: &str, i: u32, r: u32, kdf: &str, list: Option<List>, cap: i64, flags: u32) {
        let out = self.alloc(8);
        assert_eq!(self.call("BCryptSecretAgreement", &[i, r, out, 0]), 0);
        let s = self.u32_at(out);
        self.kdk(tag, s, Some(kdf), list, cap, flags);
        self.kdk(&format!("{tag} again"), s, Some("TRUNCATE"), None, 64, 0);
        assert_eq!(self.call("BCryptDestroySecret", &[s]), 0);
    }
}

#[test]
fn a_fresh_secret_for_each_kdf_is_windows() {
    both(
        |p| {
            let i = p.kimp("l p256 i", P256, "ECCPRIVATEBLOB", &i256(), 0);
            let r = p.kimp("l p256 rpub", P256, "ECCPUBLICBLOB", &rpub256(), 0);
            let c = "SP800_56A_CONCAT";
            let (id, u, v) = (buf(KDF_ALGORITHMID, b"A256GCM"), buf(KDF_PARTYUINFO, b"Alice"), buf(KDF_PARTYVINFO, b"Bob"));
            let all: List = vec![name("SHA256"), id.clone(), u.clone(), v.clone(), buf(KDF_SUPPPUBINFO, &[0, 0, 0, 0x80]), buf(KDF_SUPPPRIVINFO, b"priv")];
            for (tag, cap) in [("all", 32), ("all null", -1), ("all 0", 0), ("all 16", 16), ("all 31", 31), ("all 33", 33), ("all 100", 100)] {
                p.kdkf(&format!("l concat {tag}"), i, r, c, Some(all.clone()), cap, 0);
            }
            for (tag, list) in [("five", &all[..5]), ("four", &all[..4]), ("three", &all[..3]), ("hash only", &all[..1]), ("nohash", &all[1..4]), ("nohash all", &all[1..6])] {
                p.kdkf(&format!("l concat {tag}"), i, r, c, Some(list.to_vec()), 32, 0);
            }
            p.kdkf("l concat nolist", i, r, c, None, 32, 0);
            p.kdkf("l concat flag", i, r, c, Some(all[..4].to_vec()), 32, 1);
            let mut four = all[..4].to_vec();
            four[0] = name("SHA512");
            for cap in [64, 70, 200] {
                p.kdkf(&format!("l concat sha512 {cap}"), i, r, c, Some(four.clone()), cap, 0);
            }
            four[0] = name("MD5");
            p.kdkf("l concat md5", i, r, c, Some(four), 40, 0);
            let order: List = vec![name("SHA256"), v.clone(), u.clone(), id.clone()];
            p.kdkf("l concat order", i, r, c, Some(order.clone()), 32, 0);
            let mut twice = order.clone();
            twice.push(buf(KDF_PARTYUINFO, b"Carol"));
            p.kdkf("l concat twice", i, r, c, Some(twice), 32, 0);
            let empty: List = vec![name("SHA256"), buf(KDF_ALGORITHMID, b""), buf(KDF_PARTYUINFO, b""), buf(KDF_PARTYVINFO, b"")];
            p.kdkf("l concat empty", i, r, c, Some(empty), 32, 0);
            let hk: List = vec![name("SHA256"), (19, vec![0x5A; 16]), (20, vec![0x1F; 10])];
            p.kdkf("l hkdf all", i, r, "HKDF", Some(hk.clone()), 42, 0);
            p.kdkf("l hkdf all 32", i, r, "HKDF", Some(hk.clone()), 32, 0);
            p.kdkf("l hkdf all null", i, r, "HKDF", Some(hk.clone()), -1, 0);
            p.kdkf("l hkdf hash only", i, r, "HKDF", Some(hk[..1].to_vec()), 42, 0);
            p.kdkf("l hkdf hash salt", i, r, "HKDF", Some(hk[..2].to_vec()), 42, 0);
            p.kdkf("l hkdf salt info", i, r, "HKDF", Some(hk[1..].to_vec()), 42, 0);
            p.kdkf("l hkdf hash info", i, r, "HKDF", Some(vec![hk[0].clone(), hk[2].clone()]), 42, 0);
            let mut hk384 = hk.clone();
            hk384[0] = name("SHA384");
            p.kdkf("l hkdf sha384", i, r, "HKDF", Some(hk384.clone()), 42, 0);
            p.kdkf("l hkdf nolist", i, r, "HKDF", None, 42, 0);
            p.kdkf("l hkdf flag", i, r, "HKDF", Some(hk384), 42, 1);
            p.kdkf("l hash sha256", i, r, "HASH", Some(vec![name("SHA256")]), 64, 0);
            p.kdkf("l hmac sha256 flag", i, r, "HMAC", Some(vec![name("SHA256")]), 64, 1);
            let tls: List = vec![buf(KDF_TLS_PRF_LABEL, b"master secret"), buf(KDF_TLS_PRF_SEED, &[0x5E; 64])];
            p.kdkf("l tls default", i, r, "TLS_PRF", Some(tls.clone()), 48, 0);
            for v in [0x200u32, 0x305, 0x1234, 0xFEFC, 0xFE00, 0x3FF] {
                let mut list = tls.clone();
                list.push(buf(KDF_TLS_PRF_PROTOCOL, &v.to_le_bytes()));
                p.kdkf(&format!("l tls proto {v:x}"), i, r, "TLS_PRF", Some(list), 48, 0);
            }
            let mut long = tls.clone();
            long.push(buf(KDF_TLS_PRF_PROTOCOL, &0x303u64.to_le_bytes()));
            p.kdkf("l tls proto long", i, r, "TLS_PRF", Some(long), 48, 0);
            let mut sha = tls.clone();
            sha.push(name("SHA384"));
            p.kdkf("l tls sha384 noproto", i, r, "TLS_PRF", Some(sha), 48, 0);
            // Round m: SP800_56A_CONCAT's hash is the curve's.
            let i3 = p.kimp("m p384 i", P384, "ECCPRIVATEBLOB", &format!("{PRV384}{V384_GIX}{V384_GIY}{V384_I}"), 0);
            let r3 = p.kimp("m p384 rpub", P384, "ECCPUBLICBLOB", &format!("{PUB384}{V384_GRX}{V384_GRY}"), 0);
            let i5 = p.kimp("m p521 i", P521, "ECCPRIVATEBLOB", &format!("{PRV521}{V521_GIX}{V521_GIY}{V521_I}"), 0);
            let r5 = p.kimp("m p521 rpub", P521, "ECCPUBLICBLOB", &format!("{PUB521}{V521_GRX}{V521_GRY}"), 0);
            let party: List = vec![name("SHA256"), buf(KDF_ALGORITHMID, b"id"), buf(KDF_PARTYUINFO, b"u"), buf(KDF_PARTYVINFO, b"v")];
            p.kdkf("m p384 concat sha256", i3, r3, c, Some(party.clone()), 48, 0);
            p.kdkf("m p384 concat nohash", i3, r3, c, Some(party[1..].to_vec()), 48, 0);
            p.kdkf("m p521 concat sha256", i5, r5, c, Some(party.clone()), 64, 0);
            p.kdkf("m p521 concat nohash", i5, r5, c, Some(party[1..].to_vec()), 64, 0);
            let mut p384 = party.clone();
            p384[0] = name("SHA384");
            p.kdkf("m p521 concat sha384", i5, r5, c, Some(p384), 64, 0);
        },
        100,
    );
}
