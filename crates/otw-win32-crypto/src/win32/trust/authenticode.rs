//! Authenticode: the signature a PE file carries in its certificate table
//! (the security data directory), and its check.
//!
//! The image digest covers the whole file except three things: the
//! optional header's `CheckSum`, the security directory entry, and the
//! certificate table itself (which holds the signature). The signature is
//! a PKCS#7 SignedData whose content, an `SpcIndirectDataContent`, states
//! that digest; its signer signs the content's digest (through the
//! `messageDigest` signed attribute), and the signer's certificate must
//! chain to a trusted root for code signing. A time stamp (a counter-
//! signature) says when it was signed: the chain is checked at that time,
//! so a signature stays good after the certificate expired.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use rustls::pki_types::{alg_id, AlgorithmIdentifier, CertificateDer, SignatureVerificationAlgorithm, TrustAnchor, UnixTime};

use super::der;
use super::pkcs7::{indirect_digest, oids, Certificate, Hash, SignedData, SignerInfo};

/// WinVerifyTrust's answers (HRESULTs).
pub mod codes {
    pub const TRUST_E_PROVIDER_UNKNOWN: u32 = 0x800B_0001;
    pub const TRUST_E_ACTION_UNKNOWN: u32 = 0x800B_0002;
    pub const TRUST_E_SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
    pub const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;
    pub const CERT_E_EXPIRED: u32 = 0x800B_0101;
    pub const CERT_E_CRITICAL: u32 = 0x800B_0105;
    pub const CERT_E_MALFORMED: u32 = 0x800B_0107;
    pub const CERT_E_UNTRUSTEDROOT: u32 = 0x800B_0109;
    pub const CERT_E_CHAINING: u32 = 0x800B_010A;
    pub const TRUST_E_FAIL: u32 = 0x800B_010B;
    pub const CERT_E_WRONG_USAGE: u32 = 0x800B_0110;
    pub const TRUST_E_CERT_SIGNATURE: u32 = 0x8009_6004;
    pub const TRUST_E_BAD_DIGEST: u32 = 0x8009_6010;
    pub const TRUST_E_BASIC_CONSTRAINTS: u32 = 0x8009_6019;
    pub const NTE_BAD_ALGID: u32 = 0x8009_0008;
    pub const NTE_BAD_SIGNATURE: u32 = 0x8009_0006;
    /// HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND).
    pub const FILE_NOT_FOUND: u32 = 0x8007_0002;
}

/// Extended key usages (their OIDs' contents).
const CODE_SIGNING: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x03];
const TIME_STAMPING: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x08];

/// Where a PE file keeps what the digest leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The optional header's CheckSum (4 bytes).
    pub checksum: usize,
    /// The security directory entry (8 bytes).
    pub security_entry: usize,
    /// The certificate table: file offset and size, if the file has one.
    pub table: Option<(usize, usize)>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A PE file's layout, or None for a file that is not one.
pub fn layout(file: &[u8]) -> Option<Layout> {
    if file.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(file, 0x3C)? as usize;
    if file.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let optional = pe + 24;
    let directories = match u16_at(file, optional)? {
        0x10B => optional + 96,
        0x20B => optional + 112,
        _ => return None,
    };
    let count = u32_at(file, directories - 4)?;
    let security_entry = directories + 4 * 8;
    let table = if count > 4 {
        let offset = u32_at(file, security_entry)? as usize;
        let size = u32_at(file, security_entry + 4)? as usize;
        (offset != 0 && size != 0).then_some((offset, size))
    } else {
        None
    };
    if file.len() < security_entry + 8 {
        return None;
    }
    Some(Layout { checksum: optional + 64, security_entry, table })
}

/// The Authenticode digest of a PE file.
pub fn image_digest(file: &[u8], layout: &Layout, hash: Hash) -> Vec<u8> {
    let end = layout.table.map_or(file.len(), |(offset, _)| offset.min(file.len()));
    let mut hasher = hash.hasher();
    hasher.update(&file[..layout.checksum]);
    hasher.update(&file[layout.checksum + 4..layout.security_entry]);
    hasher.update(&file[(layout.security_entry + 8).min(end)..end]);
    hasher.finish()
}

/// The PKCS#7 signatures in the certificate table (WIN_CERT_TYPE_PKCS_SIGNED_DATA).
pub fn signatures<'a>(file: &'a [u8], layout: &Layout) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let Some((offset, size)) = layout.table else { return out };
    let Some(table) = file.get(offset..offset.saturating_add(size)) else { return out };
    let mut at = 0;
    while at + 8 <= table.len() {
        let length = u32_at(table, at).unwrap_or(0) as usize;
        let kind = u16_at(table, at + 6).unwrap_or(0);
        if length < 8 || at + length > table.len() {
            break;
        }
        if kind == 2 {
            out.push(&table[at + 8..at + length]);
        }
        // Entries are 8-byte aligned.
        at += (length + 7) & !7;
    }
    out
}

