//! A 64-bit program's chain engine configuration, chain and policy
//! parameters, usages, server name, find parameters and outs above 4 GiB
//! (#2157): `field` read each pointer in them as its low half (the usage
//! OIDs, the server's name, the exclusive root, the additional stores).
//! The same answers as below 4 GiB, nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::certstore::high_tests::{both, context_fields, store_with, Twin, CA, ROOT, SERVER};
use super::super::wintrust::{layout, F};
use crate::win32::crt::TestDir;
use crate::win32::GuestMemoryAt;

const CHAIN_CONTEXT: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::G];
const SIMPLE_CHAIN: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::P, F::D, F::D];
const CHAIN_ELEMENT: &[F] = &[F::D, F::P, F::D, F::D, F::P, F::P, F::P, F::P];
const CHAIN_PARA: &[F] = &[F::D, F::Align, F::D, F::Align, F::D, F::P];
const POLICY_PARA: &[F] = &[F::D, F::D, F::P];
const POLICY_STATUS: &[F] = &[F::D, F::D, F::D, F::D, F::P];
const SSL_EXTRA_PARA: &[F] = &[F::D, F::D, F::D, F::P];
const ENGINE_CONFIG: &[F] = &[F::D, F::P, F::P, F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::P, F::P, F::D];
const FIND_PARA: &[F] = &[F::D, F::P, F::D, F::D, F::D, F::P, F::P, F::P, F::P, F::P];

/// 2026-07-01 00:00 UTC as a FILETIME (the chain tests' time).
const AT: u64 = (1_782_864_000 + 11_644_473_600) * 10_000_000;
/// The program's find callback: above 4 GiB.
const CALLBACK: u64 = 0x9_0000_1230;

fn size(fields: &[F]) -> u64 {
    layout(fields, true).1 as u64
}

/// Where field `index` of the structure of `fields` at `base` is.
fn field(base: u64, fields: &[F], index: usize) -> u64 {
    base + layout(fields, true).0[index] as u64
}

/// A chain's error and info status, its chains' and its first chain's
/// elements' counts, and whether its end is `end`.
fn summary(t: &mut Twin, chain: u64, end: u64) -> String {
    let at = field(chain, CHAIN_CONTEXT, 1);
    let (error, info) = (t.u32_at(at), t.u32_at(at + 4));
    let chains = { let at = field(chain, CHAIN_CONTEXT, 3); t.u32_at(at) };
    let simple = { let at = field(chain, CHAIN_CONTEXT, 4); let list = t.ptr_at(at); t.ptr_at(list) };
    let count = { let at = field(simple, SIMPLE_CHAIN, 3); t.u32_at(at) };
    let elements = { let at = field(simple, SIMPLE_CHAIN, 4); t.ptr_at(at) };
    let first = t.ptr_at(elements);
    let context = { let at = field(first, CHAIN_ELEMENT, 1); t.ptr_at(at) };
    format!("error={error:#x} info={info:#x} chains={chains} elements={count} end-same={}", (context == end) as u32)
}

fn policy(t: &mut Twin, chain: u64, name: &str) -> String {
    let server = t.wide(name);
    let extra = t.structure(SSL_EXTRA_PARA, &[(0, size(SSL_EXTRA_PARA)), (1, 2), (3, server)]);
    let para = t.structure(POLICY_PARA, &[(0, size(POLICY_PARA)), (2, extra)]);
    let status = t.structure(POLICY_STATUS, &[(0, size(POLICY_STATUS)), (1, 0xEEEE), (2, 0xEEEE), (3, 0xEEEE)]);
    let ok = t.crypt32("CertVerifyCertificateChainPolicy", &[4, chain, para, status]);
    let values: Vec<String> = (1..4).map(|i| { let at = field(status, POLICY_STATUS, i); format!("{:#x}", t.u32_at(at)) }).collect();
    format!("ssl {name} ok={ok} status={values:?}")
}

