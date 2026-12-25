//! What a certificate chain needs of a certificate beyond `pkcs7`'s
//! fields: its extensions (basic constraints, extended key usage, the key
//! identifiers, DNS names, certificate policies and their mappings) and
//! whether a key signed it.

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
    /// certificatePolicies' policy OIDs (contents, anyPolicy among them),
    /// if the certificate has it.
    pub policies: Option<Vec<Vec<u8>>>,
    /// policyMappings: (issuerDomainPolicy, subjectDomainPolicy) pairs.
    pub policy_mappings: Vec<(Vec<u8>, Vec<u8>)>,
    /// policyConstraints' requireExplicitPolicy (the certificates to skip).
    pub require_explicit_policy: Option<u32>,
    /// A critical extension this reading does not know.
    pub unknown_critical: bool,
}

/// anyPolicy (2.5.29.32.0), contents.
pub const ANY_POLICY: &[u8] = &[0x55, 0x1D, 0x20, 0x00];

const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];
const SUBJECT_KEY_ID: &[u8] = &[0x55, 0x1D, 0x0E];
const AUTHORITY_KEY_ID: &[u8] = &[0x55, 0x1D, 0x23];
const SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1D, 0x11];
const CERTIFICATE_POLICIES: &[u8] = &[0x55, 0x1D, 0x20];
const POLICY_MAPPINGS: &[u8] = &[0x55, 0x1D, 0x21];
const POLICY_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x24];
/// Extensions read elsewhere or that need no reading to be honoured.
const KNOWN: &[&[u8]] = &[
    &[0x55, 0x1D, 0x0F], // keyUsage
    &[0x55, 0x1D, 0x1E], // nameConstraints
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
            CERTIFICATE_POLICIES => {
                // PolicyInformation: policyIdentifier, its qualifiers.
                let mut items = value.children();
                let mut policies = Vec::new();
                while let Some(information) = items.next(der::SEQUENCE) {
                    if let Some(oid) = information.children().next(der::OID) {
                        policies.push(oid.value.to_vec());
                    }
                }
                out.policies = Some(policies);
            }
            POLICY_MAPPINGS => {
                let mut items = value.children();
                while let Some(mapping) = items.next(der::SEQUENCE) {
                    let mut pair = mapping.children();
                    if let (Some(issuer), Some(subject)) = (pair.next(der::OID), pair.next(der::OID)) {
                        out.policy_mappings.push((issuer.value.to_vec(), subject.value.to_vec()));
                    }
                }
            }
            POLICY_CONSTRAINTS => {
                // requireExplicitPolicy [0], inhibitPolicyMapping [1].
                let mut items = value.children();
                out.require_explicit_policy = items.optional(0x80).map(|n| n.value.iter().fold(0u32, |a, &b| a.saturating_mul(256) | u32::from(b)));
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
pub fn signed_parts(certificate: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let mut outer = der::parse(certificate)?.children();
    let tbs = outer.next(der::SEQUENCE)?.raw;
    let algorithm = outer.next(der::SEQUENCE)?.value;
    let signature = outer.next(der::BIT_STRING)?.value.get(1..)?;
    Some((tbs, algorithm, signature))
}

/// Whether the key `public_key_info` (a whole SubjectPublicKeyInfo) signed
/// `certificate`: RSA PKCS#1 v1.5 and PSS, ECDSA, Ed25519, as rustls'
/// RustCrypto provider checks them (PKCS#1 v1.5 over SHA-256/384/512,
/// PSS over the same, ECDSA P-256 and P-384 over SHA-256 or SHA-384,
/// Ed25519), RSA PKCS#1 v1.5 over SHA-1 and ECDSA P-521 over
/// SHA-256/384/512. Not checked yet (such a signature does not check):
/// ECDSA over SHA-1
/// or SHA-224, P-256 and P-384 over SHA-512, RSA over MD5, MD2 or SHA-224,
/// DSA, Ed448 and the GOST and SM2 algorithms.
pub fn signed_by(certificate: &[u8], public_key_info: &[u8]) -> bool {
    let Some((tbs, algorithm, signature)) = signed_parts(certificate) else { return false };
    let Some(spki) = der::parse(public_key_info) else { return false };
    let mut fields = spki.children();
    let Some(key_algorithm) = fields.next(der::SEQUENCE).map(|a| a.value) else { return false };
    let Some(key) = fields.next(der::BIT_STRING).and_then(|b| b.value.get(1..)) else { return false };
    if algorithm == SHA1_WITH_RSA && key_algorithm == RSA_KEY {
        return rsa_sha1_signed(key, tbs, signature);
    }
    if key_algorithm == P521_KEY {
        return p521_signed(algorithm, key, tbs, signature);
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

/// id-ecPublicKey on secp521r1: a P-521 key's AlgorithmIdentifier
/// contents.
const P521_KEY: &[u8] = &[0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x05, 0x2B, 0x81, 0x04, 0x00, 0x23];
/// ecdsa-with-SHA256, -SHA384 and -SHA512's AlgorithmIdentifier contents
/// (no parameters, RFC 5758).
const ECDSA_SHA256: &[u8] = &[0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
const ECDSA_SHA512: &[u8] = &[0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04];

/// An ECDSA signature by a P-521 key (`key` its uncompressed or
/// compressed point) over SHA-256, SHA-384 or SHA-512, which rustls'
/// provider does not check but CRYPT32's chains do (#1725): Mozilla's
/// root "e-Szigno TLS Root CA 2023" signs itself with SHA-512 on P-521.
/// `signature` is the DER `SEQUENCE { r, s }` a certificate carries.
fn p521_signed(algorithm: &[u8], key: &[u8], tbs: &[u8], signature: &[u8]) -> bool {
    use p521::ecdsa::signature::hazmat::PrehashVerifier;
    use sha2::Digest;
    let hash = match algorithm {
        ECDSA_SHA256 => sha2::Sha256::digest(tbs).to_vec(),
        ECDSA_SHA384 => sha2::Sha384::digest(tbs).to_vec(),
        ECDSA_SHA512 => sha2::Sha512::digest(tbs).to_vec(),
        _ => return false,
    };
    let Ok(public) = p521::ecdsa::VerifyingKey::from_sec1_bytes(key) else { return false };
    let Some(sequence) = der::parse(signature).filter(|s| s.tag == der::SEQUENCE && s.raw.len() == signature.len()) else { return false };
    let mut parts = sequence.children();
    let (Some(r), Some(s)) = (parts.next(der::INTEGER), parts.next(der::INTEGER)) else { return false };
    if parts.next_any().is_some() {
        return false;
    }
    let (Some(r), Some(s)) = (field_bytes(r.value), field_bytes(s.value)) else { return false };
    let Ok(signature) = p521::ecdsa::Signature::from_scalars(r, s) else { return false };
    // A hash shorter than the order is that number whole (FIPS 186-5
    // 6.4.2): zeros in front, where the crate wants half the field's
    // 66 bytes at least (SHA-256's 32 would be refused).
    let mut prehash = vec![0u8; 66 - hash.len()];
    prehash.extend_from_slice(&hash);
    public.verify_prehash(&prehash, &signature).is_ok()
}

/// A DER INTEGER's contents (positive) as P-521's 66 field bytes.
fn field_bytes(integer: &[u8]) -> Option<p521::FieldBytes> {
    let value = match integer {
        [0, rest @ ..] if rest.first().is_some_and(|b| b & 0x80 != 0) => rest,
        [first, ..] if first & 0x80 != 0 => return None,
        other => other,
    };
    let value = value.iter().position(|&b| b != 0).map_or(&[][..], |i| &value[i..]);
    if value.len() > 66 {
        return None;
    }
    let mut out = p521::FieldBytes::default();
    out[66 - value.len()..].copy_from_slice(value);
    Some(out)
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

    fn unhex(text: &str) -> Vec<u8> {
        let text: String = text.split_whitespace().collect();
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// An ECDSA signature as a certificate carries it: SEQUENCE { r, s }.
    fn der_signature(r: &[u8], s: &[u8]) -> Vec<u8> {
        let integer = |v: &[u8]| {
            let v = &v[v.iter().position(|&b| b != 0).unwrap_or(v.len() - 1)..];
            let mut contents = if v[0] & 0x80 != 0 { vec![0] } else { vec![] };
            contents.extend_from_slice(v);
            der::encode(der::INTEGER, &contents)
        };
        der::encode(der::SEQUENCE, &[integer(r), integer(s)].concat())
    }

    // RFC 6979 A.2.7: the P-521 key and its signatures of "sample" and
    // "test" with SHA-256, SHA-384 and SHA-512 (and SHA-1's, which
    // CRYPT32's chains are not given here).
    const UX: &str = "01894550D0785932E00EAA23B694F213F8C3121F86DC97A04E5A7167DB4E5BCD371123D46E45DB6B5D5370A7F20FB633155D38FFA16D2BD761DCAC474B9A2F5023A4";
    const UY: &str = "00493101C962CD4D2FDDF782285E64584139C2F91B47F87FF82354D6630F746A28A0DB25741B5B34A828008B22ACC23F924FAAFBD4D33F81EA66956DFEAA2BFDFCF5";
    const RFC6979: &[(&str, &[u8], &str, &str)] = &[
        ("sample", ECDSA_SHA256,
         "01511BB4D675114FE266FC4372B87682BAECC01D3CC62CF2303C92B3526012659D16876E25C7C1E57648F23B73564D67F61C6F14D527D54972810421E7D87589E1A7",
         "004A171143A83163D6DF460AAF61522695F207A58B95C0644D87E52AA1A347916E4F7A72930B1BC06DBE22CE3F58264AFD23704CBB63B29B931F7DE6C9D949A7ECFC"),
        ("sample", ECDSA_SHA384,
         "01EA842A0E17D2DE4F92C15315C63DDF72685C18195C2BB95E572B9C5136CA4B4B576AD712A52BE9730627D16054BA40CC0B8D3FF035B12AE75168397F5D50C67451",
         "01F21A3CEE066E1961025FB048BD5FE2B7924D0CD797BABE0A83B66F1E35EEAF5FDE143FA85DC394A7DEE766523393784484BDF3E00114A1C857CDE1AA203DB65D61"),
        ("sample", ECDSA_SHA512,
         "00C328FAFCBD79DD77850370C46325D987CB525569FB63C5D3BC53950E6D4C5F174E25A1EE9017B5D450606ADD152B534931D7D4E8455CC91F9B15BF05EC36E377FA",
         "00617CCE7CF5064806C467F678D3B4080D6F1CC50AF26CA209417308281B68AF282623EAA63E5B5C0723D8B8C37FF0777B1A20F8CCB1DCCC43997F1EE0E44DA4A67A"),
        ("test", ECDSA_SHA256,
         "000E871C4A14F993C6C7369501900C4BC1E9C7B0B4BA44E04868B30B41D8071042EB28C4C250411D0CE08CD197E4188EA4876F279F90B3D8D74A3C76E6F1E4656AA8",
         "00CD52DBAA33B063C3A6CD8058A1FB0A46A4754B034FCC644766CA14DA8CA5CA9FDE00E88C1AD60CCBA759025299079D7A427EC3CC5B619BFBC828E7769BCD694E86"),
        ("test", ECDSA_SHA384,
         "014BEE21A18B6D8B3C93FAB08D43E739707953244FDBE924FA926D76669E7AC8C89DF62ED8975C2D8397A65A49DCC09F6B0AC62272741924D479354D74FF6075578C",
         "0133330865C067A0EAF72362A65E2D7BC4E461E8C8995C3B6226A21BD1AA78F0ED94FE536A0DCA35534F0CD1510C41525D163FE9D74D134881E35141ED5E8E95B979"),
        ("test", ECDSA_SHA512,
         "013E99020ABF5CEE7525D16B69B229652AB6BDF2AFFCAEF38773B4B7D08725F10CDB93482FDCC54EDCEE91ECA4166B2A7C6265EF0CE2BD7051B7CEF945BABD47EE6D",
         "01FBD0013C674AA79CB39849527916CE301C66EA7CE8B80682786AD60F98F7E78A19CA69EFF5C57400E3B3A0AD66CE0978214D13BAF4E9AC60752F7B155E2DE4DCE3"),
    ];

    #[test]
    fn p521_signatures_check_against_rfc_6979() {
        let key = [vec![4], unhex(UX), unhex(UY)].concat();
        for (message, algorithm, r, s) in RFC6979 {
            let signature = der_signature(&unhex(r), &unhex(s));
            assert!(p521_signed(algorithm, &key, message.as_bytes(), &signature), "{message} {algorithm:02x?}");
            // Another message, another hash, a changed s or a changed key: no.
            assert!(!p521_signed(algorithm, &key, b"other", &signature));
            let other = if *algorithm == ECDSA_SHA512 { ECDSA_SHA256 } else { ECDSA_SHA512 };
            assert!(!p521_signed(other, &key, message.as_bytes(), &signature));
            let mut changed = unhex(s);
            changed[65] ^= 1;
            assert!(!p521_signed(algorithm, &key, message.as_bytes(), &der_signature(&unhex(r), &changed)));
            let mut wrong_key = key.clone();
            wrong_key[1] ^= 1;
            assert!(!p521_signed(algorithm, &wrong_key, message.as_bytes(), &signature));
        }
        // SHA-1's signature of "sample" (A.2.7): ecdsa-with-SHA1 is not
        // one of the algorithms checked.
        let sha1 = der_signature(
            &unhex("00343B6EC45728975EA5CBA6659BBB6062A5FF89EEA58BE3C80B619F322C87910FE092F7D45BB0F8EEE01ED3F20BABEC079D202AE677B243AB40B5431D497C55D75D"),
            &unhex("00E7B0E675A9B24413D448B8CC119D2BF7B2D2DF032741C096634D6D65D0DBE3D5694625FB9E8104D3B842C1B0E2D0B98BEA19341E8676AEF66AE4EBA3D5475D5D16"),
        );
        assert!(!p521_signed(&[0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x01], &key, b"sample", &sha1));
        // A signature that is no SEQUENCE of two INTEGERs, or with bytes after it.
        let (r, s) = (unhex(RFC6979[0].2), unhex(RFC6979[0].3));
        let good = der_signature(&r, &s);
        assert!(!p521_signed(ECDSA_SHA256, &key, b"sample", &[good.clone(), vec![0]].concat()));
        assert!(!p521_signed(ECDSA_SHA256, &key, b"sample", &good[2..]));
        assert!(!p521_signed(ECDSA_SHA256, &key, b"sample", &[]));
    }

    #[test]
    fn a_root_signed_with_p521_checks_its_own_signature() {
        // Mozilla's e-Szigno TLS Root CA 2023 signs itself with
        // ecdsa-with-SHA512 on P-521 (#1725).
        let roots = super::super::public_roots::mozilla();
        let root = roots
            .iter()
            .find(|c| Certificate::parse(c).is_some_and(|c| super::super::pkcs7::simple_display(c.subject) == "e-Szigno TLS Root CA 2023"))
            .expect("Mozilla's list has e-Szigno TLS Root CA 2023");
        let (tbs, algorithm, signature) = signed_parts(root).unwrap();
        assert_eq!(algorithm, ECDSA_SHA512);
        assert!(issued(root, root));
        let mut changed = tbs.to_vec();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        let key_info = Certificate::parse(root).unwrap().public_key_info;
        let mut fields = der::parse(key_info).unwrap().children();
        assert_eq!(fields.next(der::SEQUENCE).unwrap().value, P521_KEY);
        let key = &fields.next(der::BIT_STRING).unwrap().value[1..];
        assert!(p521_signed(algorithm, key, tbs, signature));
        assert!(!p521_signed(algorithm, key, &changed, signature));
        // Every other root of Mozilla's signs itself with an algorithm
        // checked too.
        let unchecked: Vec<String> = roots.iter().filter(|c| !issued(c, c)).map(|c| super::super::pkcs7::simple_display(Certificate::parse(c).unwrap().subject)).collect();
        assert_eq!(unchecked, Vec::<String>::new());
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
