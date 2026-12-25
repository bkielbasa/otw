//! `certverify` against what Windows answered `vsc2197.c cert` (the
//! core's `nt6/testdata/vsc2197-windows.txt`, run 51809591962; Server
//! 2025 and 2022, x86 and x64 alike), on the two roots of the runner's
//! store the probe printed (an RSA one signed with SHA-256, an ECDSA one
//! with SHA-384).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::super::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/nt6/testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} cert {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

fn base64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let digits: Vec<u8> = text.bytes().filter(|&c| c != b'=').map(value).collect();
    digits.chunks(4).flat_map(|c| {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &d)| n | u32::from(d) << (18 - 6 * i));
        n.to_be_bytes()[1..c.len()].to_vec()
    }).collect()
}

fn root(case: &str) -> Vec<u8> {
    base64(&windows("2025", "x64", case))
}

/// Memory the probe's structures go in.
struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        Self { ctx, m, next: 0x7000_0000 }
    }

    fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        u64::from(at)
    }

    fn ptr(&self, value: u64) -> Vec<u8> {
        value.to_le_bytes()[..self.m.ptr_size() as usize].to_vec()
    }

    /// A blob (cbData, pbData) of `bytes`.
    fn blob(&mut self, bytes: &[u8]) -> u64 {
        let data = self.put(bytes);
        let mut blob = (bytes.len() as u32).to_le_bytes().to_vec();
        blob.resize(self.m.ptr_size() as usize, 0);
        blob.extend(self.ptr(data));
        self.put(&blob)
    }

    fn call(&mut self, name: &str, args: &[u64]) -> String {
        self.ctx.shared.borrow_mut().last_error = 0x1234;
        let r = call(&self.ctx, &mut self.m, name, args);
        format!("ret {r} err {}", last_error(&self.ctx))
    }
}

#[test]
fn names_compare_as_their_bytes_as_on_windows() {
    let n1 = [0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x04, b'o', b't', b'w', b'1'];
    let mut n2 = n1;
    n2[16] = b'2';
    let mut printable = n1;
    printable[11] = 0x13;
    let mut upper = n1;
    upper[13..16].copy_from_slice(b"OTW");
    for (bits, wide) in [("x64", true), ("x86", false)] {
        let mut p = Probe::new(wide);
        for version in ["2025", "2022"] {
            let a = p.blob(&n1);
            for (other, case) in [(&n1[..], "compare-same"), (&n2[..], "compare-other"), (&printable[..], "compare-printable-vs-utf8"), (&upper[..], "compare-case"), (&n1[..16], "compare-shorter")] {
                let b = p.blob(other);
                assert_eq!(p.call("CertCompareCertificateName", &[1, a, b]), windows(version, bits, case), "{case}");
            }
            let (a, b) = (p.blob(&[]), p.blob(&[]));
            assert_eq!(p.call("CertCompareCertificateName", &[1, a, b]), windows(version, bits, "compare-empty"));
            let (a, b) = (p.blob(b"abc"), p.blob(b"abc"));
            assert_eq!(p.call("CertCompareCertificateName", &[1, a, b]), windows(version, bits, "compare-not-der"));
            assert_eq!(p.call("CertCompareCertificateName", &[0, a, b]), windows(version, bits, "compare-enc0"));
        }
    }
}

/// A CERT_INFO with `extensions` ((oid, value)), its other fields 0.
fn cert_info(p: &mut Probe, extensions: &[(&str, &[u8])]) -> u64 {
    let wide = p.m.ptr_size() == 8;
    let (_, ext_size) = layout(EXTENSION, wide);
    let mut list = Vec::new();
    for (oid, value) in extensions {
        let oid_at = p.put(&[oid.as_bytes(), &[0]].concat());
        let value_at = p.put(value);
        let mut ext = vec![0u8; ext_size];
        let (offsets, _) = layout(EXTENSION, wide);
        ext[offsets[0]..offsets[0] + p.m.ptr_size() as usize].copy_from_slice(&p.ptr(oid_at));
        ext[offsets[1]..offsets[1] + 4].copy_from_slice(&1u32.to_le_bytes());
        ext[offsets[2]..offsets[2] + 4].copy_from_slice(&(value.len() as u32).to_le_bytes());
        ext[offsets[3]..offsets[3] + p.m.ptr_size() as usize].copy_from_slice(&p.ptr(value_at));
        list.extend(ext);
    }
    let list_at = if list.is_empty() { 0 } else { p.put(&list) };
    let (offsets, size) = layout(CERT_INFO, wide);
    let mut info = vec![0u8; size];
    info[offsets[EXTENSION_COUNT]..offsets[EXTENSION_COUNT] + 4].copy_from_slice(&(extensions.len() as u32).to_le_bytes());
    let pointer = p.ptr(list_at);
    info[offsets[EXTENSIONS]..offsets[EXTENSIONS] + pointer.len()].copy_from_slice(&pointer);
    p.put(&info)
}

