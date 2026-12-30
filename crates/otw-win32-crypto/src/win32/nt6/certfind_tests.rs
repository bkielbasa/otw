//! CertFindChainInStore and CertGetSubjectCertificateFromStore replayed
//! against what Windows answered for the same calls on the same test
//! certificates (chain1610 round r1718, run 51380707289,
//! `testdata/chain1610-r1718-windows.txt` and its 32-bit twin): the
//! probe's find_chains and subject_cases made through OTW, printed as it
//! printed them (the prop cases with a CERT_KEY_PROV_INFO_PROP_ID set, as
//! the probe set it, #1746). A callback is the memory's: each call recorded, every one
//! answered the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{Calls, Sparse};
use super::super::wintrust::{layout, F};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/chain1610-r1718-windows.txt");
const X86: &str = include_str!("testdata/chain1610-r1718-x86-windows.txt");

fn certificate(name: &str) -> &'static [u8] {
    match name {
        "root" => include_bytes!("testdata/chain1610/root.der"),
        "ca" => include_bytes!("testdata/chain1610/ca.der"),
        "server" => include_bytes!("testdata/chain1610/server.der"),
        "client" => include_bytes!("testdata/chain1610/client.der"),
        _ => panic!("no test certificate {name}"),
    }
}

const FIND_PARA: &[F] = &[F::D, F::P, F::D, F::D, F::D, F::P, F::P, F::P, F::P, F::P];
const CHAIN_CONTEXT: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::G];
const SIMPLE_CHAIN: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::P, F::D, F::D];
const CHAIN_ELEMENT: &[F] = &[F::D, F::P, F::D, F::D, F::P, F::P, F::P, F::P];
const CERT_CONTEXT: &[F] = &[F::D, F::P, F::D, F::P, F::P];
const CERT_INFO_HEAD: &[F] = &[F::D, F::Align, F::D, F::P, F::P, F::D, F::P, F::D, F::P];
/// The callback the probe passes: a function of the program's.
const CALLBACK: u64 = 0x6000_1000;
const NO_KEY: u32 = 0x4000;

struct Probe {
    ctx: ApiContext,
    m: Calls,
    next: u32,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        Self { ctx, m: Calls::new(Sparse::new(if wide { 8 } else { 4 })), next: 0x7000_0000 }
    }

    fn wide(&self) -> bool {
        self.m.ptr_size() == 8
    }

    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    fn field(&mut self, base: u32, fields: &[F], index: usize) -> u32 {
        let (offsets, _) = layout(fields, self.wide());
        self.u32_at(base + offsets[index] as u32)
    }

    fn pointer(&self, value: u32) -> Vec<u8> {
        if self.wide() { u64::from(value).to_le_bytes().to_vec() } else { value.to_le_bytes().to_vec() }
    }

    fn load(&mut self, name: &str) -> u32 {
        let der = certificate(name);
        let at = self.put(der);
        self.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32
    }

    fn name(&mut self, context: u32) -> String {
        let out = self.put(&[0; 128]);
        self.call("CertGetNameStringA", &[u64::from(context), 4, 0, 0, u64::from(out), 128]);
        crate::win32::nt6::read_text(&mut self.m, out, false)
    }

    /// A certificate's subject Name as a CERT_NAME_BLOB's bytes.
    fn subject(name: &str) -> Vec<u8> {
        crate::win32::trust::pkcs7::Certificate::parse(certificate(name)).unwrap().subject.to_vec()
    }
}

/// One find_chains of the probe: (what, flags, type, usage, issuers,
/// callback: -1 none, 0 or 1 its answer, size: 0 the whole structure).
fn find_chains(p: &mut Probe, store: u32, what: &str, flags: u32, kind: u32, usage: Option<&str>, issuers: &[&str], callback: i32, size: u32) -> Vec<String> {
    find_chains_spec(p, store, what, flags, kind, usage, 0, issuers, callback, size)
}

