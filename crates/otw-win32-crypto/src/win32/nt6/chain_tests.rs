//! CertGetCertificateChain, the chain policies, the stores and the catalog
//! functions replayed against what Windows answered for the same calls on
//! the same test certificates (#1610): `scripts/windows-oracle/chain1610.c`,
//! run 51311815319 (Windows Server 2025), kept as
//! `testdata/chain1610-windows.txt` (64-bit) and
//! `testdata/chain1610-x86-windows.txt` (32-bit, the untrusted cases and the
//! stores). The tests make the probe's calls through OTW and print what it
//! printed, line by line. Round r1655 (#1655, runs 51337919983 and
//! 51340554685, `testdata/chain1610-r1655-windows.txt`): chains to Mozilla's
//! roots, the ROOT store, a cross-signed CA. Round r1685 (#1685, run
//! 51348704880, `testdata/chain1610-r1685-*.txt`): chains under usage
//! properties; and a browser's scan of the root stores through OTW. Round
//! r1686 (#1686): issuance usages from certificate policies, in
//! `chain_policy_tests.rs`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, last_error, x64, x86, Sparse};
use super::super::wintrust::{layout, F};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/chain1610-windows.txt");
const X86: &str = include_str!("testdata/chain1610-x86-windows.txt");

#[path = "chain_policy_tests.rs"]
mod policy;

fn certificate(name: &str) -> &'static [u8] {
    match name {
        "root" => include_bytes!("testdata/chain1610/root.der"),
        "ca" => include_bytes!("testdata/chain1610/ca.der"),
        "server" => include_bytes!("testdata/chain1610/server.der"),
        "client" => include_bytes!("testdata/chain1610/client.der"),
        "expired" => include_bytes!("testdata/chain1610/expired.der"),
        "future" => include_bytes!("testdata/chain1610/future.der"),
        "noeku" => include_bytes!("testdata/chain1610/noeku.der"),
        "orphan" => include_bytes!("testdata/chain1610/orphan.der"),
        "oldclient" => include_bytes!("testdata/chain1610/oldclient.der"),
        "noaki" => include_bytes!("testdata/chain1610/noaki.der"),
        "exactaki" => include_bytes!("testdata/chain1610/exactaki.der"),
        "self" => include_bytes!("testdata/chain1610/self.der"),
        "badsig" => include_bytes!("testdata/chain1610/badsig.der"),
        "xroot" => include_bytes!("testdata/chain1610/xroot.der"),
        "xold" => include_bytes!("testdata/chain1610/xold.der"),
        "xca" => include_bytes!("testdata/chain1610/xca.der"),
        "xcross" => include_bytes!("testdata/chain1610/xcross.der"),
        "xserver" => include_bytes!("testdata/chain1610/xserver.der"),
        _ => panic!("no test certificate {name}"),
    }
}

/// 2026-07-01 00:00 UTC, the probe's time, as a FILETIME.
const AT: u64 = (1_782_864_000 + 11_644_473_600) * 10_000_000;

/// A process for the probe's calls: its memory and room in it.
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

    fn wide(&self) -> bool {
        self.m.ptr_size() == 8
    }

    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn room(&mut self, size: usize) -> u32 {
        self.put(&vec![0; size.max(8)])
    }

    fn text(&mut self, text: &str) -> u32 {
        self.put(&[text.as_bytes(), &[0]].concat())
    }

    fn wide_text(&mut self, text: &str) -> u32 {
        self.put(&super::super::testing::wide(text))
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&self.ctx, &mut self.m, name, args)
    }

    fn error(&self) -> u32 {
        last_error(&self.ctx)
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    /// A structure of `fields` in the process, its fields (counted without
    /// the `F::Align` marks) set from `values`.
    fn structure(&mut self, fields: &[F], values: &[(usize, u64)]) -> u32 {
        let (offsets, size) = layout(fields, self.wide());
        let real: Vec<&F> = fields.iter().filter(|f| !matches!(f, F::Align)).collect();
        let at = self.room(size);
        for &(index, value) in values {
            if matches!(real.get(index), Some(F::P)) {
                self.m.write_ptr(at + offsets[index] as u32, value).unwrap();
            } else {
                self.m.write_u32(at + offsets[index] as u32, value as u32).unwrap();
            }
        }
        at
    }

    fn field(&mut self, base: u32, fields: &[F], index: usize) -> u32 {
        let (offsets, _) = layout(fields, self.wide());
        self.u32_at(base + offsets[index] as u32)
    }

    fn load(&mut self, name: &str) -> u32 {
        self.load_der(certificate(name))
    }

    fn load_der(&mut self, der: &[u8]) -> u32 {
        let at = self.put(der);
        let context = self.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32;
        assert_ne!(context, 0);
        context
    }

    fn memory_store(&mut self) -> u32 {
        self.call("CertOpenStore", &[2, 0, 0, 0, 0]) as u32
    }

    fn store_of(&mut self, context: u32) -> u32 {
        self.field(context, CERT_CONTEXT, 4)
    }

    fn name(&mut self, context: u32) -> String {
        let out = self.room(128);
        self.call("CertGetNameStringA", &[u64::from(context), 4, 0, 0, u64::from(out), 128]);
        super::super::read_text(&mut self.m, out, false)
    }
}

const CERT_CONTEXT: &[F] = &[F::D, F::P, F::D, F::P, F::P];
const CHAIN_CONTEXT: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::G];
const SIMPLE_CHAIN: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::P, F::D, F::D];
const CHAIN_ELEMENT: &[F] = &[F::D, F::P, F::D, F::D, F::P, F::P, F::P, F::P];
const REVOCATION_INFO: &[F] = &[F::D, F::D, F::P, F::P, F::D, F::D, F::P];
const ENHKEY_USAGE: &[F] = &[F::D, F::P];
/// The whole CERT_CHAIN_PARA (as .NET passes it): cbSize, RequestedUsage,
/// RequestedIssuancePolicy, dwUrlRetrievalTimeout, fCheckRevocationFreshnessTime,
/// dwRevocationFreshnessTime, pftCacheResync, pStrongSignPara, dwStrongSignFlags.
const CHAIN_PARA: &[F] = &[F::D, F::Align, F::D, F::Align, F::D, F::P, F::Align, F::Align, F::D, F::Align, F::D, F::P, F::Align, F::D, F::D, F::D, F::P, F::P, F::D];
const POLICY_PARA: &[F] = &[F::D, F::D, F::P];
const POLICY_STATUS: &[F] = &[F::D, F::D, F::D, F::D, F::P];
const SSL_EXTRA_PARA: &[F] = &[F::D, F::D, F::D, F::P];
const ENGINE_CONFIG: &[F] = &[F::D, F::P, F::P, F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::P, F::P, F::D];

fn usage_text(p: &mut Probe, what: &str, at: u32) -> String {
    if at == 0 {
        return format!(" {what}=null");
    }
    let count = p.field(at, ENHKEY_USAGE, 0);
    let list = p.field(at, ENHKEY_USAGE, 1);
    let size = p.m.ptr_size();
    let mut out = format!(" {what}={count}");
    for i in 0..count {
        let text = p.u32_at(list + i * size);
        out += &format!(":{}", super::super::read_text(&mut p.m, text, false));
    }
    out
}

/// What the probe's show_chain prints of a chain context.
fn show_chain(p: &mut Probe, chain: u32) -> Vec<String> {
    let f = |p: &mut Probe, i| p.field(chain, CHAIN_CONTEXT, i);
    let mut out = vec![format!(
        " chain cb={} err=0x{:x} info=0x{:x} chains={} lower={} freshness={}/{} createflags=0x{:x}",
        f(p, 0), f(p, 1), f(p, 2), f(p, 3), f(p, 5), f(p, 7), f(p, 8), f(p, 9)
    )];
    let chains = f(p, 4);
    let simple = p.u32_at(chains);
    let s = |p: &mut Probe, i| p.field(simple, SIMPLE_CHAIN, i);
    let count = s(p, 3);
    out.push(format!(
        " simple cb={} err=0x{:x} info=0x{:x} elements={} trustlist={} freshness={}/{}",
        s(p, 0), s(p, 1), s(p, 2), count, (s(p, 5) != 0) as u32, s(p, 6), s(p, 7)
    ));
    let elements = s(p, 4);
    let size = p.m.ptr_size();
    for j in 0..count {
        let e = p.u32_at(elements + j * size);
        let g = |p: &mut Probe, i| p.field(e, CHAIN_ELEMENT, i);
        let context = g(p, 1);
        let name = p.name(context);
        let mut line = format!(" element {j} cb={} cn={name} err=0x{:x} info=0x{:x}", g(p, 0), g(p, 2), g(p, 3));
        let revocation = g(p, 4);
        if revocation == 0 {
            line += " rev=null";
        } else {
            let r = |p: &mut Probe, i| p.field(revocation, REVOCATION_INFO, i);
            line += &format!(
                " rev=cb{}/result0x{:x}/oid{}/specific{}/fresh{}/crl{}",
                r(p, 0), r(p, 1), if r(p, 2) != 0 { "set" } else { "null" }, (r(p, 3) != 0) as u32, r(p, 4), (r(p, 6) != 0) as u32
            );
        }
        let issuance = g(p, 5);
        line += &usage_text(p, "issuance", issuance);
        let application = g(p, 6);
        line += &usage_text(p, "app", application);
        line += if g(p, 7) != 0 { " ext=set" } else { " ext=null" };
        out.push(line);
    }
    out
}

/// One CertVerifyCertificateChainPolicy, as the probe prints it (without
/// the last error, which Windows leaves as it happens to be).
fn policy(p: &mut Probe, what: &str, chain: u32, oid: u64, flags: u32, extra: u32) -> String {
    let para = p.structure(POLICY_PARA, &[(0, layout(POLICY_PARA, p.wide()).1 as u64), (1, u64::from(flags)), (2, u64::from(extra))]);
    let (_, size) = layout(POLICY_STATUS, p.wide());
    let status = p.put(&vec![0x55; size]);
    p.m.write_u32(status, size as u32).unwrap();
    p.m.write_ptr(status + layout(POLICY_STATUS, p.wide()).0[4] as u32, 0).unwrap();
    let ok = p.call("CertVerifyCertificateChainPolicy", &[oid, u64::from(chain), u64::from(para), u64::from(status)]);
    let s = |p: &mut Probe, i| p.field(status, POLICY_STATUS, i);
    format!(" policy {what} flags=0x{flags:x} ret={ok} err=0x{:x} chain={} elem={}", s(p, 1), s(p, 2) as i32, s(p, 3) as i32)
}

fn ssl(p: &mut Probe, chain: u32, host: Option<&str>, auth: u32, checks: u32) -> String {
    let name = host.map_or(0, |h| p.wide_text(h));
    let extra = p.structure(SSL_EXTRA_PARA, &[(0, layout(SSL_EXTRA_PARA, p.wide()).1 as u64), (1, u64::from(auth)), (2, u64::from(checks)), (3, u64::from(name))]);
    let what = format!("ssl host={} auth={auth} checks=0x{checks:x}", host.unwrap_or("(null)"));
    policy(p, &what, chain, 4, 0, extra)
}