#[test]
fn the_intended_key_usage_is_the_extension_s_bits_as_on_windows() {
    const KU: &str = "2.5.29.15";
    const OTHER: (&str, &[u8]) = ("2.5.29.19", &[0x30, 0x00]);
    for (bits, wide) in [("x64", true), ("x86", false)] {
        let mut p = Probe::new(wide);
        for version in ["2025", "2022"] {
            let usage = |p: &mut Probe, extensions: &[(&str, &[u8])], size: u64, case: &str| {
                let info = cert_info(p, extensions);
                let out = p.put(&[0xCC; 8]);
                let r = p.call("CertGetIntendedKeyUsage", &[1, info, if size == 0 { 0 } else { out }, size]);
                let bytes = p.m.read_bytes(out as u32, 8).unwrap();
                let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(format!("{r} out {hex}"), windows(version, bits, &format!("usage {case}")), "{case}");
            };
            usage(&mut p, &[], 2, "none");
            usage(&mut p, &[OTHER], 2, "none-other-ext");
            usage(&mut p, &[(KU, &[0x03, 0x02, 0x00, 0xA0])], 2, "a0");
            usage(&mut p, &[OTHER, (KU, &[0x03, 0x02, 0x00, 0xA0])], 2, "a0-after-other");
            usage(&mut p, &[(KU, &[0x03, 0x02, 0x00, 0xA0])], 1, "a0-cb1");
            usage(&mut p, &[(KU, &[0x03, 0x02, 0x00, 0xA0])], 8, "a0-cb8");
            usage(&mut p, &[(KU, &[0x03, 0x02, 0x00, 0xA0])], 0, "a0-cb0");
            usage(&mut p, &[(KU, &[0x03, 0x03, 0x07, 0x86, 0x80])], 2, "8680");
            usage(&mut p, &[(KU, &[0x03, 0x03, 0x07, 0x86, 0x80])], 1, "8680-cb1");
            usage(&mut p, &[(KU, &[0x03, 0x02, 0x00, 0x00])], 2, "zero");
        }
    }
}

#[test]
fn key_usage_bits_decode_as_windows_reads_them() {
    assert_eq!(key_usage_bits(&[0x03, 0x02, 0x00, 0xA0]), Some(vec![0xA0]));
    assert_eq!(key_usage_bits(&[0x03, 0x02, 0x00, 0x00]), None, "no bit set");
    assert_eq!(key_usage_bits(&[0x04, 0x01, 0x00]), None, "no BIT STRING");
}

/// A CERT_PUBLIC_KEY_INFO of the SubjectPublicKeyInfo `spki`.
fn public_key_info(p: &mut Probe, spki: &[u8]) -> u64 {
    let mut fields = der::parse(spki).unwrap().children();
    let algorithm = fields.next(der::SEQUENCE).unwrap();
    let mut parts = algorithm.children();
    let oid = der::oid_text(parts.next(der::OID).unwrap().value);
    let parameters = parts.next_any().map_or(Vec::new(), |t| t.raw.to_vec());
    let key = fields.next(der::BIT_STRING).unwrap().value;
    let oid_at = p.put(&[oid.as_bytes(), &[0]].concat());
    let params_at = p.put(&parameters);
    let key_at = p.put(&key[1..]);
    let wide = p.m.ptr_size() == 8;
    let ptr = p.m.ptr_size() as usize;
    let mut info = vec![0u8; if wide { 48 } else { 24 }];
    info[..ptr].copy_from_slice(&p.ptr(oid_at));
    info[ptr..ptr + 4].copy_from_slice(&(parameters.len() as u32).to_le_bytes());
    info[2 * ptr..3 * ptr].copy_from_slice(&p.ptr(params_at));
    info[3 * ptr..3 * ptr + 4].copy_from_slice(&((key.len() - 1) as u32).to_le_bytes());
    info[4 * ptr..5 * ptr].copy_from_slice(&p.ptr(key_at));
    info[5 * ptr..5 * ptr + 4].copy_from_slice(&u32::from(key[0]).to_le_bytes());
    p.put(&info)
}

fn spki_of(certificate: &[u8]) -> Vec<u8> {
    crate::win32::trust::pkcs7::Certificate::parse(certificate).unwrap().public_key_info.to_vec()
}