/// As [`find_chains`], with a dwKeySpec.
#[allow(clippy::too_many_arguments)]
fn find_chains_spec(p: &mut Probe, store: u32, what: &str, flags: u32, kind: u32, usage: Option<&str>, key_spec: u32, issuers: &[&str], callback: i32, size: u32) -> Vec<String> {
    let wide = p.wide();
    let (offsets, whole) = layout(FIND_PARA, wide);
    let usage = usage.map_or(0, |u| p.put(&[u.as_bytes(), &[0]].concat()));
    let blobs: Vec<u8> = issuers
        .iter()
        .flat_map(|name| {
            let bytes = Probe::subject(name);
            let at = p.put(&bytes);
            let mut blob = (bytes.len() as u32).to_le_bytes().to_vec();
            if wide {
                blob.extend_from_slice(&[0; 4]);
            }
            blob.extend(p.pointer(at));
            blob
        })
        .collect();
    let list = if issuers.is_empty() { 0 } else { p.put(&blobs) };
    let argument = p.put(&(callback.max(0) as u32).to_le_bytes());
    let indexes = p.put(&[0x55, 0, 0, 0, 0x55, 0, 0, 0]);
    let para = p.put(&vec![0; whole]);
    let fields: [(usize, u64); 9] = [
        (0, u64::from(if size == 0 { whole as u32 } else { size })),
        (1, u64::from(usage)),
        (4, issuers.len() as u64),
        (5, u64::from(list)),
        (6, if callback >= 0 { CALLBACK } else { 0 }),
        (7, if callback >= 0 { u64::from(argument) } else { 0 }),
        (8, u64::from(indexes)),
        (9, u64::from(indexes + 4)),
        (2, u64::from(key_spec)),
    ];
    for (index, value) in fields {
        let at = para + offsets[index] as u32;
        if matches!(index, 1 | 5 | 6 | 7 | 8 | 9) {
            p.m.write_ptr(at, value).unwrap();
        } else {
            p.m.write_u32(at, value as u32).unwrap();
        }
    }
    p.m.result = callback.max(0) as u64;
    p.m.calls.clear();
    let mut lines = Vec::new();
    let mut found = 0;
    let mut chain = 0u32;
    loop {
        chain = p.call("CertFindChainInStore", &[u64::from(store), 1, u64::from(flags), u64::from(kind), u64::from(para), u64::from(chain)]) as u32;
        // The callback's calls: the certificate and the probe's argument.
        for (_, args) in core::mem::take(&mut p.m.calls) {
            let name = p.name(args[0] as u32);
            let value = p.u32_at(args[1] as u32);
            lines.push(format!(" find-callback cn={name} arg={value}"));
        }
        if chain == 0 {
            break;
        }
        found += 1;
        let simple = { let list = p.field(chain, CHAIN_CONTEXT, 4); p.u32_at(list) };
        let elements = p.field(simple, SIMPLE_CHAIN, 4);
        let end = p.u32_at(elements);
        let context = p.field(end, CHAIN_ELEMENT, 1);
        let name = p.name(context);
        let in_store = p.field(context, CERT_CONTEXT, 4) == store;
        let (err, info, count) = (p.field(chain, CHAIN_CONTEXT, 1), p.field(chain, CHAIN_CONTEXT, 2), p.field(simple, SIMPLE_CHAIN, 3));
        let (ci, ei) = (p.u32_at(indexes), p.u32_at(indexes + 4));
        lines.push(format!("findchain {what} #{found} cn={name} err=0x{err:x} info=0x{info:x} elements={count} end-in-store={} indexes={ci}/{ei}", in_store as u32));
        p.m.write_bytes(indexes, &[0x55, 0, 0, 0, 0x55, 0, 0, 0]).unwrap();
    }
    let callbacks = lines.iter().filter(|l| l.starts_with(" find-callback")).count();
    lines.push(format!("findchain {what} flags=0x{flags:x} type={kind} found={found} callbacks={callbacks} last=0x{:x}", p.error()));
    lines
}

