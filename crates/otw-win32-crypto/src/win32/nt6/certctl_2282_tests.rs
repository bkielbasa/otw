//! `scripts/windows-oracle/cert2282.c`'s cases made again (#2282): which
//! events freeing a certificate store sets, compared with what Windows
//! printed (testdata/cert2282-windows.txt), for 32- and 64-bit programs.
//! Each case is a process of its own. Windows sets an event on a change
//! from another thread (`later`); OTW has set it when the call returns, so
//! here `later` reads `now`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/cert2282-windows.txt");
const SYSTEM_W: u64 = 10;
const COLLECTION: u64 = 11;
const SYSTEM_REGISTRY_W: u64 = 13;
const CURRENT_USER: u64 = 0x1_0000;
const OPEN_EXISTING_READ_ONLY: u64 = 0x4000 | 0x8000;
const RESYNC: u64 = 1;
const NOTIFY_CHANGE: u64 = 2;
const CANCEL_NOTIFY: u64 = 5;
const NAME: u32 = 0x4000;
const EVENT: u32 = 0x4100;
const OUT: u32 = 0x4200;
const STORE: &str = "OTW2282";
const STORE_KEY: &str = "Software\\Microsoft\\SystemCertificates\\OTW2282";

struct Case {
    ctx: ApiContext,
    m: Sparse,
    line: String,
    changes: u32,
}

impl Case {
    fn new((ctx, m): (ApiContext, Sparse), name: &str) -> Self {
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m, line: format!("case {name}:"), changes: 0 }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn win32(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        crate::win32::nt6::win32(&self.ctx, &mut self.m, dll, name, args)
    }

