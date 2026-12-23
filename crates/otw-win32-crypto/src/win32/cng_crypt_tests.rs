//! DESX and XTS-AES encryption replayed against Windows: the calls of
//! scripts/windows-oracle/bcrypt1611.c rounds i and j (`round_i_desx`,
//! `round_i_xts`, round j's XTS-AES lines), every line one Windows 11
//! printed (testdata/bcrypt1611-windows-x86.txt and -x64.txt, run
//! 51344212567).

use crate::win32::cng_keys::tests::{both, Probe};

const XTS: u32 = 0x381;
const Z32: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const UNIT0: Option<&str> = Some("0000000000000000");

fn mbl(p: &mut Probe, tag: &str, k: u32, v: u32) {
    p.setp(tag, k, "MessageBlockLength", Some(&v.to_le_bytes()));
}

#[test]
fn desx_is_windows() {
    const KX: &str = "0123456789abcdeff1e0d3c2b5a49786fedcba9876543210";
    const PX: &str = "37363534333231204e6f77206973207468652074696d6520666f722000000000";
    const IV: Option<&str> = Some("fedcba9876543210");
    both(
        |p| {
            let a = p.open("DESX");
            p.props("DESX", a);
            let k = p.mk("i desx", a, KX);
            p.props("DESXkey", k);
            p.run("i desx cbc", false, k, PX, 0, IV, 512, 0);
            p.run("i desx cbc dec", true, k, "846b2914851e9a2954732f8aa0a611c115cdc2d7951b1053a63c5e03b21aa3c4", 0, IV, 512, 0);
            p.run("i desx cbc pad", false, k, "3736353433323120", 0, IV, 512, 1);
            p.mk("i desx16", a, "0123456789abcdeff1e0d3c2b5a49786");
            p.mk("i desx32", a, "0123456789abcdeff1e0d3c2b5a49786fedcba987654321000112233445566");
            p.setmode("i desx ECB", a, "ChainingModeECB", true);
            for (tag, key) in [
                ("i desx w00", "133457799bbcdff100000000000000000000000000000000"),
                ("i desx wf0", "133457799bbcdff1ffffffffffffffff0000000000000000"),
                ("i desx w0f", "133457799bbcdff10000000000000000ffffffffffffffff"),
            ] {
                let k = p.mk(tag, a, key);
                p.run(&format!("{tag} enc"), false, k, "0123456789abcdef", 0, None, 512, 0);
            }
            let k = p.mk("i desx ecb", a, KX);
            p.run("i desx ecb enc", false, k, PX, 0, None, 512, 0);
            p.run("i desx ecb dec", true, k, PX, 0, None, 512, 0);
            p.setmode("i desx CFB", a, "ChainingModeCFB", true);
            let k = p.mk("i desx cfb", a, KX);
            p.run("i desx cfb enc", false, k, "373635343332312041", 0, IV, 512, 0);
            p.setmode("i desx GCM", a, "ChainingModeGCM", true);
            p.mk("i desx 221", 0x221, KX);
            for (who, h) in [("DESX_221", 0x221), ("DESX_231", 0x231), ("DESX_241", 0x241)] {
                p.props(who, h);
            }
        },
        60,
    );
}

