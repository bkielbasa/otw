//! CertControlStore (#2132) replayed against Windows' answers to
//! windows-oracle `vsc2132.c` (testdata/vsc2132-windows.txt's `cert`
//! lines, round b's `cert b` lines; x86 and x64 the same), for 32- and
//! 64-bit programs and a 64-bit program's event place above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{x64, x86, High, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/vsc2132-windows.txt");
const WINDOWS_B: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/vsc2132b-windows.txt");
const CA: &[u8] = include_bytes!("testdata/chain1610/ca.der");
const MEMORY: u64 = 2;
const SYSTEM_W: u64 = 10;
const SYSTEM_REGISTRY_W: u64 = 13;
const COLLECTION: u64 = 11;
const CURRENT_USER: u64 = 0x1_0000;
const LOCAL_MACHINE: u64 = 0x2_0000;
const MACHINE_GROUP_POLICY: u64 = 0x8_0000;
const ENTERPRISE: u64 = 0x9_0000;
const READ_ONLY: u64 = 0x8000;
const NAME: u32 = 0x4000;
const EVENT: u32 = 0x4100;
const DER: u32 = 0x5000;

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new((ctx, m): (ApiContext, Sparse)) -> Self {
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::nt6::win32(&self.ctx, &mut self.m, "KERNEL32.dll", name, args)
    }

    fn system(&mut self, provider: u64, flags: u64, name: &str) -> u64 {
        let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME, &units).unwrap();
        self.call("CertOpenStore", &[provider, 0, 0, flags, u64::from(NAME)])
    }

    fn collection(&mut self, of: &[u64]) -> u64 {
        let store = self.call("CertOpenStore", &[COLLECTION, 0, 0, 0, 0]);
        for &sibling in of {
            assert_eq!(self.call("CertAddStoreToCollection", &[store, sibling, 0, 0]), 1);
        }
        store
    }

    fn event(&mut self) -> u32 {
        self.kernel32("CreateEventW", &[0, 0, 0, 0])
    }

    /// As a program's call starts, the events due are set first (`kernel32`
    /// goes past where `ApiContext::call` does it): a change made while
    /// another test's thread held the system's objects leaves its event to
    /// the next call (#2470).
    fn waited(&mut self, event: u32) -> &'static str {
        crate::win32::registry::notify::drain();
        if self.kernel32("WaitForSingleObject", &[event, 0]) == 0 { "set" } else { "unset" }
    }

    /// The probe's `control`: the event (if any) at EVENT.
    fn control(&mut self, what: &str, store: u64, flags: u64, code: u64, event: Option<u32>) -> String {
        if let Some(event) = event {
            self.m.write_ptr(EVENT, u64::from(event)).unwrap();
        }
        self.ctx.shared.borrow_mut().last_error = 0;
        let r = self.call("CertControlStore", &[store, flags, code, if event.is_some() { u64::from(EVENT) } else { 0 }]);
        let null = if event.is_some() { "" } else { " null" };
        format!("cert {what} code {code} flags {flags}{null}: ret {r} err {:08x}", self.ctx.shared.borrow().last_error)
    }

    /// The probe's `each_code`.
    fn each_code(&mut self, what: &str, store: u64, e: u32, out: &mut Vec<String>) {
        out.push(self.control(what, store, 0, 2, Some(e)));
        out.push(format!("cert {what} event after notify: {}", self.waited(e)));
        for (flags, code, event) in [(0, 2, Some(e)), (0, 2, None), (0, 1, Some(e)), (0, 1, None), (0, 5, Some(e)), (0, 5, Some(e)), (0, 5, None), (0, 3, None), (1, 3, None), (0, 4, None), (0, 2, None), (0, 7, None), (0, 99, None), (0x80, 1, None)] {
            out.push(self.control(what, store, flags, code, event));
        }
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
}

