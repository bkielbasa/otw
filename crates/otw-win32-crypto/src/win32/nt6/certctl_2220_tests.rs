//! `scripts/windows-oracle/cert2220.c`'s calls made again (#2220) and its
//! lines compared with what Windows printed (testdata/cert2220-windows.txt
//! and, round b, cert2220b-windows.txt; Server 2025 x64, the others the
//! same but for what `same` leaves out), for 32- and 64-bit programs.
//!
//! Left out: the stores OTW does not open (a file's, a file name's, a
//! serialized store's, a PKCS #7's) and the CRL lines (OTW keeps no
//! CRLs). Not compared, as
//! Windows' answers differ from run to run: whether a change through the
//! watching handle sets its event, the events right after a resync, what
//! a store that reads itself anew counted before it was asked to, the
//! event of the last store's closing, and the last errors three
//! successes leave.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{x64, x86, Sparse};
use crate::win32::{registry, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/cert2220-windows.txt");
const WINDOWS_B: &str = include_str!("testdata/cert2220b-windows.txt");
const CERTS: [&[u8]; 8] = [
    include_bytes!("testdata/chain1610/ca.der"),
    include_bytes!("testdata/chain1610/client.der"),
    include_bytes!("testdata/chain1610/server.der"),
    include_bytes!("testdata/chain1610/self.der"),
    include_bytes!("testdata/chain1610/root.der"),
    include_bytes!("testdata/chain1610/xca.der"),
    include_bytes!("testdata/chain1610/xroot.der"),
    include_bytes!("testdata/chain1610/xserver.der"),
];
const MEMORY: u64 = 2;
const REG: u64 = 4;
const SYSTEM_W: u64 = 10;
const COLLECTION: u64 = 11;
const SYSTEM_REGISTRY_W: u64 = 13;
const PHYSICAL_W: u64 = 14;
const CURRENT_USER: u64 = 0x1_0000;
const READ_ONLY: u64 = 0x8000;
const OPEN_EXISTING: u64 = 0x4000;
const DELETE: u64 = 0x10;
const ALWAYS: u64 = 4;
const NAME: u32 = 0x4000;
const EVENT: u32 = 0x4100;
const OUT: u32 = 0x4200;
const DER: u32 = 0x5000;
const STORE: &str = "OTW2220";
const STORE_KEY: &str = "HKEY_CURRENT_USER\\Software\\Microsoft\\SystemCertificates\\OTW2220";
const CLEAN: &str = "ctl cleanup: the store's key is gone; key sets left 0";

struct Process {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

fn yes(ok: bool) -> &'static str {
    if ok { "yes" } else { "no" }
}

impl Process {
    fn new((ctx, m): (ApiContext, Sparse)) -> Self {
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m, lines: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn win32(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        crate::win32::nt6::win32(&self.ctx, &mut self.m, dll, name, args)
    }

    fn text(&mut self, text: &str) -> u64 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME, &units).unwrap();
        u64::from(NAME)
    }

    /// CertOpenStore of a provider that takes a name; the last error.
    fn open(&mut self, provider: u64, flags: u64, name: &str) -> (u64, u32) {
        let name = self.text(name);
        self.ctx.shared.borrow_mut().last_error = 0;
        let store = self.call("CertOpenStore", &[provider, 0, 0, flags, name]);
        (store, self.ctx.shared.borrow().last_error)
    }

    fn own(&mut self, provider: u64, flags: u64) -> u64 {
        self.open(provider, CURRENT_USER | flags, STORE).0
    }

    fn memory(&mut self) -> u64 {
        self.call("CertOpenStore", &[MEMORY, 1, 0, 0, 0])
    }

    fn collection(&mut self, of: &[u64]) -> u64 {
        let store = self.call("CertOpenStore", &[COLLECTION, 0, 0, 0, 0]);
        for &sibling in of {
            assert_eq!(self.call("CertAddStoreToCollection", &[store, sibling, 0, 0]), 1);
        }
        store
    }

    fn close(&mut self, store: u64) -> u64 {
        self.call("CertCloseStore", &[store, 0])
    }

    /// An auto-reset event, as the probe's.
    fn event(&mut self) -> u32 {
        self.win32("KERNEL32.dll", "CreateEventW", &[0, 0, 0, 0])
    }

    fn state(&mut self, event: u32) -> &'static str {
        registry::notify::drain();
        if self.win32("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0 { "set" } else { "unset" }
    }

    fn add(&mut self, store: u64, der: &[u8], disposition: u64) -> bool {
        self.m.write_bytes(DER, der).unwrap();
        self.call("CertAddEncodedCertificateToStore", &[store, 1, u64::from(DER), der.len() as u64, disposition, 0]) == 1
    }

    /// Delete the first certificate `store` lists.
    fn delete_first(&mut self, store: u64) -> bool {
        let found = self.call("CertEnumCertificatesInStore", &[store, 0]);
        found != 0 && self.call("CertDeleteCertificateFromStore", &[found]) == 1
    }

    fn count(&mut self, store: u64) -> usize {
        let mut n = 0;
        let mut previous = 0;
        loop {
            previous = self.call("CertEnumCertificatesInStore", &[store, previous]);
            if previous == 0 {
                return n;
            }
            n += 1;
        }
    }

    /// CertControlStore, the event (if any) at EVENT: TRUE or FALSE, and
    /// the last error.
    fn ask(&mut self, store: u64, flags: u64, code: u64, event: Option<u32>) -> (u64, u32) {
        if let Some(event) = event {
            self.m.write_ptr(EVENT, u64::from(event)).unwrap();
        }
        self.ctx.shared.borrow_mut().last_error = 0;
        let r = self.call("CertControlStore", &[store, flags, code, if event.is_some() { u64::from(EVENT) } else { 0 }]);
        (r, self.ctx.shared.borrow().last_error)
    }

    /// The probe's `control`.
    fn control(&mut self, what: &str, store: u64, flags: u64, code: u64, event: Option<u32>) {
        let (r, error) = self.ask(store, flags, code, event);
        let null = if event.is_some() { "" } else { " null" };
        self.lines.push(format!("ctl {what} code {code} flags {flags}{null}: ret {r} err {error:08x}"));
    }

    /// The probe's `brief`.
    fn brief(&mut self, what: &str, store: u64) {
        let e = self.event();
        self.control(what, store, 0, 2, Some(e));
        let state = self.state(e);
        self.lines.push(format!("ctl {what} event after notify: {state}"));
        for (flags, code, event) in [(0, 1, Some(e)), (0, 1, None), (0, 3, None), (1, 3, None), (0, 4, None), (0, 5, Some(e)), (0, 7, None), (0, 0, None)] {
            self.control(what, store, flags, code, event);
        }
    }

    /// A key of the program's, as RegCreateKeyExW opens it.
    fn key(&mut self, path: &str) -> u32 {
        let name = self.text(path) as u32;
        assert_eq!(self.win32("ADVAPI32.dll", "RegCreateKeyExW", &[0x8000_0001, name, 0, 0, 0, 0xF003F, 0, OUT, 0]), 0);
        self.m.read_u32(OUT).unwrap()
    }

    /// The probe's `kinds`, the stores OTW opens.
    fn kinds(&mut self) {
        let cert = CERTS[0];
        self.lines.push("ctl kinds: made a certificate yes".into());
        let memory = self.memory();
        self.add(memory, cert, ALWAYS);
        let count = self.count(memory);
        self.lines.push(format!("ctl memory opened yes; count {count}"));
        self.brief("memory", memory);
        for (what, provider, name) in [("system registry CA", SYSTEM_REGISTRY_W, "CA"), ("physical CA .Default", PHYSICAL_W, "CA\\.Default")] {
            let store = self.open(provider, CURRENT_USER | READ_ONLY, name).0;
            self.lines.push(format!("ctl {what} opened {}", yes(store != 0)));
            self.brief(what, store);
            self.close(store);
        }
        let (store, error) = self.open(PHYSICAL_W, CURRENT_USER | READ_ONLY, "CA\\.NoSuch");
        self.lines.push(format!("ctl physical CA .NoSuch opened {} err {error:08x}", yes(store != 0)));
        // CERT_STORE_PROV_REG: a store kept in a key of the program's.
        let (key, key2) = (self.key("Software\\OTW2220Probe\\Store"), self.key("Software\\OTW2220Probe\\Store"));
        let what = "registry key";
        let reg = self.call("CertOpenStore", &[REG, 0, 0, 0, u64::from(key)]);
        let count = self.count(reg);
        self.lines.push(format!("ctl {what} opened {}; count {count}", yes(reg != 0)));
        self.brief(what, reg);
        let reg2 = self.call("CertOpenStore", &[REG, 0, 0, 0, u64::from(key2)]);
        let e = self.event();
        self.control(what, reg, 0, 2, Some(e));
        let added = self.add(reg2, cert, ALWAYS);
        let (state, count) = (self.state(e), self.count(reg));
        self.lines.push(format!("ctl {what}: added through another store of the key {}; event {state}; count before resync {count}", yes(added)));
        self.control(what, reg, 0, 1, Some(e));
        let count = self.count(reg);
        self.lines.push(format!("ctl {what}: count after resync {count}"));
        let folder = format!("{}\\Certificates", registry::handle_path(key).unwrap().join("\\"));
        let there = if registry::key_exists(&folder) { "is there" } else { "is not there" };
        self.lines.push(format!("ctl {what}: its Certificates key {there}, subkeys {}", registry::subkeys(&folder).len()));
        self.close(reg2);
        self.close(reg);
        self.close(memory);
    }

    /// The probe's `chromium`.
    fn chromium(&mut self) {
        let locations = [(0x1_0000, "current user"), (0x2_0000, "local machine"), (0x7_0000, "user group policy"), (0x8_0000, "machine group policy"), (0x9_0000, "enterprise")];
        for name in ["ROOT", "CA", "TrustedPeople", "Disallowed"] {
            let collection = self.collection(&[]);
            let e = self.event();
            for (flag, location) in locations {
                let what = format!("chromium {name} of {location}");
                let (store, error) = self.open(SYSTEM_REGISTRY_W, flag | OPEN_EXISTING | READ_ONLY, name);
                if store == 0 {
                    self.lines.push(format!("ctl {what} opened no err {error:08x}"));
                    continue;
                }
                let added = self.call("CertAddStoreToCollection", &[collection, store, 0, 0]) == 1;
                self.lines.push(format!("ctl {what} opened yes; added to the collection {}", yes(added)));
                self.control(&what, store, 0, 2, Some(e));
                self.control(&what, store, 0, 5, Some(e));
                let closed = self.close(store);
                self.lines.push(format!("ctl {what} closed {closed}"));
            }
            let what = format!("chromium {name} collection");
            self.control(&what, collection, 0, 2, Some(e));
            let state = self.state(e);
            self.lines.push(format!("ctl {what} event after notify: {state}"));
            for (code, event) in [(4, None), (1, Some(e)), (3, None), (5, Some(e))] {
                self.control(&what, collection, 0, code, event);
            }
            self.close(collection);
        }
    }
}

