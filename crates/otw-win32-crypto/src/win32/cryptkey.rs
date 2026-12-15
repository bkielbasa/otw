//! CryptoAPI's RSA public keys (#148): a key made of a certificate's
//! SubjectPublicKeyInfo (CRYPT32's `CryptImportPublicKeyInfo`) and the
//! check of an RSA PKCS#1 v1.5 signature over a hash with it (ADVAPI32's
//! `CryptVerifySignature`). Firefox's updater checks an update archive's
//! (MAR's) signature this way: SHA-384 and Mozilla's 4096-bit keys.
//!
//! CryptoAPI keeps big numbers little-endian: a signature passed to
//! `CryptVerifySignature` has its least significant byte first, the
//! reverse of what PKCS#1, openssl or a MAR file have (the updater turns
//! the MAR's signature around before it asks).
//!
//! The RSA itself is RustCrypto's `rsa`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use rsa::{pkcs1v15::Pkcs1v15Sign, BigUint, RsaPublicKey};

use crate::win32::trust::der;

pub const CALG_MD5: u32 = 0x8003;
pub const CALG_SHA1: u32 = 0x8004;
pub const CALG_SHA_256: u32 = 0x800C;
pub const CALG_SHA_384: u32 = 0x800D;
pub const CALG_SHA_512: u32 = 0x800E;
/// An RSA key for signatures and key exchange, as CryptImportPublicKeyInfo
/// makes of an rsaEncryption key.
pub const CALG_RSA_KEYX: u32 = 0xA400;
pub const CALG_RSA_SIGN: u32 = 0x2400;

pub const NTE_BAD_HASH: u32 = 0x8009_0002;
pub const NTE_BAD_KEY: u32 = 0x8009_0003;
pub const NTE_BAD_SIGNATURE: u32 = 0x8009_0006;
pub const NTE_BAD_ALGID: u32 = 0x8009_0008;
pub const NTE_BAD_FLAGS: u32 = 0x8009_0009;
/// CRYPT_E_ASN1_BADTAG: the key's encoding is not an RSAPublicKey.
pub const CRYPT_E_ASN1_BADTAG: u32 = 0x8009_310B;

/// CryptVerifySignature's flags.
pub const CRYPT_NOHASHOID: u32 = 0x1;
pub const CRYPT_TYPE2_FORMAT: u32 = 0x2;
pub const CRYPT_X931_FORMAT: u32 = 0x4;

/// szOID_RSA_RSA, the only kind of key made here.
pub const OID_RSA_RSA: &str = "1.2.840.113549.1.1.1";

/// An RSA public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub algorithm: u32,
    /// The modulus and the public exponent, big-endian.
    pub modulus: Vec<u8>,
    pub exponent: Vec<u8>,
}

impl Key {
    /// The modulus's size in bits (KP_KEYLEN).
    pub fn bits(&self) -> u32 {
        let modulus = trim(&self.modulus);
        match modulus.first() {
            Some(&top) => (modulus.len() as u32 - 1) * 8 + (8 - top.leading_zeros()),
            None => 0,
        }
    }
}