/// The probe's find_chain_cases that need no key, OTW keeping none, and
/// its bad arguments; then the root trusted.
fn find_chain_cases(wide: bool) -> Vec<String> {
    let _drive = crate::win32::crt::TestDir::drive("certfind-r1718");
    let mut p = Probe::new(wide);
    let store = p.call("CertOpenStore", &[2, 0, 0, 0, 0]) as u32;
    let out = p.put(&[0; 8]);
    for name in ["server", "ca", "client"] {
        let context = p.load(name);
        assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(context), 4, u64::from(out)]), 1);
    }
    let in_client = p.m.read_ptr(out).unwrap() as u32;
    let by = 1;
    let mut lines = Vec::new();
    lines.extend(find_chains(&mut p, store, "nokey-flags0", 0, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey", NO_KEY, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-server", NO_KEY, by, Some("1.3.6.1.5.5.7.3.1"), &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-client", NO_KEY, by, Some("1.3.6.1.5.5.7.3.2"), &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-email", NO_KEY, by, Some("1.3.6.1.5.5.7.3.4"), &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-issuer-root", NO_KEY, by, None, &["root"], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-issuer-ca", NO_KEY, by, None, &["ca"], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-issuer-server", NO_KEY, by, None, &["server"], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-issuer-server-root", NO_KEY, by, None, &["server", "root"], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-callback-false", NO_KEY, by, None, &[], 0, 0));
    lines.extend(find_chains(&mut p, store, "nokey-callback-true", NO_KEY, by, None, &[], 1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-type2", NO_KEY, 2, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-type0", NO_KEY, 0, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "nokey-size4", NO_KEY, by, None, &[], -1, 4));
    let short = layout(FIND_PARA, wide).0[8] as u32;
    lines.extend(find_chains(&mut p, store, "nokey-size-noindexes", NO_KEY, by, None, &["root"], -1, short));
    let found = p.call("CertFindChainInStore", &[u64::from(store), 1, u64::from(NO_KEY), 1, 0, 0]);
    lines.push(format!("findchain null-para ret={} last=0x{:x}", (found != 0) as u32, p.error()));
    let para = p.put(&vec![0; layout(FIND_PARA, wide).1]);
    p.m.write_u32(para, layout(FIND_PARA, wide).1 as u32).unwrap();
    let found = p.call("CertFindChainInStore", &[u64::from(store), 0, u64::from(NO_KEY), 1, u64::from(para), 0]);
    lines.push(format!("findchain encoding0 ret={} last=0x{:x}", (found != 0) as u32, p.error()));
    // A key provider property naming no key (#1746): the client's
    // certificate is found without NO_KEY, but with COMPARE_KEY or
    // another key spec.
    let info = prov_info(&mut p, "otw-1718-none", "Microsoft Enhanced Cryptographic Provider v1.0", 1, 1);
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(in_client), 2, 0, u64::from(info)]);
    lines.push(format!("findchain prop ret={ok}"));
    lines.extend(find_chains(&mut p, store, "prop", 0, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-compare", 1, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-cache-only", 0x8000, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-cache-only-url", 0x4, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-local-machine", 0x8, by, None, &[], -1, 0));
    lines.extend(find_chains_spec(&mut p, store, "prop-spec-exchange", 0, by, None, 1, &[], -1, 0));
    lines.extend(find_chains_spec(&mut p, store, "prop-spec-signature", 0, by, None, 2, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-client", 0, by, Some("1.3.6.1.5.5.7.3.2"), &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-server", 0, by, Some("1.3.6.1.5.5.7.3.1"), &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "prop-issuer-root", 0, by, None, &["root"], -1, 0));
    // The root in the machine's ROOT store: the chains end there.
    let key = crate::win32::nt6::certreg::key(2, "ROOT").unwrap();
    crate::win32::nt6::certreg::add(&key, certificate("root"));
    lines.extend(find_chains(&mut p, store, "trusted-prop", 0, by, None, &[], -1, 0));
    lines.extend(find_chains(&mut p, store, "trusted-nokey", NO_KEY, by, None, &["root"], -1, 0));
    lines
}