/// The probe's store, its collection and their events.
struct Own {
    a: u64,
    b: u64,
    collection: u64,
    ev: u32,
    evc: u32,
}

impl Process {
    fn resync_both(&mut self, o: &Own) {
        self.control("own", o.a, 0, 1, Some(o.ev));
        self.control("own collection", o.collection, 0, 1, Some(o.evc));
    }

    /// The probe's `events_and_counts`.
    fn events_and_counts(&mut self, o: &Own, what: &str) {
        let (first, second) = (self.state(o.ev), self.state(o.evc));
        let (a, collection, b) = (self.count(o.a), self.count(o.collection), self.count(o.b));
        self.lines.push(format!("ctl own: {what}: the store's event {first}, the collection's {second}; before resync: store {a}, collection {collection}, the changer {b}"));
        self.resync_both(o);
        let (a, collection) = (self.count(o.a), self.count(o.collection));
        let (first, second) = (self.state(o.ev), self.state(o.evc));
        self.lines.push(format!("ctl own: {what}: after resync: store {a}, collection {collection}; events {first}, {second}"));
    }

    /// The probe's `registry_step`: `change` is the registry written by
    /// hand.
    fn registry_step(&mut self, o: &Own, what: &str, change: impl FnOnce()) {
        change();
        let (first, second) = (self.state(o.ev), self.state(o.evc));
        let a = self.count(o.a);
        self.lines.push(format!("ctl registry {what}: done yes; the store's event {first}, the collection's {second}; before resync: store {a}"));
        self.ask(o.a, 0, 1, Some(o.ev));
        self.ask(o.collection, 0, 1, Some(o.evc));
        let (a, collection) = (self.count(o.a), self.count(o.collection));
        self.lines.push(format!("ctl registry {what}: after resync: store {a}, collection {collection}"));
    }

