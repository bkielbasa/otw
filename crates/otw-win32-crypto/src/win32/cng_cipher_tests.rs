//! The ciphers against their published test vectors: FIPS 197, SP 800-38A
//! (ECB, CBC, CFB8, CFB128), SP 800-38D's GCM test cases, SP 800-38C's CCM
//! examples, DES's classic vector, SP 800-67's triple DES example, RFC
//! 2268 (RC2) and RC4.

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
