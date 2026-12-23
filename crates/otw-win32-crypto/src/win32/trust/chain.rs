//! Certificate chains as CRYPT32's `CertGetCertificateChain` builds them
//! (#1610), and the BASE and SSL policies of
//! `CertVerifyCertificateChainPolicy`: from an end certificate through the
//! certificates a program gives (an additional store, the certificate's own
//! store) to a root, with each element's trust status, as measured on
//! Windows (`scripts/windows-oracle/chain1610.c`, kept output
//! `nt6/testdata/chain1610-windows.txt`).
//!
//! The roots trusted are the ones OTW's TLS trusts (`inet::tls::roots`:
//! Mozilla's, and `C:\ProgramData\OTW\ca-certificates.crt`) and the
//! code-signing roots (`trust::roots`), or a chain engine's exclusive root
//! store. TLS keeps Mozilla's roots as trust anchors (a name and a key);
//! each one's certificate (`public_roots`, #1655) is the chain's root
//! element, as Windows' ROOT store gives it (`scripts/windows-oracle/
//! chain1610.c` round r1655: a public server's chain ends at the root, a
//! self-signed element 0x10c or 0x10a, as the test root's). An anchor
//! without its certificate (none of Mozilla's) is still trusted: the chain
//! then has no root element, its top element being the certificate the
//! anchor signed.
//!
//! Revocation is answered as Windows answers it offline for certificates
//! that name no CRL or OCSP responder: no check could be made
//! (CERT_TRUST_REVOCATION_STATUS_UNKNOWN).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::der;
use super::pkcs7::Certificate;
use super::x509;

/// CERT_TRUST_* error bits.
pub mod error {
    pub const IS_NOT_TIME_VALID: u32 = 0x1;
    pub const IS_REVOKED: u32 = 0x4;
    pub const IS_NOT_SIGNATURE_VALID: u32 = 0x8;
    pub const IS_NOT_VALID_FOR_USAGE: u32 = 0x10;
    pub const IS_UNTRUSTED_ROOT: u32 = 0x20;
    pub const REVOCATION_STATUS_UNKNOWN: u32 = 0x40;
    pub const IS_PARTIAL_CHAIN: u32 = 0x1_0000;
    pub const IS_OFFLINE_REVOCATION: u32 = 0x100_0000;
    pub const NO_ISSUANCE_CHAIN_POLICY: u32 = 0x200_0000;
    pub const IS_EXPLICIT_DISTRUST: u32 = 0x400_0000;
}

/// CERT_TRUST_* information bits.
pub mod info {
    pub const HAS_EXACT_MATCH_ISSUER: u32 = 0x1;
    pub const HAS_KEY_MATCH_ISSUER: u32 = 0x2;
    pub const HAS_NAME_MATCH_ISSUER: u32 = 0x4;
    pub const IS_SELF_SIGNED: u32 = 0x8;
    pub const HAS_PREFERRED_ISSUER: u32 = 0x100;
    pub const HAS_ISSUANCE_CHAIN_POLICY: u32 = 0x200;
    pub const IS_FROM_EXCLUSIVE_TRUST_STORE: u32 = 0x2000;
}

/// CERT_CHAIN_REVOCATION_CHECK_* flags of CertGetCertificateChain.
pub mod flags {
    pub const REVOCATION_END_CERT: u32 = 0x1000_0000;
    pub const REVOCATION_CHAIN: u32 = 0x2000_0000;
    pub const REVOCATION_CHAIN_EXCLUDE_ROOT: u32 = 0x4000_0000;
}

/// CRYPT_E_NO_REVOCATION_CHECK: no check could be made.
pub const CRYPT_E_NO_REVOCATION_CHECK: u32 = 0x8009_2012;
/// CRYPT_E_REVOCATION_OFFLINE.
pub const CRYPT_E_REVOCATION_OFFLINE: u32 = 0x8009_2013;

