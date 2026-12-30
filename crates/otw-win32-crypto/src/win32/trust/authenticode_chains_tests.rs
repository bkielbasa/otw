//! The usages of a signature's chains (#2969). Microsoft's setups of the
//! Visual C++ runtime were refused with CERT_E_WRONG_USAGE: their signer
//! ("Microsoft Corporation", code signing) is under a CA without
//! extendedKeyUsage, and every certificate of the path was asked for the
//! extension. The files are OTW's own (testdata/chains, `mkchains.sh`):
//! the same shapes under a test root, and the ones that stay refused.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::pkcs7::simple_display;
use super::super::x509;
use super::*;

/// A signer for code signing under a CA without extendedKeyUsage.
const PUBLISHER64: &[u8] = include_bytes!("testdata/chains/publisher64.exe");
/// A signer without extendedKeyUsage, under the same CA.
const PLAIN_LEAF32: &[u8] = include_bytes!("testdata/chains/plain-leaf32.exe");
/// A signer for code signing under a CA for TLS servers only.
const UNDER_SERVER32: &[u8] = include_bytes!("testdata/chains/under-server32.exe");
/// A signer valid in 2020 only: without a time stamp, with one of
/// 2020-06-01 (its stamper under a CA without extendedKeyUsage), and with
/// one whose stamper is under a CA for code signing only.
const PAST32: &[u8] = include_bytes!("testdata/chains/past32.exe");
const PAST_STAMPED32: &[u8] = include_bytes!("testdata/chains/past-stamped32.exe");
const PAST_STAMPED_UNDER_CODE32: &[u8] = include_bytes!("testdata/chains/past-stamped-under-code32.exe");
const ROOT2: &str = include_str!("testdata/chains/test-root2.pem");
/// 2026-12-05.
const NOW: i64 = 1_796_428_800;
/// 2020-06-01, the time the stamps state.
const STAMPED: i64 = 1_590_969_600;

fn roots() -> Vec<TrustAnchor<'static>> {
    anchors(&crate::win32::inet::tls::pem_certificates(ROOT2))
}

fn check(file: &[u8]) -> Result<(String, usize, Option<i64>), u32> {
    verify_file(file, &roots(), NOW).map(|v| (simple_display(Certificate::parse(&v.signer).unwrap().subject), v.chain.len(), v.timestamp))
}