    /// The probe's store in a collection, as Chromium has its stores: a
    /// system registry store added and closed.
    fn collected(&mut self) -> (u64, u32) {
        let (store, error) = self.open(SYSTEM_REGISTRY_W, CURRENT_USER | OPEN_EXISTING | READ_ONLY, STORE);
        let collection = self.collection(&[store]);
        assert_eq!(self.close(store), 1);
        (collection, error)
    }

    /// The probe's `own`, without its CRL (`there`: the other process).
    fn own_store(&mut self, there: &mut Process) {
        let [c1, c2, c3, child] = [CERTS[1], CERTS[2], CERTS[3], CERTS[4]];
        let (a, b) = (self.own(SYSTEM_W, 0), self.own(SYSTEM_W, 0));
        self.lines.push(format!("ctl own: made certificates yes; opened {}", yes(a != 0 && b != 0)));
        let (collection, error) = self.collected();
        self.lines.push(format!("ctl own: the system registry store opened yes err {error:08x}"));
        self.lines.push("ctl own: added to a collection yes; closed 1".into());
        let o = Own { a, b, collection, ev: self.event(), evc: self.event() };
        self.control("own", o.a, 0, 2, Some(o.ev));
        self.control("own collection", o.collection, 0, 2, Some(o.evc));
        let (first, second, n, m) = (self.state(o.ev), self.state(o.evc), self.count(o.a), self.count(o.collection));
        self.lines.push(format!("ctl own: before a change: events {first}, {second}; store {n}, collection {m}"));

        let ok = self.add(o.b, c1, ALWAYS);
        self.lines.push(format!("ctl own: added through another handle {}", yes(ok)));
        self.events_and_counts(&o, "added through another handle");
        let ok = self.add(o.a, c2, ALWAYS);
        self.lines.push(format!("ctl own: added through the watching handle {}", yes(ok)));
        self.events_and_counts(&o, "added through the watching handle");
        let ok = self.delete_first(o.b);
        self.lines.push(format!("ctl own: deleted through another handle {}", yes(ok)));
        self.events_and_counts(&o, "deleted through another handle");
        // The same certificate added again: the key holds it already.
        self.ctx.shared.borrow_mut().last_error = 0;
        let ok = self.add(o.b, c2, 1);
        let error = self.ctx.shared.borrow().last_error;
        self.lines.push(format!("ctl own: added again as new {} err {error:08x}", yes(ok)));
        let (first, second) = (self.state(o.ev), self.state(o.evc));
        self.lines.push(format!("ctl own: nothing changed: events {first}, {second}"));
        // Another process.
        let theirs = there.own(SYSTEM_W, 0);
        let ok = there.add(theirs, child, ALWAYS);
        there.close(theirs);
        self.lines.push(format!("ctl process: added there {}; key sets left there 0", yes(ok)));
        self.events_and_counts(&o, "added by another process");

        // The registry written by hand.
        let folder = format!("{STORE_KEY}\\Certificates");
        let name = registry::subkeys(&folder).first().cloned().unwrap_or_default();
        let blob = registry::query(&format!("{folder}\\{name}"), "Blob").map(|(_, blob)| blob);
        self.lines.push(format!(
            "ctl registry: the store's key {}, a certificate's Blob read {}, its name {} characters",
            if registry::key_exists(STORE_KEY) { "is there" } else { "is not there" },
            yes(blob.is_some()),
            name.len()
        ));
        let blob = blob.unwrap();
        let certificate = format!("{folder}\\{name}");
        self.registry_step(&o, "a certificate's key deleted", || registry::delete_key(&certificate));
        self.registry_step(&o, "a certificate's key made, empty", || registry::create_key(&certificate));
        self.registry_step(&o, "its Blob set", || registry::set(&certificate, "Blob", 3, &blob));
        self.registry_step(&o, "its Blob set to the same", || registry::set(&certificate, "Blob", 3, &blob));
        for part in ["CRLs", "CTLs"] {
            let key = format!("{STORE_KEY}\\{part}\\{name}");
            self.registry_step(&o, &format!("a key made under {part}"), || registry::create_key(&key));
            self.registry_step(&o, &format!("the key under {part} deleted"), || registry::delete_key(&key));
        }
        self.registry_step(&o, "a value set on the store's key", || registry::set(STORE_KEY, "probe", 4, &[1, 0, 0, 0]));
        self.registry_step(&o, "the value deleted", || registry::delete_value(STORE_KEY, "probe"));
        let other = format!("{STORE_KEY}\\Other");
        self.registry_step(&o, "a key of another name made in the store's key", || registry::create_key(&other));
        self.registry_step(&o, "that key deleted", || registry::delete_key(&other));
        self.registry_step(&o, "a value set in a key that is no store's", || registry::set("HKEY_CURRENT_USER\\Software\\OTW2220Probe", "probe", 4, &[1, 0, 0, 0]));

        // CERT_STORE_CTRL_AUTO_RESYNC: a handle that asked, and one that did not.
        let a2 = self.own(SYSTEM_W, 0);
        let collection2 = self.collected().0;
        self.control("auto", a2, 0, 4, None);
        self.control("auto collection", collection2, 0, 4, None);
        let before = self.count(a2);
        let ok = self.add(o.b, c3, ALWAYS);
        let after = self.count(a2);
        self.lines.push(format!("ctl auto: added through another handle {}; the handle that asked counts {} more", yes(ok), after - before));
        let same = self.count(collection2) == self.count(a2);
        self.lines.push(format!("ctl auto: the collection that asked counts {} the store", if same { "as" } else { "less than" }));
        let less = self.count(a2) - self.count(o.a);
        let state = self.state(o.ev);
        self.lines.push(format!("ctl auto: the handle that did not ask counts {less} less; its event {state}"));
        self.state(o.evc);
        self.resync_both(&o);
        self.close(a2);
        self.close(collection2);

        // The collection closed, then the store deleted while a handle is open.
        // (The probe's printf read each event before its closing: MSVC
        // evaluates the arguments right to left.)
        let state = self.state(o.evc);
        let closed = self.close(o.collection);
        self.lines.push(format!("ctl own: the collection closed {closed}; its event {state}"));
        self.close(o.b);
        let (deleted, error) = self.open(SYSTEM_W, CURRENT_USER | DELETE, STORE);
        let (state, count) = (self.state(o.ev), self.count(o.a));
        self.lines.push(format!("ctl own: deleted while open: ret {} err {error:08x}; the store's event {state}; count {count}", if deleted != 0 { "a store" } else { "none" }));
        self.control("own", o.a, 0, 1, Some(o.ev));
        let count = self.count(o.a);
        self.lines.push(format!("ctl own: deleted while open: count after resync {count}"));
        let state = self.state(o.ev);
        let closed = self.close(o.a);
        self.lines.push(format!("ctl own: the store closed {closed}; its event {state}"));
    }

