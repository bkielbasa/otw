//! Chain elements' issuance usages (pIssuanceUsage) from the certificates'
//! policies (#1686), replayed against chain1610 round r1686 (run
//! 51446414430, Windows Server 2025, 64-bit; kept as
//! `testdata/chain1610-r1686-windows.txt`). The probe's certificates were
//! made on the runner by `scripts/windows-oracle/chain1686-pki.sh` with
//! fresh keys and thrown away; the tests make certificates of the same
//! shape here (names, policies, mappings, constraints, usages; one test key
//! signs them all) and compare what each chain's elements print.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::trust::der;

const R1686: &str = include_str!("testdata/chain1610-r1686-windows.txt");
/// A P-256 test key (PKCS #8) and its certificate, for the public key.
const KEY: &[u8] = include_bytes!("testdata/schannel1626/server.key.der");
const KEY_CERTIFICATE: &[u8] = include_bytes!("testdata/schannel1626/server.der");

const P1: &str = "2.23.140.1.2.1";
const P2: &str = "2.23.140.1.2.2";
const P3: &str = "2.23.140.1.2.3";
const ANY: &str = "2.5.29.32.0";

/// An OID's contents from its dotted form.
fn oid(text: &str) -> Vec<u8> {
    let arcs: Vec<u64> = text.split('.').map(|a| a.parse().unwrap()).collect();
    let mut out = vec![(arcs[0] * 40 + arcs[1]) as u8];
    for &arc in &arcs[2..] {
        let mut bytes = vec![(arc & 0x7F) as u8];
        let mut rest = arc >> 7;
        while rest != 0 {
            bytes.push(0x80 | (rest & 0x7F) as u8);
            rest >>= 7;
        }
        out.extend(bytes.iter().rev());
    }
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    der::encode(der::SEQUENCE, &parts.concat())
}

fn name(cn: &str) -> Vec<u8> {
    let rdn = |kind: &str, value: &str| der::encode(der::SET, &seq(&[der::encode(der::OID, &oid(kind)), der::encode(der::UTF8_STRING, value.as_bytes())]));
    seq(&[rdn("2.5.4.10", "OTW Test"), rdn("2.5.4.3", &format!("OTW Test Policy {cn} 1686"))])
}

fn extension(id: &str, critical: bool, value: Vec<u8>) -> Vec<u8> {
    let mut parts = vec![der::encode(der::OID, &oid(id))];
    if critical {
        parts.push(der::encode(der::BOOLEAN, &[0xFF]));
    }
    parts.push(der::encode(der::OCTET_STRING, &value));
    seq(&parts)
}

/// What chain1686-pki.sh's extension section `section` holds.
fn extensions(section: &str) -> Vec<Vec<u8>> {
    let policies = |list: &[&str]| {
        let infos: Vec<Vec<u8>> = list
            .iter()
            .map(|p| match *p {
                // P1 with a CPS qualifier (ca_p12).
                "cps" => seq(&[der::encode(der::OID, &oid(P1)), seq(&[seq(&[der::encode(der::OID, &oid("1.3.6.1.5.5.7.2.1")), der::encode(der::IA5_STRING, b"http://cps.otw.test/1686")])])]),
                p => seq(&[der::encode(der::OID, &oid(p))]),
            })
            .collect();
        extension("2.5.29.32", false, seq(&infos))
    };
    let ca = section.starts_with("root") || section.starts_with("ca");
    let mut out = if ca {
        vec![extension("2.5.29.19", true, seq(&[der::encode(der::BOOLEAN, &[0xFF])])), extension("2.5.29.15", true, der::encode(der::BIT_STRING, &[1, 0x06]))]
    } else {
        vec![
            extension("2.5.29.19", true, seq(&[])),
            extension("2.5.29.15", true, der::encode(der::BIT_STRING, &[7, 0x80])),
            extension("2.5.29.37", false, seq(&[der::encode(der::OID, &oid("1.3.6.1.5.5.7.3.1"))])),
            extension("2.5.29.17", false, seq(&[der::encode(0x82, b"leaf.otw.test")])),
        ]
    };
    match section {
        "root" | "ca_none" | "leaf_none" => {}
        "root_p1" | "ca_p1" | "leaf_p1" => out.push(policies(&[P1])),
        "ca_p12" => out.push(policies(&["cps", P2])),
        "leaf_p12" => out.push(policies(&[P1, P2])),
        "leaf_p2" => out.push(policies(&[P2])),
        "leaf_p3" => out.push(policies(&[P3])),
        "ca_any" | "leaf_any" => out.push(policies(&[ANY])),
        "ca_map" => {
            out.push(policies(&[P1]));
            out.push(extension("2.5.29.33", true, seq(&[seq(&[der::encode(der::OID, &oid(P1)), der::encode(der::OID, &oid(P3))])])));
        }
        "ca_req" => {
            out.push(policies(&[ANY]));
            out.push(extension("2.5.29.36", true, seq(&[der::encode(0x80, &[0])])));
        }
        other => panic!("no section {other}"),
    }
    out
}

