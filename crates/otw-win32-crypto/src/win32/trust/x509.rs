//! What a certificate chain needs of a certificate beyond `pkcs7`'s
//! fields: its extensions (basic constraints, extended key usage, the key
//! identifiers, DNS names) and whether a key signed it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use rustls::pki_types::SignatureVerificationAlgorithm;

use super::der;
use super::pkcs7::Certificate;

/// A certificate's extensions, as a chain reads them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extensions {
    /// basicConstraints: (cA, pathLenConstraint), if the certificate has it.
    pub basic: Option<(bool, Option<u32>)>,
    /// extKeyUsage's OIDs (contents), if the certificate has it.
    pub usages: Option<Vec<Vec<u8>>>,
    /// subjectKeyIdentifier.
    pub key_id: Option<Vec<u8>>,
    /// authorityKeyIdentifier's keyIdentifier.
    pub authority_key_id: Option<Vec<u8>>,
    /// authorityKeyIdentifier has authorityCertIssuer and its serial number.
    pub authority_issuer_serial: bool,
    /// subjectAltName's dNSNames.
    pub dns_names: Vec<String>,
    /// A critical extension this reading does not know.
    pub unknown_critical: bool,
}

const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];
const SUBJECT_KEY_ID: &[u8] = &[0x55, 0x1D, 0x0E];
const AUTHORITY_KEY_ID: &[u8] = &[0x55, 0x1D, 0x23];
const SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1D, 0x11];
/// Extensions read elsewhere or that need no reading to be honoured.
const KNOWN: &[&[u8]] = &[
    &[0x55, 0x1D, 0x0F], // keyUsage
    &[0x55, 0x1D, 0x1E], // nameConstraints
    &[0x55, 0x1D, 0x20], // certificatePolicies
    &[0x55, 0x1D, 0x24], // policyConstraints
    &[0x55, 0x1D, 0x36], // inhibitAnyPolicy
];

/// The extensions of a certificate (DER).
pub fn extensions(certificate: &[u8]) -> Extensions {
    let mut out = Extensions::default();
    let Some(tbs) = der::parse(certificate).and_then(|c| c.children().next(der::SEQUENCE)) else { return out };
    let mut fields = tbs.children();
    fields.optional(der::context(0));
    for tag in [der::INTEGER, der::SEQUENCE, der::SEQUENCE, der::SEQUENCE, der::SEQUENCE, der::SEQUENCE] {
        if fields.next(tag).is_none() {
            return out;
        }
    }
    fields.optional(0x81);
    fields.optional(0x82);
    let Some(list) = fields.optional(der::context(3)).and_then(|e| e.children().next(der::SEQUENCE)) else { return out };
    let mut reader = list.children();
    while let Some(extension) = reader.next(der::SEQUENCE) {
        let mut parts = extension.children();
        let Some(oid) = parts.next(der::OID) else { continue };
        let critical = parts.optional(der::BOOLEAN).is_some_and(|b| b.value.first().is_some_and(|&v| v != 0));
        let Some(value) = parts.next(der::OCTET_STRING).and_then(|v| der::parse(v.value)) else { continue };
        match oid.value {
            BASIC_CONSTRAINTS => {
                let mut items = value.children();
                let ca = items.optional(der::BOOLEAN).is_some_and(|b| b.value.first().is_some_and(|&v| v != 0));
                let length = items.optional(der::INTEGER).map(|n| n.value.iter().fold(0u32, |a, &b| a.saturating_mul(256) | u32::from(b)));
                out.basic = Some((ca, length));
            }
            EXT_KEY_USAGE => {
                let mut items = value.children();
                let mut usages = Vec::new();
                while let Some(usage) = items.next(der::OID) {
                    usages.push(usage.value.to_vec());
                }
                out.usages = Some(usages);
            }
            SUBJECT_KEY_ID => out.key_id = Some(value.value.to_vec()),
            AUTHORITY_KEY_ID => {
                let mut items = value.children();
                out.authority_key_id = items.optional(0x80).map(|k| k.value.to_vec());
                out.authority_issuer_serial = items.optional(0xA1).is_some() && items.optional(0x82).is_some();
            }
            SUBJECT_ALT_NAME => {
                let mut names = value.children();
                while let Some(name) = names.next_any() {
                    if name.tag == 0x82 {
                        out.dns_names.push(String::from_utf8_lossy(name.value).into_owned());
                    }
                }
            }
            other if critical && !KNOWN.contains(&other) => out.unknown_critical = true,
            _ => {}
        }
    }
    out
}

/// How a certificate's authorityKeyIdentifier names its issuer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authority {
    /// By the issuer's key identifier.
    KeyId,
    /// By the issuer's issuer and serial number only.
    IssuerSerial,
    /// No authorityKeyIdentifier: by name.
    None,
}

pub fn authority(certificate: &[u8]) -> Authority {
    let extensions = extensions(certificate);
    match (extensions.authority_key_id, extensions.authority_issuer_serial) {
        (Some(_), _) => Authority::KeyId,
        (None, true) => Authority::IssuerSerial,
        (None, false) => Authority::None,
    }
}

/// A certificate's to-be-signed bytes, its signature algorithm (the
/// AlgorithmIdentifier's contents) and its signature.
fn signed_parts(certificate: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let mut outer = der::parse(certificate)?.children();
    let tbs = outer.next(der::SEQUENCE)?.raw;
    let algorithm = outer.next(der::SEQUENCE)?.value;
    let signature = outer.next(der::BIT_STRING)?.value.get(1..)?;
    Some((tbs, algorithm, signature))
}