/// A case line of the kept output: (name, leaf, extra, usage, flags).
fn parse_case(line: &str) -> (String, String, String, u32, u32) {
    let mut parts = line.split(' ').skip(1);
    let name = parts.next().unwrap().to_string();
    let value = |key: &str| line.split(' ').find_map(|p| p.strip_prefix(key)).unwrap_or_default().to_string();
    let flags = u32::from_str_radix(value("flags=0x").as_str(), 16).unwrap();
    (name, value("leaf="), value("extra="), value("usage=").parse().unwrap(), flags)
}

/// Make the probe's chain_case call; what it printed.
fn chain_case(p: &mut Probe, line: &str, engine: u32) -> Vec<String> {
    let (name, leaf, extra, usage, flags) = parse_case(line);
    let host = match leaf.as_str() {
        "badsig" => "server.otw.test".to_string(),
        other => format!("{other}.otw.test"),
    };
    let context = p.load(&leaf);
    let mut oids = Vec::new();
    if usage & 1 != 0 {
        oids.push(p.text("1.3.6.1.5.5.7.3.1"));
    }
    if usage & 2 != 0 {
        oids.push(p.text("1.3.6.1.5.5.7.3.2"));
    }
    let list: Vec<u8> = oids.iter().flat_map(|&o| if p.wide() { u64::from(o).to_le_bytes().to_vec() } else { o.to_le_bytes().to_vec() }).collect();
    let list = if oids.is_empty() { 0 } else { p.put(&list) };
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let kind = if usage & 4 != 0 { 1 } else { 0 };
    let para = p.structure(CHAIN_PARA, &[(0, size), (1, kind), (2, oids.len() as u64), (3, u64::from(list))]);
    let store = if extra.is_empty() {
        0
    } else {
        let store = p.memory_store();
        for part in extra.split(',') {
            let c = p.load(part);
            assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(c), 4, 0]), 1);
        }
        store
    };
    let time = if name.ends_with("-now") { 0 } else { p.put(&AT.to_le_bytes()) };
    let out = p.room(8);
    let ok = p.call("CertGetCertificateChain", &[u64::from(engine), u64::from(context), u64::from(time), u64::from(store), u64::from(para), u64::from(flags), 0, u64::from(out)]);
    let mut lines = vec![format!("case {name} leaf={leaf} extra={extra} usage={usage} flags=0x{flags:x} ret={ok} last=0x{:x}", p.error())];
    let chain = p.u32_at(out);
    if ok == 0 || chain == 0 {
        return lines;
    }
    let chains = p.field(chain, CHAIN_CONTEXT, 4);
    let simple = p.u32_at(chains);
    let count = p.field(simple, SIMPLE_CHAIN, 3);
    let elements = p.field(simple, SIMPLE_CHAIN, 4);
    let size = p.m.ptr_size();
    let first = p.u32_at(elements);
    let mut contexts = format!(" contexts end-same={}", (p.field(first, CHAIN_ELEMENT, 1) == context) as u32);
    let own = p.store_of(context);
    for i in 0..count {
        let element = p.u32_at(elements + i * size);
        let c = p.field(element, CHAIN_ELEMENT, 1);
        let s = p.store_of(c);
        contexts += &format!(" {i}:{}", if s == store && store != 0 { "extra" } else if s == own { "own" } else { "other" });
    }
    lines.push(contexts);
    lines.extend(show_chain(p, chain));
    for flags in [0, 0x7, 0x10, 0x20, 0x100, 0xF00, 0x400] {
        lines.push(policy(p, "base", chain, 1, flags, 0));
    }
    for (h, auth, checks) in [
        (Some(host.as_str()), 2, 0),
        (Some("wrong.otw.test"), 2, 0),
        (Some("WRONG.otw.test"), 2, 0x1000),
        (Some(host.as_str()), 2, 0x2100),
        (Some(host.as_str()), 2, 0x200),
        (Some(host.as_str()), 2, 0x80),
        (Some(host.as_str()), 2, 0x100),
        (Some(host.as_str()), 2, 0x2000),
        (Some("SERVER.OTW.TEST"), 2, 0),
        (Some("*.otw.test"), 2, 0),
        (Some(host.as_str()), 1, 0),
        (None, 2, 0),
    ] {
        lines.push(ssl(p, chain, h, auth, checks));
    }
    lines.push(policy(p, "ssl-noextra", chain, 4, 0, 0));
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    lines
}

/// The kept lines of a case, without the policies' last errors.
fn kept_case<'a>(kept: &'a str, name: &str) -> Vec<String> {
    let mut lines = kept.lines().skip_while(|l| !l.starts_with(&format!("case {name} ")));
    let mut out = vec![lines.next().unwrap_or_else(|| panic!("case {name} kept")).to_string()];
    for line in lines.take_while(|l| l.starts_with(' ')) {
        let line = if line.starts_with(" policy") { line.rsplit_once(" last=").map_or(line, |(l, _)| l) } else { line };
        out.push(line.to_string());
    }
    out
}

fn trust_root(trusted: bool) {
    let roots = if trusted { vec![certificate("root").to_vec()] } else { Vec::new() };
    crate::win32::trust::TEST_ROOTS.with(|r| *r.borrow_mut() = roots);
}

/// An engine whose exclusive root store holds the test root.
fn exclusive_engine(p: &mut Probe) -> u32 {
    let store = p.memory_store();
    let root = p.load("root");
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(root), 4, 0]), 1);
    let size = layout(ENGINE_CONFIG, p.wide()).1 as u64;
    let config = p.structure(ENGINE_CONFIG, &[(0, size), (10, u64::from(store))]);
    let out = p.room(8);
    assert_eq!(p.call("CertCreateCertificateChainEngine", &[u64::from(config), u64::from(out)]), 1);
    p.u32_at(out)
}

fn replay_cases(kept: &str, wide: bool) -> usize {
    let mut p = Probe::new(wide);
    let mut replayed = 0;
    let mut engine = 0;
    for line in kept.lines().filter(|l| l.starts_with("case ")) {
        let name = parse_case(line).0;
        if name.starts_with("exclusive-") && engine == 0 {
            engine = exclusive_engine(&mut p);
        }
        trust_root(!name.starts_with("untrusted-") && !name.starts_with("exclusive-"));
        let ours = chain_case(&mut p, line, if name.starts_with("exclusive-") { engine } else { 0 });
        assert_eq!(ours, kept_case(kept, &name), "case {name}, {}-bit", if wide { 64 } else { 32 });
        replayed += 1;
    }
    trust_root(false);
    replayed
}

#[test]
fn chains_are_what_windows_built_for_64_bit_programs() {
    assert_eq!(replay_cases(X64, true), 43);
}

#[test]
fn chains_are_what_windows_built_for_32_bit_programs() {
    assert_eq!(replay_cases(X86, false), 10);
}

#[test]
fn the_structures_have_windows_sizes() {
    for (kept, wide) in [(X64, true), (X86, false)] {
        let line = kept.lines().find(|l| l.starts_with("sizes ")).unwrap();
        let value = |key: &str| line.split(' ').find_map(|p| p.strip_prefix(key)).unwrap().parse::<usize>().unwrap();
        let size = |fields: &[F]| layout(fields, wide).1;
        assert_eq!(size(CHAIN_CONTEXT), value("chaincontext="));
        assert_eq!(size(SIMPLE_CHAIN), value("simple="));
        assert_eq!(size(CHAIN_ELEMENT), value("element="));
        assert_eq!(size(CHAIN_PARA), value("para="));
        assert_eq!(size(POLICY_PARA), value("policypara="));
        assert_eq!(size(POLICY_STATUS), value("policystatus="));
        assert_eq!(size(SSL_EXTRA_PARA), value("sslpara="));
        assert_eq!(size(REVOCATION_INFO), value("revinfo="));
        assert_eq!(size(ENGINE_CONFIG), value("engineconfig="));
        assert_eq!(size(ENHKEY_USAGE), value("enhkeyusage="));
        let offsets = |prefix: &str| -> Vec<usize> {
            let line = kept.lines().find(|l| l.starts_with(prefix)).unwrap();
            line.split(' ').filter_map(|p| p.split_once('=')).map(|(_, v)| v.parse().unwrap()).collect()
        };
        let at = |fields: &[F], picks: &[usize]| -> Vec<usize> { picks.iter().map(|&i| layout(fields, wide).0[i]).collect() };
        assert_eq!(offsets("offsets context:"), at(CHAIN_CONTEXT, &[1, 3, 4, 5, 6, 7, 8, 9, 10]));
        assert_eq!(offsets("offsets simple:"), at(SIMPLE_CHAIN, &[1, 3, 4, 5, 6, 7]));
        assert_eq!(offsets("offsets element:"), at(CHAIN_ELEMENT, &[1, 2, 4, 5, 6, 7]));
        let para = offsets("offsets para:");
        assert_eq!(para, at(CHAIN_PARA, &[1, 1, 2, 3, 4, 7, 8, 9, 10, 11, 12]));
        assert_eq!(offsets("offsets engine:"), at(ENGINE_CONFIG, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]));
    }
}

#[test]
fn a_chain_to_a_compiled_in_anchor_is_trusted_without_a_root_element() {
    // Mozilla's roots are names and keys: the chain stops below.
    use crate::win32::trust::{chain, der, pkcs7::Certificate};
    let root = Certificate::parse(certificate("root")).unwrap();
    let contents = |e: &[u8]| der::parse(e).unwrap().value.to_vec();
    let roots = chain::Roots { anchors: vec![(contents(root.subject), contents(root.public_key_info))], ..Default::default() };
    let request = chain::Request { time: 1_782_864_000, ..Default::default() };
    let built = chain::build(certificate("server"), &[certificate("ca").to_vec()], &roots, &request);
    assert_eq!(built.elements.len(), 2);
    assert_eq!((built.error, built.info), (0, 0x100));
    assert_eq!(built.elements.iter().map(|e| (e.error, e.info)).collect::<Vec<_>>(), [(0, 0x102), (0, 0x102)]);
    assert_eq!(chain::ssl(&built, 0, Some("server.otw.test")), chain::Status::OK);
    // A key that did not sign the CA is no anchor of it.
    let other = Certificate::parse(certificate("server")).unwrap();
    let roots = chain::Roots { anchors: vec![(contents(root.subject), contents(other.public_key_info))], ..Default::default() };
    assert!(chain::build(certificate("server"), &[certificate("ca").to_vec()], &roots, &request).partial());
}

#[test]
fn a_chain_to_an_anchor_with_its_certificate_ends_at_the_root() {
    // #1655: a TLS anchor's certificate (Mozilla's, public_roots) is the
    // chain's root element, as the test root in LocalMachine\Root was on
    // Windows (case server: 0x102, 0x102, a self-signed root 0x10a).
    use crate::win32::trust::{chain, public_roots};
    let anchors = vec![public_roots::anchor_of(certificate("root")).unwrap()];
    let (certificates, anchors) = public_roots::split(&anchors, &[certificate("root")]);
    let roots = chain::Roots { certificates, anchors, ..Default::default() };
    let request = chain::Request { time: 1_782_864_000, ..Default::default() };
    let built = chain::build(certificate("server"), &[certificate("ca").to_vec()], &roots, &request);
    assert_eq!(built.elements.iter().map(|e| (e.error, e.info)).collect::<Vec<_>>(), [(0, 0x102), (0, 0x102), (0, 0x10a)]);
    assert_eq!(built.elements[2].certificate, certificate("root"));
    assert_eq!((built.error, built.info), (0, 0x100));
    assert_eq!(chain::ssl(&built, 0, Some("server.otw.test")), chain::Status::OK);
    assert_eq!(chain::base(&built, 0), chain::Status::OK);
}