#[test]
fn xts_aes_is_windows() {
    both(
        |p| {
            let a = p.open("XTS-AES");
            p.props("XTS-AES", a);
            p.props("XTS_H", XTS);
            let k = p.mk("i xts", a, Z32);
            p.props("XTSkey", k);
            // No data unit set yet.
            p.run("i xts enc nombl", false, k, Z32, 0, UNIT0, 512, 0);
            mbl(p, "i xts MBL32", k, 32);
            p.prop1("i xts after MBL", k, "MessageBlockLength");
            p.run("i xts enc", false, k, Z32, 0, UNIT0, 512, 0);
            p.run("i xts enc iv16", false, k, Z32, 0, Some("00000000000000000000000000000000"), 512, 0);
            p.run("i xts enc iv4", false, k, Z32, 0, Some("00000000"), 512, 0);
            p.run("i xts enc noiv", false, k, Z32, 0, None, 512, 0);
            p.run("i xts enc two", false, k, &Z32.repeat(2), 0, UNIT0, 512, 0);
            p.run("i xts enc 16", false, k, &Z32[..32], 0, UNIT0, 512, 0);
            p.run("i xts enc pad", false, k, Z32, 0, UNIT0, 512, 1);
            p.run("i xts q", false, k, Z32, 0, UNIT0, -1, 0);
            p.run("i xts short", false, k, Z32, 0, UNIT0, 16, 0);
            p.run("i xts dec", true, k, "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e", 0, UNIT0, 512, 0);
            mbl(p, "i xts MBL16", k, 16);
            p.run("i xts mbl16 enc", false, k, Z32, 0, UNIT0, 512, 0);
            mbl(p, "i xts MBL17", k, 17);
            p.prop1("i xts after MBL17", k, "MessageBlockLength");
            for (tag, v) in [("i xts MBL0", 0), ("i xts MBL15", 15), ("i xts MBL4096", 4096), ("i xts MBLbig", 0x100_0000)] {
                mbl(p, tag, k, v);
            }
            p.setmode("i xts CBC", k, "ChainingModeCBC", true);
            // IEEE 1619 vector 2, then its two blocks as two data units.
            let k = p.mk("i xts2", XTS, "1111111111111111111111111111111122222222222222222222222222222222");
            mbl(p, "i xts2 MBL32", k, 32);
            let unit = Some("3333333333000000");
            p.run("i xts2 enc", false, k, &"44".repeat(32), 0, unit, 512, 0);
            p.run("i xts2 dec", true, k, "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0", 0, unit, 512, 0);
            mbl(p, "i xts2 MBL16", k, 16);
            p.run("i xts2 mbl16 enc", false, k, &"44".repeat(32), 0, unit, 512, 0);
            // Key sizes: 32, 48 and 64 bytes (more: the first 64).
            for (tag, n) in [("i xts48", 48), ("i xts64", 64), ("i xts16", 16), ("i xts33", 33)] {
                p.mk(tag, XTS, &"5a".repeat(n));
            }
            let k = p.mk("i xts64", XTS, "27182818284590452353602874713526624977572470936999595749669676273141592653589793238462643383279502884197169399375105820974944592");
            p.props("XTSkey64", k);
            mbl(p, "i xts64 MBL32", k, 32);
            p.run("i xts64 enc", false, k, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f", 0, Some("ff00000000000000"), 512, 0);
            // Round j: AES-192's halves; 65 bytes kept as 64; 40 refused.
            let k = p.mk("j xts48", XTS, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f");
            p.props("j XTSkey48", k);
            mbl(p, "j xts48 MBL32", k, 32);
            p.run("j xts48 enc", false, k, Z32, 0, Some("0100000000000000"), 512, 0);
            let k = p.mk("j xts65", XTS, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f40");
            p.prop1("j xts65", k, "KeyLength");
            p.mk("j xts40", XTS, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f2021222324252627");
            let k = p.mk("j xts", XTS, "1111111111111111111111111111111122222222222222222222222222222222");
            p.prop1("j xts", k, "IV");
            mbl(p, "j xts MBL32", k, 32);
            let c = "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0";
            p.run("j xts dec48", true, k, &format!("{c}{}", &c[..32]), 0, unit, 512, 0);
            p.run("j xts dec q", true, k, c, 0, unit, -1, 0);
            p.run("j xts enc flags", false, k, &"44".repeat(32), 0, unit, 512, 2);
            p.run("j xts enc ffff", false, k, &"44".repeat(65), 0, Some("ffffffffffffffff"), 512, 0);
            p.run("j xts enc empty", false, k, "", 0, unit, 512, 0);
        },
        70,
    );
}
