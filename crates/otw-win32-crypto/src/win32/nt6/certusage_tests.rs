//! A certificate's enhanced key usages replayed against what Windows
//! answered for the same calls on the same test certificates (#1685):
//! `scripts/windows-oracle/chain1610.c` round r1685, run 51348704880
//! (Windows Server 2025), kept as `testdata/chain1610-r1685-windows.txt`
//! (64-bit) and `testdata/chain1610-r1685-x86-windows.txt` (32-bit). The
//! tests make the probe's calls through OTW and print what it printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/chain1610-r1685-windows.txt");
const X86: &str = include_str!("testdata/chain1610-r1685-x86-windows.txt");

const SERVER: &str = "1.3.6.1.5.5.7.3.1";
const CLIENT: &str = "1.3.6.1.5.5.7.3.2";
const EMAIL: &str = "1.3.6.1.5.5.7.3.4";

fn certificate(name: &str) -> &'static [u8] {
    match name {
        "root" => include_bytes!("testdata/chain1610/root.der"),
        "server" => include_bytes!("testdata/chain1610/server.der"),
        "client" => include_bytes!("testdata/chain1610/client.der"),
        "noeku" => include_bytes!("testdata/chain1610/noeku.der"),
        _ => panic!("no test certificate {name}"),
    }
}

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
    lines: Vec<String>,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        Self { ctx, m, next: 0x7000_0000, lines: Vec::new() }
    }

    fn ptr(&self) -> u32 {
        self.m.ptr_size()
    }

    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn text(&mut self, text: &str) -> u32 {
        self.put(&[text.as_bytes(), &[0]].concat())
    }

    fn pointers(&mut self, values: &[u32]) -> u32 {
        let bytes: Vec<u8> = values.iter().flat_map(|&v| if self.ptr() == 8 { u64::from(v).to_le_bytes().to_vec() } else { v.to_le_bytes().to_vec() }).collect();
        self.put(&bytes)
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&self.ctx, &mut self.m, name, args)
    }

    fn dead(&mut self) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
    }

    fn error(&self) -> u32 {
        last_error(&self.ctx)
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    fn load(&mut self, name: &str) -> u32 {
        let der = certificate(name);
        let at = self.put(der);
        let context = self.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32;
        assert_ne!(context, 0);
        context
    }

    fn say(&mut self, line: String) {
        self.lines.push(line);
    }
}