/// What a good signature told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// The signer's certificate.
    pub signer: Vec<u8>,
    /// The chain from the signer's certificate up to (not including) the
    /// trusted root.
    pub chain: Vec<Vec<u8>>,
    /// When it was signed, from a good time stamp.
    pub timestamp: Option<i64>,
}

/// The roots trusted, as webpki wants them.
pub fn anchors(roots: &[Vec<u8>]) -> Vec<TrustAnchor<'static>> {
    roots
        .iter()
        .filter_map(|der| {
            let certificate = CertificateDer::from(der.as_slice());
            webpki::anchor_from_trusted_cert(&certificate).ok().map(|anchor| anchor.to_owned())
        })
        .collect()
}

fn algorithms() -> &'static [&'static dyn SignatureVerificationAlgorithm] {
    rustls_rustcrypto::provider().signature_verification_algorithms.all
}

/// The webpki signature algorithm for a signer's digest and signature
/// algorithms.
fn signature_id(digest: &[u8], signature: &[u8]) -> Option<AlgorithmIdentifier> {
    Some(match (signature, Hash::from_oid(digest)) {
        (oids::RSA_ENCRYPTION, Some(Hash::Sha256)) | (oids::SHA256_WITH_RSA, _) => alg_id::RSA_PKCS1_SHA256,
        (oids::RSA_ENCRYPTION, Some(Hash::Sha384)) | (oids::SHA384_WITH_RSA, _) => alg_id::RSA_PKCS1_SHA384,
        (oids::RSA_ENCRYPTION, Some(Hash::Sha512)) | (oids::SHA512_WITH_RSA, _) => alg_id::RSA_PKCS1_SHA512,
        (oids::EC_PUBLIC_KEY, Some(Hash::Sha256)) | (oids::ECDSA_SHA256, _) => alg_id::ECDSA_SHA256,
        (oids::EC_PUBLIC_KEY, Some(Hash::Sha384)) | (oids::ECDSA_SHA384, _) => alg_id::ECDSA_SHA384,
        (oids::EC_PUBLIC_KEY, Some(Hash::Sha512)) | (oids::ECDSA_SHA512, _) => alg_id::ECDSA_SHA512,
        _ => return None,
    })
}

/// Check a signer's signature over its signed attributes with its
/// certificate's key, and that the attributes' message digest is
/// `content`'s.
fn check_signer(signer: &SignerInfo<'_>, certificate: &[u8], content: &[u8]) -> Result<(), u32> {
    let hash = Hash::from_oid(signer.digest_algorithm).ok_or(codes::NTE_BAD_ALGID)?;
    let stated = signer.signed_value(oids::MESSAGE_DIGEST).filter(|v| v.tag == der::OCTET_STRING).ok_or(codes::TRUST_E_NOSIGNATURE)?;
    if stated.value != hash.digest(content).as_slice() {
        return Err(codes::TRUST_E_BAD_DIGEST);
    }
    let signed = signer.signed_bytes().ok_or(codes::TRUST_E_NOSIGNATURE)?;
    let wanted = signature_id(signer.digest_algorithm, signer.signature_algorithm).ok_or(codes::NTE_BAD_ALGID)?;
    let der = CertificateDer::from(certificate);
    let entity = webpki::EndEntityCert::try_from(&der).map_err(|_| codes::CERT_E_MALFORMED)?;
    let mut result = Err(codes::NTE_BAD_ALGID);
    for algorithm in algorithms().iter().filter(|a| a.signature_alg_id() == wanted) {
        match entity.verify_signature(*algorithm, &signed, signer.signature) {
            Ok(()) => return Ok(()),
            Err(webpki::Error::UnsupportedSignatureAlgorithmForPublicKeyContext(_)) => {}
            Err(_) => result = Err(codes::NTE_BAD_SIGNATURE),
        }
    }
    result
}

