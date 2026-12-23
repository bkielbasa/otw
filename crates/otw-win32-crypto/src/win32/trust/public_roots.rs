//! Mozilla's roots as whole certificates (#1627, #1655), so that a chain to
//! a public server ends at its root certificate as on Windows (the root's
//! element, CERT_TRUST_IS_SELF_SIGNED on it, its context in the ROOT store)
//! and the ROOT store lists them.
//!
//! OTW's TLS (`inet::tls::roots`) trusts Mozilla's roots as trust anchors
//! (a name and a key, `webpki-roots`); this module does not add a second
//! list: it gives each of those anchors the certificate it was taken from
//! (`webpki-root-certs`, the same Mozilla data, the same release), and only
//! the anchors' own. An anchor without one stays an anchor.
//!
//! Third-party data: `webpki-root-certs` (the rustls project,
//! <https://github.com/rustls/webpki-roots>) holds the certificates of
//! Mozilla's root store (the CCADB's IncludedCACertificateReportPEMCSV
//! report), made available under the Community Data License Agreement –
//! Permissive – Version 2.0, <https://cdla.dev/permissive-2-0/>, as are
//! `webpki-roots`' anchors.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::der;
use super::pkcs7::Certificate;

/// A trust anchor as webpki keeps it: the subject Name's contents and the
/// SubjectPublicKeyInfo's contents.
pub type Anchor = (Vec<u8>, Vec<u8>);

/// Mozilla's root certificates (DER).
pub fn mozilla() -> Vec<&'static [u8]> {
    webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|c| c.as_ref()).collect()
}

/// The anchor of a certificate: its subject's and key's contents.
pub fn anchor_of(certificate: &[u8]) -> Option<Anchor> {
    let parsed = Certificate::parse(certificate)?;
    let contents = |element: &[u8]| der::parse(element).map(|e| e.value.to_vec());
    Some((contents(parsed.subject)?, contents(parsed.public_key_info)?))
}

/// The anchors' certificates among `certificates` (each anchor's first,
/// in the anchors' order), and the anchors none is the certificate of.
pub fn split(anchors: &[Anchor], certificates: &[&[u8]]) -> (Vec<Vec<u8>>, Vec<Anchor>) {
    let known: Vec<(Anchor, &[u8])> = certificates.iter().filter_map(|&c| anchor_of(c).map(|a| (a, c))).collect();
    let mut found = Vec::new();
    let mut left = Vec::new();
    for anchor in anchors {
        match known.iter().find(|(a, _)| a == anchor) {
            Some((_, certificate)) => found.push(certificate.to_vec()),
            None => left.push(anchor.clone()),
        }
    }
    (found, left)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn tls_anchors() -> Vec<Anchor> {
        crate::win32::inet::tls::roots().roots.iter().map(|a| (a.subject.as_ref().to_vec(), a.subject_public_key_info.as_ref().to_vec())).collect()
    }

    #[test]
    fn every_anchor_tls_trusts_has_its_certificate() {
        // One list: the certificates are the TLS anchors', all of them,
        // none more (the two crates are the same Mozilla release).
        let anchors = tls_anchors();
        let (found, left) = split(&anchors, &mozilla());
        assert!(left.is_empty(), "anchors without a certificate: {}", left.len());
        assert_eq!(found.len(), anchors.len());
        assert_eq!(mozilla().len(), anchors.len());
        for (certificate, anchor) in found.iter().zip(&anchors) {
            assert_eq!(anchor_of(certificate).as_ref(), Some(anchor));
            let parsed = Certificate::parse(certificate).unwrap();
            assert_eq!(parsed.subject, parsed.issuer, "a root names itself");
        }
    }

    #[test]
    fn an_anchor_without_its_certificate_stays_an_anchor() {
        let anchors = tls_anchors();
        let mut other = anchors[0].clone();
        other.1[20] ^= 1; // another key
        let wanted = [anchors[1].clone(), other.clone()];
        let (found, left) = split(&wanted, &mozilla());
        assert_eq!(found.len(), 1);
        assert_eq!(anchor_of(&found[0]), Some(anchors[1].clone()));
        assert_eq!(left, [other]);
        assert_eq!(split(&wanted, &[]).1.len(), 2);
    }
}