    /// The probe's `collections`.
    fn collections(&mut self) {
        let (cert, second) = (CERTS[5], CERTS[6]);
        let m = self.memory();
        self.add(m, cert, ALWAYS);
        let c1 = self.collection(&[m]);
        let closed = self.close(m);
        let count = self.count(c1);
        self.lines.push(format!("ctl collection: a memory store added and closed {closed}; the collection counts {count}"));
        self.close(c1);

        let m2 = self.memory();
        let c2 = self.collection(&[m2]);
        self.add(m2, cert, ALWAYS);
        let count = self.count(c2);
        self.lines.push(format!("ctl collection: a certificate added to its store later: the collection counts {count}"));
        self.ctx.shared.borrow_mut().last_error = 0;
        let ok = self.add(c2, second, ALWAYS);
        let error = self.ctx.shared.borrow().last_error;
        let (n, m) = (self.count(m2), self.count(c2));
        self.lines.push(format!("ctl collection: added to the collection, its store not for adding: ret {} err {error:08x}; store {n}, collection {m}", u8::from(ok)));
        let ok = self.delete_first(m2);
        let count = self.count(c2);
        self.lines.push(format!("ctl collection: deleted from its store {}: the collection counts {count}", yes(ok)));
        self.add(m2, cert, ALWAYS);
        self.call("CertRemoveStoreFromCollection", &[c2, m2]);
        let (n, m) = (self.count(c2), self.count(m2));
        self.lines.push(format!("ctl collection: its store removed from it: the collection counts {n}, the store {m}"));
        self.close(c2);
        self.close(m2);

        let m3 = self.memory();
        let c3 = self.collection(&[]);
        // (CERT_PHYSICAL_STORE_ADD_ENABLE_FLAG.)
        self.call("CertAddStoreToCollection", &[c3, m3, 1, 0]);
        self.ctx.shared.borrow_mut().last_error = 0;
        let ok = self.add(c3, cert, ALWAYS);
        let error = self.ctx.shared.borrow().last_error;
        let (n, m) = (self.count(m3), self.count(c3));
        self.lines.push(format!("ctl collection: added to the collection, its store for adding: ret {} err {error:08x}; store {n}, collection {m}", u8::from(ok)));
        let ok = self.delete_first(c3);
        let (n, m) = (self.count(m3), self.count(c3));
        self.lines.push(format!("ctl collection: deleted through the collection {}: store {n}, collection {m}", yes(ok)));
        self.close(c3);
        self.close(m3);

        let m4 = self.memory();
        self.add(m4, cert, ALWAYS);
        let d = self.call("CertDuplicateStore", &[m4]);
        let closed = self.close(m4);
        let count = self.count(d);
        self.lines.push(format!("ctl duplicate: {}; the store closed once {closed}; the duplicate counts {count}", if d == m4 { "the same handle" } else { "another handle" }));
        self.ctx.shared.borrow_mut().last_error = 0;
        // (CERT_CLOSE_STORE_CHECK_FLAG.)
        let r = self.call("CertCloseStore", &[d, 2]);
        let error = self.ctx.shared.borrow().last_error;
        self.lines.push(format!("ctl duplicate: closed again, checked: ret {r} err {error:08x}"));
    }