    fn text(&mut self, text: &str) -> u32 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME, &units).unwrap();
        NAME
    }

    fn store(&mut self, provider: u64, flags: u64) -> u64 {
        let name = u64::from(self.text(STORE));
        let store = self.call("CertOpenStore", &[provider, 0, 0, CURRENT_USER | flags, name]);
        assert_ne!(store, 0);
        store
    }

    fn system(&mut self) -> u64 {
        self.store(SYSTEM_W, 0)
    }

    fn collection(&mut self, of: &[u64]) -> u64 {
        let store = self.call("CertOpenStore", &[COLLECTION, 0, 0, 0, 0]);
        for &sibling in of {
            assert_eq!(self.call("CertAddStoreToCollection", &[store, sibling, 0, 0]), 1);
        }
        store
    }

    fn event(&mut self) -> u32 {
        self.win32("KERNEL32.dll", "CreateEventW", &[0, 0, 0, 0])
    }

    fn control(&mut self, store: u64, code: u64, event: u32) {
        self.m.write_ptr(EVENT, u64::from(event)).unwrap();
        assert_eq!(self.call("CertControlStore", &[store, 0, code, u64::from(EVENT)]), 1);
    }

    fn close(&mut self, store: u64) {
        assert_eq!(self.call("CertCloseStore", &[store, 0]), 1);
    }

    /// The probe's `look`: the auto-reset event's state, taken by looking.
    fn look(&mut self, what: &str, event: u32) {
        crate::win32::registry::notify::drain();
        let state = if self.win32("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0 { "now" } else { "never" };
        self.line += &format!(" {what}={state}");
    }

    /// The probe's `change`: a value of the store's key set to another.
    fn change(&mut self) {
        let path = self.text(STORE_KEY);
        assert_eq!(self.win32("ADVAPI32.dll", "RegOpenKeyExW", &[0x8000_0001, path, 0, 2, OUT]), 0);
        let key = self.m.read_u32(OUT).unwrap();
        self.changes += 1;
        self.m.write_u32(OUT, self.ctx.shared.borrow().pid << 8 | self.changes).unwrap();
        let name = self.text("otw2282");
        assert_eq!(self.win32("ADVAPI32.dll", "RegSetValueExW", &[key, name, 0, 4, OUT, 4]), 0);
        self.win32("ADVAPI32.dll", "RegCloseKey", &[key]);
    }

    /// The probe's `one`.
    fn one(&mut self, store: u64, code: u64, cancel: bool) {
        let e = self.event();
        self.control(store, code, e);
        if cancel {
            self.control(store, CANCEL_NOTIFY, e);
        }
        self.close(store);
        self.look("closed", e);
    }

    /// The probe's `run_case`. (Its pauses are of no matter here.)
    fn run(&mut self, name: &str) {
        let (e1, e2, e3) = (self.event(), self.event(), self.event());
        let registry = name.contains("registry");
        let of = |c: &mut Case| if registry { c.store(SYSTEM_REGISTRY_W, OPEN_EXISTING_READ_ONLY) } else { c.system() };
        match name {
            "system" | "system-paused" | "registry" | "registry-paused" => {
                let s = of(self);
                self.one(s, NOTIFY_CHANGE, false);
            }
            "system-resync" | "system-resync-paused" => {
                let s = self.system();
                self.one(s, RESYNC, false);
            }
            "cancelled" | "cancelled-paused" => {
                let s = self.system();
                self.one(s, NOTIFY_CHANGE, true);
            }
            "collection-first" | "collection-first-registry" | "store-first" | "store-first-registry" => {
                let s = of(self);
                let c = self.collection(&[s]);
                self.control(c, NOTIFY_CHANGE, e1);
                let mut order = [("collection-closed", c), ("store-closed", s)];
                if name.starts_with("store-first") {
                    order.reverse();
                }
                for (what, store) in order {
                    self.close(store);
                    self.look(what, e1);
                }
            }
            "duplicate" => {
                let s = self.system();
                let d = self.call("CertDuplicateStore", &[s]);
                self.control(s, NOTIFY_CHANGE, e1);
                self.close(d);
                self.look("first-close", e1);
                self.close(s);
                self.look("last-close", e1);
            }
            "two-stores" => {
                let (a, b) = (self.system(), self.system());
                self.control(a, NOTIFY_CHANGE, e1);
                self.control(b, NOTIFY_CHANGE, e2);
                self.close(a);
                self.look("a-closed-a", e1);
                self.look("a-closed-b", e2);
                self.close(b);
                self.look("b-closed-a", e1);
                self.look("b-closed-b", e2);
            }
            "in-turn" => {
                for (what, e) in [("first", e1), ("second", e2), ("third", e3)] {
                    let s = self.system();
                    self.control(s, NOTIFY_CHANGE, e);
                    self.close(s);
                    self.look(what, e);
                }
                self.look("first-again", e1);
                self.look("second-again", e2);
            }
            "after-change" => {
                let s = self.system();
                self.control(s, NOTIFY_CHANGE, e1);
                self.change();
                self.look("changed", e1);
                self.control(s, NOTIFY_CHANGE, e2);
                self.close(s);
                self.look("closed-old", e1);
                self.look("closed-new", e2);
            }
            "exit-thread" => {
                let s = self.system();
                self.control(s, NOTIFY_CHANGE, e1);
                self.look("untouched", e1);
            }
            "two-changes" | "change-cancel" => {
                let s = self.system();
                self.control(s, NOTIFY_CHANGE, e1);
                self.change();
                self.look("changed", e1);
                if name == "two-changes" {
                    self.change();
                    self.look("changed-again", e1);
                } else {
                    self.control(s, CANCEL_NOTIFY, e1);
                }
                self.close(s);
                self.look("closed", e1);
            }
            "taken-again" => {
                let s = self.system();
                self.control(s, NOTIFY_CHANGE, e1);
                self.change();
                self.look("changed", e1);
                self.control(s, NOTIFY_CHANGE, e2);
                self.change();
                self.look("changed-again-old", e1);
                self.look("changed-again-new", e2);
                self.close(s);
                self.look("closed-old", e1);
                self.look("closed-new", e2);
            }
            "removed" | "removed-open" => {
                let open = name == "removed-open";
                let s = self.system();
                let c = self.collection(&[s]);
                self.control(c, NOTIFY_CHANGE, e1);
                if !open {
                    self.close(s);
                    self.look("store-closed", e1);
                }
                self.call("CertRemoveStoreFromCollection", &[c, s]);
                self.look("removed", e1);
                if open {
                    self.close(s);
                    self.look("store-closed", e1);
                }
                self.close(c);
                self.look("collection-closed", e1);
            }
            "collection-two" => {
                let (a, b) = (self.system(), self.system());
                let c = self.collection(&[a, b]);
                self.control(c, NOTIFY_CHANGE, e1);
                for (what, store) in [("collection-closed", c), ("a-closed", a), ("b-closed", b)] {
                    self.close(store);
                    self.look(what, e1);
                }
            }
            _ => panic!("no case {name}"),
        }
    }
}

#[test]
fn freeing_a_store_sets_its_events_as_on_windows() {
    for (guest, tag) in [(x86 as fn() -> (ApiContext, Sparse), "cert2282-n"), (x64, "cert2282-w")] {
        let _drive = crate::win32::crt::TestDir::drive(tag);
        // (The parent makes the store's key before the cases.)
        let mut parent = Case::new(guest(), "");
        let s = parent.system();
        parent.close(s);
        let mut cases = 0;
        for windows in WINDOWS.lines().filter_map(|l| l.split_once("20 x ").map(|(_, line)| line)) {
            let name = windows.strip_prefix("case ").and_then(|l| l.split_once(':')).unwrap().0;
            let mut case = Case::new(guest(), name);
            case.run(name);
            assert_eq!(case.line, windows.replace("=later", "=now"), "{tag}");
            cases += 1;
        }
        assert_eq!(cases, 23);
    }
}