/// The roots a chain may end at.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    /// Root certificates (DER).
    pub certificates: Vec<Vec<u8>>,
    /// Trust anchors without a certificate: (the subject Name's contents,
    /// the SubjectPublicKeyInfo's contents), as webpki keeps them.
    pub anchors: Vec<(Vec<u8>, Vec<u8>)>,
    /// The roots are a chain engine's exclusive root store.
    pub exclusive: bool,
    /// Each certificate's usages as the ROOT store gives them
    /// (CERT_ENHKEY_USAGE_PROP_ID, OIDs' contents), by index: None for any.
    pub usages: Vec<Option<Vec<Vec<u8>>>>,
    /// Certificates distrusted wherever a chain meets them (the machine's
    /// Disallowed store's, #1718).
    pub distrusted: Vec<Vec<u8>>,
}

impl Roots {
    /// What OTW trusts: the TLS roots (Mozilla's as their certificates) and
    /// the code-signing roots, each certificate once.
    pub fn system() -> Self {
        let tls = crate::win32::inet::tls::roots();
        let anchors: Vec<_> = tls.roots.iter().map(|a| (a.subject.as_ref().to_vec(), a.subject_public_key_info.as_ref().to_vec())).collect();
        let (mut certificates, anchors) = super::public_roots::split(&anchors, &super::public_roots::mozilla());
        let mut more = super::roots();
        let text = crate::win32::crt::host_path(crate::win32::inet::tls::EXTRA_ROOTS.as_bytes()).and_then(|path| std::fs::read(path).ok());
        if let Some(text) = text {
            more.extend(crate::win32::inet::tls::pem_certificates(&String::from_utf8_lossy(&text)));
        }
        // Mozilla's roots are trusted for TLS (#1685); one OTW also trusts
        // for code signing, or a file's, for any use.
        let mut usages: Vec<Option<Vec<Vec<u8>>>> = certificates.iter().map(|c| (!more.contains(c)).then(tls_usages)).collect();
        for certificate in more {
            if !certificates.contains(&certificate) {
                certificates.push(certificate);
                usages.push(None);
            }
        }
        Self { certificates, anchors, exclusive: false, usages, distrusted: Vec::new() }
    }

    /// Only these roots (CERT_CHAIN_ENGINE_CONFIG's hExclusiveRoot).
    pub fn exclusive(certificates: Vec<Vec<u8>>) -> Self {
        let usages = vec![None; certificates.len()];
        Self { certificates, anchors: Vec::new(), exclusive: true, usages, distrusted: Vec::new() }
    }

    /// These roots trusted too, for any use (the ones a program added to a
    /// ROOT store, #1718).
    pub fn with(mut self, more: Vec<Vec<u8>>) -> Self {
        for certificate in more {
            if !self.certificates.contains(&certificate) {
                self.certificates.push(certificate);
                self.usages.push(None);
            }
        }
        self
    }

    fn trusts(&self, certificate: &[u8]) -> bool {
        self.certificates.iter().any(|c| c == certificate)
    }

    /// The usages the ROOT store gives `certificate`: None for any.
    pub fn usage_of(&self, certificate: &[u8]) -> Option<Vec<Vec<u8>>> {
        let index = self.certificates.iter().position(|c| c == certificate)?;
        self.usages.get(index).cloned().flatten()
    }
}

/// id-kp-clientAuth and id-kp-serverAuth (contents), in that order.
const CLIENT_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];
const SERVER_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

/// The usages OTW's ROOT store gives each of Mozilla's roots (its
/// CERT_ENHKEY_USAGE_PROP_ID, #1685). Mozilla's data trusts them for TLS
/// servers; Windows keeps a list of usages per root (Microsoft's data, not
/// copied). OTW gives each the list Windows gives ISRG Root X1, client and
/// server authentication in that order (chain1610 round r1685: 47 of the
/// 554 roots of Windows' ROOT store have it, 26 server authentication
/// alone), so that a chain to a public root lists them as
/// Windows' chains to ISRG Root X1 and Sectigo's root do (round r1655).
pub fn tls_usages() -> Vec<Vec<u8>> {
    vec![CLIENT_AUTH.to_vec(), SERVER_AUTH.to_vec()]
}

/// The usage a chain is asked for (CERT_CHAIN_PARA's RequestedUsage).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// USAGE_MATCH_TYPE_AND (every OID) rather than OR (any one).
    pub all: bool,
    /// The OIDs' contents.
    pub oids: Vec<Vec<u8>>,
}