    /// Round b.
    fn round_b(&mut self) {
        let [c1, c2, c3] = [CERTS[1], CERTS[2], CERTS[3]];
        let (e, e2) = (self.event(), self.event());
        let user = |p: &mut Process, provider: u64, name: &str| p.open(provider, CURRENT_USER | READ_ONLY, name).0;
        let leaf = user(self, SYSTEM_REGISTRY_W, "CA");
        self.control("b registry CA", leaf, 0, 2, Some(e));
        self.control("b registry CA", leaf, 0, 5, Some(e));
        self.control("b registry CA after a cancel", leaf, 0, 2, Some(e));
        self.control("b registry CA", leaf, 0, 5, Some(e));
        self.control("b registry CA auto after a cancel", leaf, 0, 4, None);
        let system = user(self, SYSTEM_W, "CA");
        self.control("b system CA", system, 0, 2, Some(e));
        self.control("b system CA", system, 0, 5, Some(e));
        self.control("b system CA after a cancel", system, 0, 2, Some(e));
        self.control("b system CA", system, 0, 5, Some(e));

        let fresh = user(self, SYSTEM_REGISTRY_W, "TrustedPeople");
        let c = self.collection(&[fresh]);
        self.control("b collection of a new registry store", c, 0, 2, Some(e));
        self.control("b collection of a new registry store, again", c, 0, 2, Some(e));
        self.control("b collection of a new registry store", c, 0, 5, Some(e));
        self.close(c);
        self.close(fresh);
        for (what, name, provider, leaf_first) in [
            ("b collection of a new store then a watched one", "Disallowed", SYSTEM_REGISTRY_W, Some(false)),
            ("b collection of a watched store then a new one", "ROOT", SYSTEM_REGISTRY_W, Some(true)),
            ("b collection of a new system store", "TrustedPublisher", SYSTEM_W, None),
        ] {
            let fresh = user(self, provider, name);
            let c = match leaf_first {
                Some(true) => self.collection(&[leaf, fresh]),
                Some(false) => self.collection(&[fresh, leaf]),
                None => self.collection(&[fresh]),
            };
            self.control(what, c, 0, 2, Some(e));
            self.control(what, c, 0, 5, Some(e));
            self.close(c);
            self.close(fresh);
        }
        let fresh = user(self, SYSTEM_W, "AuthRoot");
        self.control("b new system store auto", fresh, 0, 4, None);
        self.control("b system store after auto", fresh, 0, 2, Some(e));
        self.control("b system store after auto", fresh, 0, 5, Some(e));
        for store in [fresh, leaf, system] {
            self.close(store);
        }

        // The probe's own store: a cancelled request, then a change.
        let (a, b) = (self.own(SYSTEM_W, 0), self.own(SYSTEM_W, 0));
        self.control("b own", a, 0, 2, Some(e));
        self.control("b own", a, 0, 5, Some(e));
        self.add(b, c1, ALWAYS);
        let state = self.state(e);
        self.lines.push(format!("ctl b own: changed after a cancel: event {state}"));
        self.control("b own after a cancel and a change", a, 0, 2, Some(e));
        self.control("b own a second event", a, 0, 2, Some(e2));
        self.add(b, c2, ALWAYS);
        let (first, second) = (self.state(e), self.state(e2));
        self.lines.push(format!("ctl b own: changed with two events: {first}, {second}"));
        self.control("b own null after a change", a, 0, 2, None);
        self.control("b own resync null after a change", a, 0, 1, None);
        self.control("b own after those", a, 0, 2, Some(e));
        self.control("b own", a, 0, 5, Some(e));

        // AUTO_RESYNC, then an event beside it; after the store read anew.
        let s = self.own(SYSTEM_W, 0);
        self.control("b auto", s, 0, 4, None);
        self.control("b auto then an event", s, 0, 2, Some(e));
        let before = self.count(s);
        self.add(b, c3, ALWAYS);
        let state = self.state(e);
        self.lines.push(format!("ctl b auto: changed: event {state}"));
        let after = self.count(s);
        self.lines.push(format!("ctl b auto: counts {} more", after - before));
        self.control("b auto after it read anew", s, 0, 2, Some(e));
        self.control("b auto again", s, 0, 4, None);
        self.control("b auto", s, 0, 5, Some(e));
        self.close(s);
        self.closings(e, a);
        self.close(b);
        self.open(SYSTEM_W, CURRENT_USER | DELETE, STORE);
    }