/// A CRYPT_KEY_PROV_INFO of the program's with no parameters.
fn prov_info(p: &mut Probe, container: &str, provider: &str, prov_type: u32, key_spec: u32) -> u32 {
    let text = |p: &mut Probe, s: &str| p.put(&s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let (container, provider) = (text(p, container), text(p, provider));
    let fields = [F::P, F::P, F::D, F::D, F::D, F::P, F::D];
    let (offsets, size) = layout(&fields, p.wide());
    let at = p.put(&vec![0; size]);
    p.m.write_ptr(at + offsets[0] as u32, u64::from(container)).unwrap();
    p.m.write_ptr(at + offsets[1] as u32, u64::from(provider)).unwrap();
    p.m.write_u32(at + offsets[2] as u32, prov_type).unwrap();
    p.m.write_u32(at + offsets[6] as u32, key_spec).unwrap();
    at
}

/// The kept lines of the cases replayed.
fn kept(text: &str, ours: &[String]) -> Vec<String> {
    let case = |l: &str| l.split(' ').nth(1).map(str::to_string);
    let names: Vec<String> = ours.iter().filter(|l| l.starts_with("findchain ")).filter_map(|l| case(l)).collect();
    text.lines()
        .filter(|l| l.starts_with(" find-callback") || (l.starts_with("findchain ") && case(l).is_some_and(|c| names.contains(&c))))
        .map(str::to_string)
        .collect()
}

#[test]
fn chains_are_found_in_a_store_as_windows_found_them() {
    for (text, wide) in [(X64, true), (X86, false)] {
        let ours = find_chain_cases(wide);
        let windows = kept(text, &ours);
        assert_eq!(windows.len(), 69, "{}-bit: the kept lines", if wide { 64 } else { 32 });
        for (index, (ours, windows)) in ours.iter().zip(&windows).enumerate() {
            assert_eq!(ours, windows, "{}-bit, line {}", if wide { 64 } else { 32 }, index + 1);
        }
        assert_eq!(ours.len(), windows.len());
    }
}

#[test]
fn without_a_key_no_certificate_is_found() {
    // A certificate without a key property is passed over unless NO_KEY
    // is given, with COMPARE_KEY too.
    let mut p = Probe::new(true);
    let store = p.call("CertOpenStore", &[2, 0, 0, 0, 0]) as u32;
    let client = p.load("client");
    let out = p.put(&[0; 8]);
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(client), 4, u64::from(out)]), 1);
    let lines = find_chains(&mut p, store, "prop-compare", 1, 1, None, &[], -1, 0);
    assert_eq!(lines, ["findchain prop-compare flags=0x1 type=1 found=0 callbacks=0 last=0x80092004"]);
    let lines = find_chains(&mut p, store, "flags0", 0, 1, None, &[], -1, 0);
    assert_eq!(lines, ["findchain flags0 flags=0x0 type=1 found=0 callbacks=0 last=0x80092004"]);
}