/// What CertGetCertificateChain is asked.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// The time to check validity at (Unix seconds).
    pub time: i64,
    pub usage: Option<Usage>,
    /// dwFlags.
    pub flags: u32,
    /// Certificates whose usage property (CERT_ENHKEY_USAGE_PROP_ID) a
    /// program set or removed, with it (None: removed, any usage): over the
    /// roots' own (`Roots::usage_of`).
    pub properties: Vec<(Vec<u8>, Option<Vec<Vec<u8>>>)>,
}

/// One element of a chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub certificate: Vec<u8>,
    pub error: u32,
    pub info: u32,
    /// pApplicationUsage: None for any usage.
    pub application: Option<Vec<Vec<u8>>>,
    /// pIssuanceUsage: the certificate policies valid here (`issuance`),
    /// None for any.
    pub issuance: Option<Vec<Vec<u8>>>,
    /// pRevocationInfo's dwRevocationResult, if revocation was checked.
    pub revocation: Option<u32>,
}

/// A simple chain, end first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    pub elements: Vec<Element>,
    pub error: u32,
    pub info: u32,
}

impl Chain {
    pub fn partial(&self) -> bool {
        self.error & error::IS_PARTIAL_CHAIN != 0
    }
}

fn contents(element: &[u8]) -> &[u8] {
    der::parse(element).map_or(&[][..], |e| e.value)
}

/// How a certificate names its issuer: by key identifier, by the issuer's
/// issuer and serial number, or by name alone.
fn match_info(certificate: &[u8]) -> u32 {
    match x509::authority(certificate) {
        x509::Authority::KeyId => info::HAS_KEY_MATCH_ISSUER,
        x509::Authority::IssuerSerial => info::HAS_EXACT_MATCH_ISSUER,
        x509::Authority::None => info::HAS_NAME_MATCH_ISSUER,
    }
}

/// The usages valid for a certificate under the ones above it: None for any.
fn narrow(above: Option<Vec<Vec<u8>>>, own: Option<Vec<Vec<u8>>>) -> Option<Vec<Vec<u8>>> {
    match (above, own) {
        (None, own) => own,
        (above, None) => above,
        (Some(above), Some(own)) => Some(own.into_iter().filter(|u| above.contains(u)).collect()),
    }
}

/// The certificate policies valid at each of `certificates` (end first),
/// as Windows lists them in pIssuanceUsage (chain1610 round r1686): from
/// the top down, each certificate's certificatePolicies narrowed by the
/// ones above, anyPolicy standing for any (None) and taking what is above;
/// a certificate without the extension allows none, but a self-signed top
/// without it any; the top's own policies count. Below a certificate with
/// policyMappings, a policy of the subject's domain is listed as the
/// issuer's domain policy it maps from. requireExplicitPolicy changes no
/// list (see `explicit_policy`).
pub fn issuance(certificates: &[Vec<u8>], self_signed_top: bool) -> Vec<Option<Vec<Vec<u8>>>> {
    let mut out = vec![None; certificates.len()];
    let mut above: Option<Vec<Vec<u8>>> = None;
    let mut mappings: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let last = certificates.len().saturating_sub(1);
    for (index, certificate) in certificates.iter().enumerate().rev() {
        let extensions = x509::extensions(certificate);
        let own = match extensions.policies {
            None if index == last && self_signed_top => None,
            None => Some(Vec::new()),
            Some(list) if list.iter().any(|p| p == x509::ANY_POLICY) => None,
            Some(list) => {
                let mut own: Vec<Vec<u8>> = Vec::new();
                for policy in list {
                    let policy = mappings.iter().find(|(_, subject)| *subject == policy).map_or(policy, |(issuer, _)| issuer.clone());
                    if !own.contains(&policy) {
                        own.push(policy);
                    }
                }
                Some(own)
            }
        };
        above = narrow(above, own);
        out[index] = above.clone();
        mappings = extensions.policy_mappings;
    }
    out
}