fn round_a(p: &mut Process) -> Vec<String> {
    let mut out = Vec::new();
    let e = p.event();
    let memory = p.call("CertOpenStore", &[MEMORY, 1, 0, 0, 0]);
    p.each_code("memory", memory, e, &mut out);
    let root = p.system(SYSTEM_W, CURRENT_USER, "ROOT");
    p.each_code("current user ROOT", root, e, &mut out);
    let ca = p.system(SYSTEM_W, LOCAL_MACHINE | READ_ONLY, "CA");
    p.each_code("local machine CA", ca, e, &mut out);
    let gp = p.system(SYSTEM_W, MACHINE_GROUP_POLICY | READ_ONLY, "ROOT");
    out.push(format!("cert group policy ROOT opened {}", if gp != 0 { "yes" } else { "no" }));
    p.each_code("group policy ROOT", gp, e, &mut out);
    let enterprise = p.system(SYSTEM_W, ENTERPRISE | READ_ONLY, "ROOT");
    out.push(format!("cert enterprise ROOT opened {}", if enterprise != 0 { "yes" } else { "no" }));
    let units: Vec<u8> = "CA".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    p.m.write_bytes(NAME, &units).unwrap();
    let system_ca = p.call("CertOpenSystemStoreW", &[0, u64::from(NAME)]);
    p.each_code("CertOpenSystemStore CA", system_ca, e, &mut out);
    let empty = p.collection(&[]);
    p.each_code("empty collection", empty, e, &mut out);
    let with_memory = p.collection(&[memory]);
    p.each_code("collection of a memory store", with_memory, e, &mut out);
    let systems = p.collection(&[root, ca, gp]);
    p.each_code("collection of system stores", systems, e, &mut out);
    let mixed = p.collection(&[root, memory]);
    p.each_code("collection of a system and a memory store", mixed, e, &mut out);
    // A change through another handle of a store of the probe's own.
    let a = p.system(SYSTEM_W, CURRENT_USER, "OTW2132");
    let b = p.system(SYSTEM_W, CURRENT_USER, "OTW2132");
    let ev = p.event();
    out.push(p.control("own", a, 0, 2, Some(ev)));
    let before = p.waited(ev);
    out.push(format!("cert own: made a certificate yes; before a change {before}; count {}", p.count(a)));
    p.m.write_bytes(DER, CA).unwrap();
    let added = p.call("CertAddEncodedCertificateToStore", &[b, 1, u64::from(DER), CA.len() as u64, 4, 0]) == 1;
    let event = p.waited(ev);
    out.push(format!("cert own: added through the other handle {}; event {event}; count before resync {}", if added { "yes" } else { "no" }, p.count(a)));
    out.push(p.control("own", a, 0, 1, Some(ev)));
    let count = p.count(a);
    out.push(format!("cert own: count after resync {count}; event {}", p.waited(ev)));
    let found = p.call("CertEnumCertificatesInStore", &[b, 0]);
    assert_eq!(p.call("CertDeleteCertificateFromStore", &[found]), 1);
    out.push(format!("cert own: deleted through the other handle; event {}", if p.waited(ev) == "set" { "set (re-armed by the resync)" } else { "unset" }));
    out.push(p.control("own", a, 0, 2, Some(ev)));
    out.push(p.control("own", a, 0, 5, Some(ev)));
    p.call("CertAddEncodedCertificateToStore", &[b, 1, u64::from(DER), CA.len() as u64, 4, 0]);
    out.push(format!("cert own: added after cancel; event {}", p.waited(ev)));
    out.push(p.control("own", a, 0, 2, Some(ev)));
    p.call("CertCloseStore", &[a, 0]);
    out.push(format!("cert own: notify then the store closed; event {}", p.waited(ev)));
    p.call("CertCloseStore", &[b, 0]);
    out
}

#[test]
fn cert_control_store_answers_as_on_windows() {
    for (pair, tag) in [(x86(), "certctl-a-n"), (x64(), "certctl-a-w")] {
        let _drive = crate::win32::crt::TestDir::drive(tag);
        let mut p = Process::new(pair);
        let ours = round_a(&mut p);
        let theirs: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("cert ")).collect();
        for (ours, theirs) in ours.iter().zip(&theirs) {
            assert_eq!(ours, theirs, "{}-bit", p.m.1 * 8);
        }
        assert_eq!(ours.len(), theirs.len());
    }
}

