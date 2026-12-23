//! HMAC against RFC 4231 and RFC 2202, PBKDF2 against RFC 6070, HKDF
//! against RFC 5869, TLS 1.2's PRF against the TLS list's vector, the
//! concatenation KDF against RFC 7518; the #1638 KDFs replayed against
//! Windows.

use super::*;
use crate::win32::cng_cipher::tests::{hex, unhex};

#[test]
fn hmac_is_the_rfcs() {
    let key = [0x0Bu8; 20];
    let data = b"Hi There";
    assert_eq!(hex(&Hmac::mac(HashAlg::Sha256, &key, &[data])), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
    assert_eq!(
        hex(&Hmac::mac(HashAlg::Sha512, &key, &[data])),
        "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"
    );
    assert_eq!(hex(&Hmac::mac(HashAlg::Sha1, &key, &[data])), "b617318655057264e28bc0b6fb378c8ef146be00");
    assert_eq!(hex(&Hmac::mac(HashAlg::Md5, &key[..16], &[data])), "9294727a3638bb1c13f48ef8158bfc9d");
    // A key longer than a block is hashed first (RFC 4231 test 6).
    let long = [0xAAu8; 131];
    assert_eq!(
        hex(&Hmac::mac(HashAlg::Sha256, &long, &[b"Test Using Larger Than Block-Size Key - Hash Key First"])),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
    // After a finish the object starts again.
    let mut h = Hmac::new(HashAlg::Sha256, &key);
    h.update(b"Hi ");
    h.update(b"There");
    let first = h.finish();
    h.update(data);
    assert_eq!(h.finish(), first);
}

#[test]
fn pbkdf2_is_rfc_6070s() {
    assert_eq!(hex(&pbkdf2(HashAlg::Sha1, b"password", b"salt", 1, 20)), "0c60c80f961f0e71f3a9b524af6012062fe037a6");
    assert_eq!(hex(&pbkdf2(HashAlg::Sha1, b"password", b"salt", 2, 20)), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
    assert_eq!(hex(&pbkdf2(HashAlg::Sha1, b"password", b"salt", 4096, 20)), "4b007901b765489abead49d926f721d065a429c1");
    assert_eq!(
        hex(&pbkdf2(HashAlg::Sha1, b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, 25)),
        "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"
    );
}

#[test]
fn hkdf_is_rfc_5869s() {
    let ikm = [0x0Bu8; 22];
    let prk = hkdf_extract(HashAlg::Sha256, &unhex("000102030405060708090a0b0c"), &ikm);
    assert_eq!(hex(&prk), "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
    assert_eq!(
        hex(&hkdf_expand(HashAlg::Sha256, &prk, &unhex("f0f1f2f3f4f5f6f7f8f9"), 42).unwrap()),
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
    );
    // Test 3: no salt, no info.
    let prk = hkdf_extract(HashAlg::Sha256, &[], &ikm);
    assert_eq!(hex(&prk), "19ef24a32c717b167f33a91d6f648bdf96596776afdb6377ac434c1c293ccb04");
    assert_eq!(
        hex(&hkdf_expand(HashAlg::Sha256, &prk, &[], 42).unwrap()),
        "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"
    );
    assert!(hkdf_expand(HashAlg::Sha256, &prk, &[], 255 * 32).is_some());
    assert!(hkdf_expand(HashAlg::Sha256, &prk, &[], 255 * 32 + 1).is_none());
}

// ---- #1638: the TLS PRFs, SP 800-56A's concatenation KDF, CAPI_KDF ----

#[test]
fn tls12_prf_is_the_published_vector() {
    // The TLS 1.2 PRF (SHA-256) test vector posted to the IETF TLS list.
    let out = tls12_prf(HashAlg::Sha256, &unhex("9bbe436ba940f017b17652849a71db35"), b"test label", &unhex("a0ba9f936cda311827a6f796ffd5198c"), 100);
    assert_eq!(
        hex(&out),
        "e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a6b301791e90d35c9c9a46b4e14baf9af0fa022f7077def17abfd3797c0564bab4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff70187347b66"
    );
    // P_hash is the same past any length's cut.
    assert_eq!(p_hash(HashAlg::Sha256, b"k", b"s", 33)[..20], p_hash(HashAlg::Sha256, b"k", b"s", 20)[..]);
}

#[test]
fn tls1_prf_splits_the_secret() {
    // An even secret: two halves; an odd one shares its middle byte
    // (Windows' bytes for these are replayed in the BCRYPT test below).
    let secret: Vec<u8> = (0..33).collect();
    let out = tls1_prf(&secret, b"L", b"S", 40);
    let md5 = p_hash(HashAlg::Md5, &secret[..17], b"LS", 40);
    let sha1 = p_hash(HashAlg::Sha1, &secret[16..], b"LS", 40);
    assert_eq!(out, md5.iter().zip(&sha1).map(|(a, b)| a ^ b).collect::<Vec<u8>>());
    // No secret at all: both halves empty.
    assert_eq!(tls1_prf(&[], b"L", b"S", 8).len(), 8);
}

#[test]
fn concat_kdf_is_rfc_7518s_example() {
    // RFC 7518 Appendix C: ECDH-ES's key for A128GCM, Alice and Bob.
    let z = unhex("9e56d91d817135d372834283bf84269cfb316ea3da806a48f6daa7798cfe90c4");
    let other = unhex("000000074131323847434d00000005416c69636500000003426f6200000080");
    assert_eq!(hex(&concat_kdf(HashAlg::Sha256, &z, &other, 16)), "56aa8deaf8236d205c2228cd71a7101a");
}

#[test]
fn capi_kdf_is_crypt_derive_keys() {
    // The hash of the secret; past it the hashes of 64 bytes of 0x36 and
    // of 0x5C XORed with it (also for SHA-512's 64-byte hash), at most two
    // hashes' bytes: Windows' bytes (bcrypt1611.c round i).
    let secret: Vec<u8> = (0..20).collect();
    assert_eq!(hex(&capi_kdf(HashAlg::Sha1, &secret, 16).unwrap()), "602c63d2f3d13ca3206cdf204cde24e7");
    assert_eq!(hex(&capi_kdf(HashAlg::Sha1, &secret, 21).unwrap()), "2b0122ee38aa6ed62c13595bbebf4d04a17d936493");
    assert_eq!(hex(&capi_kdf(HashAlg::Md5, &secret, 24).unwrap()), "ef555931e35f7d8b60f871b358ff185b521a920514221a66");
    assert_eq!(hex(&capi_kdf(HashAlg::Sha512, &secret, 100).unwrap()[..20]), "fa53a3b15f3784dc0945cb3eb64dee9a26049c76");
    assert_eq!(capi_kdf(HashAlg::Sha1, &secret, 40).map(|v| v.len()), Some(40));
    assert_eq!(capi_kdf(HashAlg::Sha1, &secret, 41), None);
}

// ---- The new KDFs through BCryptKeyDerivation, replayed against Windows
// (bcrypt1611.c's `round_i_kdfs`, run 51344212567) ----

mod replay {
    use crate::win32::cng_cipher::tests::unhex;
    use crate::win32::cng_keys::tests::{both, hash_param, Probe};

    const MS: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
    const SEED: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf";

    fn label() -> (u32, Vec<u8>) {
        (4, b"master secret".to_vec())
    }

    fn seed(n: usize) -> (u32, Vec<u8>) {
        (5, unhex(SEED)[..n].to_vec())
    }

    fn tls(p: &mut Probe) {
        let k = p.mk("i tls11", 0x361, MS);
        p.props("TLS11key", k);
        p.kdf_run("i tls11 48", k, &[label(), seed(64)], 48);
        p.kdf_run("i tls11 100", k, &[label(), seed(64)], 100);
        p.kdf_run("i tls11 nolabel", k, &[seed(64)], 48);
        p.kdf_run("i tls11 noseed", k, &[label()], 48);
        p.kdf_null("i tls11 noparams", k, 48);
        p.kdf_run("i tls11 seed32", k, &[label(), seed(32)], 48);
        p.kdf_run("i tls11 hash", k, &[label(), seed(64), hash_param("SHA256", true)], 48);
        p.kdf_run("i tls11 proto", k, &[label(), seed(64), (7, 0x0303u32.to_le_bytes().to_vec())], 48);
        p.kdf_run("i tls11 label0", k, &[(4, Vec::new()), seed(64)], 48);
        let k = p.mk("i tls11 odd", 0x361, "000102030405060708090a0b0c0d0e0f1011121314151617181920212223242526");
        p.kdf_run("i tls11 odd", k, &[label(), seed(64)], 48);
        p.mk("i tls11 0", 0x361, "");
        let k = p.mk("i tls12", 0x371, MS);
        p.kdf_run("i tls12 nohash", k, &[label(), seed(64)], 48);
        for (tag, hash, n) in [
            ("i tls12 sha256", "SHA256", 48),
            ("i tls12 sha256 100", "SHA256", 100),
            ("i tls12 sha384", "SHA384", 48),
            ("i tls12 sha512", "SHA512", 48),
            ("i tls12 sha1", "SHA1", 48),
            ("i tls12 md5", "MD5", 48),
            ("i tls12 lower", "sha256", 48),
        ] {
            p.kdf_run(tag, k, &[label(), seed(64), hash_param(hash, true)], n);
        }
        p.kdf_run("i tls12 seed32", k, &[label(), seed(32), hash_param("SHA256", true)], 48);
        p.kdf_run("i tls12 nolabel", k, &[seed(64), hash_param("SHA256", true)], 48);
        // The published TLS 1.2 vector.
        let k = p.mk("i tls12v", 0x371, "9bbe436ba940f017b17652849a71db35");
        p.kdf_run("i tls12v", k, &[(4, b"test label".to_vec()), (5, unhex("a0ba9f936cda311827a6f796ffd5198c")), hash_param("SHA256", true)], 100);
        p.props("TLS11_H", 0x361);
        p.props("TLS12_H", 0x371);
    }

    #[test]
    fn the_tls_prfs_are_windows() {
        both(tls, 30);
    }

    fn concat_and_capi(p: &mut Probe) {
        let k = p.mk("i concat", 0x351, "9e56d91d817135d372834283bf84269cfb316ea3da806a48f6daa7798cfe90c4");
        p.props("CONCATkey", k);
        let rest = |id: Vec<u8>| vec![(8, id), (9, unhex("00000005416c696365")), (10, unhex("00000003426f62")), (11, unhex("00000080"))];
        let id = unhex("000000074131323847434d");
        let with = |hash: &str, id: &[u8]| {
            let mut list = vec![hash_param(hash, true)];
            list.extend(rest(id.to_vec()));
            list
        };
        p.kdf_run("i concat", k, &with("SHA256", &id), 16);
        p.kdf_run("i concat 80", k, &with("SHA256", &id), 80);
        p.kdf_run("i concat nohash", k, &rest(id.clone()), 16);
        p.kdf_run("i concat onlyhash", k, &[hash_param("SHA256", true)], 16);
        p.kdf_null("i concat noparams", k, 16);
        p.kdf_run("i concat nopub", k, &with("SHA256", &id)[..4], 16);
        let mut priv_ = with("SHA256", &id);
        priv_.push((12, vec![1, 2]));
        p.kdf_run("i concat priv", k, &priv_, 16);
        p.kdf_run("i concat sha1", k, &with("SHA1", &id), 32);
        p.kdf_run("i concat sha512", k, &with("SHA512", &id), 16);
        p.kdf_run("i concat md5", k, &with("MD5", &id), 16);
        p.kdf_run("i concat alg0", k, &with("SHA256", &[]), 16);
        let k = p.mk("i capi", 0x321, "000102030405060708090a0b0c0d0e0f10111213");
        p.props("CAPIkey", k);
        for (tag, hash, n) in [
            ("i capi sha1 16", "SHA1", 16),
            ("i capi sha1 20", "SHA1", 20),
            ("i capi sha1 21", "SHA1", 21),
            ("i capi sha1 32", "SHA1", 32),
            ("i capi sha1 40", "SHA1", 40),
            ("i capi sha1 41", "SHA1", 41),
            ("i capi sha256 32", "SHA256", 32),
            ("i capi sha256 48", "SHA256", 48),
            ("i capi md5 24", "MD5", 24),
            ("i capi sha512 64", "SHA512", 64),
            ("i capi sha512 100", "SHA512", 100),
        ] {
            p.kdf_run(tag, k, &[hash_param(hash, true)], n);
        }
        p.kdf_null("i capi nohash", k, 16);
        let k = p.mk("i capi 32", 0x321, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        p.kdf_run("i capi32 sha1 24", k, &[hash_param("SHA1", true)], 24);
        p.kdf_run("i capi32 sha256 48", k, &[hash_param("SHA256", true)], 48);
        let k = p.mk("i capi 4", 0x321, "00010203");
        p.kdf_run("i capi4 sha1 24", k, &[hash_param("SHA1", true)], 24);
        p.props("CAPI_H", 0x321);
        p.props("CONCAT_H", 0x351);
    }

    #[test]
    fn the_concat_and_capi_kdfs_are_windows() {
        both(concat_and_capi, 40);
    }
}
