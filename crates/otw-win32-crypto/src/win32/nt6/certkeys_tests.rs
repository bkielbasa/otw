//! A certificate's key properties, CryptAcquireCertificatePrivateKey and
//! CertFindChainInStore's key filter replayed against what Windows
//! answered for the same calls on the same test certificates (chain1610
//! round r1746, run 51387974342, `testdata/chain1610-r1746-windows.txt`
//! and its 32-bit twin): the probe's my_stores, key_prov_info_cases,
//! key_prov_info_registry and handle_cases made through OTW and printed as
//! it printed them. Not replayed: the machine's MY store (the runner's
//! own certificates, not kept), the properties a chain's building
//! computes (the enumerations after a search, a SHA-1 hash a search by
//! certificate computed, a Blob rewritten with them) and the keys the
//! probe made (OTW keeps no private keys).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::Sparse;
use super::super::wintrust::{layout, F};
use super::ProvInfo;
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/chain1610-r1746-windows.txt");
const X86: &str = include_str!("testdata/chain1610-r1746-x86-windows.txt");

fn certificate(name: &str) -> &'static [u8] {
    match name {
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
const PROV_INFO: &[F] = &[F::P, F::P, F::D, F::D, F::D, F::P, F::D];
const PROV_PARAM: &[F] = &[F::D, F::P, F::D, F::D];
const KEY_CONTEXT: &[F] = &[F::D, F::P, F::D];

const MS_ENHANCED_PROV: &str = "Microsoft Enhanced Cryptographic Provider v1.0";
const MS_KEY_STORAGE_PROVIDER: &str = "Microsoft Software Key Storage Provider";
const CLIENT_AUTH: &str = "1.3.6.1.5.5.7.3.2";
/// The probe's handles: a CSP's and an NCrypt key's, as the program got them.
const PROV: u64 = 0x0012_3450;
const NKEY: u64 = 0x0045_6780;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
    lines: Vec<String>,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        Self { ctx, m: Sparse::new(if wide { 8 } else { 4 }), next: 0x7000_0000, lines: Vec::new() }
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

    fn wtext(&mut self, text: &str) -> u32 {
        self.put(&text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn dead(&self) {
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    fn ptr_at(&mut self, at: u32) -> u64 {
        self.m.read_ptr(at).unwrap()
    }

    fn field(&mut self, base: u32, fields: &[F], index: usize) -> u32 {
        let (offsets, _) = layout(fields, self.wide());
        self.u32_at(base + offsets[index] as u32)
    }

    fn say(&mut self, line: String) {
        self.lines.push(line);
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

    fn memory_store(&mut self) -> u32 {
        self.call("CertOpenStore", &[2, 0, 0, 0, 0]) as u32
    }

    fn count(&mut self, store: u32) -> i32 {
        let (mut n, mut c) = (0, 0u64);
        loop {
            c = self.call("CertEnumCertificatesInStore", &[u64::from(store), c]);
            if c == 0 {
                return n;
            }
            n += 1;
        }
    }

    fn props_enum(&mut self, what: &str, c: u32) {
        let mut line = format!("{what} enum");
        let mut id = 0;
        loop {
            id = self.call("CertEnumCertificateContextProperties", &[u64::from(c), id]);
            if id == 0 {
                break;
            }
            line += &format!(" {id}");
        }
        self.say(line);
    }

    /// The probe's prop_read: the size, a short buffer, then the whole of
    /// it in a buffer of `room` bytes of 0xCC. (its address, the size).
    fn prop_read(&mut self, what: &str, c: u32, id: u32, room: u32) -> (u32, u32) {
        let n = self.put(&0x55u32.to_le_bytes());
        let get = |p: &mut Probe, buf: u32| p.call("CertGetCertificateContextProperty", &[u64::from(c), u64::from(id), u64::from(buf), u64::from(n)]);
        self.dead();
        let ok = get(self, 0);
        let size = self.u32_at(n);
        let last = if ok != 0 { 0 } else { self.error() };
        self.say(format!("{what} prop{id} size ret={ok} size={size} last=0x{last:x}"));
        if ok == 0 {
            return (0, 0);
        }
        let buf = self.put(&vec![0xCC; room as usize]);
        if size > 0 {
            self.m.write_u32(n, size - 1).unwrap();
            self.dead();
            let ok = get(self, buf);
            let (got, last) = (self.u32_at(n), if ok != 0 { 0 } else { self.error() });
            self.say(format!("{what} prop{id} short ret={ok} size={got} last=0x{last:x}"));
        }
        self.m.write_bytes(buf, &vec![0xCC; room as usize]).unwrap();
        self.m.write_u32(n, room).unwrap();
        self.dead();
        let ok = get(self, buf);
        let (got, last) = (self.u32_at(n), if ok != 0 { 0 } else { self.error() });
        let after = if got < room { self.m.read_bytes(buf + got, 1).unwrap()[0] } else { 0 };
        self.say(format!("{what} prop{id} ret={ok} size={got} last=0x{last:x} after=0x{after:02x}"));
        (buf, if ok != 0 { got } else { 0 })
    }

    fn kpi_show(&mut self, what: &str, c: u32) {
        let (buf, n) = self.prop_read(what, c, 2, 2048);
        if n == 0 {
            return;
        }
        let wide = self.wide();
        let ((offsets, size), (param_offsets, param_size)) = (layout(PROV_INFO, wide), layout(PROV_PARAM, wide));
        let off = |p: &mut Probe, at: u32| {
            let v = p.ptr_at(at);
            if v == 0 { -1 } else { v as i64 - i64::from(buf) }
        };
        let field = |p: &mut Probe, i: usize| p.u32_at(buf + offsets[i] as u32);
        let (container, prov, rg) = (off(self, buf + offsets[0] as u32), off(self, buf + offsets[1] as u32), off(self, buf + offsets[5] as u32));
        let (kind, flags, count, spec) = (field(self, 2), field(self, 3), field(self, 4), field(self, 6));
        self.say(format!("{what} kpi container={container} prov={prov} type={kind} flags=0x{flags:x} params={count} rg={rg} spec=0x{spec:x} struct={size}"));
        let list = self.ptr_at(buf + offsets[5] as u32) as u32;
        for i in 0..count.min(4) {
            let p = list + i * param_size as u32;
            let (id, cb, pf) = (self.u32_at(p), self.u32_at(p + param_offsets[2] as u32), self.u32_at(p + param_offsets[3] as u32));
            let data = off(self, p + param_offsets[1] as u32);
            self.say(format!("{what} kpi param {i} id={id} size={cb} data={data} flags=0x{pf:x} struct={param_size}"));
        }
        if n as usize > size {
            let tail = self.m.read_bytes(buf + size as u32, n as usize - size).unwrap();
            self.say(hex(" kpi tail", &tail));
        }
    }

    fn dword_show(&mut self, what: &str, c: u32, id: u32) {
        let (buf, n) = self.prop_read(what, c, id, 64);
        if n != 0 {
            let data = self.m.read_bytes(buf, n as usize).unwrap();
            self.say(hex(" data", &data));
        }
    }

    fn serialize_show(&mut self, what: &str, c: u32) {
        let n = self.put(&[0; 4]);
        self.dead();
        let ok = self.call("CertSerializeCertificateStoreElement", &[u64::from(c), 0, 0, u64::from(n)]);
        let size = self.u32_at(n);
        let last = if ok != 0 { 0 } else { self.error() };
        self.say(format!("{what} serialize size ret={ok} size={size} last=0x{last:x}"));
        if ok == 0 {
            return;
        }
        let buf = self.put(&vec![0; size as usize]);
        assert_eq!(self.call("CertSerializeCertificateStoreElement", &[u64::from(c), 0, u64::from(buf), u64::from(n)]), 1);
        let bytes = self.m.read_bytes(buf, size as usize).unwrap();
        let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let mut at = 0;
        while at + 12 <= bytes.len() {
            let (id, enc, len) = (word(at), word(at + 4), word(at + 8) as usize);
            if id == 0x20 {
                self.say(format!(" element id=0x20 enc={enc} size={len}"));
                break;
            }
            self.say(hex(&format!(" element id={id} enc={enc}"), &bytes[at + 12..at + 12 + len]));
            at += 12 + len;
        }
    }

    /// The probe's kpi_set: a CRYPT_KEY_PROV_INFO, with one parameter
    /// (PP_KEYEXCHANGE_PIN, "abc") if asked for.
    fn kpi_set(&mut self, c: u32, container: Option<&str>, prov: Option<&str>, kind: u32, flags: u32, spec: u32, param: bool) -> u64 {
        let wide = self.wide();
        let ((offsets, size), (param_offsets, param_size)) = (layout(PROV_INFO, wide), layout(PROV_PARAM, wide));
        let container = container.map_or(0, |t| self.wtext(t));
        let prov = prov.map_or(0, |t| self.wtext(t));
        let info = self.put(&vec![0; size]);
        for (i, v) in [(0, container), (1, prov)] {
            self.m.write_ptr(info + offsets[i] as u32, u64::from(v)).unwrap();
        }
        for (i, v) in [(2, kind), (3, flags), (6, spec)] {
            self.m.write_u32(info + offsets[i] as u32, v).unwrap();
        }
        if param {
            let pin = self.put(b"abc");
            let p = self.put(&vec![0; param_size]);
            self.m.write_u32(p, 32).unwrap();
            self.m.write_ptr(p + param_offsets[1] as u32, u64::from(pin)).unwrap();
            self.m.write_u32(p + param_offsets[2] as u32, 3).unwrap();
            self.m.write_u32(info + offsets[4] as u32, 1).unwrap();
            self.m.write_ptr(info + offsets[5] as u32, u64::from(p)).unwrap();
        }
        self.dead();
        self.call("CertSetCertificateContextProperty", &[u64::from(c), 2, 0, u64::from(info)])
    }

    fn acquire(&mut self, what: &str, c: u32, flags: u32, known: u64) {
        let out = self.put(&[0x55, 0, 0, 0, 0, 0, 0, 0]);
        let (spec, free) = (self.put(&0x55u32.to_le_bytes()), self.put(&0x55u32.to_le_bytes()));
        self.dead();
        let ok = self.call("CryptAcquireCertificatePrivateKey", &[u64::from(c), u64::from(flags), 0, u64::from(out), u64::from(spec), u64::from(free)]);
        let h = self.ptr_at(out);
        let handle = match h {
            0x55 => "left",
            0 => "null",
            h if known != 0 && h == known => "known",
            _ => "new",
        };
        let (spec, free, last) = (self.u32_at(spec), self.u32_at(free), self.error());
        self.say(format!("acquire {what} flags=0x{flags:x} ret={ok} last=0x{last:x} handle={handle} spec=0x{spec:x} free=0x{free:x}"));
    }

    fn acquire_all(&mut self, what: &str, c: u32, known: u64) {
        for flags in [0, 2, 4, 0x40, 0x1_0000, 0x2_0000, 0x4_0000, 0x4_0040, 1, 0x2_0001] {
            self.acquire(what, c, flags, known);
        }
    }

    /// The probe's find_chains, without issuers or a callback.
    fn find_chains(&mut self, what: &str, store: u32, flags: u32, usage: Option<&str>, key_spec: u32) {
        let wide = self.wide();
        let (offsets, whole) = layout(FIND_PARA, wide);
        let usage = usage.map_or(0, |u| self.put(&[u.as_bytes(), &[0]].concat()));
        let indexes = self.put(&[0x55, 0, 0, 0, 0x55, 0, 0, 0]);
        let para = self.put(&vec![0; whole]);
        self.m.write_u32(para, whole as u32).unwrap();
        self.m.write_ptr(para + offsets[1] as u32, u64::from(usage)).unwrap();
        self.m.write_u32(para + offsets[2] as u32, key_spec).unwrap();
        self.m.write_ptr(para + offsets[8] as u32, u64::from(indexes)).unwrap();
        self.m.write_ptr(para + offsets[9] as u32, u64::from(indexes + 4)).unwrap();
        let (mut found, mut chain) = (0, 0u32);
        loop {
            self.dead();
            chain = self.call("CertFindChainInStore", &[u64::from(store), 1, u64::from(flags), 1, u64::from(para), u64::from(chain)]) as u32;
            if chain == 0 {
                break;
            }
            found += 1;
            let simple = {
                let list = self.field(chain, CHAIN_CONTEXT, 4);
                self.u32_at(list)
            };
            let elements = self.field(simple, SIMPLE_CHAIN, 4);
            let end = self.u32_at(elements);
            let context = self.field(end, CHAIN_ELEMENT, 1);
            let name = self.name(context);
            let in_store = self.field(context, CERT_CONTEXT, 4) == store;
            let (err, info, count) = (self.field(chain, CHAIN_CONTEXT, 1), self.field(chain, CHAIN_CONTEXT, 2), self.field(simple, SIMPLE_CHAIN, 3));
            let (ci, ei) = (self.u32_at(indexes), self.u32_at(indexes + 4));
            self.say(format!("findchain {what} #{found} cn={name} err=0x{err:x} info=0x{info:x} elements={count} end-in-store={} indexes={ci}/{ei}", in_store as u32));
        }
        let last = self.error();
        self.say(format!("findchain {what} flags=0x{flags:x} type=1 found={found} callbacks=0 last=0x{last:x}"));
    }

    fn find_key(&mut self, what: &str, c: u32) {
        let store = self.memory_store();
        self.call("CertAddCertificateLinkToStore", &[u64::from(store), u64::from(c), 4, 0]);
        self.find_chains(what, store, 0, None, 0);
        self.find_chains(&format!("{what}-compare"), store, 1, None, 0);
        self.find_chains(&format!("{what}-spec-exchange"), store, 0, None, 1);
        self.find_chains(&format!("{what}-spec-signature"), store, 0, None, 2);
        self.find_chains(&format!("{what}-spec-ncrypt"), store, 0, None, 0xFFFF_FFFF);
        self.call("CertCloseStore", &[u64::from(store), 0]);
    }

    fn open_system(&mut self, provider: u64, flags: u32, name: &str) -> (u32, u32) {
        let name = self.wtext(name);
        self.dead();
        let store = self.call("CertOpenStore", &[provider, 0, 0, u64::from(flags), u64::from(name)]) as u32;
        (store, if store != 0 { 0 } else { self.error() })
    }

    /// The probe's reg_show of a certificate's key: its Blob.
    fn reg_show(&mut self, what: &str, key: &str) {
        let values = crate::win32::registry::values(key);
        let subkeys = crate::win32::registry::subkeys(key).len();
        self.say(format!("reg {what} open=0 subkeys={subkeys} values={}", values.len()));
        for (name, kind, data) in values {
            self.say(hex(&format!(" value {name} type={kind}"), &data));
        }
    }
}

fn hex(what: &str, data: &[u8]) -> String {
    let digits: String = data.iter().map(|b| format!("{b:02x}")).collect();
    format!("{what} {} {digits}", data.len())
}

const USER: u32 = 0x1_0000;
const READ_ONLY_EXISTING: u32 = 0x8000 | 0x4000;

fn my_stores(p: &mut Probe) {
    for (what, provider, flags) in [("system-user", 10, USER), ("system-user-ro", 10, USER | READ_ONLY_EXISTING), ("registry-user-ro", 13, USER | READ_ONLY_EXISTING)] {
        let (store, last) = p.open_system(provider, flags, "MY");
        let count = if store != 0 { p.count(store) } else { -1 };
        p.say(format!("my {what} ret={} last=0x{last:x} count={count}", (store != 0) as u32));
        p.find_chains(&format!("my-{what}"), store, 0, None, 0);
        p.find_chains(&format!("my-{what}-client"), store, 0, Some(CLIENT_AUTH), 0);
        p.call("CertCloseStore", &[u64::from(store), 0]);
    }
    let name = p.wtext("MY");
    p.dead();
    let store = p.call("CertOpenSystemStoreW", &[0, u64::from(name)]) as u32;
    let count = p.count(store);
    p.say(format!("my opensystemstore ret={} last=0x0 count={count}", (store != 0) as u32));
    p.find_chains("my-opensystemstore", store, 0, None, 0);
}

fn key_prov_info_cases(p: &mut Probe) {
    let (client, alone) = (p.load("client"), p.load("server"));
    let s = p.memory_store();
    let out = p.put(&[0; 8]);
    p.call("CertAddCertificateContextToStore", &[u64::from(s), u64::from(client), 4, u64::from(out)]);
    let in_store = p.ptr_at(out) as u32;
    p.props_enum("kpi new", in_store);
    p.kpi_show("kpi none", in_store);
    p.dword_show("kpi none", in_store, 6);
    p.acquire_all("none", in_store, 0);
    let ok = p.kpi_set(in_store, Some("otw-1746-none"), Some(MS_ENHANCED_PROV), 1, 0, 1, true);
    let last = p.error();
    p.say(format!("kpi set full ret={ok} last=0x{last:x}"));
    p.props_enum("kpi full", in_store);
    p.kpi_show("kpi full", in_store);
    p.dword_show("kpi full", in_store, 6);
    p.serialize_show("kpi full", in_store);
    let other = p.call("CertFindCertificateInStore", &[u64::from(s), 1, 0, 0xD_0000, u64::from(client), 0]) as u32;
    p.say(format!("kpi other same={}", (other == in_store) as u32));
    p.kpi_show("kpi other", other);
    p.kpi_show("kpi file-context", client);
    p.acquire_all("kpi-missing-csp", in_store, 0);
    let ok = p.kpi_set(in_store, None, None, 0, 0x40, 2, false);
    let last = p.error();
    p.say(format!("kpi set nulls ret={ok} last=0x{last:x}"));
    p.kpi_show("kpi nulls", in_store);
    p.dword_show("kpi nulls", in_store, 6);
    p.serialize_show("kpi nulls", in_store);
    p.acquire("kpi-nulls", in_store, 0, 0);
    let ok = p.kpi_set(in_store, Some("otw-1746-none"), Some(MS_KEY_STORAGE_PROVIDER), 0, 0x40, 0, false);
    let last = p.error();
    p.say(format!("kpi set cng ret={ok} last=0x{last:x}"));
    p.kpi_show("kpi cng", in_store);
    p.dword_show("kpi cng", in_store, 6);
    p.acquire_all("kpi-missing-cng", in_store, 0);
    p.find_key("kpi-missing-cng", in_store);
    let ok = p.kpi_set(in_store, Some("otw-1746-none"), Some(MS_ENHANCED_PROV), 1, 0x20, 2, false);
    let last = p.error();
    p.say(format!("kpi set machine ret={ok} last=0x{last:x}"));
    p.kpi_show("kpi machine", in_store);
    p.find_key("kpi-missing-csp", in_store);
    for what in ["kpi delete", "kpi delete-again"] {
        p.dead();
        let ok = p.call("CertSetCertificateContextProperty", &[u64::from(in_store), 2, 0, 0]);
        let last = p.error();
        p.say(format!("{what} ret={ok} last=0x{last:x}"));
        if what == "kpi delete" {
            p.props_enum("kpi deleted", in_store);
            p.kpi_show("kpi deleted", in_store);
            p.dword_show("kpi deleted", in_store, 6);
        }
    }
    // The key spec property by itself.
    let spec = p.put(&1u32.to_le_bytes());
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(alone), 6, 0, u64::from(spec)]);
    let last = p.error();
    p.say(format!("keyspec set ret={ok} last=0x{last:x}"));
    p.dword_show("keyspec", alone, 6);
    p.props_enum("keyspec", alone);
    p.find_key("keyspec-only", alone);
}

fn key_prov_info_registry(p: &mut Probe) {
    let ca = p.load("ca");
    let (s, last) = p.open_system(10, USER, "OTW1746");
    p.say(format!("open OTW1746 loc=0x10000 flags=0x0 ret={} last=0x{last:x}", (s != 0) as u32));
    let out = p.put(&[0; 8]);
    p.call("CertAddCertificateContextToStore", &[u64::from(s), u64::from(ca), 1, u64::from(out)]);
    let in_store = p.ptr_at(out) as u32;
    let sha1: String = crate::win32::hash::sha1(certificate("ca")).iter().map(|b| format!("{b:02X}")).collect();
    let key = format!("{}\\Certificates\\{sha1}", crate::win32::nt6::certreg::key(1, "OTW1746").unwrap());
    p.reg_show("kpi-reg added", &key);
    let ok = p.kpi_set(in_store, Some("otw-1746-none"), Some(MS_ENHANCED_PROV), 1, 0, 1, true);
    let last = p.error();
    p.say(format!("kpi-reg set ret={ok} last=0x{last:x}"));
    p.reg_show("kpi-reg set", &key);
    p.call("CertCloseStore", &[u64::from(s), 0]);
    let (again, last) = p.open_system(10, USER | 0x4000, "OTW1746");
    p.say(format!("open OTW1746 loc=0x10000 flags=0x4000 ret={} last=0x{last:x}", (again != 0) as u32));
    let found = p.call("CertFindCertificateInStore", &[u64::from(again), 1, 0, 0xD_0000, u64::from(ca), 0]) as u32;
    p.props_enum("kpi-reg reopened", found);
    p.kpi_show("kpi-reg reopened", found);
    p.find_chains("kpi-reg", again, 0, None, 0);
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(found), 2, 0, 0]);
    let last = p.error();
    p.say(format!("kpi-reg delete ret={ok} last=0x{last:x}"));
    p.call("CertCloseStore", &[u64::from(again), 0]);
    let name = p.wtext("OTW1746");
    p.dead();
    p.call("CertOpenStore", &[10, 0, 0, u64::from(USER | 0x10), u64::from(name)]);
    let last = p.error();
    p.say(format!("kpi-reg store-delete last=0x{last:x}"));
}