/// chain1686-pki.sh's `mk` lines: (name, issuer, section).
const MADE: &[(&str, &str, &str)] = &[
    ("root", "self", "root"),
    ("root-p1", "self", "root_p1"),
    ("ca-p12", "root", "ca_p12"),
    ("ca-p1", "root", "ca_p1"),
    ("ca-any", "root", "ca_any"),
    ("ca-none", "root", "ca_none"),
    ("ca-map", "root", "ca_map"),
    ("ca-req", "root", "ca_req"),
    ("ca-p12-rp", "root-p1", "ca_p12"),
    ("leaf-p1", "ca-p12", "leaf_p1"),
    ("leaf-p12", "ca-p1", "leaf_p12"),
    ("leaf-p1-any", "ca-any", "leaf_p1"),
    ("leaf-any", "ca-p1", "leaf_any"),
    ("leaf-p2", "ca-p1", "leaf_p2"),
    ("leaf-p1-none", "ca-none", "leaf_p1"),
    ("leaf-none", "ca-p1", "leaf_none"),
    ("leaf-p3", "ca-map", "leaf_p3"),
    ("leaf-none-req", "ca-req", "leaf_none"),
    ("leaf-p1-req", "ca-req", "leaf_p1"),
    ("leaf-p12-rp", "ca-p12-rp", "leaf_p12"),
    ("leaf-any-any", "ca-any", "leaf_any"),
];

thread_local! {
    /// The certificates made, each once (a signature is randomized: a
    /// root made again would not be the trusted one).
    static MADE_ONCE: core::cell::RefCell<Vec<(String, Vec<u8>)>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// The test certificate `cn`, signed by the test key, valid 2020 to 2040.
fn made(cn: &str) -> Vec<u8> {
    if let Some(der) = MADE_ONCE.with(|m| m.borrow().iter().find(|(n, _)| n == cn).map(|(_, d)| d.clone())) {
        return der;
    }
    let der = make(cn);
    MADE_ONCE.with(|m| m.borrow_mut().push((cn.to_string(), der.clone())));
    der
}

fn make(cn: &str) -> Vec<u8> {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let (index, &(_, issuer, section)) = MADE.iter().enumerate().find(|(_, m)| m.0 == cn).unwrap_or_else(|| panic!("no certificate {cn}"));
    let issuer = if issuer == "self" { cn } else { issuer };
    let algorithm = seq(&[der::encode(der::OID, &oid("1.2.840.10045.4.3.2"))]);
    let spki = crate::win32::trust::pkcs7::Certificate::parse(KEY_CERTIFICATE).unwrap().public_key_info.to_vec();
    let tbs = seq(&[
        der::encode(der::context(0), &der::encode(der::INTEGER, &[2])),
        der::encode(der::INTEGER, &[1, index as u8 + 1]),
        algorithm.clone(),
        name(issuer),
        seq(&[der::encode(der::UTC_TIME, b"200101000000Z"), der::encode(der::UTC_TIME, b"400101000000Z")]),
        name(cn),
        spki,
        der::encode(der::context(3), &seq(&extensions(section))),
    ]);
    let key = rustls_rustcrypto::sign::any_ecdsa_type(&PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec()))).unwrap();
    let signer = key.choose_scheme(&[rustls::SignatureScheme::ECDSA_NISTP256_SHA256]).unwrap();
    let signature = signer.sign(&tbs).unwrap();
    seq(&[tbs, algorithm, der::encode(der::BIT_STRING, &[&[0][..], &signature].concat())])
}