fn hex(what: &str, bytes: &[u8]) -> String {
    format!("{what} {} {}", bytes.len(), bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// The probe's eku_show: one CertGetEnhancedKeyUsage with a NULL buffer,
/// a short one, none, a big one (its block) and an exact one.
fn eku_show(p: &mut Probe, what: &str, context: u32, flags: u32) {
    let size_at = p.put(&0x5555u32.to_le_bytes());
    let get = |p: &mut Probe, buffer: u32, room: u32| {
        p.m.write_u32(size_at, room).unwrap();
        p.dead();
        let ok = p.call("CertGetEnhancedKeyUsage", &[u64::from(context), u64::from(flags), u64::from(buffer), u64::from(size_at)]);
        (ok, p.u32_at(size_at), p.error())
    };
    let (ok, size, last) = get(p, 0, 0x5555);
    p.say(format!("eku {what} flags=0x{flags:x} query ret={ok} size={size} last=0x{last:x}"));
    if ok == 0 || size > 0x10000 {
        return;
    }
    let buffer = p.put(&vec![0xcc; size as usize + 64]);
    let fill = |p: &mut Probe| p.m.write_bytes(buffer, &vec![0xcc; size as usize + 64]).unwrap();
    let untouched = |p: &mut Probe| (p.m.read_bytes(buffer, 1).unwrap()[0] == 0xcc) as u32;
    if size > 0 {
        let (ok, room, last) = get(p, buffer, size - 1);
        let u = untouched(p);
        p.say(format!("eku {what} flags=0x{flags:x} short ret={ok} size={room} last=0x{last:x} untouched={u}"));
    }
    fill(p);
    let (ok, room, last) = get(p, buffer, 0);
    let u = untouched(p);
    p.say(format!("eku {what} flags=0x{flags:x} zero ret={ok} size={room} last=0x{last:x} untouched={u}"));
    fill(p);
    let (ok, room, last) = get(p, buffer, size + 64);
    let mut line = format!("eku {what} flags=0x{flags:x} big ret={ok} size={room} last=0x{last:x}");
    if ok != 0 {
        let pointer = p.ptr();
        let count = p.u32_at(buffer);
        let list = p.m.read_ptr(buffer + pointer).unwrap() as u32;
        line += &format!(" count={count} list={}", if list == 0 { -1 } else { i64::from(list - buffer) });
        for i in 0..count {
            let text = p.m.read_ptr(list + i * pointer).unwrap() as u32;
            line += &format!(" {}:{}", text - buffer, super::super::read_text(&mut p.m, text, false));
        }
        p.say(line);
        let tail = 2 * pointer + count * pointer;
        if tail <= room {
            let bytes = p.m.read_bytes(buffer + tail, (room - tail).min(160) as usize).unwrap();
            p.say(hex("eku tail", &bytes));
        }
    } else {
        p.say(line);
    }
    fill(p);
    let (ok, room, last) = get(p, buffer, size);
    p.say(format!("eku {what} flags=0x{flags:x} exact ret={ok} size={room} last=0x{last:x}"));
}

fn eku_all(p: &mut Probe, what: &str, context: u32) {
    for flags in [0, 2, 4] {
        eku_show(p, what, context, flags);
    }
}

fn eku_property(p: &mut Probe, what: &str, context: u32) {
    let data = p.put(&[0; 512]);
    let size = p.put(&512u32.to_le_bytes());
    p.dead();
    let ok = p.call("CertGetCertificateContextProperty", &[u64::from(context), 9, u64::from(data), u64::from(size)]);
    if ok != 0 {
        let n = p.u32_at(size);
        let bytes = p.m.read_bytes(data, n as usize).unwrap();
        p.say(hex(what, &bytes));
    } else {
        let last = p.error();
        p.say(format!("{what} none last=0x{last:x}"));
    }
}

/// A CERT_ENHKEY_USAGE of `oids` (None: a NULL pointer).
fn usage_of(p: &mut Probe, oids: Option<&[&str]>) -> u32 {
    let Some(oids) = oids else { return 0 };
    let texts: Vec<u32> = oids.iter().map(|o| p.text(o)).collect();
    let list = if texts.is_empty() { 0 } else { p.pointers(&texts) };
    let mut block = (oids.len() as u32).to_le_bytes().to_vec();
    if p.ptr() == 8 {
        block.extend([0; 4]);
        block.extend(u64::from(list).to_le_bytes());
    } else {
        block.extend(list.to_le_bytes());
    }
    p.put(&block)
}

fn eku_set(p: &mut Probe, what: &str, context: u32, oids: Option<&[&str]>) {
    let usage = usage_of(p, oids);
    p.dead();
    let ok = p.call("CertSetEnhancedKeyUsage", &[u64::from(context), u64::from(usage)]);
    let last = p.error();
    p.say(format!("eku-set {what} ret={ok} last=0x{last:x}"));
    eku_property(p, " prop", context);
}

fn eku_add(p: &mut Probe, what: &str, context: u32, oid: &str, add: bool) {
    let text = p.text(oid);
    p.dead();
    let name = if add { "CertAddEnhancedKeyUsageIdentifier" } else { "CertRemoveEnhancedKeyUsageIdentifier" };
    let ok = p.call(name, &[u64::from(context), u64::from(text)]);
    let last = p.error();
    p.say(format!("eku-{} {what} {oid} ret={ok} last=0x{last:x}", if add { "add" } else { "remove" }));
    eku_property(p, " prop", context);
}

fn valid_usages(p: &mut Probe, what: &str, contexts: &[u32]) {
    let list = if contexts.is_empty() { 0 } else { p.pointers(contexts) };
    let count_at = p.put(&0x55u32.to_le_bytes());
    let size_at = p.put(&0x5555u32.to_le_bytes());
    let get = |p: &mut Probe, buffer: u32, room: u32| {
        p.m.write_u32(count_at, 0x55).unwrap();
        p.m.write_u32(size_at, room).unwrap();
        p.dead();
        let ok = p.call("CertGetValidUsages", &[contexts.len() as u64, u64::from(list), u64::from(count_at), u64::from(buffer), u64::from(size_at)]);
        (ok, p.u32_at(count_at) as i32, p.u32_at(size_at), p.error())
    };
    let (ok, count, size, last) = get(p, 0, 0x5555);
    p.say(format!("valid {what} query ret={ok} count={count} size={size} last=0x{last:x}"));
    if ok == 0 || size > 0x10000 {
        return;
    }
    let buffer = p.put(&vec![0xcc; size as usize + 64]);
    let (ok, count, room, last) = get(p, buffer, size + 64);
    let mut line = format!("valid {what} big ret={ok} count={count} size={room} last=0x{last:x}");
    if ok != 0 {
        for i in 0..count.max(0) as u32 {
            let text = p.m.read_ptr(buffer + i * p.ptr()).unwrap() as u32;
            line += &format!(" {}:{}", text - buffer, super::super::read_text(&mut p.m, text, false));
        }
    }
    p.say(line);
    if size > 0 {
        let (ok, count, room, last) = get(p, buffer, size - 1);
        p.say(format!("valid {what} short ret={ok} count={count} size={room} last=0x{last:x}"));
    }
}

/// The probe's eku_cases on one certificate.
fn eku_cases(p: &mut Probe, name: &str) {
    let context = p.load(name);
    eku_all(p, &format!("{name}-plain"), context);
    eku_property(p, " prop", context);
    eku_set(p, name, context, Some(&[CLIENT, SERVER]));
    eku_all(p, &format!("{name}-prop-client-server"), context);
    eku_set(p, name, context, Some(&[EMAIL]));
    eku_all(p, &format!("{name}-prop-email"), context);
    eku_set(p, name, context, Some(&[]));
    eku_all(p, &format!("{name}-prop-empty"), context);
    eku_set(p, name, context, None);
    eku_show(p, &format!("{name}-prop-removed"), context, 0);
    eku_add(p, name, context, SERVER, true);
    eku_add(p, name, context, SERVER, true);
    eku_add(p, name, context, CLIENT, true);
    eku_show(p, &format!("{name}-added"), context, 0);
    eku_add(p, name, context, SERVER, false);
    eku_add(p, name, context, SERVER, false);
    eku_add(p, name, context, CLIENT, false);
    eku_show(p, &format!("{name}-all-removed"), context, 0);
    eku_show(p, &format!("{name}-all-removed"), context, 4);
    eku_set(p, name, context, None);
}

fn eku_misc(p: &mut Probe) {
    let (server, client, noeku, root) = (p.load("server"), p.load("client"), p.load("noeku"), p.load("root"));
    eku_show(p, "server-flags6", server, 6);
    eku_show(p, "server-flags1", server, 1);
    eku_show(p, "server-flags16", server, 0x10);
    let junk = p.put(&[1, 2, 3]);
    // CRYPT_DATA_BLOB: cbData then pbData (a pointer, aligned).
    let blob = if p.ptr() == 8 { p.put(&[3u64.to_le_bytes(), u64::from(junk).to_le_bytes()].concat()) } else { p.pointers(&[3, junk]) };
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(noeku), 9, 0, u64::from(blob)]);
    p.say(format!("eku-junk set ret={ok}"));
    eku_all(p, "noeku-junk", noeku);
    p.call("CertSetCertificateContextProperty", &[u64::from(noeku), 9, 0, 0]);
    valid_usages(p, "none", &[]);
    valid_usages(p, "server", &[server]);
    valid_usages(p, "noeku", &[noeku]);
    valid_usages(p, "root", &[root]);
    valid_usages(p, "server-client", &[server, client]);
    valid_usages(p, "server-noeku", &[server, noeku]);
    valid_usages(p, "noeku-root", &[noeku, root]);
    eku_set(p, "noeku", noeku, Some(&[EMAIL]));
    valid_usages(p, "noeku-prop-email", &[noeku]);
    valid_usages(p, "server-noeku-prop-email", &[server, noeku]);
    eku_set(p, "noeku", noeku, Some(&[]));
    valid_usages(p, "noeku-prop-empty", &[noeku]);
    eku_set(p, "noeku", noeku, None);
}

