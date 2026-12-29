//! Code signing (#141): Authenticode signatures of PE files checked as
//! WinVerifyTrust checks them, for installers that check what they
//! downloaded before they run it (Firefox's stub installer checks the full
//! installer is signed by Mozilla).
//!
//! - [`der`]: DER, as much as PKCS#7 and X.509 need;
//! - [`pkcs7`]: SignedData, signers and their attributes, certificates'
//!   fields, names as `CertGetNameString` shows them;
//! - [`pkcs12`]: files of certificates with their keys, encrypted with a
//!   password (#2634);
//! - [`authenticode`]: the PE image digest, the signature's check (the
//!   digest, the signer's signature, a time stamp, the chain to a trusted
//!   root, through webpki with RustCrypto's RSA and ECDSA);
//! - [`x509`]: certificates' extensions and signatures, as chains read them;
//! - [`chain`]: CertGetCertificateChain's chains and the BASE and SSL
//!   policies (#1610);
//! - [`public_roots`]: Mozilla's roots as certificates, the TLS anchors'
//!   own (#1655);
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
pub mod chain;
pub mod der;
pub mod pkcs12;
pub mod pkcs7;
pub mod public_roots;
pub mod x509;

/// The public roots trusted for code signing, as data (PEM): see the
/// file's head for which and why.
pub const ROOTS: &str = include_str!("roots.pem");

/// More roots for code signing, on drive C: (PEM): a company's own, or a
/// test authority's. Only an elevated process may change it
/// (`C:\ProgramData\OTW` is an administrators' folder, #531): User
/// Account Control names the publisher it vouches for.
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
    fn only_an_administrator_may_add_a_code_signing_root() {
        // #531: a root here makes User Account Control name a verified
        // publisher, for every user: a standard user may not add one.
        use crate::win32::security::{access, Decision, FileOp, Sid, Token};
        let none = |_: &str| false;
        let standard = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
        assert_eq!(access::file(&standard, FileOp::Write, EXTRA_ROOTS, &none), Decision::Deny);
        assert_eq!(access::file(&standard, FileOp::Read, EXTRA_ROOTS, &none), Decision::Allow);
        let elevated = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", true);
        assert_eq!(access::file(&elevated, FileOp::Write, EXTRA_ROOTS, &none), Decision::Allow);
    }

    #[test]
    fn the_verified_publisher_is_who_signed_the_file() {
        trust_test_root();
        let signed = include_bytes!("testdata/signed32.exe");
        // UAC's publisher, which the core asks the registered leaves for
        // (#403): WinTrust's answer (a test of the core's until #405).
        use crate::win32::security::elevation::Program;
        let app = Program { is64: false, level: None, file_name: "SETUP.EXE".into(), version: Vec::new(), signer: None };
        assert_eq!(app.publisher(), "Unknown");
        assert_eq!(app.clone().signed_by(signed).publisher(), "OTW Test Signer");
        // A file changed after signing has no verified publisher.
        let mut tampered = signed.to_vec();
        tampered[0x400] ^= 1; // in its code
        assert_eq!(app.clone().signed_by(&tampered).publisher(), "Unknown");
        assert_eq!(app.signed_by(b"MZ not a program").publisher(), "Unknown");
    }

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