/// A CERT_KEY_CONTEXT read back: (cbSize, the handle, the spec).
fn key_context(p: &mut Probe, buf: u32) -> (u32, u64, u32) {
    let (offsets, _) = layout(KEY_CONTEXT, p.wide());
    (p.u32_at(buf), p.ptr_at(buf + offsets[1] as u32), p.u32_at(buf + offsets[2] as u32))
}

fn handle_cases(p: &mut Probe) {
    let known = |h: u64, k: u64| if h == k { "known" } else { "other" };
    p.say("handles csp ret=1".into());
    // CERT_KEY_CONTEXT_PROP_ID.
    let c = p.load("client");
    let (offsets, size) = layout(KEY_CONTEXT, p.wide());
    let kc = p.put(&vec![0; size]);
    p.m.write_u32(kc, size as u32).unwrap();
    p.m.write_ptr(kc + offsets[1] as u32, PROV).unwrap();
    p.m.write_u32(kc + offsets[2] as u32, 1).unwrap();
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 5, 0, u64::from(kc)]);
    let last = p.error();
    p.say(format!("keyctx set ret={ok} last=0x{last:x} struct={size}"));
    p.props_enum("keyctx", c);
    let (buf, n) = p.prop_read("keyctx", c, 5, 256);
    if n != 0 {
        let (cb, h, spec) = key_context(p, buf);
        p.say(format!("keyctx data cb={cb} handle={} spec=0x{spec:x}", known(h, PROV)));
    }
    let (buf, n) = p.prop_read("keyctx", c, 1, 256);
    if n != 0 {
        let h = p.ptr_at(buf);
        p.say(format!("keyctx prop1 handle={}", known(h, PROV)));
    }
    p.dword_show("keyctx", c, 6);
    p.kpi_show("keyctx", c);
    p.acquire_all("keyctx", c, PROV);
    p.find_key("keyctx", c);
    p.m.write_u32(kc, 4).unwrap();
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 5, 0, u64::from(kc)]);
    let last = p.error();
    p.say(format!("keyctx set-cb4 ret={ok} last=0x{last:x}"));
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 5, 0, 0]);
    let last = p.error();
    p.say(format!("keyctx delete ret={ok} last=0x{last:x}"));
    p.props_enum("keyctx deleted", c);
    // CERT_KEY_PROV_HANDLE_PROP_ID: the handle itself.
    let c = p.load("client");
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 1, 0, PROV]);
    let last = p.error();
    p.say(format!("provhandle set ret={ok} last=0x{last:x}"));
    p.props_enum("provhandle", c);
    let (buf, n) = p.prop_read("provhandle", c, 1, 256);
    if n != 0 {
        let h = p.ptr_at(buf);
        p.say(format!("provhandle prop1 handle={}", known(h, PROV)));
    }
    let (buf, n) = p.prop_read("provhandle", c, 5, 256);
    if n != 0 {
        let (cb, h, spec) = key_context(p, buf);
        p.say(format!("provhandle keyctx cb={cb} handle={} spec=0x{spec:x}", known(h, PROV)));
    }
    p.dword_show("provhandle", c, 6);
    p.acquire_all("provhandle", c, PROV);
    p.find_key("provhandle", c);
    // CERT_NCRYPT_KEY_HANDLE_PROP_ID: the handle itself.
    p.say("handles ncrypt ok".into());
    let c = p.load("client");
    p.dead();
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 78, 0, NKEY]);
    let last = p.error();
    p.say(format!("nkey set ret={ok} last=0x{last:x}"));
    p.props_enum("nkey", c);
    let (buf, n) = p.prop_read("nkey", c, 78, 256);
    if n != 0 {
        let h = p.ptr_at(buf);
        p.say(format!("nkey prop78 handle={}", known(h, NKEY)));
    }
    let (buf, n) = p.prop_read("nkey", c, 5, 256);
    if n != 0 {
        let (cb, h, spec) = key_context(p, buf);
        p.say(format!("nkey keyctx cb={cb} handle={} spec=0x{spec:x}", known(h, NKEY)));
    }
    p.dword_show("nkey", c, 6);
    p.dword_show("nkey", c, 1);
    p.acquire_all("nkey", c, NKEY);
    p.find_key("nkey", c);
}