/// What OTW leaves out of a line: whether a decoded block's short buffer
/// was written to (Windows writes into it; what is not measured).
fn comparable(line: &str) -> String {
    let decoded_short = line.starts_with("eku ") && line.contains(" short ") && !line.contains(" flags=0x0 ") && !line.contains(" flags=0x6 ");
    match line.split_once(" untouched=") {
        Some((head, _)) if decoded_short => head.to_string(),
        _ => line.to_string(),
    }
}

fn replay(kept: &str, wide: bool) {
    let mut p = Probe::new(wide);
    let pointer = p.ptr();
    p.say(format!("r1685 ptr={pointer} enhkeyusage={}", 2 * pointer));
    for name in ["server", "noeku", "root"] {
        eku_cases(&mut p, name);
    }
    eku_misc(&mut p);
    let expected: Vec<String> = kept.lines().take_while(|l| !l.starts_with("store ")).map(comparable).collect();
    let ours: Vec<String> = p.lines.iter().map(|l| comparable(l)).collect();
    assert_eq!(expected.len(), ours.len(), "{}-bit: as many lines", pointer * 8);
    for (index, (ours, windows)) in ours.iter().zip(&expected).enumerate() {
        assert_eq!(ours, windows, "{}-bit, line {}", pointer * 8, index + 1);
    }
}

#[test]
fn enhanced_key_usages_are_what_windows_answered_for_64_bit_programs() {
    replay(X64, true);
}