#[test]
fn the_system_roots_are_the_tls_anchors_certificates() {
    // One source of truth: the chains' roots are the anchors TLS checks
    // servers against, each as its certificate, in the same order; none is
    // left an anchor alone.
    use crate::win32::trust::{chain, public_roots};
    let tls = crate::win32::inet::tls::roots();
    let roots = chain::Roots::system();
    assert!(roots.anchors.is_empty());
    assert!(tls.roots.len() >= 100, "Mozilla's roots: {}", tls.roots.len());
    for (anchor, certificate) in tls.roots.iter().zip(&roots.certificates) {
        let ours = public_roots::anchor_of(certificate).unwrap();
        assert_eq!((ours.0.as_slice(), ours.1.as_slice()), (anchor.subject.as_ref(), anchor.subject_public_key_info.as_ref()));
    }
    // The code-signing roots follow, each certificate once.
    for (index, certificate) in roots.certificates.iter().enumerate() {
        assert!(!roots.certificates[index + 1..].contains(certificate));
    }
    assert!(crate::win32::trust::roots().iter().all(|c| roots.certificates.contains(c)));
}

const R1655: &str = include_str!("testdata/chain1610-r1655-windows.txt");

/// Mozilla's root whose simple display name is `name`.
fn mozilla_root(name: &str) -> &'static [u8] {
    use crate::win32::trust::{pkcs7, public_roots};
    public_roots::mozilla()
        .into_iter()
        .find(|c| pkcs7::Certificate::parse(c).is_some_and(|c| pkcs7::simple_display(c.subject) == name))
        .unwrap_or_else(|| panic!("{name} is one of Mozilla's roots"))
}

/// The probe's public_chain of a root alone (no store sent along), at the
/// probe's time: its show_chain lines and policies.
fn root_alone(p: &mut Probe, root: u32, host: &str) -> Vec<String> {
    let oid = p.text("1.3.6.1.5.5.7.3.1");
    let list = if p.wide() { p.put(&u64::from(oid).to_le_bytes()) } else { p.put(&oid.to_le_bytes()) };
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let para = p.structure(CHAIN_PARA, &[(0, size), (1, 0), (2, 1), (3, u64::from(list))]);
    let time = p.put(&AT.to_le_bytes());
    let out = p.room(8);
    let ok = p.call("CertGetCertificateChain", &[0, u64::from(root), u64::from(time), 0, u64::from(para), 0, 0, u64::from(out)]);
    assert_eq!((ok, p.error()), (1, 0x8009_2004));
    let chain = p.u32_at(out);
    let mut lines = show_chain(p, chain);
    lines.push(policy(p, "base", chain, 1, 0, 0));
    lines.push(ssl(p, chain, Some(host), 2, 0));
    lines.push(ssl(p, chain, Some("wrong.otw.test"), 2, 0));
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    lines
}

/// A kept line as OTW answers it: without a policy's last error. (The
/// elements' application usages are compared: a Mozilla root of OTW's
/// ROOT store has the ones Windows gives ISRG Root X1, #1685.)
fn comparable(line: &str) -> String {
    let line = if line.starts_with(" policy") { line.rsplit_once(" last=").map_or(line, |(l, _)| l) } else { line };
    line.to_string()
}

#[test]
fn a_public_root_alone_is_a_trusted_chain_of_one_as_on_windows() {
    // chain1610 round r1655, root-alone: ISRG Root X1 from Windows' ROOT
    // store, one self-signed element 0x10c (named, no key identifier of its
    // issuer), trusted; the SSL policy finds no name in it.
    let kept: Vec<String> = R1655
        .lines()
        .skip_while(|l| *l != "root-alone")
        .skip(2)
        .take_while(|l| l.starts_with(' '))
        .filter(|l| !l.contains(" inroot="))
        .map(comparable)
        .collect();
    assert_eq!(kept.len(), 6);
    let mut p = Probe::new(true);
    let root = p.load_der(mozilla_root("ISRG Root X1"));
    let ours: Vec<String> = root_alone(&mut p, root, "isrg.otw.test").iter().map(|l| comparable(l)).collect();
    assert_eq!(ours, kept);
}

#[test]
fn chains_to_public_servers_end_at_a_root_of_the_root_store() {
    // chain1610 round r1655: four live servers' chains (not kept: only what
    // Windows printed) each end at a self-signed root that the ROOT store
    // holds, trusted. Where that root is one of Mozilla's, OTW's has the
    // bits Windows gave it. Two are roots Mozilla no longer has (GlobalSign
    // Root CA, DigiCert Global Root CA), reached through a cross-signed
    // copy of one Mozilla has (GTS Root R1, DigiCert TLS RSA4096 Root G5):
    // OTW's chain ends at that one's own certificate instead (the cross-
    // signed copy passed by, as a_cross_signed_ca_is_passed_by... pins).
    let mut p = Probe::new(true);
    let name = p.wide_text("ROOT");
    let store = p.call("CertOpenSystemStoreW", &[0, u64::from(name)]) as u32;
    assert_ne!(store, 0);
    let mozilla = |cn: &str| {
        use crate::win32::trust::{pkcs7, public_roots};
        public_roots::mozilla().into_iter().any(|c| pkcs7::Certificate::parse(c).is_some_and(|c| pkcs7::simple_display(c.subject) == cn))
    };
    let mut sites = 0;
    let mut gone = Vec::new();
    let mut lines = R1655.lines().peekable();
    while let Some(line) = lines.next() {
        if !line.starts_with("public ") {
            continue;
        }
        let block: Vec<&str> = core::iter::from_fn(|| lines.next_if(|l| l.starts_with(' '))).collect();
        let shown: Vec<&str> = block.iter().copied().filter(|l| l.starts_with(" element ") && l.contains(" cb=")).collect();
        let top = shown.last().unwrap();
        assert!(shown.len() >= 3, "{line}: leaf, intermediates, root");
        let value = |key: &str| top.split(' ').find_map(|p| p.strip_prefix(key)).unwrap().to_string();
        let cn_of = |l: &str| l.split(" cn=").nth(1).unwrap().split(" err=").next().unwrap().to_string();
        let count = shown.len() - 1;
        assert!(block.iter().any(|l| *l == format!(" element {count} inroot=1 end-same=0 selfnamed=1")), "{line}");
        assert!(block.iter().any(|l| l.starts_with(" chain cb=72 err=0x0 info=0x100 ")), "{line}: trusted");
        let mut cn = cn_of(top);
        if !mozilla(&cn) {
            gone.push(cn.clone());
            cn = cn_of(shown[count - 1]);
            assert!(mozilla(&cn), "{line}: {cn} under {}", gone.last().unwrap());
            let der = mozilla_root(&cn);
            let root = p.load_der(der);
            let ours = root_alone(&mut p, root, "root.otw.test");
            assert!(ours[0].contains(" err=0x0 info=0x100 "), "{cn} trusted");
            assert_ne!(p.call("CertFindCertificateInStore", &[u64::from(store), 1, 0, 0xD_0000, u64::from(root), 0]), 0, "{cn} in ROOT");
            sites += 1;
            continue;
        }
        let der = mozilla_root(&cn);
        let root = p.load_der(der);
        let ours = root_alone(&mut p, root, "root.otw.test");
        let element = ours.iter().find(|l| l.starts_with(" element 0 ")).unwrap();
        assert!(ours[1].contains(" elements=1 "), "{cn}");
        assert!(element.contains(&format!(" err={} info={} ", value("err="), value("info="))), "{cn}: {element} as {top}");
        assert_eq!(comparable(&ours[ours.len() - 3]), " policy base flags=0x0 ret=1 err=0x0 chain=-1 elem=-1");
        assert_ne!(p.call("CertFindCertificateInStore", &[u64::from(store), 1, 0, 0xD_0000, u64::from(root), 0]), 0, "{cn} in ROOT");
        sites += 1;
    }
    assert_eq!(sites, 4);
    assert_eq!(gone, ["DigiCert Global Root CA", "GlobalSign Root CA"]);
}

#[test]
fn a_cross_signed_ca_is_passed_by_for_the_way_to_a_trusted_root() {
    // chain1610 round r1655: the CA under a trusted root and cross-signed
    // by an untrusted one, in either order: Windows ends at the trusted
    // root; with none trusted, at the untrusted root rather than short of
    // the root it was not given; the cross-signed CA alone stops short.
    let mut p = Probe::new(true);
    let mut replayed = 0;
    for line in R1655.lines().filter(|l| l.starts_with("case ")) {
        let name = parse_case(line).0;
        let roots = if name.starts_with("untrusted-") { Vec::new() } else { vec![certificate("xroot").to_vec()] };
        crate::win32::trust::TEST_ROOTS.with(|r| *r.borrow_mut() = roots);
        assert_eq!(chain_case(&mut p, line, 0), kept_case(R1655, &name), "case {name}");
        replayed += 1;
    }
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
    assert_eq!(replayed, 8);
}

#[test]
fn the_root_store_lists_the_roots_chains_end_at() {
    // r1655: ROOT holds the same certificates however it is opened (the
    // user's, the machine's, CertOpenSystemStore, an ANSI name), finds a
    // root by name and by SHA-1, its context in that store; CA is another.
    let mut p = Probe::new(true);
    let count = |p: &mut Probe, store: u32| {
        let mut n = 0;
        let mut previous = 0;
        loop {
            previous = p.call("CertEnumCertificatesInStore", &[u64::from(store), previous]);
            if previous == 0 {
                break n;
            }
            n += 1;
        }
    };
    let wide = p.wide_text("Root");
    let ansi = p.text("ROOT");
    let system = p.wide_text("ROOT");
    let ca = p.wide_text("CA");
    let user = p.call("CertOpenStore", &[10, 0, 0, 0x1_0000, u64::from(wide)]) as u32;
    let machine = p.call("CertOpenStore", &[10, 0, 0, 0x2_0000, u64::from(wide)]) as u32;
    let upper = p.call("CertOpenStore", &[9, 0, 0, 0x1_0000, u64::from(ansi)]) as u32;
    let registry = p.call("CertOpenStore", &[13, 0, 0, 0x2_0000, u64::from(wide)]) as u32;
    let opened = p.call("CertOpenSystemStoreW", &[0, u64::from(system)]) as u32;
    let other = p.call("CertOpenSystemStoreW", &[0, u64::from(ca)]) as u32;
    let roots = crate::win32::trust::chain::Roots::system().certificates.len();
    for store in [user, machine, upper, registry, opened] {
        assert_eq!(count(&mut p, store), roots);
    }
    assert_eq!(count(&mut p, other), 0);
    let isrg = p.wide_text("ISRG Root X1");
    let found = p.call("CertFindCertificateInStore", &[u64::from(opened), 1, 0, 0x8_0007, u64::from(isrg), 0]) as u32;
    assert_ne!(found, 0);
    assert_eq!(p.name(found), "ISRG Root X1");
    assert_eq!(p.store_of(found), opened);
    let hash = crate::win32::hash::sha1(mozilla_root("ISRG Root X1"));
    let bytes = p.put(&hash);
    let blob = p.structure(&[F::D, F::P], &[(0, 20), (1, u64::from(bytes))]);
    let again = p.call("CertFindCertificateInStore", &[u64::from(opened), 1, 0, 0x1_0000, u64::from(blob), 0]) as u32;
    assert_ne!(again, 0);
    assert_eq!(p.name(again), "ISRG Root X1");
    // Closing one leaves the others.
    assert_eq!(p.call("CertCloseStore", &[u64::from(user), 0]), 1);
    assert_eq!(count(&mut p, machine), roots);
}