fn r1746(wide: bool) -> Vec<String> {
    let _drive = crate::win32::crt::TestDir::drive(if wide { "certkeys-r1746-64" } else { "certkeys-r1746-32" });
    let mut p = Probe::new(wide);
    my_stores(&mut p);
    key_prov_info_cases(&mut p);
    key_prov_info_registry(&mut p);
    handle_cases(&mut p);
    p.lines
}

/// A tail's parameter pointer (pbData) masked: an address of the run's.
fn masked(line: &str, wide: bool) -> String {
    let Some(rest) = line.strip_prefix(" kpi tail ") else { return line.to_string() };
    let Some((size, digits)) = rest.split_once(' ') else { return line.to_string() };
    if !digits.starts_with("20000000") {
        return line.to_string();
    }
    let (at, len) = if wide { (16, 16) } else { (8, 8) };
    format!(" kpi tail {size} {}{}{}", &digits[..at], "p".repeat(len), &digits[at + len..])
}

/// The Windows lines the replay makes: up to the keys the probe made,
/// without what a chain's building computed.
fn kept(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for line in text.lines() {
        if line.starts_with("made ") {
            break;
        }
        if core::mem::take(&mut skip_next) {
            continue;
        }
        let computed = line.starts_with("kpi deleted enum")
            || line.starts_with("keyctx deleted enum")
            || line.starts_with("kpi nulls serialize size")
            || line.starts_with(" element id=3 ")
            || line.starts_with("r1746 ");
        if line.starts_with("reg kpi-reg deleted") {
            skip_next = true;
            continue;
        }
        if !computed {
            out.push(line);
        }
    }
    out
}