/// A webpki chain error as WinVerifyTrust reports it.
pub fn chain_error(error: &webpki::Error) -> u32 {
    use webpki::Error as E;
    match error {
        E::UnknownIssuer => codes::CERT_E_UNTRUSTEDROOT,
        E::CertExpired { .. } | E::CertNotValidYet { .. } | E::InvalidCertValidity => codes::CERT_E_EXPIRED,
        E::RequiredEkuNotFoundContext(_) => codes::CERT_E_WRONG_USAGE,
        E::InvalidSignatureForPublicKey
        | E::UnsupportedSignatureAlgorithmContext(_)
        | E::UnsupportedSignatureAlgorithmForPublicKeyContext(_)
        | E::SignatureAlgorithmMismatch => codes::TRUST_E_CERT_SIGNATURE,
        E::CaUsedAsEndEntity | E::EndEntityUsedAsCa | E::PathLenConstraintViolated => codes::TRUST_E_BASIC_CONSTRAINTS,
        E::UnsupportedCriticalExtension => codes::CERT_E_CRITICAL,
        E::MaximumPathDepthExceeded | E::MaximumPathBuildCallsExceeded | E::MaximumSignatureChecksExceeded => codes::CERT_E_CHAINING,
        E::BadDer | E::BadDerTime | E::TrailingData(_) | E::UnsupportedCertVersion | E::InvalidSerialNumber | E::MalformedExtensions => codes::CERT_E_MALFORMED,
        _ => codes::TRUST_E_FAIL,
    }
}