#[test]
fn enhanced_key_usages_are_what_windows_answered_for_32_bit_programs() {
    replay(X86, false);
}

/// The store lines' locations and names.
fn location(name: &str) -> u32 {
    match name {
        "user" => 1,
        "machine" => 2,
        "service" => 4,
        "users" => 6,
        "user-gp" => 7,
        "machine-gp" => 8,
        "machine-ent" => 9,
        _ => panic!("location {name}"),
    }
}

#[test]
fn system_stores_open_where_windows_has_them() {
    // r1685's store lines: each location and name a browser's scan opens,
    // read-only and existing only, through the registry provider and the
    // system one. Windows' ROOT has its 535 or 554 roots, OTW's its own:
    // a ROOT that has some is "roots" on both sides; the other stores
    // (Windows' CA and AuthRoot hold some of Microsoft's) are compared
    // for being there.
    let kept: Vec<&str> = X64.lines().filter(|l| l.starts_with("store ")).collect();
    assert_eq!(kept.len(), 84);
    let mut p = Probe::new(true);
    for line in kept {
        let value = |key: &str| line.split(' ').find_map(|f| f.strip_prefix(key)).unwrap().to_string();
        let provider = if value("prov=") == "system" { 10 } else { 13 };
        let name = value("name=");
        let flags = location(&value("loc=")) << 16 | 0x4000 | 0x8000;
        let text = p.put(&super::super::testing::wide(&name));
        p.dead();
        let store = p.call("CertOpenStore", &[provider, 0, 0, u64::from(flags), u64::from(text)]) as u32;
        let last = if store == 0 { p.error() } else { 0 };
        let count = if store == 0 {
            -1
        } else {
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
        let root = name == "ROOT";
        let shown = |count: i32| match count {
            n if n > 0 && root => "roots".to_string(),
            n if n >= 0 && !root => "open".to_string(),
            n => n.to_string(),
        };
        let ours = format!("ret={} last=0x{last:x} count={}", (store != 0) as u32, shown(count));
        let windows = format!("ret={} last={} count={}", value("ret="), value("last="), shown(value("count=").parse().unwrap()));
        assert_eq!(ours, windows, "{line}");
        if store != 0 {
            p.call("CertCloseStore", &[u64::from(store), 0]);
        }
    }
}

#[test]
fn a_root_of_the_root_store_is_good_for_tls_as_windows_gives_isrg_root_x1() {
    // r1685: ISRG Root X1 in Windows' ROOT store has the usage property
    // client and server authentication (no extension): flags 0 and the
    // property's give them, the extension's none. OTW's ROOT gives each
    // of Mozilla's roots the same (#1685); a context of the same bytes
    // made elsewhere has no property.
    let isrg_lines: Vec<String> = {
        let mut out = Vec::new();
        let mut lines = X64.lines().peekable();
        while let Some(line) = lines.next() {
            if line.starts_with("eku user-system-isrg ") {
                out.push(line.to_string());
                if line.contains(" big ret=1") {
                    if let Some(tail) = lines.next_if(|l| l.starts_with("eku tail")) {
                        out.push(tail.to_string());
                    }
                }
            }
        }
        out
    };
    assert_eq!(isrg_lines.len(), 13);
    let mut p = Probe::new(true);
    let name = p.put(&super::super::testing::wide("ROOT"));
    let store = p.call("CertOpenSystemStoreW", &[0, u64::from(name)]) as u32;
    let subject = p.put(&super::super::testing::wide("ISRG Root X1"));
    let root = p.call("CertFindCertificateInStore", &[u64::from(store), 1, 0, 0x8_0007, u64::from(subject), 0]) as u32;
    assert_ne!(root, 0);
    eku_all(&mut p, "user-system-isrg", root);
    eku_property(&mut p, " prop", root);
    let mut expected = isrg_lines;
    expected.push(" prop 22 301406082b0601050507030206082b06010505070301".to_string());
    let ours: Vec<String> = p.lines.iter().map(|l| comparable(l)).collect();
    assert_eq!(ours, expected.iter().map(|l| comparable(l)).collect::<Vec<_>>());
    // The same bytes in a store of their own: no property, good for all.
    let der = crate::win32::trust::public_roots::mozilla()
        .into_iter()
        .find(|c| crate::win32::trust::pkcs7::Certificate::parse(c).is_some_and(|c| crate::win32::trust::pkcs7::simple_display(c.subject) == "ISRG Root X1"))
        .unwrap();
    let at = p.put(der);
    let alone = p.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32;
    p.lines.clear();
    eku_show(&mut p, "alone", alone, 0);
    assert_eq!(p.lines[0], "eku alone flags=0x0 query ret=1 size=16 last=0x80092004");
}