/// When a certificate above the end one requires an explicit policy
/// (policyConstraints' requireExplicitPolicy: from that many certificates
/// below it on), the chain's (error, info) bits, on no element (chain1610
/// round r1686, a CA of anyPolicy with requireExplicitPolicy 0): none
/// valid at the end certificate is CERT_TRUST_NO_ISSUANCE_CHAIN_POLICY,
/// some CERT_TRUST_HAS_ISSUANCE_CHAIN_POLICY. Without the constraint,
/// disjoint policies are neither. (Any policy at the end, anyPolicy all
/// the way down, was not measured: neither.)
pub fn explicit_policy(certificates: &[Vec<u8>], issuance: &[Option<Vec<Vec<u8>>>]) -> (u32, u32) {
    let required = certificates.iter().enumerate().skip(1).any(|(index, c)| x509::extensions(c).require_explicit_policy.is_some_and(|skip| (skip as usize) < index));
    match issuance.first() {
        Some(Some(list)) if required && list.is_empty() => (error::NO_ISSUANCE_CHAIN_POLICY, 0),
        Some(Some(_)) if required => (0, info::HAS_ISSUANCE_CHAIN_POLICY),
        _ => (0, 0),
    }
}

/// Where the top of a chain ended.
enum Top {
    /// A self-signed certificate.
    SelfSigned,
    /// A trust anchor without a certificate signed the top element.
    Anchor,
    /// No issuer was found.
    Partial,
}

/// The issuer of `certificate` among `candidates` (subject names it, not
/// already in the chain): one whose key signed it first, else any.
fn issuer<'a>(certificate: &Certificate<'_>, candidates: &'a [Vec<u8>], chain: &[Vec<u8>]) -> Option<(&'a [u8], bool)> {
    let named: Vec<&Vec<u8>> = candidates
        .iter()
        .filter(|c| !chain.contains(c))
        .filter(|c| Certificate::parse(c).is_some_and(|c| c.subject == certificate.issuer))
        .collect();
    if let Some(good) = named.iter().find(|c| x509::issued(certificate.raw, c)) {
        return Some((good.as_slice(), true));
    }
    named.first().map(|c| (c.as_slice(), false))
}

/// A way up from the last of `chain` to a trusted root (any self-signed
/// one with `any_root`), or to a certificate an anchor signed, through
/// issuers whose keys signed: the first one, trying each issuer in
/// `candidates`' order. `chain` holds it when there is one.
fn path_up(chain: &mut Vec<Vec<u8>>, candidates: &[Vec<u8>], roots: &Roots, any_root: bool) -> Option<Top> {
    let current = chain.last()?.clone();
    let parsed = Certificate::parse(&current)?;
    if parsed.issuer == parsed.subject && x509::signed_by(&current, parsed.public_key_info) {
        return (any_root || roots.trusts(&current)).then_some(Top::SelfSigned);
    }
    if chain.len() >= 16 {
        return None;
    }
    let issuers: Vec<&Vec<u8>> = candidates
        .iter()
        .filter(|c| !chain.contains(c))
        .filter(|c| Certificate::parse(c).is_some_and(|c| c.subject == parsed.issuer))
        .filter(|c| x509::issued(&current, c))
        .collect();
    for issuer in issuers {
        chain.push(issuer.clone());
        if let Some(top) = path_up(chain, candidates, roots, any_root) {
            return Some(top);
        }
        chain.pop();
    }
    let name = contents(parsed.issuer);
    roots.anchors.iter().any(|(subject, key)| subject.as_slice() == name && x509::signed_by(&current, &der::encode(der::SEQUENCE, key))).then_some(Top::Anchor)
}