fn trim(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

/// A key of a SubjectPublicKeyInfo's algorithm (its OID's dotted text)
/// and key bits (the BIT STRING's bytes: a DER RSAPublicKey), as
/// CryptImportPublicKeyInfoEx makes one; `algorithm` is the CALG asked
/// for (0: CALG_RSA_KEYX).
pub fn import_public_key_info(oid: &str, bits: &[u8], algorithm: u32) -> Result<Key, u32> {
    if oid != OID_RSA_RSA {
        return Err(NTE_BAD_ALGID);
    }
    let algorithm = match algorithm {
        0 => CALG_RSA_KEYX,
        CALG_RSA_KEYX | CALG_RSA_SIGN => algorithm,
        _ => return Err(NTE_BAD_ALGID),
    };
    let sequence = der::parse(bits).filter(|s| s.tag == der::SEQUENCE).ok_or(CRYPT_E_ASN1_BADTAG)?;
    let mut parts = sequence.children();
    let modulus = parts.next(der::INTEGER).ok_or(CRYPT_E_ASN1_BADTAG)?;
    let exponent = parts.next(der::INTEGER).ok_or(CRYPT_E_ASN1_BADTAG)?;
    let key = Key { algorithm, modulus: trim(modulus.value).to_vec(), exponent: trim(exponent.value).to_vec() };
    if key.modulus.is_empty() || key.exponent.is_empty() {
        return Err(NTE_BAD_KEY);
    }
    Ok(key)
}

/// A CryptoAPI key blob's type (BLOBHEADER.bType).
pub const PUBLICKEYBLOB: u8 = 0x06;
pub const PRIVATEKEYBLOB: u8 = 0x07;
pub const NTE_BAD_TYPE: u32 = 0x8009_000A;
pub const NTE_BAD_VER: u32 = 0x8009_0007;
pub const NTE_BAD_DATA: u32 = 0x8009_0005;

/// A key of a CryptoAPI key blob, as CryptImportKey makes one: a
/// PUBLICKEYBLOB (BLOBHEADER, RSAPUBKEY "RSA1", the modulus
/// little-endian), or the public half of an RSA PRIVATEKEYBLOB ("RSA2").
/// The .NET Framework's runtime imports the public keys of strong-named
/// assemblies this way.
pub fn import_key_blob(blob: &[u8]) -> Result<Key, u32> {
    let u32_at = |at: usize| blob.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (kind, version) = (*blob.first().ok_or(NTE_BAD_DATA)?, *blob.get(1).ok_or(NTE_BAD_DATA)?);
    let algorithm = u32_at(4).ok_or(NTE_BAD_DATA)?;
    let magic = match kind {
        PUBLICKEYBLOB => 0x3141_5352,  // "RSA1"
        PRIVATEKEYBLOB => 0x3241_5352, // "RSA2"
        _ => return Err(NTE_BAD_TYPE),
    };
    if version != 2 && version != 3 {
        return Err(NTE_BAD_VER);
    }
    if algorithm != CALG_RSA_KEYX && algorithm != CALG_RSA_SIGN {
        return Err(NTE_BAD_ALGID);
    }
    if u32_at(8) != Some(magic) {
        return Err(NTE_BAD_DATA);
    }
    let bits = u32_at(12).ok_or(NTE_BAD_DATA)? as usize;
    let exponent = u32_at(16).ok_or(NTE_BAD_DATA)?;
    let modulus = blob.get(20..20 + bits.div_ceil(8)).ok_or(NTE_BAD_DATA)?;
    let mut modulus = modulus.to_vec();
    modulus.reverse();
    let key = Key { algorithm, modulus: trim(&modulus).to_vec(), exponent: trim(&exponent.to_be_bytes()).to_vec() };
    if key.modulus.is_empty() || key.exponent.is_empty() {
        return Err(NTE_BAD_KEY);
    }
    Ok(key)
}

/// A key's PUBLICKEYBLOB (CryptExportKey): what [`import_key_blob`]
/// reads, the modulus as long as the key's bit length says.
pub fn public_key_blob(key: &Key) -> Vec<u8> {
    let bits = key.bits();
    let mut blob = vec![PUBLICKEYBLOB, 2, 0, 0];
    blob.extend_from_slice(&key.algorithm.to_le_bytes());
    blob.extend_from_slice(b"RSA1");
    blob.extend_from_slice(&bits.to_le_bytes());
    let exponent = key.exponent.iter().fold(0u32, |e, &b| (e << 8) | u32::from(b));
    blob.extend_from_slice(&exponent.to_le_bytes());
    let mut modulus: Vec<u8> = trim(&key.modulus).iter().rev().copied().collect();
    modulus.resize((bits as usize).div_ceil(8), 0);
    blob.extend_from_slice(&modulus);
    blob
}

/// The DER DigestInfo before a hash in a PKCS#1 v1.5 signature.
pub fn digest_info_prefix(hash_algorithm: u32) -> Option<&'static [u8]> {
    Some(match hash_algorithm {
        CALG_MD5 => &[0x30, 0x20, 0x30, 0x0C, 0x06, 0x08, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x05, 0x05, 0x00, 0x04, 0x10],
        CALG_SHA1 => &[0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2B, 0x0E, 0x03, 0x02, 0x1A, 0x05, 0x00, 0x04, 0x14],
        CALG_SHA_256 => &[0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20],
        CALG_SHA_384 => &[0x30, 0x41, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30],
        CALG_SHA_512 => &[0x30, 0x51, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40],
        _ => return None,
    })
}

