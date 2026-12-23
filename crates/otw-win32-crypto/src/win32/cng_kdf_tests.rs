//! HMAC against RFC 4231 and RFC 2202, PBKDF2 against RFC 6070, HKDF
//! against RFC 5869.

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