    /// Round b's `closing` lines: one event for every closing, and each
    /// line's state read before its own closing (MSVC evaluates the
    /// printf's arguments right to left), so it says what the closing
    /// before it set (#2282).
    fn closings(&mut self, e: u32, a: u64) {
        let closing = |p: &mut Process, what: &str, store: u64| {
            let state = p.state(e);
            let closed = p.close(store);
            p.lines.push(format!("ctl b closing: {what}: closed {closed}; event {state}"));
        };
        let registry = |p: &mut Process| p.own(SYSTEM_REGISTRY_W, OPEN_EXISTING | READ_ONLY);

        let s = self.own(SYSTEM_W, 0);
        self.ask(s, 0, 2, Some(e));
        closing(self, "a system store, an event taken", s);
        let s = self.own(SYSTEM_W, 0);
        self.ask(s, 0, 1, Some(e));
        closing(self, "a system store, an event taken by a resync", s);
        let s = registry(self);
        self.ask(s, 0, 2, Some(e));
        closing(self, "a system registry store, an event taken", s);
        let s = registry(self);
        let c = self.collection(&[s]);
        self.ask(c, 0, 2, Some(e));
        closing(self, "a collection of an open registry store", c);
        closing(self, "then its store", s);
        let s = self.own(SYSTEM_W, 0);
        let c = self.collection(&[s]);
        self.ask(c, 0, 2, Some(e));
        closing(self, "a system store in a collection, the store first", s);
        closing(self, "then the collection", c);
        let s = self.own(SYSTEM_W, 0);
        self.ask(s, 0, 2, Some(e));
        self.ask(s, 0, 5, Some(e));
        closing(self, "a system store, its event cancelled", s);
        let s = self.call("CertDuplicateStore", &[a]);
        self.ask(a, 0, 2, Some(e));
        closing(self, "a duplicate of a watched store", s);
        closing(self, "then the store", a);
    }
}