/// CryptVerifySignature's check: `signature` (little-endian, CryptoAPI's
/// order) is `key`'s PKCS#1 v1.5 signature of `digest`, a hash of
/// `hash_algorithm`. The error is what the function sets.
pub fn verify_signature(key: &Key, hash_algorithm: u32, digest: &[u8], signature: &[u8], flags: u32) -> Result<(), u32> {
    if flags & !(CRYPT_NOHASHOID | CRYPT_TYPE2_FORMAT | CRYPT_X931_FORMAT) != 0 || flags & CRYPT_X931_FORMAT != 0 {
        return Err(NTE_BAD_FLAGS);
    }
    let prefix: &[u8] = if flags & CRYPT_NOHASHOID != 0 { &[] } else { digest_info_prefix(hash_algorithm).ok_or(NTE_BAD_HASH)? };
    let public = RsaPublicKey::new_with_max_size(BigUint::from_bytes_be(&key.modulus), BigUint::from_bytes_be(&key.exponent), 16384)
        .map_err(|_| NTE_BAD_KEY)?;
    // As long as the modulus, or it is not a signature of this key.
    let size = (key.bits() as usize + 7) / 8;
    if signature.len() != size {
        return Err(NTE_BAD_SIGNATURE);
    }
    let big_endian: Vec<u8> = signature.iter().rev().copied().collect();
    let scheme = Pkcs1v15Sign { hash_len: Some(digest.len()), prefix: prefix.into() };
    public.verify(scheme, digest, &big_endian).map_err(|_| NTE_BAD_SIGNATURE)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// The test MAR signer's certificate (trust/testdata/mkmar.py).
    const CERTIFICATE: &[u8] = include_bytes!("trust/testdata/test-mar.der");

    /// The certificate's SubjectPublicKeyInfo: its algorithm's OID text and
    /// the key's bytes.
    fn spki(certificate: &[u8]) -> (String, Vec<u8>) {
        let tbs = der::parse(certificate).unwrap().children().next(der::SEQUENCE).unwrap();
        let mut fields = tbs.children();
        fields.optional(der::context(0));
        for _ in 0..5 {
            fields.next_any().unwrap(); // serial, algorithm, issuer, validity, subject
        }
        let info = fields.next(der::SEQUENCE).unwrap();
        let mut parts = info.children();
        let algorithm = parts.next(der::SEQUENCE).unwrap();
        let oid = algorithm.children().next(der::OID).unwrap();
        let bits = parts.next(der::BIT_STRING).unwrap();
        (der::oid_text(oid.value), bits.value[1..].to_vec())
    }

    #[test]
    fn imports_the_certificates_rsa_key() {
        let (oid, bits) = spki(CERTIFICATE);
        let key = import_public_key_info(&oid, &bits, 0).unwrap();
        assert_eq!(key.algorithm, CALG_RSA_KEYX);
        assert_eq!(key.bits(), 4096);
        assert_eq!(key.exponent, vec![0x01, 0x00, 0x01]);
        assert_eq!(import_public_key_info(&oid, &bits, CALG_RSA_SIGN).unwrap().algorithm, CALG_RSA_SIGN);
        // Not RSA (an EC key), or not an RSAPublicKey.
        assert_eq!(import_public_key_info("1.2.840.10045.2.1", &bits, 0), Err(NTE_BAD_ALGID));
        assert_eq!(import_public_key_info(&oid, &[0x04, 0x01, 0x00], 0), Err(CRYPT_E_ASN1_BADTAG));
        assert_eq!(import_public_key_info(&oid, &bits, 0x6610), Err(NTE_BAD_ALGID));
    }

    #[test]
    fn digest_info_prefixes_end_with_the_hash_length() {
        for (algorithm, length) in [(CALG_MD5, 16), (CALG_SHA1, 20), (CALG_SHA_256, 32), (CALG_SHA_384, 48), (CALG_SHA_512, 64)] {
            let prefix = digest_info_prefix(algorithm).unwrap();
            assert_eq!(*prefix.last().unwrap() as usize, length);
            // The DigestInfo SEQUENCE's length covers the prefix and the hash.
            assert_eq!(prefix[1] as usize, prefix.len() - 2 + length);
        }
        assert!(digest_info_prefix(0x8008).is_none());
    }

    /// The test MAR (trust/testdata/mkmar.py): signed by the
    /// certificate's key, its signature at 28..540, big-endian.
    const MAR: &[u8] = include_bytes!("trust/testdata/signed.mar");

    /// What the MAR's signature signs (the file without the signature's
    /// bytes), hashed with SHA-384; and the signature as the file has it.
    fn mar_digest_and_signature() -> (Vec<u8>, Vec<u8>) {
        use sha2::Digest;
        let mut hasher = sha2::Sha384::new();
        hasher.update(&MAR[..28]);
        hasher.update(&MAR[540..]);
        (hasher.finalize().to_vec(), MAR[28..540].to_vec())
    }

    #[test]
    fn a_public_key_blob_is_the_same_key() {
        // The .NET Framework's runtime imports a strong-named assembly's
        // public key as a PUBLICKEYBLOB (CryptImportKey).
        let (oid, bits) = spki(CERTIFICATE);
        let key = import_public_key_info(&oid, &bits, CALG_RSA_SIGN).unwrap();
        let mut blob = vec![PUBLICKEYBLOB, 2, 0, 0];
        blob.extend_from_slice(&CALG_RSA_SIGN.to_le_bytes());
        blob.extend_from_slice(b"RSA1");
        blob.extend_from_slice(&key.bits().to_le_bytes());
        blob.extend_from_slice(&0x1_0001u32.to_le_bytes());
        blob.extend(key.modulus.iter().rev());
        assert_eq!(import_key_blob(&blob), Ok(key.clone()));
        // And exported again as it was.
        assert_eq!(public_key_blob(&key), blob);
        let (digest, big_endian) = mar_digest_and_signature();
        let little_endian: Vec<u8> = big_endian.iter().rev().copied().collect();
        assert_eq!(verify_signature(&import_key_blob(&blob).unwrap(), CALG_SHA_384, &digest, &little_endian, 0), Ok(()));
        // A private key blob's public half.
        let mut private = blob.clone();
        private[0] = PRIVATEKEYBLOB;
        private[8..12].copy_from_slice(b"RSA2");
        private.extend(vec![0u8; 64]);
        assert_eq!(import_key_blob(&private).map(|k| k.modulus), Ok(key.modulus.clone()));
        // A session key, a short blob, a wrong magic.
        let mut simple = blob.clone();
        simple[0] = 0x01;
        assert_eq!(import_key_blob(&simple), Err(NTE_BAD_TYPE));
        assert_eq!(import_key_blob(&blob[..100]), Err(NTE_BAD_DATA));
        let mut magic = blob.clone();
        magic[8..12].copy_from_slice(b"RSA2");
        assert_eq!(import_key_blob(&magic), Err(NTE_BAD_DATA));
    }

    #[test]
    fn signatures_are_little_endian() {
        let (oid, bits) = spki(CERTIFICATE);
        let key = import_public_key_info(&oid, &bits, 0).unwrap();
        let (digest, big_endian) = mar_digest_and_signature();
        let little_endian: Vec<u8> = big_endian.iter().rev().copied().collect();
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &little_endian, 0), Ok(()));
        // The order openssl and the MAR file have is not CryptoAPI's.
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &big_endian, 0), Err(NTE_BAD_SIGNATURE));
        // Another hash, a changed signature byte.
        let mut other = digest.clone();
        other[0] ^= 1;
        assert_eq!(verify_signature(&key, CALG_SHA_384, &other, &little_endian, 0), Err(NTE_BAD_SIGNATURE));
        let mut changed = little_endian.clone();
        changed[100] ^= 0x80;
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &changed, 0), Err(NTE_BAD_SIGNATURE));
        // The same bytes said to be a SHA-512 hash, or without the
        // DigestInfo (CRYPT_NOHASHOID): another padded block.
        let longer = [digest.clone(), vec![0; 16]].concat();
        assert_eq!(verify_signature(&key, CALG_SHA_512, &longer, &little_endian, 0), Err(NTE_BAD_SIGNATURE));
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &little_endian, CRYPT_NOHASHOID), Err(NTE_BAD_SIGNATURE));
        // A wrong length, a hash without a DigestInfo, unknown flags.
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &little_endian[..511], 0), Err(NTE_BAD_SIGNATURE));
        assert_eq!(verify_signature(&key, 0x8008, &digest, &little_endian, 0), Err(NTE_BAD_HASH));
        assert_eq!(verify_signature(&key, CALG_SHA_384, &digest, &little_endian, 0x100), Err(NTE_BAD_FLAGS));
    }
}