#[test]
fn events_codes_and_stores_answer_as_on_windows() {
    for (pair, tag) in [(x86(), "certctl-b-n"), (x64(), "certctl-b-w")] {
        let _drive = crate::win32::crt::TestDir::drive(tag);
        let mut p = Process::new(pair);
        let mut ours = Vec::new();
        let e = p.event();
        let root = p.system(SYSTEM_W, CURRENT_USER, "ROOT");
        ours.push(p.control("b ROOT", root, 0, 0, None));
        ours.push(p.control("b ROOT", root, 0, 6, None));
        ours.push(p.control("b ROOT", root, 0, 2, Some(e)));
        ours.push(p.control("b ROOT again", root, 0, 2, Some(e)));
        let e2 = p.event();
        ours.push(p.control("b ROOT another event", root, 0, 2, Some(e2)));
        ours.push(p.control("b ROOT cancel the first", root, 0, 5, Some(e)));
        ours.push(p.control("b ROOT cancel one never given", root, 0, 5, Some(e)));
        ours.push(p.control("b ROOT a made-up event", root, 0, 2, Some(0x1234_5678)));
        ours.push(p.control("b ROOT a null event", root, 0, 2, Some(0)));
        ours.push(p.control("b ROOT flags 1 notify", root, 1, 2, Some(e2)));
        let inner = p.collection(&[root]);
        let nested = p.collection(&[inner]);
        ours.push(p.control("b collection of a collection of ROOT", nested, 0, 2, Some(e)));
        let read_only = p.system(SYSTEM_W, CURRENT_USER | READ_ONLY, "CA");
        ours.push(p.control("b read-only CA", read_only, 0, 2, Some(e)));
        ours.push(p.control("b read-only CA", read_only, 0, 3, None));
        let my = p.system(SYSTEM_W, CURRENT_USER, "MY");
        ours.push(p.control("b MY", my, 0, 2, Some(e)));
        let registry = p.system(SYSTEM_REGISTRY_W, CURRENT_USER, "CA");
        ours.push(p.control("b system registry CA", registry, 0, 2, Some(e)));
        let theirs: Vec<&str> = WINDOWS_B.lines().filter(|l| l.starts_with("cert b")).collect();
        assert_eq!(ours, theirs);
    }
}

/// Another process's change of the store's key sets the event.
#[test]
fn another_processs_change_of_the_store_sets_the_event() {
    let _drive = crate::win32::crt::TestDir::drive("certctl-two");
    let (mut a, mut b) = (Process::new(x64()), Process::new(x86()));
    let mine = a.system(SYSTEM_W, CURRENT_USER, "OTW2132Two");
    let theirs = b.system(SYSTEM_W, CURRENT_USER, "OTW2132Two");
    let e = a.event();
    a.control("two", mine, 0, 2, Some(e));
    assert_eq!(a.waited(e), "unset");
    b.m.write_bytes(DER, CA).unwrap();
    assert_eq!(b.call("CertAddEncodedCertificateToStore", &[theirs, 1, u64::from(DER), CA.len() as u64, 4, 0]), 1);
    crate::win32::registry::notify::drain();
    assert_eq!(a.waited(e), "set");
    assert_eq!(a.count(mine), 0, "not resynchronised yet");
    a.control("two", mine, 0, 1, None);
    assert_eq!(a.count(mine), 1);
}

/// A 64-bit program's place of the event above 4 GiB is read whole.
#[test]
fn the_event_is_read_from_its_place_above_4_gib() {
    let _drive = crate::win32::crt::TestDir::drive("certctl-high");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let mut m = High::new();
    let h = 0x8_0000_0000u64;
    let units: Vec<u8> = "ROOT".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(NAME, &units).unwrap();
    let store = crate::win32::nt6::call(&ctx, &mut m, "CertOpenStore", &[SYSTEM_W, 0, 0, CURRENT_USER, u64::from(NAME)]).unwrap().wide.unwrap();
    assert_ne!(store, 0);
    let event = crate::win32::nt6::win32(&ctx, &mut m, "KERNEL32.dll", "CreateEventW", &[0, 0, 0, 0]);
    // The event's place above 4 GiB, nothing at its low half.
    m.write_bytes_at(h, &u64::from(event).to_le_bytes()).unwrap();
    let r = crate::win32::nt6::call(&ctx, &mut m, "CertControlStore", &[store, 0, 2, h]).unwrap().wide.unwrap();
    assert_eq!((r, ctx.shared.borrow().last_error), (1, 0x8009_2004), "the event taken, newly");
}