/// Build the chain of `end` through `pool` to one of `roots`.
pub fn build(end: &[u8], pool: &[Vec<u8>], roots: &Roots, request: &Request) -> Chain {
    let mut candidates: Vec<Vec<u8>> = pool.to_vec();
    for root in &roots.certificates {
        if !candidates.contains(root) {
            candidates.push(root.clone());
        }
    }
    let mut certificates = vec![end.to_vec()];
    let mut preferred = Vec::new();
    let mut bad_signature = Vec::new();
    let mut top = loop {
        let current = certificates.last().cloned().unwrap_or_default();
        let Some(parsed) = Certificate::parse(&current) else { break Top::Partial };
        if parsed.issuer == parsed.subject && x509::signed_by(&current, parsed.public_key_info) {
            preferred.push(true);
            bad_signature.push(false);
            break Top::SelfSigned;
        }
        if certificates.len() >= 16 {
            preferred.push(false);
            bad_signature.push(false);
            break Top::Partial;
        }
        match issuer(&parsed, &candidates, &certificates) {
            Some((found, signed)) => {
                preferred.push(signed);
                bad_signature.push(!signed);
                certificates.push(found.to_vec());
            }
            None => {
                let name = contents(parsed.issuer);
                let anchored = roots.anchors.iter().any(|(subject, key)| subject.as_slice() == name && x509::signed_by(&current, &der::encode(der::SEQUENCE, key)));
                preferred.push(anchored);
                bad_signature.push(false);
                break if anchored { Top::Anchor } else { Top::Partial };
            }
        }
    };
    let mut trusted = match top {
        Top::SelfSigned => roots.trusts(&certificates[certificates.len() - 1]),
        Top::Anchor => true,
        Top::Partial => false,
    };
    if !trusted {
        // The first issuers found lead nowhere trusted (a cross-signed
        // intermediate sent along, its root not trusted): another way up
        // that ends at a trusted root wins, else, for a chain that stopped
        // short, one that ends at a root nobody trusts, as Windows chose
        // (chain1610 round r1655, the cross- cases).
        for any_root in [false, true] {
            if any_root && !matches!(top, Top::Partial) {
                break;
            }
            let mut path = vec![end.to_vec()];
            if let Some(found) = path_up(&mut path, &candidates, roots, any_root) {
                preferred = vec![true; path.len()];
                bad_signature = vec![false; path.len()];
                certificates = path;
                top = found;
                trusted = !any_root || matches!(top, Top::Anchor) || roots.trusts(&certificates[certificates.len() - 1]);
                break;
            }
        }
    }
    // A distrusted certificate (round r1718, the disallowed- cases): the
    // chain stops there, short of its issuer, but a distrusted root is
    // still the top, untrusted.
    let distrust = certificates.iter().position(|c| roots.distrusted.contains(c));
    if let Some(index) = distrust {
        if !(index == certificates.len() - 1 && matches!(top, Top::SelfSigned)) {
            certificates.truncate(index + 1);
            preferred.truncate(index + 1);
            bad_signature.truncate(index + 1);
            top = Top::Partial;
            trusted = false;
        }
    }
    let last = certificates.len() - 1;
    // The usages, from the top down: each certificate's extension, under
    // its usage property (a program's, else a trusted root's in the ROOT
    // store), under the ones above (chain1610 round r1685).
    let mut application = vec![None; certificates.len()];
    let mut above: Option<Vec<Vec<u8>>> = None;
    for (index, certificate) in certificates.iter().enumerate().rev() {
        let property = match request.properties.iter().find(|(c, _)| c == certificate) {
            Some((_, property)) => property.clone(),
            None if index == last && matches!(top, Top::SelfSigned) && trusted => roots.usage_of(certificate),
            None => None,
        };
        above = narrow(above, narrow(property, x509::extensions(certificate).usages));
        application[index] = above.clone();
    }
    let mut issuance = issuance(&certificates, matches!(top, Top::SelfSigned));
    let (policy_error, policy_info) = explicit_policy(&certificates, &issuance);
    let checked = |index: usize| {
        let self_signed_top = index == last && matches!(top, Top::SelfSigned);
        if request.flags & flags::REVOCATION_END_CERT != 0 {
            index == 0
        } else if request.flags & flags::REVOCATION_CHAIN != 0 {
            true
        } else if request.flags & flags::REVOCATION_CHAIN_EXCLUDE_ROOT != 0 {
            !self_signed_top
        } else {
            false
        }
    };
    let mut elements = Vec::new();
    for (index, certificate) in certificates.iter().enumerate() {
        let parsed = Certificate::parse(certificate);
        let self_signed_top = index == last && matches!(top, Top::SelfSigned);
        let mut error = 0;
        let mut info = match_info(certificate);
        if parsed.as_ref().is_some_and(|c| request.time < c.not_before || request.time > c.not_after) {
            error |= error::IS_NOT_TIME_VALID;
        }
        if bad_signature[index] {
            error |= error::IS_NOT_SIGNATURE_VALID;
        }
        if preferred[index] {
            info |= info::HAS_PREFERRED_ISSUER;
        }
        if self_signed_top {
            info |= info::IS_SELF_SIGNED;
            if !trusted {
                error |= error::IS_UNTRUSTED_ROOT;
            } else if roots.exclusive {
                info |= info::IS_FROM_EXCLUSIVE_TRUST_STORE;
            }
        }
        // Each element whose usages leave out the one asked for (r1685: a
        // root's property narrowing them all marks them all).
        if let (Some(usage), Some(valid)) = (&request.usage, &application[index]) {
            if !usage.oids.is_empty() {
                let ok = if usage.all { usage.oids.iter().all(|u| valid.contains(u)) } else { usage.oids.iter().any(|u| valid.contains(u)) };
                if !ok {
                    error |= error::IS_NOT_VALID_FOR_USAGE;
                }
            }
        }
        // Revoked and explicitly distrusted; below the top, its issuer not
        // looked for: no match information.
        if distrust == Some(index) {
            error |= error::IS_REVOKED | error::IS_EXPLICIT_DISTRUST;
            if self_signed_top {
                error |= error::IS_UNTRUSTED_ROOT;
            } else {
                info = 0;
            }
        }
        let revocation = checked(index).then(|| {
            if self_signed_top {
                0
            } else if trusted {
                error |= error::REVOCATION_STATUS_UNKNOWN;
                CRYPT_E_NO_REVOCATION_CHECK
            } else {
                error |= error::REVOCATION_STATUS_UNKNOWN | error::IS_OFFLINE_REVOCATION;
                CRYPT_E_REVOCATION_OFFLINE
            }
        });
        elements.push(Element { certificate: certificate.clone(), error, info, application: application[index].clone(), issuance: issuance[index].take(), revocation });
    }
    let mut error = elements.iter().fold(0, |a, e| a | e.error);
    if matches!(top, Top::Partial) {
        error |= error::IS_PARTIAL_CHAIN;
    }
    error |= policy_error;
    let mut info = if elements.iter().all(|e| e.info & info::HAS_PREFERRED_ISSUER != 0) && !matches!(top, Top::Partial) { info::HAS_PREFERRED_ISSUER } else { 0 };
    info |= policy_info;
    info |= elements.iter().fold(0, |a, e| a | e.info & info::IS_FROM_EXCLUSIVE_TRUST_STORE);
    Chain { elements, error, info }
}