/// The probe's subject_cases.
fn subject_cases(wide: bool) -> Vec<String> {
    let mut p = Probe::new(wide);
    let store = p.call("CertOpenStore", &[2, 0, 0, 0, 0]) as u32;
    let (server, ca) = (p.load("server"), p.load("ca"));
    for context in [server, ca] {
        assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(context), 4, 0]), 1);
    }
    let mut lines = Vec::new();
    let info = p.field(server, CERT_CONTEXT, 3);
    p.ctx.shared.borrow_mut().last_error = 0xDEAD;
    let found = p.call("CertGetSubjectCertificateFromStore", &[u64::from(store), 1, u64::from(info)]) as u32;
    let in_store = found != 0 && p.field(found, CERT_CONTEXT, 4) == store;
    lines.push(format!("subject server ret={} same={} in-store={} last=0x{:x}", (found != 0) as u32, (found == server) as u32, in_store as u32, p.error()));
    // A CERT_INFO with the issuer and the serial number alone, then the
    // CA's serial number.
    let (offsets, size) = layout(CERT_INFO_HEAD, wide);
    let copy = |p: &mut Probe, from: u32, to: u32, first: usize| {
        let (cb, pb) = (p.u32_at(from + offsets[first] as u32), p.m.read_ptr(from + offsets[first + 1] as u32).unwrap());
        p.m.write_u32(to + offsets[first] as u32, cb).unwrap();
        p.m.write_ptr(to + offsets[first + 1] as u32, pb).unwrap();
    };
    let alone = p.put(&vec![0; size + 64]);
    copy(&mut p, info, alone, 6);
    copy(&mut p, info, alone, 1);
    for (what, encoding) in [("issuer-serial", 1), ("wrong-serial", 1), ("encoding0", 0), ("encoding-both", 0x1_0001)] {
        if what == "wrong-serial" {
            let ca_info = p.field(ca, CERT_CONTEXT, 3);
            copy(&mut p, ca_info, alone, 1);
        } else {
            copy(&mut p, info, alone, 1);
        }
        let found = p.call("CertGetSubjectCertificateFromStore", &[u64::from(store), encoding, u64::from(alone)]);
        lines.push(format!("subject {what} ret={} last=0x{:x}", (found != 0) as u32, if found != 0 { 0 } else { p.error() }));
    }
    for what in ["crl", "ctl"] {
        p.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let name = if what == "crl" { "CertFreeCRLContext" } else { "CertFreeCTLContext" };
        let ok = p.call(name, &[0]);
        lines.push(format!("free {what}-null ret={ok} last=0x{:x}", p.error()));
    }
    lines
}

#[test]
fn a_signers_certificate_is_found_by_issuer_and_serial_number_as_on_windows() {
    for (text, wide) in [(X64, true), (X86, false)] {
        let windows: Vec<&str> = text.lines().filter(|l| l.starts_with("subject ") || l.starts_with("free ")).collect();
        assert_eq!(subject_cases(wide), windows, "{}-bit", if wide { 64 } else { 32 });
    }
}

#[test]
fn the_functions_are_there_for_32_bit_programs() {
    for name in ["CertFindChainInStore", "CertGetSubjectCertificateFromStore", "CertFreeCRLContext", "CertFreeCTLContext", "CryptMsgOpenToDecode", "CryptMsgUpdate"] {
        assert!(crate::win32::dlls::registry::nt6_for_32_bit(name), "CRYPT32.dll!{name} for 32-bit programs");
    }
    let (ctx, mut m) = super::super::testing::x86();
    ctx.shared.borrow_mut().last_error = 0xDEAD;
    assert_eq!(super::super::testing::call32(&ctx, &mut m, "CRYPT32.dll", "CertFreeCRLContext", &[0]), 1);
    assert_eq!(super::super::testing::call32(&ctx, &mut m, "CRYPT32.dll", "CertFindChainInStore", &[0, 1, 0, 2, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 0x8007_0057);
}

/// GnuTLS walks a system store's CRLs after its certificates (VLC's TLS,
/// #2984): there are none, and the loop ends.
#[test]
fn a_store_has_no_crls_to_enumerate() {
    assert!(crate::win32::dlls::registry::nt6_for_32_bit("CertEnumCRLsInStore"));
    let (ctx, mut m) = super::super::testing::x86();
    assert_eq!(super::super::testing::call32(&ctx, &mut m, "CRYPT32.dll", "CertEnumCRLsInStore", &[0x10, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 0x8009_2004);
}
