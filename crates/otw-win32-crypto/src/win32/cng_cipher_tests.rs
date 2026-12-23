//! The ciphers against their published test vectors: FIPS 197, SP 800-38A
//! (ECB, CBC, CFB8, CFB128), SP 800-38D's GCM test cases, SP 800-38C's CCM
//! examples, DES's classic vector, SP 800-67's triple DES example, RFC
//! 2268 (RC2) and RC4; RFC 4493 and SP 800-38B (CMAC), NIST's GCM vectors
//! (GMAC), RFC 3394 (key wrap), IEEE 1619 (XTS-AES) and OpenSSL's DESX
//! vector (which Windows gives too).

use super::*;

pub(crate) fn unhex(text: &str) -> Vec<u8> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn ecb_hex(cipher: &Block, plain: &str) -> String {
    let mut data = unhex(plain);
    ecb(cipher, &mut data, false);
    let out = hex(&data);
    ecb(cipher, &mut data, true);
    assert_eq!(hex(&data), plain.replace(' ', ""));
    out
}

#[test]
fn aes_is_fips_197s() {
    let plain = "00112233445566778899aabbccddeeff";
    let key = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    assert_eq!(ecb_hex(&Block::aes(&key[..16]).unwrap(), plain), "69c4e0d86a7b0430d8cdb78070b4c55a");
    assert_eq!(ecb_hex(&Block::aes(&key[..24]).unwrap(), plain), "dda97ca4864cdfe06eaf70a0ec0d7191");
    assert_eq!(ecb_hex(&Block::aes(&key).unwrap(), plain), "8ea2b7ca516745bfeafc49904b496089");
    assert!(Block::aes(&key[..15]).is_none());
    assert!(Block::aes(&key[..17]).is_none());
}

const SP800_38A_KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
const SP800_38A_PLAIN: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51";