/// The usages each certificate a SignedData carries names, sorted by
/// subject, each certificate once: None without the extension.
fn usages_in(signed: &[u8]) -> Vec<(String, Option<Vec<String>>)> {
    let signed = SignedData::parse(signed).unwrap();
    let mut out: Vec<(String, Option<Vec<String>>)> = signed
        .certificates
        .iter()
        .map(|c| {
            let named = x509::extensions(c).usages.map(|list| list.iter().map(|oid| der::oid_text(oid)).collect());
            (simple_display(Certificate::parse(c).unwrap().subject), named)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The same of a file's signature.
fn usages(file: &[u8]) -> Vec<(String, Option<Vec<String>>)> {
    usages_in(embedded_signature(file).unwrap())
}

/// The file offset of a slice of `file`.
fn offset(file: &[u8], part: &[u8]) -> usize {
    part.as_ptr() as usize - file.as_ptr() as usize
}

/// The RFC 3161 time stamp token of a file's signature, as bytes of `file`.
fn token(file: &[u8]) -> &[u8] {
    let signed = SignedData::parse(embedded_signature(file).unwrap()).unwrap();
    let attribute = signed.signers[0].unsigned().into_iter().find(|a| a.oid == oids::RFC3161_COUNTER_SIGN).expect("an RFC 3161 time stamp");
    attribute.values[0].raw
}

#[test]
fn a_signer_under_a_ca_without_usages_is_accepted() {
    // The shape of the real setups: the signer names code signing (and a
    // usage of its publisher's own), its CA no usage at all.
    let code_signing = String::from("1.3.6.1.5.5.7.3.3");
    assert_eq!(
        usages(PUBLISHER64),
        vec![
            (String::from("OTW Test CA Without Usages"), None),
            (String::from("OTW Test Publisher"), Some(vec![code_signing, String::from("1.3.6.1.4.1.55555.1")])),
        ]
    );
    assert_eq!(check(PUBLISHER64), Ok((String::from("OTW Test Publisher"), 2, None)));
}

#[test]
fn a_file_altered_by_one_byte_is_refused() {
    let layout = layout(PUBLISHER64).unwrap();
    let (table, _) = layout.table.unwrap();
    // Each byte of a few places before the certificate table.
    for at in [0x40, 0x200, 0x400, 0x401, table - 1] {
        let mut file = PUBLISHER64.to_vec();
        file[at] ^= 1;
        assert_eq!(check(&file), Err(codes::TRUST_E_BAD_DIGEST), "byte {at:#x}");
    }
    // The signature itself.
    let signed = SignedData::parse(embedded_signature(PUBLISHER64).unwrap()).unwrap();
    let mut file = PUBLISHER64.to_vec();
    file[offset(PUBLISHER64, signed.signers[0].signature) + 7] ^= 1;
    assert_eq!(check(&file), Err(codes::NTE_BAD_SIGNATURE));
}

#[test]
fn a_signer_must_name_code_signing() {
    // No extendedKeyUsage on the signer's certificate: it is not one for
    // code signing, whatever its CA allows. (OTW's rule; what Windows does
    // with such a signer was not measured.)
    assert_eq!(usages(PLAIN_LEAF32)[1], (String::from("OTW Test Publisher Without Usages"), None));
    assert_eq!(check(PLAIN_LEAF32), Err(codes::CERT_E_WRONG_USAGE));
    // The old test authority's TLS server certificate still is refused.
    let old = anchors(&crate::win32::inet::tls::pem_certificates(include_str!("testdata/test-root.pem")));
    assert_eq!(verify_file(include_bytes!("testdata/server32.exe"), &old, NOW), Err(codes::CERT_E_WRONG_USAGE));
}

#[test]
fn a_ca_that_names_usages_must_name_code_signing() {
    let server_auth = String::from("1.3.6.1.5.5.7.3.1");
    let named = usages(UNDER_SERVER32);
    assert_eq!(named[0], (String::from("OTW Test CA For Servers"), Some(vec![server_auth])));
    assert_eq!(named[1], (String::from("OTW Test Publisher Under Servers"), Some(vec![String::from("1.3.6.1.5.5.7.3.3")])));
    assert_eq!(check(UNDER_SERVER32), Err(codes::CERT_E_WRONG_USAGE));
}

#[test]
fn an_expired_signer_needs_a_good_time_stamp() {
    // None: refused.
    assert_eq!(check(PAST32), Err(codes::CERT_E_EXPIRED));
    // One of the time it was valid, by a stamper whose chain is another
    // (its CA without usages, as the signer's): accepted at that time.
    let time_stamping = String::from("1.3.6.1.5.5.7.3.8");
    assert_eq!(
        usages_in(token(PAST_STAMPED32)),
        vec![(String::from("OTW Test Time Stamp CA Without Usages"), None), (String::from("OTW Test Time Stamper"), Some(vec![time_stamping]))]
    );
    assert_eq!(check(PAST_STAMPED32), Ok((String::from("OTW Test Past Publisher"), 2, Some(STAMPED))));
    // The stamp's own signature altered by one byte: no stamp.
    let stamp = SignedData::parse(token(PAST_STAMPED32)).unwrap();
    let mut file = PAST_STAMPED32.to_vec();
    file[offset(PAST_STAMPED32, stamp.signers[0].signature) + 7] ^= 1;
    assert_eq!(check(&file), Err(codes::CERT_E_EXPIRED));
    // The time it states altered (the stamper signed the other one).
    let content = stamp.content.unwrap().value;
    let mut file = PAST_STAMPED32.to_vec();
    file[offset(PAST_STAMPED32, content) + content.len() / 2] ^= 1;
    assert_eq!(check(&file), Err(codes::CERT_E_EXPIRED));
}

#[test]
fn a_time_stamp_under_a_ca_for_code_only_does_not_count() {
    // The stamper names time stamping, its CA code signing alone: the
    // signer's usage does not make a stamper's chain.
    assert_eq!(
        usages_in(token(PAST_STAMPED_UNDER_CODE32)),
        vec![
            (String::from("OTW Test CA For Code Only"), Some(vec![String::from("1.3.6.1.5.5.7.3.3")])),
            (String::from("OTW Test Time Stamper Under Code"), Some(vec![String::from("1.3.6.1.5.5.7.3.8")])),
        ]
    );
    assert_eq!(check(PAST_STAMPED_UNDER_CODE32), Err(codes::CERT_E_EXPIRED));
}

#[test]
fn a_signers_certificate_does_not_stamp_time() {
    // The chain of a time stamp asks its end certificate for time
    // stamping: a code signer's does not have it.
    let signed = SignedData::parse(embedded_signature(PUBLISHER64).unwrap()).unwrap();
    let signer = signed.signer_certificate(&signed.signers[0].id).unwrap();
    assert_eq!(chain(signer, &signed.certificates, &roots(), NOW, TIME_STAMPING), Err(codes::CERT_E_WRONG_USAGE));
    assert_eq!(chain(signer, &signed.certificates, &roots(), NOW, CODE_SIGNING).map(|c| c.len()), Ok(2));
    // Nor does a root nobody trusts make a chain.
    assert_eq!(chain(signer, &signed.certificates, &[], NOW, CODE_SIGNING), Err(codes::CERT_E_UNTRUSTEDROOT));
}