#[test]
fn key_properties_and_private_keys_are_as_on_windows() {
    for (text, wide) in [(X64, true), (X86, false)] {
        let bits = if wide { 64 } else { 32 };
        let ours: Vec<String> = r1746(wide).iter().map(|l| masked(l, wide)).collect();
        let ours: Vec<&str> = ours.iter().filter(|l| !kept_out(l)).map(String::as_str).collect();
        let windows: Vec<String> = kept(text).iter().map(|l| masked(l, wide)).collect();
        for (index, (ours, windows)) in ours.iter().zip(&windows).enumerate() {
            assert_eq!(ours, windows, "{bits}-bit, line {}", index + 1);
        }
        assert_eq!(ours.len(), windows.len(), "{bits}-bit: the lines");
    }
}

/// What OTW prints that the kept Windows lines leave out.
fn kept_out(line: &str) -> bool {
    line.starts_with("kpi deleted enum") || line.starts_with("keyctx deleted enum") || line.starts_with("kpi nulls serialize size") || line.starts_with(" element id=3 ")
}

#[test]
fn a_key_provider_information_is_kept_as_a_serialized_store_keeps_it() {
    // The kpi full element of round r1746.
    let info = ProvInfo {
        container: Some("otw-1746-none".encode_utf16().collect()),
        provider: Some(MS_ENHANCED_PROV.encode_utf16().collect()),
        prov_type: 1,
        flags: 0,
        params: vec![super::Param { id: 32, data: b"abc".to_vec(), flags: 0 }],
        key_spec: 1,
    };
    let element = X64.lines().find(|l| l.starts_with(" element id=2 enc=1 180 ")).unwrap().rsplit(' ').next().unwrap();
    assert_eq!(hex("", &info.serialize()), format!(" 180 {element}"));
    assert_eq!(ProvInfo::deserialize(&info.serialize()), Some(info.clone()));
    // NULL names, no parameters: the seven DWORDs alone.
    let nulls = ProvInfo { flags: 0x40, key_spec: 2, ..ProvInfo::default() };
    assert_eq!(hex("", &nulls.serialize()), " 28 00000000000000000000000040000000000000000000000002000000");
    assert_eq!(ProvInfo::deserialize(&nulls.serialize()), Some(nulls));
    assert_eq!(ProvInfo::deserialize(&[0; 12]), None);
}

