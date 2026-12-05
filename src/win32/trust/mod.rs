//! Code signing (#141): Authenticode signatures of PE files checked as
//! WinVerifyTrust checks them, for installers that check what they
//! downloaded before they run it (Firefox's stub installer checks the full
//! installer is signed by Mozilla).
//!
//! - [`der`]: DER, as much as PKCS#7 and X.509 need;
//! - [`pkcs7`]: SignedData, signers and their attributes, certificates'
//!   fields, names as `CertGetNameString` shows them;
//! - [`authenticode`]: the PE image digest, the signature's check (the
//!   digest, the signer's signature, a time stamp, the chain to a trusted
//!   root, through webpki with RustCrypto's RSA and ECDSA);
//! - the roots trusted for code signing: [`roots`].
//!
//! The APIs (WINTRUST's `WinVerifyTrust`, CRYPT32's `CryptQueryObject`,
//! `CryptMsgGetParam`, `CertFindCertificateInStore`, `CertGetNameString`)
//! are `nt6::wintrust`.
//!
//! What OTW does not do: revocation (no CRL or OCSP is fetched; Windows
//! itself does not by default for Authenticode), catalog signatures
//! (OTW's system files are not signed, so there are no catalogs), and
//! the nested signatures Windows ignores for WinVerifyTrust too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod authenticode;
pub mod der;
pub mod pkcs7;

/// The public roots trusted for code signing, as data (PEM): see the
/// file's head for which and why.
pub const ROOTS: &str = include_str!("roots.pem");

/// More roots for code signing, on drive C: (PEM): a company's own, or a
/// test authority's.
pub const EXTRA_ROOTS: &str = "C:\\ProgramData\\OTW\\code-signing-roots.crt";

/// The roots trusted for code signing: OTW's list and the extra file's.
pub fn roots() -> Vec<Vec<u8>> {
    let mut out = crate::win32::inet::tls::pem_certificates(ROOTS);
    #[cfg(test)]
    TEST_ROOTS.with(|roots| out.extend(roots.borrow().iter().cloned()));
    let text = crate::win32::crt::host_path(EXTRA_ROOTS.as_bytes()).and_then(|path| std::fs::read(path).ok());
    if let Some(text) = text {
        out.extend(crate::win32::inet::tls::pem_certificates(&String::from_utf8_lossy(&text)));
    }
    out
}

/// Who signed the PE file `file`, as User Account Control names the
/// verified publisher: the signer's display name when its Authenticode
/// signature checks out against [`roots`], else `None`.
pub fn publisher(file: &[u8]) -> Option<String> {
    let roots = roots();
    let anchors = authenticode::anchors(&roots);
    let verified = authenticode::verify_file(file, &anchors, crate::win32::clock::now_secs()).ok()?;
    let signer = pkcs7::Certificate::parse(&verified.signer)?;
    Some(pkcs7::simple_display(signer.subject)).filter(|name| !name.is_empty())
}

#[cfg(test)]
thread_local! {
    /// Roots a test trusts too, on its own thread.
    pub static TEST_ROOTS: std::cell::RefCell<Vec<Vec<u8>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The test authority's root (testdata), trusted on this thread.
#[cfg(test)]
pub fn trust_test_root() {
    let root = crate::win32::inet::tls::pem_certificates(include_str!("testdata/test-root.pem"));
    TEST_ROOTS.with(|roots| *roots.borrow_mut() = root);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_committed_roots_are_all_usable_anchors() {
        let roots = pkcs7_roots();
        assert_eq!(roots.len(), 30);
        assert_eq!(authenticode::anchors(&roots).len(), roots.len(), "every root parses as a trust anchor");
        let names: Vec<String> = roots.iter().map(|r| pkcs7::simple_display(pkcs7::Certificate::parse(r).unwrap().subject)).collect();
        for wanted in ["Microsoft Root Certificate Authority 2011", "DigiCert Trusted Root G4", "USERTrust RSA Certification Authority"] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} is trusted: {names:?}");
        }
    }

    fn pkcs7_roots() -> Vec<Vec<u8>> {
        crate::win32::inet::tls::pem_certificates(ROOTS)
    }
}