/// The probe's r1686_case: the chain of `leaf` with `ca` in a store, under
/// an engine trusting root and root-p1 alone, at the probe's time; what
/// show_chain printed.
fn r1686_case(p: &mut Probe, engine: u32, leaf: &str, ca: &str) -> Vec<String> {
    let context = p.load_der(&made(leaf));
    let store = p.memory_store();
    let c = p.load_der(&made(ca));
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(c), 4, 0]), 1);
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let para = p.structure(CHAIN_PARA, &[(0, size)]);
    let time = p.put(&AT.to_le_bytes());
    let out = p.room(8);
    let ok = p.call("CertGetCertificateChain", &[u64::from(engine), u64::from(context), u64::from(time), u64::from(store), u64::from(para), 0, 0, u64::from(out)]);
    assert_eq!(ok, 1, "{leaf}");
    let chain = p.u32_at(out);
    let lines = show_chain(p, chain);
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    lines
}

fn engine(p: &mut Probe) -> u32 {
    let store = p.memory_store();
    for root in ["root", "root-p1"] {
        let c = p.load_der(&made(root));
        assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(c), 4, 0]), 1);
    }
    let size = layout(ENGINE_CONFIG, p.wide()).1 as u64;
    let config = p.structure(ENGINE_CONFIG, &[(0, size), (10, u64::from(store))]);
    let out = p.room(8);
    assert_eq!(p.call("CertCreateCertificateChainEngine", &[u64::from(config), u64::from(out)]), 1);
    p.u32_at(out)
}

#[test]
fn each_element_lists_the_policies_valid_down_the_chain_as_on_windows() {
    let mut p = Probe::new(true);
    let engine = engine(&mut p);
    let mut cases = 0;
    let mut lines = R1686.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("r1686 leaf=") else { continue };
        let (leaf, ca) = rest.split_once(" ca=").unwrap();
        let kept: Vec<&str> = core::iter::from_fn(|| lines.next_if(|l| l.starts_with(' '))).collect();
        let ours = r1686_case(&mut p, engine, leaf, ca);
        assert_eq!(ours, kept, "leaf={leaf} ca={ca}");
        cases += 1;
    }
    assert_eq!(cases, 14);
}

#[test]
fn policies_narrow_from_the_top_down_with_any_policy_and_mappings() {
    use crate::win32::trust::chain::issuance;
    let some = |list: &[&str]| Some(list.iter().map(|p| oid(p)).collect::<Vec<_>>());
    let chain = |names: &[&str]| names.iter().map(|n| made(n)).collect::<Vec<_>>();
    // The leaf's second policy is not the CA's: left out.
    assert_eq!(issuance(&chain(&["leaf-p12", "ca-p1", "root"]), true), [some(&[P1]), some(&[P1]), None]);
    // anyPolicy takes what is above; above it, any.
    assert_eq!(issuance(&chain(&["leaf-any", "ca-p1", "root"]), true), [some(&[P1]), some(&[P1]), None]);
    assert_eq!(issuance(&chain(&["leaf-p1-any", "ca-any", "root"]), true), [some(&[P1]), None, None]);
    // No extension below the top: none; the top's own policies count.
    assert_eq!(issuance(&chain(&["leaf-p1-none", "ca-none", "root"]), true), [some(&[]), some(&[]), None]);
    assert_eq!(issuance(&chain(&["leaf-p12-rp", "ca-p12-rp", "root-p1"]), true), [some(&[P1]), some(&[P1]), some(&[P1])]);
    // A mapped policy is listed as the issuer's.
    assert_eq!(issuance(&chain(&["leaf-p3", "ca-map", "root"]), true), [some(&[P1]), some(&[P1]), None]);
    // A top that is not self-signed (a partial chain) without policies: none.
    assert_eq!(issuance(&chain(&["leaf-p1", "ca-none"]), false), [some(&[]), some(&[])]);
}

#[test]
fn a_required_explicit_policy_is_the_chains_error_or_information_alone() {
    use crate::win32::trust::chain::{error, explicit_policy, info, issuance};
    let bits = |names: &[&str]| {
        let certificates: Vec<Vec<u8>> = names.iter().map(|n| made(n)).collect();
        explicit_policy(&certificates, &issuance(&certificates, true))
    };
    assert_eq!(bits(&["leaf-none-req", "ca-req", "root"]), (error::NO_ISSUANCE_CHAIN_POLICY, 0));
    assert_eq!(bits(&["leaf-p1-req", "ca-req", "root"]), (0, info::HAS_ISSUANCE_CHAIN_POLICY), "a policy there");
    assert_eq!(bits(&["leaf-p2", "ca-p1", "root"]), (0, 0), "none there, none required");
    assert_eq!(bits(&["ca-req", "root"]), (0, 0), "the constraint is for the certificates below");
}