#[test]
fn bad_arguments_are_answered_as_windows_answered() {
    let mut p = Probe::new(true);
    let context = p.load("server");
    let para = p.structure(CHAIN_PARA, &[(0, 96)]);
    let out = p.room(8);
    // args getchain-null-para ret=0 last=0x80070057
    assert_eq!(p.call("CertGetCertificateChain", &[0, u64::from(context), 0, 0, 0, 0, 0, u64::from(out)]), 0);
    assert_eq!(p.error(), 0x8007_0057);
    // args getchain-para-cb0 / -cb12 / -machine-engine: ret=1 last=0x80092004
    for (engine, size) in [(0u64, 0u64), (0, 12), (1, 96)] {
        p.m.write_u32(para, size as u32).unwrap();
        assert_eq!(p.call("CertGetCertificateChain", &[engine, u64::from(context), 0, 0, u64::from(para), 0, 0, u64::from(out)]), 1);
        assert_eq!(p.error(), 0x8009_2004);
    }
    let chain = p.u32_at(out);
    // duplicate same=1
    assert_eq!(p.call("CertDuplicateCertificateChain", &[u64::from(chain)]), u64::from(chain));
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    let status = p.structure(POLICY_STATUS, &[(0, 24)]);
    let ppara = p.structure(POLICY_PARA, &[(0, 16)]);
    // args policy-unknown-oid ret=0 last=0x2, the status as it was.
    assert_eq!(p.call("CertVerifyCertificateChainPolicy", &[99, u64::from(chain), u64::from(ppara), u64::from(status)]), 0);
    assert_eq!((p.error(), p.field(status, POLICY_STATUS, 1)), (2, 0));
    // args policy-null-para ret=1: err=0x800b010a chain=0 elem=-1 (a
    // partial chain: the test root is not given).
    assert_eq!(p.call("CertVerifyCertificateChainPolicy", &[1, u64::from(chain), 0, u64::from(status)]), 1);
    assert_eq!((p.field(status, POLICY_STATUS, 1), p.field(status, POLICY_STATUS, 2), p.field(status, POLICY_STATUS, 3)), (0x800B_010A, 0, u32::MAX));
    // args policy-status-cb0 ret=1, err=0x800b010a
    p.m.write_u32(status, 0).unwrap();
    assert_eq!(p.call("CertVerifyCertificateChainPolicy", &[1, u64::from(chain), u64::from(ppara), u64::from(status)]), 1);
    assert_eq!(p.field(status, POLICY_STATUS, 1), 0x800B_010A);
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    // args engine-cb4 ret=0 last=0x80070057; engine-cb-old ret=1.
    let config = p.structure(ENGINE_CONFIG, &[(0, 4)]);
    assert_eq!(p.call("CertCreateCertificateChainEngine", &[u64::from(config), u64::from(out)]), 0);
    assert_eq!(p.error(), 0x8007_0057);
    p.m.write_u32(config, layout(ENGINE_CONFIG, true).0[10] as u32).unwrap();
    assert_eq!(p.call("CertCreateCertificateChainEngine", &[u64::from(config), u64::from(out)]), 1);
    let engine = p.u32_at(out);
    p.call("CertFreeCertificateChainEngine", &[u64::from(engine)]);
    p.call("CertFreeCertificateChainEngine", &[0]);
    // Windows dereferences these; OTW refuses them.
    assert_eq!(p.call("CertGetCertificateChain", &[0, 0, 0, 0, u64::from(para), 0, 0, u64::from(out)]), 0);
    assert_eq!(p.call("CertDuplicateCertificateChain", &[0]), 0);
}