#[test]
fn signatures_verify_or_fail_with_windows_errors() {
    let rsa = root("rsa-root-b64");
    let ec = root("ec-root-b64");
    for (bits, wide) in [("x64", true), ("x86", false)] {
        let mut p = Probe::new(wide);
        let w = |case: &str| windows("2025", bits, case);
        let rsa_key = spki_of(&rsa);
        let ec_key = spki_of(&ec);
        let subject = p.blob(&rsa);
        let issuer = public_key_info(&mut p, &rsa_key);
        let verify = |p: &mut Probe, encoding: u64, subject_type: u64, subject: u64, issuer_type: u64, issuer: u64, flags: u64| {
            p.call("CryptVerifyCertificateSignatureEx", &[0, encoding, subject_type, subject, issuer_type, issuer, flags, 0])
        };
        assert_eq!(verify(&mut p, 1, 1, subject, 1, issuer, 0), w("verify-rsa-blob-pubkey"));
        let der_at = p.put(&rsa);
        let context = call(&p.ctx, &mut p.m, "CertCreateCertificateContext", &[1, der_at, rsa.len() as u64]);
        assert_ne!(context, 0);
        assert_eq!(verify(&mut p, 1, 2, context, 2, context, 0), w("verify-rsa-cert-cert"));
        assert_eq!(verify(&mut p, 1, 2, context, 4, 0, 0), w("verify-rsa-issuer-null"));
        let mut bad = rsa.clone();
        *bad.last_mut().unwrap() ^= 1;
        let bad_signature = p.blob(&bad);
        assert_eq!(verify(&mut p, 1, 1, bad_signature, 1, issuer, 0), w("verify-rsa-bad-signature"));
        let mut bad = rsa.clone();
        bad[15] ^= 1;
        let bad_tbs = p.blob(&bad);
        assert_eq!(verify(&mut p, 1, 1, bad_tbs, 1, issuer, 0), w("verify-rsa-bad-tbs"));
        let garbage = p.blob(&[0x30, 0x03, 0x02, 0x01, 0x00]);
        assert_eq!(verify(&mut p, 1, 1, garbage, 1, issuer, 0), w("verify-garbage"));
        assert_eq!(verify(&mut p, 1, 9, subject, 1, issuer, 0), w("verify-subject-type9"));
        assert_eq!(verify(&mut p, 1, 1, subject, 9, issuer, 0), w("verify-issuer-type9"));
        assert_eq!(verify(&mut p, 0, 1, subject, 1, issuer, 0), w("verify-encoding0"));
        assert_eq!(verify(&mut p, 1, 1, subject, 1, issuer, 0x80), w("verify-flags80"));
        let ec_issuer = public_key_info(&mut p, &ec_key);
        assert_eq!(verify(&mut p, 1, 1, subject, 1, ec_issuer, 0), w("verify-rsa-with-ec-key"));
        let ec_subject = p.blob(&ec);
        assert_eq!(verify(&mut p, 1, 1, ec_subject, 1, ec_issuer, 0), w("verify-ec-blob-pubkey"));
    }
}

#[test]
fn an_rsa_key_of_another_size_is_an_invalid_parameter() {
    let rsa = root("rsa-root-b64");
    let key = spki_of(&rsa);
    assert_eq!(check(&rsa, &key), Ok(()));
    let (_, bits) = key_parts(&key).unwrap();
    let (_, _, signature) = x509::signed_parts(&rsa).unwrap();
    assert_eq!(rsa_modulus_length(bits), Some(signature.len()));
    // A key of 1024 bits (modulus 0x80 bytes, its top bit set).
    let mut modulus = vec![0u8; 129];
    modulus[1] = 0x80;
    let rsa_public = der::encode(der::SEQUENCE, &[der::encode(der::INTEGER, &modulus), der::encode(der::INTEGER, &[1, 0, 1])].concat());
    let algorithm = der::encode(der::SEQUENCE, &[der::encode(der::OID, RSA_KEY), der::encode(der::NULL, &[])].concat());
    let small = der::encode(der::SEQUENCE, &[algorithm, der::encode(der::BIT_STRING, &[&[0u8][..], &rsa_public].concat())].concat());
    assert_eq!(rsa_modulus_length(key_parts(&small).unwrap().1), Some(128));
    assert_eq!(check(&rsa, &small), Err(STATUS_INVALID_PARAMETER));
    assert_eq!(check(&rsa, &[0x30, 0x00]), Err(STATUS_INVALID_PARAMETER));
}