#[test]
fn chains_their_engines_parameters_and_policies_above_4_gib_are_whole() {
    let _drive = TestDir::drive("chain-high2157");
    let lines = both(|t| {
        let mut lines = Vec::new();
        let (roots, _) = store_with(t, ROOT);
        let (cas, _) = store_with(t, CA);
        let (_, leaf) = store_with(t, SERVER);
        // An engine: its additional stores' list above, the exclusive root.
        let additional = t.pointers(&[cas]);
        let config = t.structure(ENGINE_CONFIG, &[(0, size(ENGINE_CONFIG)), (4, 1), (5, additional), (10, roots)]);
        let out = t.put(&[0xEE; 8]);
        assert_eq!(t.crypt32("CertCreateCertificateChainEngine", &[config, out]), 1);
        let engine = t.ptr_at(out);
        lines.push(format!("engine {}", t.place(engine)));
        // The chain: the time, the usage's OIDs and list above.
        let oid = t.text("1.3.6.1.5.5.7.3.1");
        let list = t.pointers(&[oid]);
        let para = t.structure(CHAIN_PARA, &[(0, size(CHAIN_PARA)), (1, 0), (2, 1), (3, list)]);
        let time = t.put(&AT.to_le_bytes());
        let out = t.put(&[0xEE; 8]);
        let ok = t.crypt32("CertGetCertificateChain", &[engine, leaf, time, 0, para, 0, 0, out]);
        let chain = t.ptr_at(out);
        let shown = summary(t, chain, leaf);
        lines.push(format!("chain ok={ok} {} {shown}", t.place(chain)));
        // An e-mail usage the server's certificate has not.
        let email = t.text("1.3.6.1.5.5.7.3.4");
        let list = t.pointers(&[email]);
        let para = t.structure(CHAIN_PARA, &[(0, size(CHAIN_PARA)), (1, 0), (2, 1), (3, list)]);
        let ok = t.crypt32("CertGetCertificateChain", &[engine, leaf, time, 0, para, 0, 0, out]);
        let other = t.ptr_at(out);
        let shown = summary(t, other, leaf);
        lines.push(format!("email ok={ok} {shown}"));
        // The SSL policy: the server's name above.
        lines.push(policy(t, chain, "server.otw.test"));
        lines.push(policy(t, chain, "other.otw.test"));
        for chain in [chain, other] {
            t.crypt32("CertFreeCertificateChain", &[chain]);
        }
        t.crypt32("CertFreeCertificateChainEngine", &[engine]);
        lines
    });
    assert!(lines.iter().any(|l| l.starts_with("chain ok=1 otw error=0x0 ")), "the exclusive root trusted: {lines:?}");
    assert_ne!(lines[3].split(" ok=").nth(1), lines[4].split(" ok=").nth(1), "the server's name read: {lines:?}");
}

/// A copy above of the blob at `at` in OTW's structure (cbData, pbData).
fn copy_blob(t: &mut Twin, at: u64) -> (u64, u64) {
    let (size, data) = (t.u32_at(at), t.ptr_at(at + 8));
    let bytes = t.bytes_at(data, size as usize);
    (u64::from(size), t.put(&bytes))
}

#[test]
fn chains_found_and_subjects_by_structures_above_4_gib_are_whole() {
    let _drive = TestDir::drive("certfind-high2157");
    both(|t| {
        let mut lines = Vec::new();
        let (store, leaf) = store_with(t, SERVER);
        let ca = t.put(CA);
        assert_eq!(t.crypt32("CertAddEncodedCertificateToStore", &[store, 1, ca, CA.len() as u64, 4, 0]), 1);
        let (_, root) = store_with(t, ROOT);
        // The root's subject (CERT_INFO's at 80) as the issuer looked for.
        let (_, _, root_info, _) = context_fields(t, root);
        let (size, data) = copy_blob(t, root_info + 80);
        let issuers = t.pointers(&[size, data]);
        let usage = t.text("1.3.6.1.5.5.7.3.1");
        let argument = t.put(&[7, 0, 0, 0]);
        let indexes = t.put(&[0x55; 8]);
        let values = [(0, size_of_find()), (1, usage), (4, 1), (5, issuers), (6, CALLBACK), (7, argument), (8, indexes), (9, indexes + 4)];
        let para = t.structure(FIND_PARA, &values);
        t.answer(1);
        let found = t.crypt32("CertFindChainInStore", &[store, 1, 0x4000, 1, para, 0]);
        let calls: Vec<String> = t.take_calls().into_iter().map(|(function, args)| format!("{:#x} {}", function, t.place(args[1]))).collect();
        lines.push(format!("found {} callbacks={calls:?} indexes={},{}", t.place(found), t.u32_at(indexes), t.u32_at(indexes + 4)));
        assert_ne!(found, 0, "{lines:?}");
        t.crypt32("CertFreeCertificateChain", &[found]);
        // A CERT_INFO above with the serial number and issuer alone.
        let (_, _, info, _) = context_fields(t, leaf);
        let serial = copy_blob(t, info + 8);
        let issuer = copy_blob(t, info + 48);
        let alone = t.room(96);
        for (at, (size, data)) in [(alone + 8, serial), (alone + 48, issuer)] {
            t.m().write_u32_at(at, size as u32).unwrap();
            t.m().write_u64_at(at + 8, data).unwrap();
        }
        let subject = t.crypt32("CertGetSubjectCertificateFromStore", &[store, 1, alone]);
        let (encoded, size, _, _) = if subject == 0 { (0, 0, 0, 0) } else { context_fields(t, subject) };
        let same = subject != 0 && t.bytes_at(encoded, size as usize) == SERVER;
        lines.push(format!("subject {} server={}", t.place(subject), same as u32));
        assert!(same, "{lines:?}");
        lines
    });
}

fn size_of_find() -> u64 {
    size(FIND_PARA)
}