// ── Policies ──

/// HRESULTs of CertVerifyCertificateChainPolicy's status.
pub mod codes {
    pub const TRUST_E_CERT_SIGNATURE: u32 = 0x8009_6004;
    pub const CRYPT_E_REVOKED: u32 = 0x8009_2010;
    pub const TRUST_E_BASIC_CONSTRAINTS: u32 = 0x8009_6019;
    pub const CERT_E_UNTRUSTEDCA: u32 = 0x800B_0112;
    pub const CERT_E_EXPIRED: u32 = 0x800B_0101;
    pub const CERT_E_UNTRUSTEDROOT: u32 = 0x800B_0109;
    pub const CERT_E_CHAINING: u32 = 0x800B_010A;
    pub const CERT_E_CN_NO_MATCH: u32 = 0x800B_010F;
    pub const CERT_E_WRONG_USAGE: u32 = 0x800B_0110;
}

/// CERT_CHAIN_POLICY_STATUS: dwError, lChainIndex, lElementIndex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub error: u32,
    pub chain: i32,
    pub element: i32,
}

impl Status {
    pub const OK: Status = Status { error: 0, chain: -1, element: -1 };

    fn at(error: u32, element: i32) -> Self {
        Self { error, chain: 0, element }
    }
}

/// CERT_CHAIN_POLICY_* flags of the BASE policy.
pub mod policy_flags {
    pub const IGNORE_NOT_TIME_VALID: u32 = 0x1;
    pub const ALLOW_UNKNOWN_CA: u32 = 0x10;
    pub const IGNORE_WRONG_USAGE: u32 = 0x20;
    pub const IGNORE_END_REV_UNKNOWN: u32 = 0x100;
    pub const IGNORE_CA_REV_UNKNOWN: u32 = 0x400;
    pub const IGNORE_ROOT_REV_UNKNOWN: u32 = 0x800;
}