#[test]
fn a_registry_blob_with_a_key_provider_information_gives_the_property() {
    // A Blob written as Windows wrote it (round r1746, kpi-reg set): a
    // store opened after has the property, the SHA-1 hash enumerated
    // first.
    let _drive = crate::win32::crt::TestDir::drive("certkeys-blob");
    let blob_hex = X64.lines().skip_while(|l| !l.starts_with("reg kpi-reg set")).nth(1).unwrap().rsplit(' ').next().unwrap();
    let blob: Vec<u8> = (0..blob_hex.len()).step_by(2).map(|i| u8::from_str_radix(&blob_hex[i..i + 2], 16).unwrap()).collect();
    let store = crate::win32::nt6::certreg::key(1, "OTW1746").unwrap();
    crate::win32::nt6::certreg::create(&store);
    let sha1: String = crate::win32::hash::sha1(certificate("ca")).iter().map(|b| format!("{b:02X}")).collect();
    crate::win32::registry::set(&format!("{store}\\Certificates\\{sha1}"), "Blob", 3, &blob);
    let mut p = Probe::new(false);
    let (s, _) = p.open_system(10, USER | 0x4000, "OTW1746");
    let found = p.call("CertEnumCertificatesInStore", &[u64::from(s), 0]) as u32;
    p.props_enum("reopened", found);
    p.find_chains("blob", s, 0, None, 1);
    assert_eq!(p.lines[0], "reopened enum 3 2");
    assert_eq!(p.lines[1], "findchain blob #1 cn=OTW Test Chain CA 1610 err=0x10000 info=0x0 elements=1 end-in-store=1 indexes=85/85");
    // And CryptAcquireCertificatePrivateKey looks for its key: not there.
    p.acquire("blob", found, 0, 0);
    assert_eq!(p.lines[3], "acquire blob flags=0x0 ret=0 last=0x80090016 handle=null spec=0x1 free=0x0");
}

#[test]
fn the_functions_are_there_for_32_bit_programs() {
    for name in ["CryptAcquireCertificatePrivateKey", "CertSerializeCertificateStoreElement"] {
        assert!(crate::win32::dlls::registry::nt6_for_32_bit(name), "CRYPT32.dll!{name} for 32-bit programs");
    }
}