// ── Stores ──

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The probe's save(): a size query, the bytes, a buffer one byte short.
fn save(p: &mut Probe, what: &str, store: u32, kind: u32, lines: &mut Vec<String>) {
    let blob = p.room(16);
    let ok = p.call("CertSaveStore", &[u64::from(store), 0x1_0001, u64::from(kind), 2, u64::from(blob), 0]);
    let size = p.u32_at(blob);
    lines.push(format!("save {what} as={kind} size-query ret={ok} size={size} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let data = p.room(size as usize);
    p.m.write_ptr(blob + p.m.ptr_size(), u64::from(data)).unwrap();
    let ok = p.call("CertSaveStore", &[u64::from(store), 0x1_0001, u64::from(kind), 2, u64::from(blob), 0]);
    lines.push(format!("save {what} as={kind} ret={ok}"));
    let size = p.u32_at(blob);
    let bytes = p.m.read_bytes(data, size as usize).unwrap();
    lines.push(format!("  bytes {size} {}", hex(&bytes)));
    p.m.write_u32(blob, size - 1).unwrap();
    let ok = p.call("CertSaveStore", &[u64::from(store), 0x1_0001, u64::from(kind), 2, u64::from(blob), 0]);
    lines.push(format!("save {what} as={kind} short ret={ok} size={} last=0x{:x}", p.u32_at(blob), if ok == 0 { p.error() } else { 0 }));
}

fn kept_lines(kept: &str, from: &str, to: &str) -> Vec<String> {
    kept.lines().skip_while(|l| !l.starts_with(from)).take_while(|l| !l.starts_with(to)).map(str::to_string).collect()
}

/// The probe's stores(), as far as Windows did not crash in it.
fn stores(p: &mut Probe) -> Vec<String> {
    let mut lines = Vec::new();
    let one = p.memory_store();
    let two = p.memory_store();
    let ca = p.load("ca");
    let server = p.load("server");
    save(p, "empty", one, 1, &mut lines);
    save(p, "empty", one, 2, &mut lines);
    let der = certificate("ca");
    let bytes = p.put(der);
    let added_at = p.room(8);
    let ok = p.call("CertAddEncodedCertificateToStore", &[u64::from(one), 1, u64::from(bytes), der.len() as u64, 1, u64::from(added_at)]);
    let added = p.u32_at(added_at);
    lines.push(format!("store add-encoded ret={ok} instore={} same-as-created={}", (p.store_of(added) == one) as u32, (added == ca) as u32));
    let ok = p.call("CertAddEncodedCertificateToStore", &[u64::from(one), 1, u64::from(bytes), der.len() as u64, 1, 0]);
    lines.push(format!("store add-encoded-again ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let ok = p.call("CertAddCertificateContextToStore", &[u64::from(one), u64::from(server), 4, 0]);
    lines.push(format!("store add-context ret={ok} server-store-is-one={}", (p.store_of(server) == one) as u32));
    save(p, "two-certs", one, 1, &mut lines);
    save(p, "two-certs", one, 2, &mut lines);
    let link_at = p.room(8);
    let ok = p.call("CertAddCertificateLinkToStore", &[u64::from(two), u64::from(added), 4, u64::from(link_at)]);
    let link = p.u32_at(link_at);
    let in_store = p.store_of(link);
    lines.push(format!(
        "link ret={ok} last=0x{:x} same={} store-is-two={} store-is-one={}",
        if ok == 0 { p.error() } else { 0 },
        (link == added) as u32,
        (in_store == two) as u32,
        (in_store == one) as u32
    ));
    let ok = p.call("CertAddCertificateLinkToStore", &[u64::from(two), u64::from(added), 1, 0]);
    lines.push(format!("link again-new ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let ok = p.call("CertAddCertificateLinkToStore", &[u64::from(two), u64::from(server), 2, 0]);
    lines.push(format!("link server-use-existing ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let mut e = 0;
    for n in 0.. {
        e = p.call("CertEnumCertificatesInStore", &[u64::from(two), u64::from(e)]) as u32;
        if e == 0 {
            break;
        }
        let name = p.name(e);
        lines.push(format!("link enum {n} {name} store-is-two={}", (p.store_of(e) == two) as u32));
    }
    lines.push(format!("link enum end last=0x{:x}", p.error()));
    save(p, "links", two, 1, &mut lines);
    save(p, "links", two, 2, &mut lines);
    lines.push("link null-store exception 0xc0000005".into()); // Windows dereferences it
    assert_eq!(p.call("CertAddCertificateLinkToStore", &[0, u64::from(added), 4, 0]), 0);
    let ok = p.call("CertAddCertificateLinkToStore", &[u64::from(two), u64::from(added), 99, 0]);
    lines.push(format!("link bad-disposition ret={ok} last=0x{:x}", p.error()));
    let blob = p.room(16);
    let ok = p.call("CertSaveStore", &[u64::from(one), 0x1_0001, 7, 2, u64::from(blob), 0]);
    lines.push(format!("save bad-as ret={ok} last=0x{:x}", p.error()));
    let ok = p.call("CertSaveStore", &[u64::from(one), 0x1_0001, 1, 9, u64::from(blob), 0]);
    lines.push(format!("save bad-to ret={ok} last=0x{:x}", p.error()));
    for (what, kind, to, path) in [("file-w", 2u32, 4u32, "C:\\saved1610.p7b"), ("file-a", 1, 3, "C:\\saved1610.sst")] {
        let name = if to == 4 { p.wide_text(path) } else { p.text(path) };
        let ok = p.call("CertSaveStore", &[u64::from(one), 0x1_0001, u64::from(kind), u64::from(to), u64::from(name), 0]);
        lines.push(format!("save {what} ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
        let host = crate::win32::crt::host_path(path.as_bytes()).unwrap();
        let saved = std::fs::read(host).unwrap();
        lines.push(format!("  file {} {}", saved.len(), hex(&saved)));
    }
    let name = p.text("C:\\saved1610.bin");
    let file = super::super::win32(&p.ctx, &mut p.m, "KERNEL32.dll", "CreateFileA", &[name, 0x4000_0000, 0, 0, 2, 0, 0]);
    let ok = p.call("CertSaveStore", &[u64::from(one), 0x1_0001, 1, 1, u64::from(file), 0]);
    lines.push(format!("save handle ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    super::super::win32(&p.ctx, &mut p.m, "KERNEL32.dll", "CloseHandle", &[file]);
    let host = crate::win32::crt::host_path(b"C:\\saved1610.bin").unwrap();
    assert_eq!(std::fs::read(host).unwrap(), crate::win32::nt6::certstore::serialized(&[(certificate("server"), false), (der, true)]));
    let junk = p.put(b"\x30\x03\x02\x01\x01");
    for (what, encoding, at, size) in [("bad", 1u64, junk, 5u64), ("empty", 1, bytes, 0), ("no-encoding", 0, bytes, der.len() as u64)] {
        let made = p.call("CertCreateCertificateContext", &[encoding, u64::from(at), size]);
        lines.push(format!("create {what} ret={} last=0x{:x}", if made != 0 { "set" } else { "null" }, p.error()));
    }
    let made = p.call("CertCreateCertificateContext", &[1, u64::from(bytes), der.len() as u64]) as u32;
    let own = p.store_of(made);
    lines.push(format!("create store={}", if own != 0 { "set" } else { "null" }));
    let held = p.call("CertEnumCertificatesInStore", &[u64::from(own), 0]);
    lines.push(format!("create store-holds={}", (held != 0) as u32));
    // CryptHashPublicKeyInfo of the server's key: its CERT_INFO's
    // SubjectPublicKeyInfo (CERT_INFO field 12 on).
    let info = p.field(server, CERT_CONTEXT, 3);
    let (offsets, _) = layout(CERT_INFO_TO_KEY, p.wide());
    let spki = u64::from(info + offsets[12] as u32);
    let size = p.room(8);
    let ok = p.call("CryptHashPublicKeyInfo", &[0, 0, 0, 1, spki, 0, u64::from(size)]);
    lines.push(format!("hashkey size-query ret={ok} size={} last=0x{:x}", p.u32_at(size), if ok == 0 { p.error() } else { 0 }));
    let hash = p.room(64);
    for alg in [0u32, 0x8004, 0x8003, 0x800C, 0x800E, 0xDEAD] {
        p.m.write_u32(size, 64).unwrap();
        let ok = p.call("CryptHashPublicKeyInfo", &[0, u64::from(alg), 0, 1, spki, u64::from(hash), u64::from(size)]);
        let n = if ok != 0 { p.u32_at(size) } else { 0 };
        let bytes = p.m.read_bytes(hash, n as usize).unwrap();
        lines.push(format!("hashkey alg=0x{alg:x} ret={ok} last=0x{:x} {n} {}", if ok == 0 { p.error() } else { 0 }, hex(&bytes)));
    }
    p.m.write_u32(size, 4).unwrap();
    let ok = p.call("CryptHashPublicKeyInfo", &[0, 0, 0, 1, spki, u64::from(hash), u64::from(size)]);
    lines.push(format!("hashkey short ret={ok} size={} last=0x{:x}", p.u32_at(size), p.error()));
    p.m.write_u32(size, 64).unwrap();
    let ok = p.call("CryptHashPublicKeyInfo", &[0, 0, 0, 0, spki, u64::from(hash), u64::from(size)]);
    lines.push(format!("hashkey no-encoding ret={ok} size={} last=0x{:x}", p.u32_at(size), p.error()));
    let key = p.field(info, CERT_INFO_TO_KEY, 16);
    let first = p.m.read_bytes(key, 8).unwrap();
    lines.push(format!("  spki 8 {}", hex(&first)));
    lines
}

/// CERT_INFO up to SubjectPublicKeyInfo.PublicKey (`wintrust`'s CERT_INFO).
const CERT_INFO_TO_KEY: &[F] = &[
    F::D, F::Align, F::D, F::P, F::P, F::D, F::P, F::D, F::P, F::T, F::T, F::D, F::P, F::P, F::D, F::P, F::D, F::P, F::D, F::Align,
];

#[test]
fn stores_save_link_and_hash_as_windows_did() {
    for (kept, wide) in [(X64, true), (X86, false)] {
        let _drive = crate::win32::crt::TestDir::drive("chain1610-stores");
        let mut p = Probe::new(wide);
        let ours = stores(&mut p);
        let mut windows = kept_lines(kept, "save empty", "cat ");
        if !wide {
            // The 32-bit probe stopped after the key's bytes.
            windows.truncate(ours.len());
        }
        assert_eq!(ours, windows, "{}-bit", if wide { 64 } else { 32 });
    }
}

// ── Catalogs ──

fn catalogs(p: &mut Probe) -> Vec<String> {
    let mut lines = Vec::new();
    let admin_at = p.room(8);
    let ok = p.call("CryptCATAdminAcquireContext", &[u64::from(admin_at), 0, 0]);
    lines.push(format!("cat acquire ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let admin = p.u32_at(admin_at);
    let sha256 = p.wide_text("SHA256");
    let ok = p.call("CryptCATAdminAcquireContext2", &[u64::from(admin_at), 0, u64::from(sha256), 0, 0]);
    lines.push(format!("cat acquire2 ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    let admin2 = p.u32_at(admin_at);
    let ok = p.call("CryptCATAdminAcquireContext2", &[0, 0, 0, 0, 0]);
    lines.push(format!("cat acquire2-null ret={ok} last=0x{:x}", p.error()));
    let size = p.room(8);
    let hash = p.room(64);
    for (i, path) in ["C:\\cat1610.txt", "C:\\signed32.exe"].iter().enumerate() {
        let name = p.text(path);
        let file = u64::from(super::super::win32(&p.ctx, &mut p.m, "KERNEL32.dll", "CreateFileA", &[name, 0x8000_0000, 1, 0, 3, 0, 0]));
        p.m.write_u32(size, 0).unwrap();
        let ok = p.call("CryptCATAdminCalcHashFromFileHandle", &[file, u64::from(size), 0, 0]);
        lines.push(format!("cat hash file={i} size-query ret={ok} size={} last=0x{:x}", p.u32_at(size), if ok == 0 { p.error() } else { 0 }));
        p.m.write_u32(size, 64).unwrap();
        let ok = p.call("CryptCATAdminCalcHashFromFileHandle", &[file, u64::from(size), u64::from(hash), 0]);
        let n = p.u32_at(size);
        let digest = p.m.read_bytes(hash, n as usize).unwrap();
        lines.push(format!("cat hash file={i} ret={ok} last=0x{:x} {n} {}", if ok == 0 { p.error() } else { 0 }, hex(&digest)));
        let info = p.call("CryptCATAdminEnumCatalogFromHash", &[u64::from(admin), u64::from(hash), u64::from(n), 0, 0]);
        lines.push(format!("cat enum file={i} ret={} last=0x{:x}", if info != 0 { "set" } else { "null" }, p.error()));
        p.m.write_u32(size, 4).unwrap();
        let ok = p.call("CryptCATAdminCalcHashFromFileHandle", &[file, u64::from(size), u64::from(hash), 0]);
        lines.push(format!("cat hash file={i} short ret={ok} size={} last=0x{:x}", p.u32_at(size), p.error()));
        p.m.write_u32(size, 64).unwrap();
        let ok = p.call("CryptCATAdminCalcHashFromFileHandle2", &[u64::from(admin2), file, u64::from(size), u64::from(hash), 0]);
        let n = p.u32_at(size);
        let digest = p.m.read_bytes(hash, n as usize).unwrap();
        lines.push(format!("cat hash2 file={i} ret={ok} last=0x{:x} {n} {}", if ok == 0 { p.error() } else { 0 }, hex(&digest)));
        let info = p.call("CryptCATAdminEnumCatalogFromHash", &[u64::from(admin2), u64::from(hash), u64::from(n), 0, 0]);
        lines.push(format!("cat enum2 file={i} ret={} last=0x{:x}", if info != 0 { "set" } else { "null" }, p.error()));
        super::super::win32(&p.ctx, &mut p.m, "KERNEL32.dll", "CloseHandle", &[file as u32]);
    }
    p.m.write_u32(size, 64).unwrap();
    let ok = p.call("CryptCATAdminCalcHashFromFileHandle", &[u64::from(u32::MAX), u64::from(size), u64::from(hash), 0]);
    lines.push(format!("cat hash bad-handle ret={ok} size={} last=0x{:x}", p.u32_at(size), p.error()));
    let ok = p.call("CryptCATAdminCalcHashFromFileHandle", &[0, u64::from(size), u64::from(hash), 0]);
    lines.push(format!("cat hash null-handle ret={ok} last=0x{:x}", p.error()));
    let info = p.call("CryptCATAdminEnumCatalogFromHash", &[0, u64::from(hash), 20, 0, 0]);
    lines.push(format!("cat enum null-admin ret={} last=0x{:x}", if info != 0 { "set" } else { "null" }, p.error()));
    let ci = p.room(524);
    let ok = p.call("CryptCATCatalogInfoFromContext", &[0, u64::from(ci), 0]);
    lines.push(format!("cat info null ret={ok} last=0x{:x} sizeof=524", p.error()));
    let ok = p.call("CryptCATAdminReleaseCatalogContext", &[u64::from(admin), 0, 0]);
    lines.push(format!("cat release-catalog-null ret={ok} last=0x{:x}", p.error()));
    for (what, handle) in [("release", admin), ("release2", admin2), ("release-null", 0)] {
        let ok = p.call("CryptCATAdminReleaseContext", &[u64::from(handle), 0]);
        lines.push(format!("cat {what} ret={ok} last=0x{:x}", if ok == 0 { p.error() } else { 0 }));
    }
    lines
}

#[test]
fn no_catalog_holds_a_files_hash() {
    let drive = crate::win32::crt::TestDir::drive("chain1610-catalogs");
    std::fs::write(drive.join("cat1610.txt"), b"OTW catalog probe 1610\n").unwrap();
    std::fs::write(drive.join("signed32.exe"), include_bytes!("../trust/testdata/signed32.exe")).unwrap();
    let mut p = Probe::new(true);
    assert_eq!(catalogs(&mut p), kept_lines(X64, "cat acquire ", "engine exclusive"));
}

#[test]
fn the_functions_are_there_for_32_bit_programs() {
    use super::super::testing::call32;
    let (ctx, mut m) = x86();
    assert!(crate::win32::dlls::registry::nt6_for_32_bit("CertGetCertificateChain"));
    assert!(crate::win32::dlls::registry::nt6_for_32_bit("CryptCATAdminAcquireContext"));
    assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertFreeCertificateChain", &[0]), 0);
    assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "CryptCATAdminReleaseContext", &[0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
}

// ── Round r1685 (#1685): usage properties and a browser's scan ──

const R1685: &str = include_str!("testdata/chain1610-r1685-windows.txt");
const R1685_X86: &str = include_str!("testdata/chain1610-r1685-x86-windows.txt");

/// CertSetEnhancedKeyUsage(context, a CERT_ENHKEY_USAGE of `oids`, None
/// for NULL).
fn set_usage(p: &mut Probe, context: u32, oids: Option<&[&str]>) {
    let usage = match oids {
        None => 0,
        Some(oids) => {
            let texts: Vec<u32> = oids.iter().map(|o| p.text(o)).collect();
            let list: Vec<u8> = texts.iter().flat_map(|&t| if p.wide() { u64::from(t).to_le_bytes().to_vec() } else { t.to_le_bytes().to_vec() }).collect();
            let list = if texts.is_empty() { 0 } else { p.put(&list) };
            p.structure(ENHKEY_USAGE, &[(0, oids.len() as u64), (1, u64::from(list))])
        }
    };
    assert_eq!(p.call("CertSetEnhancedKeyUsage", &[u64::from(context), u64::from(usage)]), 1);
}

/// The probe's prop_chain: a chain built by an engine of its own, shown.
fn prop_chain(p: &mut Probe, name: &str, leaf: u32, extra: u32, usage: u32) -> Vec<String> {
    let size = layout(ENGINE_CONFIG, p.wide()).1 as u64;
    let config = p.structure(ENGINE_CONFIG, &[(0, size)]);
    let out = p.room(8);
    assert_eq!(p.call("CertCreateCertificateChainEngine", &[u64::from(config), u64::from(out)]), 1);
    let engine = p.u32_at(out);
    let mut oids = Vec::new();
    if usage & 1 != 0 {
        oids.push(p.text("1.3.6.1.5.5.7.3.1"));
    }
    if usage & 2 != 0 {
        oids.push(p.text("1.3.6.1.5.5.7.3.2"));
    }
    let list: Vec<u8> = oids.iter().flat_map(|&o| if p.wide() { u64::from(o).to_le_bytes().to_vec() } else { o.to_le_bytes().to_vec() }).collect();
    let list = if oids.is_empty() { 0 } else { p.put(&list) };
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let para = p.structure(CHAIN_PARA, &[(0, size), (1, 0), (2, oids.len() as u64), (3, u64::from(list))]);
    let time = p.put(&AT.to_le_bytes());
    let out = p.room(8);
    let ok = p.call("CertGetCertificateChain", &[u64::from(engine), u64::from(leaf), u64::from(time), u64::from(extra), u64::from(para), 0, 0, u64::from(out)]);
    let mut lines = vec![format!("prop-case {name} usage={usage} ret={ok} last=0x{:x}", p.error())];
    let chain = p.u32_at(out);
    lines.extend(show_chain(p, chain));
    lines.push(policy(p, "base", chain, 1, 0, 0));
    lines.push(ssl(p, chain, Some("server.otw.test"), 2, 0));
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    p.call("CertFreeCertificateChainEngine", &[u64::from(engine)]);
    lines
}

/// The probe's prop_chains: the test root in the machine's ROOT store
/// with a usage property set and removed, then the leaf's and the CA's.
fn prop_chains(wide: bool) -> Vec<String> {
    const SERVER: &str = "1.3.6.1.5.5.7.3.1";
    const CLIENT: &str = "1.3.6.1.5.5.7.3.2";
    const EMAIL: &str = "1.3.6.1.5.5.7.3.4";
    // The root the probe adds to the machine's ROOT store is trusted for
    // it (#1718), kept in this test's own registry.
    let _drive = crate::win32::crt::TestDir::drive("chain1610-props");
    let mut p = Probe::new(wide);
    let name = p.wide_text("Root");
    let store = p.call("CertOpenStore", &[10, 0, 0, 0x2_0000, u64::from(name)]) as u32;
    let root = p.load("root");
    let out = p.room(8);
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(root), 3, u64::from(out)]), 1);
    let added = p.u32_at(out);
    let (server, noeku, ca) = (p.load("server"), p.load("noeku"), p.load("ca"));
    let extra = p.memory_store();
    let out = p.room(8);
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(extra), u64::from(ca), 4, u64::from(out)]), 1);
    let ca_in = p.u32_at(out);
    let mut lines = Vec::new();
    lines.extend(prop_chain(&mut p, "none-server", server, extra, 1));
    set_usage(&mut p, added, Some(&[CLIENT]));
    lines.extend(prop_chain(&mut p, "root-client-server", server, extra, 1));
    lines.extend(prop_chain(&mut p, "root-client-noeku", noeku, extra, 1));
    lines.extend(prop_chain(&mut p, "root-client-noeku-nousage", noeku, extra, 0));
    lines.extend(prop_chain(&mut p, "root-client-noeku-client", noeku, extra, 2));
    set_usage(&mut p, added, Some(&[CLIENT, SERVER]));
    lines.extend(prop_chain(&mut p, "root-both-server", server, extra, 1));
    lines.extend(prop_chain(&mut p, "root-both-noeku", noeku, extra, 1));
    lines.extend(prop_chain(&mut p, "root-both-noeku-nousage", noeku, extra, 0));
    lines.extend(prop_chain(&mut p, "root-both-noeku-and", noeku, extra, 3));
    lines.extend(prop_chain(&mut p, "root-both-root", root, 0, 1));
    set_usage(&mut p, added, Some(&[]));
    lines.extend(prop_chain(&mut p, "root-empty-server", server, extra, 1));
    lines.extend(prop_chain(&mut p, "root-empty-noeku-nousage", noeku, extra, 0));
    set_usage(&mut p, added, Some(&[EMAIL]));
    lines.extend(prop_chain(&mut p, "root-email-noeku-nousage", noeku, extra, 0));
    lines.extend(prop_chain(&mut p, "root-email-server-nousage", server, extra, 0));
    set_usage(&mut p, added, None);
    lines.extend(prop_chain(&mut p, "root-removed-server", server, extra, 1));
    set_usage(&mut p, server, Some(&[CLIENT]));
    lines.extend(prop_chain(&mut p, "leaf-client-server", server, extra, 1));
    set_usage(&mut p, server, None);
    set_usage(&mut p, noeku, Some(&[CLIENT]));
    lines.extend(prop_chain(&mut p, "leaf-client-noeku", noeku, extra, 1));
    set_usage(&mut p, noeku, None);
    set_usage(&mut p, ca_in, Some(&[CLIENT]));
    lines.extend(prop_chain(&mut p, "ca-client-server", server, extra, 1));
    lines.extend(prop_chain(&mut p, "ca-client-noeku-nousage", noeku, extra, 0));
    lines
}

fn kept_prop_cases(kept: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in kept.lines() {
        if line.starts_with("prop-case ") {
            inside = true;
        } else if !line.starts_with(' ') || line.starts_with(" prop ") {
            inside = false;
        }
        if inside {
            out.push(comparable(line));
        }
    }
    out
}

fn replay_prop_cases(kept: &str, wide: bool) {
    let expected = kept_prop_cases(kept);
    assert_eq!(expected.iter().filter(|l| l.starts_with("prop-case ")).count(), 19);
    let ours: Vec<String> = prop_chains(wide).iter().map(|l| comparable(l)).collect();
    for (index, (ours, windows)) in ours.iter().zip(&expected).enumerate() {
        assert_eq!(ours, windows, "{}-bit, line {}", if wide { 64 } else { 32 }, index + 1);
    }
    assert_eq!(ours.len(), expected.len());
}

#[test]
fn usage_properties_narrow_chains_as_on_windows_for_64_bit_programs() {
    // r1685: a root's usage property (in the ROOT store) narrows every
    // element's usages and marks each that leaves out the usage asked
    // for; a leaf's or a CA's property narrows it and those below.
    replay_prop_cases(R1685, true);
}

#[test]
fn usage_properties_narrow_chains_as_on_windows_for_32_bit_programs() {
    replay_prop_cases(R1685_X86, false);
}

/// The CRYPT32 functions a browser's scan of the system's roots calls
/// (Firefox's enterprise roots, `security.enterprise_roots.enabled`, on by
/// default on Windows): it opens ROOT and CA of the machine's, its group
/// policy's and enterprise's, the user's and the user group policy's
/// registry stores, read-only and existing only; lists each with
/// CertFindCertificateInStore(CERT_FIND_ANY); asks each root its usages
/// (CertGetEnhancedKeyUsage, the size then the block: server
/// authentication, any usage, or none with CRYPT_E_NOT_FOUND, good for
/// all) and, in the releases before, its own chain for server
/// authentication (CertGetCertificateChain, CertVerifyCertificateChainPolicy
/// SSL, CertFreeCertificateChain); takes the certificate's bytes from the
/// context and closes the store.
const SCAN: &[&str] = &[
    "CertOpenStore",
    "CertFindCertificateInStore",
    "CertEnumCertificatesInStore",
    "CertGetEnhancedKeyUsage",
    "CertGetCertificateChain",
    "CertVerifyCertificateChainPolicy",
    "CertFreeCertificateChain",
    "CertDuplicateCertificateContext",
    "CertFreeCertificateContext",
    "CertGetCertificateContextProperty",
    "CertCloseStore",
];

/// A guest's call: through the 32-bit system call interface (which fails
/// the test for a function OTW lacks), or the 64-bit one.
fn guest(p: &mut Probe, name: &str, args: &[u64]) -> u64 {
    if p.wide() {
        p.call(name, args)
    } else {
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        super::super::testing::call32(&p.ctx, &mut p.m, "CRYPT32.dll", name, &args)
    }
}

/// The scan, as the browser makes it: by store, how many certificates it
/// listed and how many roots it would take as trust anchors for TLS; the
/// anchors (DER); the chains it built.
fn browser_scan(p: &mut Probe) -> (Vec<(String, usize, usize)>, Vec<Vec<u8>>, usize) {
    let mut found = Vec::new();
    let mut taken = Vec::new();
    let mut chains = 0;
    // LOCAL_MACHINE, its GROUP_POLICY and ENTERPRISE, CURRENT_USER and its
    // GROUP_POLICY; OPEN_EXISTING | READONLY.
    for location in [2u32, 8, 9, 1, 7] {
        for name in ["ROOT", "CA"] {
            let text = p.wide_text(name);
            let store = guest(p, "CertOpenStore", &[13, 0, 0, u64::from(location << 16 | 0x4000 | 0x8000), u64::from(text)]) as u32;
            if store == 0 {
                assert_eq!(p.error(), 2, "{name} at {location}: not there");
                continue;
            }
            let (mut total, mut anchors) = (0, 0);
            let mut context = 0u32;
            loop {
                context = guest(p, "CertFindCertificateInStore", &[u64::from(store), 1, 0, 0, 0, u64::from(context)]) as u32;
                if context == 0 {
                    assert_eq!(p.error(), 0x8009_2004);
                    break;
                }
                total += 1;
                let der_at = p.field(context, CERT_CONTEXT, 1);
                let der_size = p.field(context, CERT_CONTEXT, 2);
                let der = p.m.read_bytes(der_at, der_size as usize).unwrap();
                assert!(crate::win32::trust::pkcs7::Certificate::parse(&der).is_some());
                if name != "ROOT" {
                    continue;
                }
                // Its usages: the size, then the block.
                let size_at = p.room(8);
                assert_eq!(guest(p, "CertGetEnhancedKeyUsage", &[u64::from(context), 0, 0, u64::from(size_at)]), 1);
                let size = p.u32_at(size_at);
                let block = p.room(size as usize);
                assert_eq!(guest(p, "CertGetEnhancedKeyUsage", &[u64::from(context), 0, u64::from(block), u64::from(size_at)]), 1);
                let count = p.u32_at(block);
                let list = p.field(block, ENHKEY_USAGE, 1);
                let good = if count == 0 {
                    p.error() == 0x8009_2004
                } else {
                    (0..count).any(|i| {
                        let text = p.m.read_ptr(list + i * p.m.ptr_size()).unwrap() as u32;
                        let oid = super::super::read_text(&mut p.m, text, false);
                        oid == "1.3.6.1.5.5.7.3.1" || oid == "2.5.29.37.0"
                    })
                };
                // Its own chain for server authentication, as the
                // releases before asked: one element, trusted, SSL fine.
                let oid = p.text("1.3.6.1.5.5.7.3.1");
                let oids = if p.wide() { p.put(&u64::from(oid).to_le_bytes()) } else { p.put(&oid.to_le_bytes()) };
                let para_size = layout(CHAIN_PARA, p.wide()).1 as u64;
                let para = p.structure(CHAIN_PARA, &[(0, para_size), (1, 0), (2, 1), (3, u64::from(oids))]);
                let out = p.room(8);
                // CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL | _REVOCATION_CHECK_CACHE_ONLY: nothing fetched.
                assert_eq!(guest(p, "CertGetCertificateChain", &[0, u64::from(context), 0, 0, u64::from(para), 0x8000_0004, 0, u64::from(out)]), 1);
                let chain = p.u32_at(out);
                let error = p.field(chain, CHAIN_CONTEXT, 1);
                let chains_at = p.field(chain, CHAIN_CONTEXT, 4);
                let simple = p.u32_at(chains_at);
                let elements = p.field(simple, SIMPLE_CHAIN, 3);
                let policy_para = p.structure(POLICY_PARA, &[(0, layout(POLICY_PARA, p.wide()).1 as u64)]);
                let status = p.structure(POLICY_STATUS, &[(0, layout(POLICY_STATUS, p.wide()).1 as u64)]);
                assert_eq!(guest(p, "CertVerifyCertificateChainPolicy", &[4, u64::from(chain), u64::from(policy_para), u64::from(status)]), 1);
                let ssl = p.field(status, POLICY_STATUS, 1);
                guest(p, "CertFreeCertificateChain", &[u64::from(chain)]);
                chains += 1;
                if good && error == 0 && elements == 1 && ssl == 0 {
                    anchors += 1;
                    taken.push(der);
                }
            }
            assert_eq!(guest(p, "CertCloseStore", &[u64::from(store), 0]), 1);
            found.push((format!("{location}:{name}"), total, anchors));
        }
    }
    (found, taken, chains)
}

fn scan_finds_the_roots(wide: bool) {
    use crate::kernel::pe::ImportName;
    for name in SCAN {
        assert!(crate::win32::arg_count("CRYPT32.dll", &ImportName::ByName((*name).into())).is_some(), "CRYPT32.dll!{name} is implemented");
        assert!(crate::win32::dlls::registry::nt6_for_32_bit(name), "CRYPT32.dll!{name} for 32-bit programs");
    }
    let mut p = Probe::new(wide);
    let started = std::time::Instant::now();
    let (found, taken, chains) = browser_scan(&mut p);
    let took = started.elapsed();
    eprintln!("the scan of {chains} roots took {took:?}");
    let roots = crate::win32::trust::chain::Roots::system();
    // Every one of Mozilla's roots is taken: good for server
    // authentication, its own chain trusted. (Of the code-signing roots,
    // the ones that expired or are not for servers are not.)
    let mozilla: Vec<&Vec<u8>> = roots.certificates.iter().zip(&roots.usages).filter(|(_, u)| u.is_some()).map(|(c, _)| c).collect();
    // (Those OTW trusts for code signing too are for any use.)
    assert!(mozilla.len() > 80, "Mozilla's roots have their usages: {}", mozilla.len());
    // Each root's own signature checks: the ones signed with SHA-1
    // (DigiCert Global Root CA, AAA Certificate Services, ...) and the one
    // signed with ECDSA on P-521 (e-Szigno TLS Root CA 2023, #1725) too.
    let name = |c: &[u8]| crate::win32::trust::pkcs7::Certificate::parse(c).map(|c| crate::win32::trust::pkcs7::simple_display(c.subject)).unwrap_or_default();
    let left: Vec<String> = mozilla.iter().filter(|r| !taken.contains(r)).map(|r| name(r)).collect();
    assert_eq!(left, Vec::<String>::new());
    // Only the machine's registry ROOT holds roots (round r1685); the
    // CA stores and the others are empty, group policy's user ROOT is not
    // there.
    let expected: Vec<(String, usize, usize)> = [
        ("2:ROOT", roots.certificates.len(), taken.len()),
        ("2:CA", 0, 0),
        ("8:ROOT", 0, 0),
        ("8:CA", 0, 0),
        ("9:ROOT", 0, 0),
        ("9:CA", 0, 0),
        ("1:ROOT", 0, 0),
        ("1:CA", 0, 0),
        ("7:CA", 0, 0),
    ]
    .iter()
    .map(|(s, t, a)| (s.to_string(), *t, *a))
    .collect();
    assert_eq!(found, expected);
    assert_eq!(chains, roots.certificates.len());
    // No network, nothing quadratic: the whole scan in moments (0.27 s
    // for 123 roots in a debug build on the Mac; Windows took 0.13-0.16 s
    // for its own chains of 535-554, r1685).
    assert!(took < core::time::Duration::from_secs(10), "the scan took {took:?}");
}

#[test]
fn a_browsers_scan_of_the_root_stores_meets_no_missing_function_64_bit() {
    scan_finds_the_roots(true);
}

#[test]
fn a_browsers_scan_of_the_root_stores_meets_no_missing_function_32_bit() {
    scan_finds_the_roots(false);
}

// ── Round r1718 (#1718): roots a program adds, Disallowed, named stores ──

const R1718: &str = include_str!("testdata/chain1610-r1718-windows.txt");
const R1718_X86: &str = include_str!("testdata/chain1610-r1718-x86-windows.txt");

/// The probe's r_chain: a chain for server authentication at the probe's
/// time through the default engine, shown in one line, BASE and SSL.
fn r_chain(p: &mut Probe, what: &str, leaf: &str, extra: &str) -> Vec<String> {
    let context = p.load(leaf);
    let store = p.memory_store();
    for name in extra.split(',').filter(|n| !n.is_empty()) {
        let c = p.load(name);
        assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(c), 4, 0]), 1);
    }
    let oid = p.text("1.3.6.1.5.5.7.3.1");
    let list = if p.wide() { p.put(&u64::from(oid).to_le_bytes()) } else { p.put(&oid.to_le_bytes()) };
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let para = p.structure(CHAIN_PARA, &[(0, size), (1, 0), (2, 1), (3, u64::from(list))]);
    let time = p.put(&AT.to_le_bytes());
    let out = p.room(8);
    let ok = p.call("CertGetCertificateChain", &[0, u64::from(context), u64::from(time), u64::from(store), u64::from(para), 0, 0, u64::from(out)]);
    let chain = p.u32_at(out);
    let f = |p: &mut Probe, i| p.field(chain, CHAIN_CONTEXT, i);
    let simple = { let list = f(p, 4); p.u32_at(list) };
    let count = p.field(simple, SIMPLE_CHAIN, 3);
    let mut line = format!("r-chain {what} leaf={leaf} extra={extra} ret={ok} err=0x{:x} info=0x{:x} elements={count}", f(p, 1), f(p, 2));
    let elements = p.field(simple, SIMPLE_CHAIN, 4);
    let size = p.m.ptr_size();
    for j in 0..count {
        let e = p.u32_at(elements + j * size);
        let context = p.field(e, CHAIN_ELEMENT, 1);
        let name = p.name(context);
        line += &format!(" [{name} err=0x{:x} info=0x{:x}]", p.field(e, CHAIN_ELEMENT, 2), p.field(e, CHAIN_ELEMENT, 3));
    }
    let lines = vec![line, policy(p, "base", chain, 1, 0, 0), ssl(p, chain, Some("server.otw.test"), 2, 0)];
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    lines
}

/// The kept r_chain blocks, in order, without the policies' last errors.
fn kept_r_chains(kept: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut inside = false;
    for line in kept.lines() {
        if line.starts_with("r-chain ") {
            out.push(vec![line.to_string()]);
            inside = true;
        } else if inside && line.starts_with(" policy ") {
            out.last_mut().unwrap().push(comparable(line));
        } else {
            inside = false;
        }
    }
    out
}

/// A system store opened through the system provider (CERT_STORE_PROV_SYSTEM_W).
fn system_store(p: &mut Probe, location: u32, name: &str, flags: u32) -> u32 {
    let text = p.wide_text(name);
    p.call("CertOpenStore", &[10, 0, 0, u64::from(location | flags), u64::from(text)]) as u32
}

fn in_store(p: &mut Probe, store: u32, context: u32) -> bool {
    p.call("CertFindCertificateInStore", &[u64::from(store), 1, 0, 0xD_0000, u64::from(context), 0]) != 0
}

fn count_in(p: &mut Probe, store: u32) -> usize {
    let mut n = 0;
    let mut previous = 0;
    loop {
        previous = p.call("CertEnumCertificatesInStore", &[u64::from(store), previous]);
        if previous == 0 {
            return n;
        }
        n += 1;
    }
}

/// Add `context` to `store` with `disposition`: the context in the store.
fn add_to(p: &mut Probe, store: u32, context: u32, disposition: u32) -> u32 {
    let out = p.room(8);
    assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(context), u64::from(disposition), u64::from(out)]), 1);
    p.u32_at(out)
}

const LM: u32 = 0x2_0000;
const CU: u32 = 0x1_0000;

/// Another process of the same machine: its own memory and handles, the
/// same registry (the test's drive).
fn child(p: &Probe, chains: &mut Vec<Vec<String>>, sees: (bool, bool, bool, usize)) {
    let mut c = Probe::new(p.wide());
    let root = c.load("root");
    let (lm, cu) = (system_store(&mut c, LM, "Root", 0), system_store(&mut c, CU, "Root", 0));
    let named = system_store(&mut c, LM, "OTW1718", 0x4000);
    let named_count = if named == 0 { 0 } else { count_in(&mut c, named) };
    assert_eq!((in_store(&mut c, lm, root), in_store(&mut c, cu, root), named != 0, named_count), sees, "child sees");
    chains.push(r_chain(&mut c, "child", "server", "ca"));
}

/// The probe's machine_root_cases, disallowed_cases and named_store, in
/// its order: the chains built, the store answers checked on the way.
fn r1718_stores(wide: bool) -> Vec<Vec<String>> {
    use crate::win32::nt6::certreg;
    let _drive = crate::win32::crt::TestDir::drive("chain1610-r1718");
    let mut p = Probe::new(wide);
    let mut chains = Vec::new();
    let root = p.load("root");
    chains.push(r_chain(&mut p, "before", "server", "ca"));
    let before = system_store(&mut p, LM, "Root", 0);
    let lm = system_store(&mut p, LM, "Root", 0);
    let added = add_to(&mut p, lm, root, 1);
    assert_eq!(p.store_of(added), lm);
    chains.push(r_chain(&mut p, "added", "server", "ca"));
    chains.push(r_chain(&mut p, "added-root-given", "server", "ca,root"));
    // A handle opened before the root was added does not list it; one
    // opened after does, the user's system ROOT too, not the user's
    // registry ROOT.
    assert!(!in_store(&mut p, before, root));
    let again = system_store(&mut p, LM, "Root", 0);
    let user = system_store(&mut p, CU, "Root", 0);
    let name = p.wide_text("Root");
    let user_registry = p.call("CertOpenStore", &[13, 0, 0, u64::from(CU | 0x8000), u64::from(name)]) as u32;
    let machine_registry = p.call("CertOpenStore", &[13, 0, 0, u64::from(LM | 0x8000), u64::from(name)]) as u32;
    let seen = (in_store(&mut p, again, root), in_store(&mut p, user, root), in_store(&mut p, user_registry, root), in_store(&mut p, machine_registry, root));
    assert_eq!(seen, (true, true, false, true));
    let key = certreg::key(2, "ROOT").unwrap();
    assert_eq!(certreg::certificates(&key), [certificate("root").to_vec()]);
    assert_eq!(p.call("CertCloseStore", &[u64::from(lm), 0]), 1);
    chains.push(r_chain(&mut p, "lm-closed", "server", "ca"));
    child(&p, &mut chains, (true, true, false, 0));
    // Deleted through another handle: gone from it, not from a handle that
    // listed it.
    let found = p.call("CertFindCertificateInStore", &[u64::from(again), 1, 0, 0xD_0000, u64::from(root), 0]);
    assert_eq!(p.call("CertDeleteCertificateFromStore", &[found]), 1);
    assert!(certreg::certificates(&key).is_empty());
    assert_eq!((in_store(&mut p, again, root), in_store(&mut p, user, root)), (false, true));
    chains.push(r_chain(&mut p, "deleted", "server", "ca"));
    // Written to the registry by hand: trusted, in a store opened after.
    certreg::add(&key, certificate("root"));
    chains.push(r_chain(&mut p, "registry-written", "server", "ca"));
    let fresh = system_store(&mut p, LM, "Root", 0);
    assert_eq!((in_store(&mut p, fresh, root), in_store(&mut p, again, root)), (true, false));
    certreg::remove(&key, certificate("root"));
    chains.push(r_chain(&mut p, "registry-deleted", "server", "ca"));
    // CertAddEncodedCertificateToStore.
    let der = certificate("root");
    let at = p.put(der);
    let out = p.room(8);
    assert_eq!(p.call("CertAddEncodedCertificateToStore", &[u64::from(again), 1, u64::from(at), der.len() as u64, 3, u64::from(out)]), 1);
    chains.push(r_chain(&mut p, "added-encoded", "server", "ca"));
    let encoded = p.u32_at(out);
    assert_eq!(p.call("CertDeleteCertificateFromStore", &[u64::from(encoded)]), 1);
    chains.push(r_chain(&mut p, "deleted-encoded", "server", "ca"));
    // The machine's Disallowed store, the root trusted.
    let lm = system_store(&mut p, LM, "Root", 0);
    let bad = system_store(&mut p, LM, "Disallowed", 0);
    let user_bad = system_store(&mut p, CU, "Disallowed", 0);
    let in_root = add_to(&mut p, lm, root, 3);
    chains.push(r_chain(&mut p, "disallowed-none", "server", "ca"));
    for name in ["ca", "root", "server"] {
        let context = p.load(name);
        let in_bad = add_to(&mut p, bad, context, 3);
        if name == "ca" {
            assert!(!in_store(&mut p, user_bad, context));
        }
        chains.push(r_chain(&mut p, &format!("disallowed-{name}"), "server", "ca"));
        assert_eq!(p.call("CertDeleteCertificateFromStore", &[u64::from(in_bad)]), 1);
    }
    chains.push(r_chain(&mut p, "disallowed-removed", "server", "ca"));
    assert_eq!(p.call("CertDeleteCertificateFromStore", &[u64::from(in_root)]), 1);
    // A store made by name, in either location: there once made, kept,
    // seen by another process, deleted.
    let ca = p.load("ca");
    for (location, machine) in [(LM, true), (CU, false)] {
        assert_eq!(system_store(&mut p, location, "OTW1718", 0x4000), 0);
        assert_eq!(p.error(), 2);
        let made = system_store(&mut p, location, "OTW1718", 0);
        assert_ne!(made, 0);
        assert_eq!(count_in(&mut p, made), 0);
        add_to(&mut p, made, ca, 1);
        p.call("CertCloseStore", &[u64::from(made), 0]);
        let reopened = system_store(&mut p, location, "OTW1718", 0x4000);
        assert_eq!(count_in(&mut p, reopened), 1);
        if machine {
            child(&p, &mut chains, (false, false, true, 1));
        }
        assert_eq!(system_store(&mut p, location, "OTW1718", 0x10), 0);
        assert_eq!(p.error(), 0);
        assert_eq!(system_store(&mut p, location, "OTW1718", 0x4000), 0);
        assert_eq!(p.error(), 2);
    }
    chains
}

fn replay_r1718_stores(kept: &str, wide: bool) {
    let windows = kept_r_chains(kept);
    assert_eq!(windows.len(), 16);
    let ours: Vec<Vec<String>> = r1718_stores(wide).iter().map(|c| c.iter().map(|l| comparable(l)).collect()).collect();
    for (ours, windows) in ours.iter().zip(&windows) {
        assert_eq!(ours, windows, "{}-bit", if wide { 64 } else { 32 });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_root_a_program_adds_is_trusted_and_a_disallowed_certificate_distrusted_as_on_windows_64_bit() {
    replay_r1718_stores(R1718, true);
}

#[test]
fn a_root_a_program_adds_is_trusted_and_a_disallowed_certificate_distrusted_as_on_windows_32_bit() {
    replay_r1718_stores(R1718_X86, false);
}

const R1718B: &str = include_str!("testdata/chain1610-r1718b-windows.txt");
const R1718B_X86: &str = include_str!("testdata/chain1610-r1718b-x86-windows.txt");

/// The probe's user_root_cases: the test root added to the current user's
/// ROOT store, then deleted. (Windows asks the user first, a message box of
/// the process answered Yes here; OTW does not ask.)
fn r1718_user_root(wide: bool) -> Vec<Vec<String>> {
    let _drive = crate::win32::crt::TestDir::drive("chain1610-r1718-user");
    let mut p = Probe::new(wide);
    let root = p.load("root");
    let user = system_store(&mut p, CU, "Root", 0);
    let added = add_to(&mut p, user, root, 3);
    let mut chains = vec![r_chain(&mut p, "user-added", "server", "ca")];
    // The machine's ROOT does not list it.
    let machine = system_store(&mut p, LM, "Root", 0);
    assert!(!in_store(&mut p, machine, root));
    assert_eq!(p.call("CertDeleteCertificateFromStore", &[u64::from(added)]), 1);
    chains.push(r_chain(&mut p, "user-deleted", "server", "ca"));
    chains
}

#[test]
fn a_root_added_to_the_users_root_store_is_trusted_until_deleted_as_on_windows() {
    for (kept, wide) in [(R1718B, true), (R1718B_X86, false)] {
        let ours: Vec<Vec<String>> = r1718_user_root(wide).iter().map(|c| c.iter().map(|l| comparable(l)).collect()).collect();
        assert_eq!(ours, kept_r_chains(kept), "{}-bit", if wide { 64 } else { 32 });
    }
}

/// The probe's policy_chain: a chain through the default engine at the
/// probe's time (no usage asked), the root in the machine's ROOT store if
/// `trusted`, then the policies besides BASE and SSL.
fn policy_chain(wide: bool, what: &str, leaf: &str, extra: &str, trusted: bool) -> Vec<String> {
    let _drive = crate::win32::crt::TestDir::drive("chain1610-r1718-policies");
    // (Location 2: the local machine's.)
    let key = crate::win32::nt6::certreg::key(2, "ROOT").unwrap();
    if trusted {
        crate::win32::nt6::certreg::add(&key, certificate("root"));
    }
    let mut p = Probe::new(wide);
    let context = p.load(leaf);
    let store = p.memory_store();
    for name in extra.split(',').filter(|n| !n.is_empty()) {
        let c = p.load(name);
        assert_eq!(p.call("CertAddCertificateContextToStore", &[u64::from(store), u64::from(c), 4, 0]), 1);
    }
    let size = layout(CHAIN_PARA, p.wide()).1 as u64;
    let para = p.structure(CHAIN_PARA, &[(0, size)]);
    let time = p.put(&AT.to_le_bytes());
    let out = p.room(8);
    assert_eq!(p.call("CertGetCertificateChain", &[0, u64::from(context), u64::from(time), u64::from(store), u64::from(para), 0, 0, u64::from(out)]), 1);
    let chain = p.u32_at(out);
    let simple = { let list = p.field(chain, CHAIN_CONTEXT, 4); p.u32_at(list) };
    let count = p.field(simple, SIMPLE_CHAIN, 3);
    let mut lines = vec![format!("pchain {what} leaf={leaf} extra={extra} trusted={} err=0x{:x} elements={count}", trusted as u32, p.field(chain, CHAIN_CONTEXT, 1))];
    let cases: [(&str, u64, u32); 11] = [
        ("authenticode", 2, 0),
        ("authenticode", 2, 0x10),
        ("authenticode", 2, 0x20),
        ("authenticode-ts", 3, 0),
        ("basic", 5, 0),
        ("basic", 5, 0x8000_0000),
        ("basic", 5, 0x4000_0000),
        ("basic", 5, 0xC000_0000),
        ("ntauth", 6, 0),
        ("msroot", 7, 0),
        ("ev", 8, 0),
    ];
    for (name, oid, flags) in cases {
        lines.push(policy(&mut p, name, chain, oid, flags, 0));
    }
    p.call("CertFreeCertificateChain", &[u64::from(chain)]);
    if trusted {
        crate::win32::nt6::certreg::remove(&key, certificate("root"));
    }
    lines
}

#[test]
fn the_other_policies_answer_as_windows_did_for_the_same_chains() {
    let cases = [
        ("server", "server", "ca", true),
        ("server-untrusted", "server", "ca,root", false),
        ("server-partial", "server", "", false),
        ("ca", "ca", "", true),
        ("root", "root", "", true),
        ("client", "client", "ca", true),
        ("expired", "expired", "ca", true),
        ("badsig", "badsig", "ca", true),
        ("self", "self", "", false),
        ("noeku", "noeku", "ca", true),
    ];
    for (kept, wide) in [(R1718B, true), (R1718B_X86, false)] {
        let windows: Vec<String> = kept
            .lines()
            .skip_while(|l| !l.starts_with("pchain "))
            .take_while(|l| l.starts_with("pchain ") || l.starts_with(" policy "))
            .map(comparable)
            .collect();
        assert_eq!(windows.len(), 120);
        let ours: Vec<String> = cases.iter().flat_map(|&(what, leaf, extra, trusted)| policy_chain(wide, what, leaf, extra, trusted)).collect();
        for (index, (ours, windows)) in ours.iter().zip(&windows).enumerate() {
            assert_eq!(ours, windows, "{}-bit, line {}", if wide { 64 } else { 32 }, index + 1);
        }
    }
}