/// SECURITY_FLAG_IGNORE_* of the SSL policy's fdwChecks.
pub mod ssl_checks {
    pub const UNKNOWN_CA: u32 = 0x100;
    pub const WRONG_USAGE: u32 = 0x200;
    pub const CERT_CN_INVALID: u32 = 0x1000;
    pub const CERT_DATE_INVALID: u32 = 0x2000;
}

/// What the policies leave out.
#[derive(Clone, Copy, Debug, Default)]
struct Ignore {
    unknown_ca: bool,
    time: bool,
    usage: bool,
    end_revocation: bool,
    ca_revocation: bool,
    root_revocation: bool,
}

fn first(chain: &Chain, bit: u32) -> Option<usize> {
    chain.elements.iter().position(|e| e.error & bit != 0)
}

/// The checks both policies make, in Windows' order: the signatures, the
/// root (a partial chain: the caller's code), the usage, the times; then
/// `name`'s (the SSL policy's server name); then revocation.
fn evaluate(chain: &Chain, ignore: Ignore, name: impl Fn() -> Option<Status>) -> Status {
    if let Some(index) = first(chain, error::IS_NOT_SIGNATURE_VALID) {
        return Status::at(codes::TRUST_E_CERT_SIGNATURE, index as i32);
    }
    // A distrusted certificate is revoked, before the root or a partial
    // chain is (round r1718).
    if let Some(index) = first(chain, error::IS_EXPLICIT_DISTRUST) {
        return Status::at(codes::CRYPT_E_REVOKED, index as i32);
    }
    if !ignore.unknown_ca {
        if let Some(index) = first(chain, error::IS_UNTRUSTED_ROOT) {
            return Status::at(codes::CERT_E_UNTRUSTEDROOT, index as i32);
        }
        if chain.partial() {
            return Status::at(0, -1); // the caller's code
        }
    }
    if !ignore.usage {
        if let Some(index) = first(chain, error::IS_NOT_VALID_FOR_USAGE) {
            return Status::at(codes::CERT_E_WRONG_USAGE, index as i32);
        }
    }
    if !ignore.time {
        if let Some(index) = first(chain, error::IS_NOT_TIME_VALID) {
            return Status::at(codes::CERT_E_EXPIRED, index as i32);
        }
    }
    if let Some(status) = name() {
        return status;
    }
    let last = chain.elements.len().saturating_sub(1);
    let root = chain.elements.last().is_some_and(|e| e.info & info::IS_SELF_SIGNED != 0);
    let unknown = chain.elements.iter().enumerate().position(|(index, e)| {
        let ignored = match index {
            0 => ignore.end_revocation,
            i if i == last && root => ignore.root_revocation,
            _ => ignore.ca_revocation,
        };
        e.error & error::REVOCATION_STATUS_UNKNOWN != 0 && !ignored
    });
    if let Some(index) = unknown {
        let offline = chain.elements[index].error & error::IS_OFFLINE_REVOCATION != 0;
        return Status::at(if offline { CRYPT_E_REVOCATION_OFFLINE } else { CRYPT_E_NO_REVOCATION_CHECK }, index as i32);
    }
    Status::OK
}

/// CERT_CHAIN_POLICY_BASE.
pub fn base(chain: &Chain, flags: u32) -> Status {
    let ignore = Ignore {
        unknown_ca: flags & policy_flags::ALLOW_UNKNOWN_CA != 0,
        time: flags & policy_flags::IGNORE_NOT_TIME_VALID != 0,
        usage: flags & policy_flags::IGNORE_WRONG_USAGE != 0,
        end_revocation: flags & policy_flags::IGNORE_END_REV_UNKNOWN != 0,
        ca_revocation: flags & policy_flags::IGNORE_CA_REV_UNKNOWN != 0,
        root_revocation: flags & policy_flags::IGNORE_ROOT_REV_UNKNOWN != 0,
    };
    match evaluate(chain, ignore, || None) {
        Status { error: 0, chain: 0, element: -1 } => Status::at(codes::CERT_E_CHAINING, -1),
        status => status,
    }
}