/// Build the chain from `leaf` through `certificates` to one of `anchors`,
/// for `usage`, at `time`; the chain without the root.
///
/// The usage (#2969): the end certificate must name it in its
/// extendedKeyUsage (a signer's: code signing; a time stamper's, RFC 3161
/// 2.3: time stamping). A CA above it that has the extension must name it
/// too, and one without the extension restricts nothing (RFC 5280
/// 4.2.1.12 puts the extension on end certificates; the CAs of real
/// publishers, Microsoft's "Code Signing PCA" among them, have none).
/// webpki's `required` asks every certificate of the path for the
/// extension, which refused those with CERT_E_WRONG_USAGE.
fn chain(leaf: &[u8], certificates: &[&[u8]], anchors: &[TrustAnchor<'_>], time: i64, usage: &'static [u8]) -> Result<Vec<Vec<u8>>, u32> {
    let leaf_der = CertificateDer::from(leaf);
    let entity = webpki::EndEntityCert::try_from(&leaf_der).map_err(|e| chain_error(&e))?;
    if !super::x509::extensions(leaf).usages.is_some_and(|named| named.iter().any(|oid| oid == usage)) {
        return Err(codes::CERT_E_WRONG_USAGE);
    }
    let intermediates: Vec<CertificateDer<'_>> = certificates.iter().filter(|c| **c != leaf).map(|c| CertificateDer::from(*c)).collect();
    let when = UnixTime::since_unix_epoch(core::time::Duration::from_secs(time.max(0) as u64));
    let path = entity
        .verify_for_usage(algorithms(), anchors, &intermediates, when, webpki::KeyUsage::required_if_present(usage), None, None)
        .map_err(|e| chain_error(&e))?;
    let mut out = vec![leaf.to_vec()];
    out.extend(path.intermediate_certificates().map(|c| c.der().as_ref().to_vec()));
    Ok(out)
}

/// The time a counter-signature (a time stamp of `signer`'s signature)
/// gives, if it is good: its digest is of the signature, its signer's
/// signature checks out, and that signer chains to a root for time
/// stamping at that time.
fn timestamp(signed: &SignedData<'_>, signer: &SignerInfo<'_>, anchors: &[TrustAnchor<'_>]) -> Option<i64> {
    for attribute in signer.unsigned() {
        for value in &attribute.values {
            let time = match attribute.oid {
                // PKCS#9 counterSignature: a SignerInfo over the signature,
                // with the certificates in the main SignedData.
                oids::COUNTER_SIGNATURE => {
                    let counter = SignerInfo::parse(value)?;
                    let certificate = signed.signer_certificate(&counter.id)?;
                    check_signer(&counter, certificate, signer.signature).ok()?;
                    let time = der::time(&counter.signed_value(oids::SIGNING_TIME)?)?;
                    chain(certificate, &signed.certificates, anchors, time, TIME_STAMPING).ok()?;
                    time
                }
                // RFC 3161: a SignedData of a TSTInfo whose message
                // imprint is the signature's digest.
                oids::RFC3161_COUNTER_SIGN => {
                    let token = SignedData::parse(value.raw)?;
                    if token.content_type != oids::TST_INFO {
                        continue;
                    }
                    let content = token.content.filter(|c| c.tag == der::OCTET_STRING)?;
                    let info = der::parse(content.value)?;
                    let mut fields = info.children();
                    fields.next(der::INTEGER)?;
                    fields.next(der::OID)?;
                    let imprint = fields.next(der::SEQUENCE)?;
                    let mut parts = imprint.children();
                    let hash = Hash::from_oid(parts.next(der::SEQUENCE)?.children().next(der::OID)?.value)?;
                    if parts.next(der::OCTET_STRING)?.value != hash.digest(signer.signature).as_slice() {
                        continue;
                    }
                    fields.next(der::INTEGER)?;
                    let time = der::time(&fields.next(der::GENERALIZED_TIME)?)?;
                    let stamper = token.signers.first()?;
                    let certificate = token.signer_certificate(&stamper.id)?;
                    check_signer(stamper, certificate, content.value).ok()?;
                    chain(certificate, &token.certificates, anchors, time, TIME_STAMPING).ok()?;
                    time
                }
                _ => continue,
            };
            return Some(time);
        }
    }
    None
}

/// Check one PKCS#7 signature of a file whose image digest is
/// `digest_of(hash)`.
pub fn verify_signature(signature: &[u8], digest_of: impl Fn(Hash) -> Vec<u8>, anchors: &[TrustAnchor<'_>], now: i64) -> Result<Verified, u32> {
    let signed = SignedData::parse(signature).ok_or(codes::TRUST_E_NOSIGNATURE)?;
    if signed.content_type != oids::SPC_INDIRECT_DATA {
        return Err(codes::TRUST_E_NOSIGNATURE);
    }
    let content = signed.content.ok_or(codes::TRUST_E_NOSIGNATURE)?;
    let (algorithm, stated) = indirect_digest(&content).ok_or(codes::TRUST_E_NOSIGNATURE)?;
    let hash = Hash::from_oid(algorithm).ok_or(codes::NTE_BAD_ALGID)?;
    if digest_of(hash) != stated {
        return Err(codes::TRUST_E_BAD_DIGEST);
    }
    // Authenticode has exactly one signer.
    let signer = signed.signers.first().ok_or(codes::TRUST_E_NOSIGNATURE)?;
    let certificate = signed.signer_certificate(&signer.id).ok_or(codes::TRUST_E_NOSIGNATURE)?;
    check_signer(signer, certificate, content.value)?;
    let stamped = timestamp(&signed, signer, anchors);
    let chain = chain(certificate, &signed.certificates, anchors, stamped.unwrap_or(now), CODE_SIGNING)?;
    Ok(Verified { signer: certificate.to_vec(), chain, timestamp: stamped })
}

/// Check a PE file's Authenticode signature: the first one in its
/// certificate table.
pub fn verify_file(file: &[u8], anchors: &[TrustAnchor<'_>], now: i64) -> Result<Verified, u32> {
    let layout = layout(file).ok_or(codes::TRUST_E_SUBJECT_FORM_UNKNOWN)?;
    let signature = *signatures(file, &layout).first().ok_or(codes::TRUST_E_NOSIGNATURE)?;
    verify_signature(signature, |hash| image_digest(file, &layout, hash), anchors, now)
}

/// The PKCS#7 a file carries: a PE's embedded signature.
pub fn embedded_signature(file: &[u8]) -> Option<&[u8]> {
    let layout = layout(file)?;
    signatures(file, &layout).first().copied()
}

/// The certificate a signer names, parsed.
pub fn signer_certificate<'a>(signed: &SignedData<'a>) -> Option<Certificate<'a>> {
    let signer = signed.signers.first()?;
    Certificate::parse(signed.signer_certificate(&signer.id)?)
}

#[cfg(test)]
#[path = "authenticode_chains_tests.rs"]
mod chains_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    // Small PEs signed with osslsigncode by a test authority (see
    // testdata/README.md): a root, a code-signing CA, and signers.
    const SIGNED32: &[u8] = include_bytes!("testdata/signed32.exe");
    const SIGNED64: &[u8] = include_bytes!("testdata/signed64.exe");
    const ECDSA64: &[u8] = include_bytes!("testdata/ecdsa64.exe");
    const EXPIRED32: &[u8] = include_bytes!("testdata/expired32.exe");
    const SERVER32: &[u8] = include_bytes!("testdata/server32.exe");
    const TEST_ROOT: &str = include_str!("testdata/test-root.pem");
    /// 2026-12-05.
    const NOW: i64 = 1_796_428_800;

    fn test_anchors() -> Vec<TrustAnchor<'static>> {
        anchors(&crate::win32::inet::tls::pem_certificates(TEST_ROOT))
    }

    fn signer_name(verified: &Verified) -> String {
        super::super::pkcs7::simple_display(Certificate::parse(&verified.signer).unwrap().subject)
    }

    #[test]
    fn a_signed_file_verifies() {
        for file in [SIGNED32, SIGNED64] {
            let verified = verify_file(file, &test_anchors(), NOW).unwrap();
            assert_eq!(signer_name(&verified), "OTW Test Signer");
            assert_eq!(verified.chain.len(), 2, "the signer and the CA, not the root");
            assert_eq!(verified.timestamp, None);
        }
        let verified = verify_file(ECDSA64, &test_anchors(), NOW).unwrap();
        assert_eq!(signer_name(&verified), "OTW Test ECDSA Signer");
    }

    #[test]
    fn the_digest_leaves_out_the_checksum_the_directory_entry_and_the_table() {
        let layout = layout(SIGNED32).unwrap();
        // The digests osslsigncode signed (its `Current message digest`).
        assert_eq!(image_digest(SIGNED32, &layout, Hash::Sha256)[..4], [0x96, 0x66, 0x5D, 0x6E]);
        let layout64 = super::layout(SIGNED64).unwrap();
        assert_eq!(layout64.security_entry - layout64.checksum, 112 - 64 + 32, "PE32+'s directories start 16 bytes later");
        assert_eq!(image_digest(SIGNED64, &layout64, Hash::Sha256)[..4], [0xC6, 0xCC, 0xAB, 0x78]);
        assert_eq!(image_digest(ECDSA64, &super::layout(ECDSA64).unwrap(), Hash::Sha384)[..4], [0x54, 0x4C, 0xA2, 0xBC]);
        // A new checksum does not change it.
        let mut file = SIGNED32.to_vec();
        file[layout.checksum] ^= 0x55;
        assert_eq!(verify_file(&file, &test_anchors(), NOW).map(|_| ()), Ok(()));
    }

    #[test]
    fn a_tampered_file_fails() {
        // A byte of the code.
        let layout = layout(SIGNED32).unwrap();
        let mut file = SIGNED32.to_vec();
        file[0x400] ^= 1;
        assert_eq!(verify_file(&file, &test_anchors(), NOW), Err(codes::TRUST_E_BAD_DIGEST));
        // A byte of the headers.
        let mut file = SIGNED64.to_vec();
        file[0x40] ^= 1;
        assert_eq!(verify_file(&file, &test_anchors(), NOW), Err(codes::TRUST_E_BAD_DIGEST));
        // The signer's signature.
        let signature = signatures(SIGNED32, &layout)[0];
        let signed = SignedData::parse(signature).unwrap();
        let at = signed.signers[0].signature.as_ptr() as usize - SIGNED32.as_ptr() as usize;
        let mut file = SIGNED32.to_vec();
        file[at + 10] ^= 1;
        assert_eq!(verify_file(&file, &test_anchors(), NOW), Err(codes::NTE_BAD_SIGNATURE));
        // The digest the signature states (the signed content).
        let stated = indirect_digest(&signed.content.unwrap()).unwrap().1;
        let at = stated.as_ptr() as usize - SIGNED32.as_ptr() as usize;
        let mut file = SIGNED32.to_vec();
        file[at] ^= 1;
        assert_eq!(verify_file(&file, &test_anchors(), NOW), Err(codes::TRUST_E_BAD_DIGEST));
    }

    #[test]
    fn unsigned_and_not_a_pe() {
        let mut file = SIGNED32.to_vec();
        let layout = layout(&file).unwrap();
        file[layout.security_entry..layout.security_entry + 8].fill(0);
        assert_eq!(verify_file(&file, &test_anchors(), NOW), Err(codes::TRUST_E_NOSIGNATURE));
        assert_eq!(verify_file(b"hello, world", &test_anchors(), NOW), Err(codes::TRUST_E_SUBJECT_FORM_UNKNOWN));
    }

    #[test]
    fn the_chain_must_reach_a_trusted_root_in_time_for_code_signing() {
        // OTW's own roots do not include the test authority.
        let real = anchors(&crate::win32::inet::tls::pem_certificates(super::super::ROOTS));
        assert_eq!(verify_file(SIGNED32, &real, NOW), Err(codes::CERT_E_UNTRUSTEDROOT));
        assert_eq!(verify_file(SIGNED32, &[], NOW), Err(codes::CERT_E_UNTRUSTEDROOT));
        // A signer whose certificate ran out (2021), with no time stamp.
        assert_eq!(verify_file(EXPIRED32, &test_anchors(), NOW), Err(codes::CERT_E_EXPIRED));
        // A certificate for TLS servers, not code.
        assert_eq!(verify_file(SERVER32, &test_anchors(), NOW), Err(codes::CERT_E_WRONG_USAGE));
    }
}