/// A line without what differs from run to run on Windows.
fn same(line: &str) -> String {
    let cut = |line: &str, at: &str| line.split_once(at).map_or(line, |(before, _)| before).to_owned();
    if line.contains(": after resync: ") {
        cut(line, "; events ")
    } else if line.starts_with("ctl own: added through the watching handle: ") {
        line.replace("the store's event set", "the store's event ?").replace("the store's event unset", "the store's event ?")
    } else if line.starts_with("ctl registry key: added through another store") {
        cut(line, "; count before resync")
    } else if line.starts_with("ctl registry key code 1 flags 0:") || line.starts_with("ctl own: added again as new") {
        cut(line, " err ")
    } else if line.starts_with("ctl own: deleted while open: ret") {
        format!("{}{}", cut(line, " err "), line.split_once("; ").map_or("", |(_, after)| after))
    } else if line.starts_with("ctl own: the store closed") {
        cut(line, "; its event")
    } else {
        line.to_owned()
    }
}

/// Windows' lines without what OTW does not have.
fn theirs(output: &'static str) -> Vec<&'static str> {
    const NOT_OPENED: [&str; 7] = ["ctl empty file", "ctl file ", "ctl file name", "ctl serialized", "ctl collection of a serialized store", "ctl PKCS #7", "ctl kinds: saved as"];
    let lines: Vec<&str> = output.lines().filter(|l| !l.starts_with('#') && !l.starts_with("pointer size") && !NOT_OPENED.iter().any(|p| l.starts_with(p))).collect();
    // The CRL's lines, and the stores read anew between them.
    let crl = |l: &&str| l.starts_with("ctl crl");
    match (lines.iter().position(crl), lines.iter().rposition(crl)) {
        (Some(first), Some(last)) => lines[..first].iter().chain(&lines[last + 1..]).copied().collect(),
        _ => lines,
    }
}

fn compare(ours: &[String], theirs: &[&str], bits: u32) {
    for (index, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
        assert_eq!(same(ours), same(theirs), "line {index}, {bits}-bit");
    }
    assert_eq!(ours.len(), theirs.len());
}

#[test]
fn every_kind_of_store_and_chromiums_answer_as_on_windows() {
    for (pair, other, tag) in [(x86(), x64(), "cert2220-n"), (x64(), x86(), "cert2220-w")] {
        let _drive = crate::win32::crt::TestDir::drive(tag);
        let (mut p, mut there) = (Process::new(pair), Process::new(other));
        p.lines.push(CLEAN.into());
        p.kinds();
        p.chromium();
        p.own_store(&mut there);
        p.collections();
        p.lines.push(CLEAN.into());
        p.lines.push("done".into());
        compare(&p.lines, &theirs(WINDOWS), p.m.1 * 8);
    }
}

#[test]
fn a_watch_starts_and_ends_as_on_windows() {
    for (pair, tag) in [(x86(), "cert2220b-n"), (x64(), "cert2220b-w")] {
        let _drive = crate::win32::crt::TestDir::drive(tag);
        let mut p = Process::new(pair);
        p.lines.push(CLEAN.into());
        p.round_b();
        p.lines.push(CLEAN.into());
        p.lines.push("done".into());
        compare(&p.lines, &theirs(WINDOWS_B), p.m.1 * 8);
    }
}

/// What VS Code's Chromium does at start (#2220): each store added to a
/// collection and closed, the collection asked for its changes. Another
/// process's certificate sets the event, and the collection read anew
/// lists it.
#[test]
fn a_collection_of_closed_stores_is_watched_and_read_anew() {
    let _drive = crate::win32::crt::TestDir::drive("cert2220-chromium");
    let (mut chromium, mut installer) = (Process::new(x64()), Process::new(x86()));
    let theirs = installer.own(SYSTEM_W, 0);
    let collection = chromium.collected().0;
    let e = chromium.event();
    assert_eq!(chromium.ask(collection, 0, 2, Some(e)), (1, 0x8009_2004), "taken, not E_INVALIDARG");
    assert_eq!(chromium.state(e), "unset");
    assert!(installer.add(theirs, CERTS[0], ALWAYS));
    assert_eq!(chromium.state(e), "set");
    assert_eq!(chromium.count(collection), 0, "not read anew yet");
    assert_eq!(chromium.ask(collection, 0, 1, Some(e)).0, 1);
    assert_eq!(chromium.count(collection), 1);
    assert!(installer.delete_first(theirs));
    assert_eq!(chromium.state(e), "set");
    assert_eq!(chromium.ask(collection, 0, 1, None).0, 1);
    assert_eq!(chromium.count(collection), 0);
}

/// A store read anew keeps the certificates its key still holds as they
/// were: a context the program has of one is the one it is given again.
#[test]
fn a_resync_keeps_the_contexts_of_what_is_still_there() {
    let _drive = crate::win32::crt::TestDir::drive("cert2220-contexts");
    let mut p = Process::new(x64());
    let (a, b) = (p.own(SYSTEM_W, 0), p.own(SYSTEM_W, 0));
    assert!(p.add(a, CERTS[0], ALWAYS));
    let first = p.call("CertEnumCertificatesInStore", &[a, 0]);
    assert!(p.add(b, CERTS[1], ALWAYS));
    assert_eq!(p.ask(a, 0, 1, None).0, 1);
    assert_eq!(p.count(a), 2);
    assert_eq!(p.call("CertEnumCertificatesInStore", &[a, 0]), first);
}