/// CERT_CHAIN_POLICY_AUTHENTICODE and _AUTHENTICODE_TS: on the chains
/// measured (chain1610 round r1718, the pchain cases: trusted, untrusted,
/// partial, expired, badly signed, with ALLOW_UNKNOWN_CA and
/// IGNORE_WRONG_USAGE) the BASE policy's answers.
pub fn authenticode(chain: &Chain, flags: u32) -> Status {
    base(chain, flags)
}

/// BASIC_CONSTRAINTS_CERT_CHAIN_POLICY_CA_FLAG and _END_ENTITY_FLAG.
const BASIC_CA: u32 = 0x8000_0000;
const BASIC_END_ENTITY: u32 = 0x4000_0000;

/// CERT_CHAIN_POLICY_BASIC_CONSTRAINTS: with one of its flags the end
/// certificate must be that kind (a CA: basicConstraints' cA), else
/// TRUST_E_BASIC_CONSTRAINTS at it; with neither or both, any (round
/// r1718). Nothing else of the chain counts.
pub fn basic_constraints(chain: &Chain, flags: u32) -> Status {
    let wanted = flags & (BASIC_CA | BASIC_END_ENTITY);
    let Some(end) = chain.elements.first() else { return Status::OK };
    let ca = matches!(x509::extensions(&end.certificate).basic, Some((true, _)));
    let allowed = wanted == 0 || wanted & if ca { BASIC_CA } else { BASIC_END_ENTITY } != 0;
    if allowed {
        Status::OK
    } else {
        Status::at(codes::TRUST_E_BASIC_CONSTRAINTS, 0)
    }
}

/// CERT_CHAIN_POLICY_NT_AUTH: the BASE policy's answer, then the end's
/// issuer is no CA of the NTAuth store (OTW's is empty, as the runner's
/// was): CERT_E_UNTRUSTEDCA at element 1, for a root alone at none (round
/// r1718).
pub fn nt_auth(chain: &Chain, flags: u32) -> Status {
    match base(chain, flags) {
        Status::OK if chain.elements.len() > 1 => Status::at(codes::CERT_E_UNTRUSTEDCA, 1),
        Status::OK => Status { error: codes::CERT_E_UNTRUSTEDCA, chain: -1, element: -1 },
        status => status,
    }
}

/// CERT_CHAIN_POLICY_MICROSOFT_ROOT: the top is none of Microsoft's roots
/// (OTW has none): CERT_E_UNTRUSTEDROOT at it, whatever else is wrong
/// (round r1718).
pub fn microsoft_root(chain: &Chain) -> Status {
    Status::at(codes::CERT_E_UNTRUSTEDROOT, chain.elements.len().saturating_sub(1) as i32)
}

/// CERT_CHAIN_POLICY_EV: no root of OTW's is an EV root: CERT_E_WRONG_USAGE
/// at the end (round r1718).
pub fn extended_validation() -> Status {
    Status::at(codes::CERT_E_WRONG_USAGE, 0)
}

/// CERT_CHAIN_POLICY_SSL with SSL_EXTRA_CERT_CHAIN_POLICY_PARA's checks
/// and server name (none: no name is checked).
pub fn ssl(chain: &Chain, checks: u32, server: Option<&str>) -> Status {
    let ignore = Ignore {
        unknown_ca: checks & ssl_checks::UNKNOWN_CA != 0,
        time: checks & ssl_checks::CERT_DATE_INVALID != 0,
        usage: checks & ssl_checks::WRONG_USAGE != 0,
        // SECURITY_FLAG_IGNORE_REVOCATION (0x80) leaves it in.
        ..Ignore::default()
    };
    let name = || {
        let host = server.filter(|h| !h.is_empty())?;
        if checks & ssl_checks::CERT_CN_INVALID != 0 {
            return None;
        }
        let end = chain.elements.first()?;
        let names = x509::extensions(&end.certificate).dns_names;
        (!names.iter().any(|n| x509::name_matches(n, host))).then(|| Status::at(codes::CERT_E_CN_NO_MATCH, 0))
    };
    match evaluate(chain, ignore, name) {
        // A partial chain is an unknown root to the SSL policy.
        Status { error: 0, chain: 0, element: -1 } => Status::at(codes::CERT_E_UNTRUSTEDROOT, -1),
        status => status,
    }
}