#[test]
fn ecb_cbc_and_cfb_are_sp_800_38as() {
    let cipher = Block::aes(&unhex(SP800_38A_KEY)).unwrap();
    assert_eq!(ecb_hex(&cipher, SP800_38A_PLAIN), "3ad77bb40d7a3660a89ecaf32466ef97f5d3d58503b9699de785895a96fdbaaf");
    // CBC (F.2.1), the IV left the last block; in two calls the same.
    let mut data = unhex(SP800_38A_PLAIN);
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cbc(&cipher, &mut data[..16], &mut iv, false);
    cbc(&cipher, &mut data[16..], &mut iv, false);
    assert_eq!(hex(&data), "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2");
    assert_eq!(hex(&iv), "5086cb9b507219ee95db113a917678b2");
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cbc(&cipher, &mut data, &mut iv, true);
    assert_eq!(hex(&data), SP800_38A_PLAIN);
    // CBC-AES256 (F.2.5).
    let cipher256 = Block::aes(&unhex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4")).unwrap();
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cbc(&cipher256, &mut data, &mut iv, false);
    assert_eq!(hex(&data), "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d");
    // CFB8 (F.3.7) and CFB128 (F.3.13), both ways.
    let mut data = unhex(&SP800_38A_PLAIN[..36]);
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cfb(&cipher, &mut data, &mut iv, 1, false);
    assert_eq!(hex(&data), "3b79424c9c0dd436bace9e0ed4586a4f32b9");
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cfb(&cipher, &mut data, &mut iv, 1, true);
    assert_eq!(hex(&data), &SP800_38A_PLAIN[..36]);
    let mut data = unhex(SP800_38A_PLAIN);
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cfb(&cipher, &mut data, &mut iv, 16, false);
    assert_eq!(hex(&data), "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b");
    assert_eq!(hex(&iv), "c8a64537a0b3a93fcde3cdad9f1ce58b");
    let mut iv = unhex("000102030405060708090a0b0c0d0e0f");
    cfb(&cipher, &mut data, &mut iv, 16, true);
    assert_eq!(hex(&data), SP800_38A_PLAIN);
}

const GCM_P: &str = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
const GCM_C: &str = "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091";

fn gcm_once(key: &str, nonce: &str, aad: &str, plain: &str) -> (String, String) {
    let cipher = Block::aes(&unhex(key)).unwrap();
    let mut gcm = Gcm::new(&cipher, &unhex(nonce));
    gcm.aad(&unhex(aad));
    let mut data = unhex(plain);
    gcm.crypt(&cipher, &mut data, false);
    (hex(&data), hex(&gcm.tag(&cipher)))
}

#[test]
fn gcm_is_the_test_cases_of_its_specification() {
    let zero = "00000000000000000000000000000000";
    assert_eq!(gcm_once(zero, &zero[..24], "", ""), (String::new(), "58e2fccefa7e3061367f1d57a4e7455a".into()));
    assert_eq!(gcm_once(zero, &zero[..24], "", zero), ("0388dace60b6a392f328c2b971b2fe78".into(), "ab6e47d42cec13bdf53a67b21257bddf".into()));
    let key = "feffe9928665731c6d6a8f9467308308";
    let aad = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
    assert_eq!(gcm_once(key, "cafebabefacedbaddecaf888", aad, GCM_P), (GCM_C.into(), "5bc94fbc3221a5db94fae95ae7121a47".into()));
    // Test case 5: an 8-byte IV (GHASHed into J0).
    assert_eq!(
        gcm_once(key, "cafebabefacedbad", aad, GCM_P).1,
        "3612d2e79e3b0785561be14aaca2fccb"
    );
    // In parts (chained calls): the same ciphertext and tag; decrypting
    // makes the same tag.
    let cipher = Block::aes(&unhex(key)).unwrap();
    let mut gcm = Gcm::new(&cipher, &unhex("cafebabefacedbaddecaf888"));
    gcm.aad(&unhex(aad));
    let mut data = unhex(GCM_P);
    let (first, rest) = data.split_at_mut(16);
    gcm.crypt(&cipher, first, false);
    let (second, third) = rest.split_at_mut(32);
    gcm.crypt(&cipher, second, false);
    gcm.crypt(&cipher, third, false);
    assert_eq!(hex(&data), GCM_C);
    assert_eq!(hex(&gcm.tag(&cipher)), "5bc94fbc3221a5db94fae95ae7121a47");
    let mut gcm = Gcm::new(&cipher, &unhex("cafebabefacedbaddecaf888"));
    gcm.aad(&unhex(aad));
    gcm.crypt(&cipher, &mut data, true);
    assert_eq!(hex(&data), GCM_P);
    assert_eq!(hex(&gcm.tag(&cipher)), "5bc94fbc3221a5db94fae95ae7121a47");
}

#[test]
fn ccm_is_sp_800_38cs_examples() {
    let cipher = Block::aes(&unhex("404142434445464748494a4b4c4d4e4f")).unwrap();
    let mut data = unhex("20212223");
    let tag = ccm_encrypt(&cipher, &unhex("10111213141516"), &unhex("0001020304050607"), &mut data, 4);
    assert_eq!((hex(&data), hex(&tag)), ("7162015b".into(), "4dac255d".into()));
    let mut data = unhex("202122232425262728292a2b2c2d2e2f");
    let nonce = unhex("1011121314151617");
    let aad = unhex("000102030405060708090a0b0c0d0e0f");
    let tag = ccm_encrypt(&cipher, &nonce, &aad, &mut data, 6);
    assert_eq!((hex(&data), hex(&tag)), ("d2a1f0e051ea5f62081a7792073d593d".into(), "1fc64fbfaccd".into()));
    let tag = ccm_decrypt(&cipher, &nonce, &aad, &mut data, 6);
    assert_eq!((hex(&data), hex(&tag)), ("202122232425262728292a2b2c2d2e2f".into(), "1fc64fbfaccd".into()));
    // Example 3: a 12-byte nonce, 20 bytes of data, an 8-byte tag.
    let mut data = unhex("202122232425262728292a2b2c2d2e2f3031323334353637");
    let tag = ccm_encrypt(&cipher, &unhex("101112131415161718191a1b"), &unhex("000102030405060708090a0b0c0d0e0f10111213"), &mut data, 8);
    assert_eq!(hex(&data), "e3b201a9f5b71a7a9b1ceaeccd97e70b6176aad9a4428aa5");
    assert_eq!(hex(&tag), "484392fbc1b09951");
}

#[test]
fn des_and_triple_des_are_the_standards() {
    let des = Block::Des(Des::new(&unhex("133457799bbcdff1")));
    assert_eq!(ecb_hex(&des, "0123456789abcdef"), "85e813540f0ab405");
    let key = unhex("0123456789abcdef23456789abcdef01456789abcdef0123");
    let des3 = Block::Des3(Box::new([Des::new(&key[..8]), Des::new(&key[8..16]), Des::new(&key[16..])]));
    assert_eq!(ecb_hex(&des3, &hex(b"The qufck brown fox jump")), "a826fd8ce53b855fcce21c8112256fe668d5c05dd9b6b900");
}

#[test]
fn rc2_is_rfc_2268s() {
    let cases = [
        ("0000000000000000", 63, "0000000000000000", "ebb773f993278eff"),
        ("ffffffffffffffff", 64, "ffffffffffffffff", "278b27e42e2f0d49"),
        ("3000000000000000", 64, "1000000000000001", "30649edf9be7d2c2"),
        ("88", 64, "0000000000000000", "61a8a244adacccf0"),
        ("88bca90e90875a", 64, "0000000000000000", "6ccf4308974c267f"),
        ("88bca90e90875a7f0f79c384627bafb2", 64, "0000000000000000", "1a807d272bbe5db1"),
        ("88bca90e90875a7f0f79c384627bafb2", 128, "0000000000000000", "2269552ab0f85ca6"),
        ("88bca90e90875a7f0f79c384627bafb216f80a6f85920584c42fceb0be255daf1e", 129, "0000000000000000", "5b78d3a43dfff1f1"),
    ];
    for (key, bits, plain, expected) in cases {
        assert_eq!(ecb_hex(&Block::Rc2(Rc2::new(&unhex(key), bits)), plain), expected, "{key} {bits}");
    }
}

#[test]
fn rc4_goes_on_across_calls() {
    let mut rc4 = Rc4::new(b"Key");
    let mut data = b"Plaintext".to_vec();
    rc4.apply(&mut data);
    assert_eq!(hex(&data), "bbf316e8d940af0ad3");
    let mut rc4 = Rc4::new(b"Key");
    let (mut a, mut b) = (b"Plain".to_vec(), b"text".to_vec());
    rc4.apply(&mut a);
    rc4.apply(&mut b);
    assert_eq!(hex(&a) + &hex(&b), "bbf316e8d940af0ad3");
}

// ---- #1638: CMAC, GMAC, key wrap, XTS-AES, DESX ----

const M64: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";

fn cmac_hex(key: &str, data: &[u8]) -> String {
    let mut c = Cmac::new(Block::aes(&unhex(key)).unwrap());
    c.update(data);
    hex(&c.finish())
}

#[test]
fn cmac_is_rfc_4493s_and_sp_800_38bs() {
    let m = unhex(M64);
    // RFC 4493 4 (AES-128), SP 800-38B D.2 and D.3 (AES-192, AES-256).
    let k128 = "2b7e151628aed2a6abf7158809cf4f3c";
    assert_eq!(cmac_hex(k128, &[]), "bb1d6929e95937287fa37d129b756746");
    assert_eq!(cmac_hex(k128, &m[..16]), "070a16b46b4d4144f79bdd9dd04a287c");
    assert_eq!(cmac_hex(k128, &m[..40]), "dfa66747de9ae63030ca32611497c827");
    assert_eq!(cmac_hex(k128, &m), "51f0bebf7e3b9d92fc49741779363cfe");
    let k192 = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
    assert_eq!(cmac_hex(k192, &[]), "d17ddf46adaacde531cac483de7a9367");
    assert_eq!(cmac_hex(k192, &m[..40]), "8a1de5be2eb31aad089a82e6ee908b0e");
    let k256 = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    assert_eq!(cmac_hex(k256, &[]), "028962f61b7bf89efc6b551f4667d983");
    assert_eq!(cmac_hex(k256, &m), "e1992190549f6ed5696a2c056c315410");
    // In pieces (a whole block held back until more comes), and again
    // after a finish.
    let mut c = Cmac::new(Block::aes(&unhex(k128)).unwrap());
    for piece in [&m[..5], &m[5..16], &m[16..16], &m[16..32], &m[32..40]] {
        c.update(piece);
    }
    assert_eq!(hex(&c.finish()), "dfa66747de9ae63030ca32611497c827");
    c.update(&m[..16]);
    assert_eq!(hex(&c.finish()), "070a16b46b4d4144f79bdd9dd04a287c");
    assert_eq!(hex(&c.finish()), "bb1d6929e95937287fa37d129b756746");
}

#[test]
fn gmac_is_gcm_with_no_plaintext() {
    // NIST's gcmEncryptExtIV128 (PTlen 0, AADlen 128, count 0).
    let cipher = Block::aes(&unhex("77be63708971c4e240d1cb79e8d77feb")).unwrap();
    let tag = gmac(&cipher, &unhex("e0e00f19fed7ba0136a797f3"), &unhex("7a43ec1d9c0a5a78a0b16533a6213cab"));
    assert_eq!(hex(&tag), "209fcc8d3675ed938e9c7166709dd946");
}

fn ecb_wrap(kek: &str, key: &str) -> String {
    let kek = Block::aes(&unhex(kek)).unwrap();
    hex(&wrap(|b| kek.encrypt(b), &unhex(key)).unwrap().data)
}

#[test]
fn key_wrap_is_rfc_3394s() {
    let kek = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let key = "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f";
    let cases = [
        (32, 32, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"),
        (48, 32, "96778b25ae6ca435f92b5b97c050aed2468ab8a17ad84e5d"),
        (64, 32, "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7"),
        (48, 48, "031d33264e15d33268f24ec260743edce1c6c7ddee725a936ba814915c6762d2"),
        (64, 48, "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1"),
        (64, 64, "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"),
    ];
    for (kek_hex, key_hex, wrapped) in cases {
        let (kek, key) = (&kek[..kek_hex], &key[..key_hex]);
        assert_eq!(ecb_wrap(kek, key), wrapped, "{kek} {key}");
        let block = Block::aes(&unhex(kek)).unwrap();
        let back = unwrap(|b| block.decrypt(b), &unhex(wrapped)).unwrap();
        assert_eq!(hex(&back.data), key);
    }
    // A changed byte: no key; lengths no wrapped key has: None.
    let block = Block::aes(&unhex(&kek[..32])).unwrap();
    let mut bad = unhex("1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe6");
    assert!(unwrap(|b| block.decrypt(b), &bad).unwrap().data.is_empty());
    bad.pop();
    assert!(unwrap(|b| block.decrypt(b), &bad).is_none());
    assert!(unwrap(|b| block.decrypt(b), &[0; 8]).is_none());
    assert!(wrap(|b| block.encrypt(b), &[0; 5]).is_none());
    // One block (a DES key) goes through the six rounds too, as Windows wraps it.
    assert_eq!(ecb_wrap(&kek[..32], "133457799bbcdff1"), "f0d6079988bcf057af7fec57f155a13a");
}

fn xts_hex(key: &str, unit: u128, plain: &str) -> String {
    let key = unhex(key);
    let (k1, k2) = (Block::aes(&key[..key.len() / 2]).unwrap(), Block::aes(&key[key.len() / 2..]).unwrap());
    let mut data = unhex(plain);
    xts(&k1, &k2, &mut data, unit, false);
    let out = hex(&data);
    xts(&k1, &k2, &mut data, unit, true);
    assert_eq!(hex(&data), plain);
    out
}

#[test]
fn xts_is_ieee_1619s() {
    // Vectors 1 and 2, and 15 (ciphertext stealing, 17 bytes).
    assert_eq!(xts_hex(&"00".repeat(32), 0, &"00".repeat(32)), "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e");
    assert_eq!(
        xts_hex(&("11".repeat(16) + &"22".repeat(16)), 0x33_3333_3333, &"44".repeat(32)),
        "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0"
    );
    let k15 = "fffefdfcfbfaf9f8f7f6f5f4f3f2f1f0bfbebdbcbbbab9b8b7b6b5b4b3b2b1b0";
    assert_eq!(xts_hex(k15, 0x12_3456_789a, "000102030405060708090a0b0c0d0e0f10"), "6c1625db4671522d3d7599601de7ca09ed");
    // Other partial lengths go back to their plaintext.
    for n in [18, 31, 33, 47] {
        let plain: String = (0..n).map(|i: u8| format!("{i:02x}")).collect();
        xts_hex(k15, 7, &plain);
    }
}

#[test]
fn desx_whitens_around_des() {
    // The DES key alone with zero whitening keys is DES.
    let desx = |key: &str| Block::desx(&unhex(key));
    assert_eq!(ecb_hex(&desx("133457799bbcdff100000000000000000000000000000000"), "0123456789abcdef"), "85e813540f0ab405");
    // The second 8 bytes XOR the plaintext, the third the ciphertext.
    assert_eq!(ecb_hex(&desx("133457799bbcdff10000000000000000ffffffffffffffff"), "0123456789abcdef"), "7a17ecabf0f54bfa");
    assert_eq!(ecb_hex(&desx("133457799bbcdff1ffffffffffffffff0000000000000000"), "0123456789abcdef"), "4ab65b3d4b061518");
    // OpenSSL's DESX-CBC vector (Windows' bytes too).
    let cipher = desx("0123456789abcdeff1e0d3c2b5a49786fedcba9876543210");
    let mut data = unhex("37363534333231204e6f77206973207468652074696d6520666f722000000000");
    let mut iv = unhex("fedcba9876543210");
    cbc(&cipher, &mut data, &mut iv, false);
    assert_eq!(hex(&data), "846b2914851e9a2954732f8aa0a611c115cdc2d7951b1053a63c5e03b21aa3c4");
}