/// Whether the key `public_key_info` (a whole SubjectPublicKeyInfo) signed
/// `certificate`: RSA PKCS#1 v1.5 and PSS, ECDSA, Ed25519, as rustls'
/// RustCrypto provider checks them.
pub fn signed_by(certificate: &[u8], public_key_info: &[u8]) -> bool {
    let Some((tbs, algorithm, signature)) = signed_parts(certificate) else { return false };
    let Some(spki) = der::parse(public_key_info) else { return false };
    let mut fields = spki.children();
    let Some(key_algorithm) = fields.next(der::SEQUENCE).map(|a| a.value) else { return false };
    let Some(key) = fields.next(der::BIT_STRING).and_then(|b| b.value.get(1..)) else { return false };
    if algorithm == SHA1_WITH_RSA && key_algorithm == RSA_KEY {
        return rsa_sha1_signed(key, tbs, signature);
    }
    let all: &[&dyn SignatureVerificationAlgorithm] = rustls_rustcrypto::provider().signature_verification_algorithms.all;
    all.iter()
        .filter(|a| a.signature_alg_id().as_ref() == algorithm && a.public_key_alg_id().as_ref() == key_algorithm)
        .any(|a| a.verify_signature(key, tbs, signature).is_ok())
}

/// sha1WithRSAEncryption's AlgorithmIdentifier contents (with NULL
/// parameters), and rsaEncryption's.
const SHA1_WITH_RSA: &[u8] = &[0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x05, 0x05, 0x00];
const RSA_KEY: &[u8] = &[0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01, 0x05, 0x00];

/// An RSA PKCS#1 v1.5 signature over SHA-1, which TLS no longer takes but
/// CRYPT32's chains do: many of Mozilla's older roots sign themselves so
/// (DigiCert Global Root CA, AAA Certificate Services, ...), and a root
/// whose own signature does not check is no self-signed root (#1685).
fn rsa_sha1_signed(key: &[u8], tbs: &[u8], signature: &[u8]) -> bool {
    use rsa::{pkcs1v15::Pkcs1v15Sign, BigUint, RsaPublicKey};
    let Some(sequence) = der::parse(key) else { return false };
    let mut parts = sequence.children();
    let (Some(modulus), Some(exponent)) = (parts.next(der::INTEGER), parts.next(der::INTEGER)) else { return false };
    let Ok(public) = RsaPublicKey::new_with_max_size(BigUint::from_bytes_be(modulus.value), BigUint::from_bytes_be(exponent.value), 16384) else {
        return false;
    };
    let prefix = crate::win32::cryptkey::digest_info_prefix(0x8004).unwrap_or_default();
    let scheme = Pkcs1v15Sign { hash_len: Some(20), prefix: prefix.into() };
    public.verify(scheme, &crate::win32::hash::sha1(tbs), signature).is_ok()
}

/// Whether `issuer` (DER) signed `certificate` (DER).
pub fn issued(certificate: &[u8], issuer: &[u8]) -> bool {
    Certificate::parse(issuer).is_some_and(|i| signed_by(certificate, i.public_key_info))
}

/// A DNS name matches a certificate's name (case-insensitive, a `*.`
/// wildcard standing for one whole left-most label).
pub fn name_matches(pattern: &str, host: &str) -> bool {
    let (pattern, host) = (pattern.trim_end_matches('.').to_ascii_lowercase(), host.trim_end_matches('.').to_ascii_lowercase());
    if let Some(rest) = pattern.strip_prefix("*.") {
        return host.split_once('.').is_some_and(|(label, tail)| !label.is_empty() && tail == rest);
    }
    pattern == host
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const ROOT: &[u8] = include_bytes!("../nt6/testdata/chain1610/root.der");
    const CA: &[u8] = include_bytes!("../nt6/testdata/chain1610/ca.der");
    const SERVER: &[u8] = include_bytes!("../nt6/testdata/chain1610/server.der");
    const BADSIG: &[u8] = include_bytes!("../nt6/testdata/chain1610/badsig.der");
    const NOEKU: &[u8] = include_bytes!("../nt6/testdata/chain1610/noeku.der");

    #[test]
    fn extensions_are_read() {
        let server = extensions(SERVER);
        assert_eq!(server.basic, Some((false, None)));
        assert_eq!(server.usages, Some(vec![vec![0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01]]));
        assert_eq!(server.dns_names, ["server.otw.test"]);
        assert!(!server.unknown_critical);
        let ca = extensions(CA);
        assert_eq!(ca.basic, Some((true, Some(0))));
        assert_eq!(ca.usages, None);
        assert_eq!(server.authority_key_id, ca.key_id);
        assert!(ca.key_id.is_some());
        assert_eq!(extensions(ROOT).basic, Some((true, None)));
        assert_eq!(extensions(NOEKU).usages, None);
    }

    #[test]
    fn signatures_are_checked() {
        assert!(issued(SERVER, CA));
        assert!(issued(CA, ROOT));
        assert!(issued(ROOT, ROOT));
        assert!(!issued(SERVER, ROOT));
        assert!(!issued(BADSIG, CA));
    }

    #[test]
    fn names_match_as_tls_does() {
        assert!(name_matches("server.otw.test", "SERVER.otw.test."));
        assert!(name_matches("*.otw.test", "a.otw.test"));
        assert!(!name_matches("*.otw.test", "a.b.otw.test"));
        assert!(!name_matches("*.otw.test", "otw.test"));
        assert!(!name_matches("server.otw.test", "wrong.otw.test"));
    }
}
