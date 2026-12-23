//! What CoInitializeEx, CoInitialize, OleInitialize, CoUninitialize,
//! OleUninitialize, CoIncrementMTAUsage and CoDecrementMTAUsage answer and
//! leave, against what Windows answered (`com1622.c` round `ini`, run
//! 51372467743: Server 2025 and 2022, 32- and 64-bit, all the same; #1738):
//! each of the probe's threads replayed step by step on a thread of its
//! own, 32- and 64-bit, CoGetApartmentType after the steps the probe asks
//! it, the line compared whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::apartment::apartment_type;
use crate::win32::nt6::apartment_world::World;

const STA: u32 = 2;
const MTA: u32 = 0;

/// One of the probe's threads: its line as the probe prints it.
struct Thread<'a> {
    w: &'a mut World,
    id: u32,
    line: String,
}

impl<'a> Thread<'a> {
    fn new(w: &'a mut World, label: &str) -> Self {
        Self::on(w, crate::win32::tid::next_id(), label)
    }

    fn on(w: &'a mut World, id: u32, label: &str) -> Self {
        Thread { w, id, line: label.to_string() }
    }

    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let running = std::mem::replace(&mut self.w.thread, self.id);
        let ctx = self.w.ctx.clone();
        let result = crate::win32::nt6::win32(&ctx, self.w, "OLE32.dll", name, args);
        self.w.thread = running;
        result
    }

    /// OLE32's functions of `nt6` (CoIncrementMTAUsage,
    /// CoDecrementMTAUsage) on the thread.
    fn nt6(&mut self, name: &str, args: &[u64]) -> u64 {
        let running = std::mem::replace(&mut self.w.thread, self.id);
        let result = self.w.api(name, args);
        self.w.thread = running;
        result
    }

    /// ini_apt: CoGetApartmentType's HRESULT, type and qualifier (what
    /// `nt.rs` writes: CO_E_NOTINITIALIZED with the type -1 and the
    /// qualifier 0 outside any).
    fn apt(&mut self, step: &str) {
        let (hr, kind, qualifier) = match apartment_type(&self.w.ctx, self.id) {
            Some((kind, qualifier)) => (0, kind as i32, qualifier as i32),
            None => (0x8004_01F0u32, -1, 0),
        };
        self.line += &format!(" {step}={hr:08x}/{kind}/{qualifier}");
    }

    fn hr(&mut self, step: &str, hr: u32) {
        self.line += &format!(" {step}={hr:08x}");
    }

    fn co(&mut self, step: &str, flags: u32) {
        let hr = self.api("CoInitializeEx", &[0, flags]);
        self.hr(step, hr);
    }

    fn coinit(&mut self, step: &str) {
        let hr = self.api("CoInitialize", &[0]);
        self.hr(step, hr);
    }

    fn ole(&mut self, step: &str) {
        let hr = self.api("OleInitialize", &[0]);
        self.hr(step, hr);
    }

    fn un(&mut self) {
        self.api("CoUninitialize", &[]);
    }

    fn ou(&mut self, step: &str) {
        self.api("OleUninitialize", &[]);
        self.apt(step);
    }

    /// ini_unwind: CoUninitialize `n` times, the apartment after each.
    fn unwind(&mut self, tag: &str, n: u32) {
        for i in 1..=n {
            self.un();
            self.apt(&format!("{tag}{i}"));
        }
    }

    /// The probe's thread has returned: its line is Windows'.
    fn check(self, ptr_size: u32) {
        let label: String = self.line.split(' ').take(if self.line.starts_with("ini flags") { 3 } else { 2 }).collect::<Vec<_>>().join(" ");
        assert_eq!(self.line, World::windows(&format!("{label} ")), "{ptr_size}");
        let ctx = self.w.ctx.clone();
        crate::win32::sync::new_thread_handle(&ctx, self.id);
        crate::win32::sync::thread_exited(&ctx, self.id, 0);
    }
}

fn world(ptr_size: u32) -> (World, u32) {
    let mut w = World::new(ptr_size);
    let main = crate::win32::tid::next_id();
    w.ctx.shared.borrow_mut().main_thread = main;
    w.thread = main;
    (w, main)
}

/// The process's first thread, in its single-threaded apartment
/// (APTTYPE_MAINSTA) since the probe began, as the round finds it.
fn main_in_sta(w: &mut World, main: u32) {
    let mut t = Thread::on(w, main, "");
    t.co("", STA);
    assert_eq!(t.line, " =00000000");
}

#[test]
fn the_same_model_again_is_s_false_the_other_rpc_e_changed_mode_taking_no_count() {
    for ptr_size in [4, 8] {
        let (mut w, main) = world(ptr_size);
        let mut t = Thread::new(&mut w, "ini base");
        t.apt("a");
        t.check(ptr_size);
        main_in_sta(&mut w, main);
        let mut t = Thread::on(&mut w, main, "ini main");
        t.co("sta", STA);
        t.co("mta", MTA);
        t.apt("a");
        assert_eq!(t.line, World::windows("ini main "), "{ptr_size}");
        t.un();

        let mut t = Thread::new(&mut w, "ini sta");
        t.apt("before");
        t.co("sta", STA);
        t.apt("a");
        t.co("sta2", STA);
        t.coinit("coinit");
        t.co("sta-ole1dde", STA | 4);
        t.co("mta", MTA);
        t.apt("a");
        t.co("mta-speed", MTA | 8);
        t.unwind("u", 6);
        t.co("then-mta", MTA);
        t.apt("a");
        t.unwind("u", 2);
        t.check(ptr_size);

        let mut t = Thread::new(&mut w, "ini mta");
        t.co("mta", MTA);
        t.apt("a");
        t.co("mta2", MTA);
        t.co("mta-speed", MTA | 8);
        t.co("sta", STA);
        t.coinit("coinit");
        t.ole("ole");
        t.apt("a");
        t.unwind("u", 5);
        t.co("then-sta", STA);
        t.apt("a");
        t.unwind("u", 2);
        t.check(ptr_size);

        let mut t = Thread::new(&mut w, "ini none");
        t.un();
        t.apt("u");
        t.ou("ou");
        t.co("sta", STA);
        t.unwind("u", 2);
        t.check(ptr_size);
    }
}

#[test]
fn ole_initialize_takes_a_count_of_its_own_and_ole_uninitialize_gives_it_back() {
    for ptr_size in [4, 8] {
        let (mut w, main) = world(ptr_size);
        main_in_sta(&mut w, main);
        let mut t = Thread::new(&mut w, "ini ole");
        t.ole("ole");
        t.apt("a");
        t.ole("ole2");
        t.co("sta", STA);
        t.co("mta", MTA);
        t.ou("ou1");
        t.un();
        t.apt("u1");
        t.ou("ou2");
        t.ou("ou3");
        t.unwind("u", 2);
        t.check(ptr_size);

        let mut t = Thread::new(&mut w, "ini ole-only");
        t.ole("ole");
        t.ole("ole2");
        t.ou("ou1");
        t.ou("ou2");
        t.ou("ou3");
        t.ole("then-ole");
        t.apt("a");
        t.ou("ou");
        t.check(ptr_size);

        let mut t = Thread::new(&mut w, "ini ole-after-mta");
        t.co("mta", MTA);
        t.ole("ole");
        t.apt("a");
        t.ou("ou");
        t.unwind("u", 2);
        t.check(ptr_size);

        let mut t = Thread::new(&mut w, "ini ole-after-sta");
        t.co("sta", STA);
        t.ole("ole");
        t.apt("a");
        t.ou("ou");
        t.unwind("u", 2);
        t.check(ptr_size);
    }
}

#[test]
fn flags_beyond_the_model_and_a_reserved_pointer_are_e_invalidarg() {
    for ptr_size in [4, 8] {
        let (mut w, main) = world(ptr_size);
        main_in_sta(&mut w, main);
        for flags in [0, 1, 2, 3, 4, 6, 8, 0xA, 0xE, 0x10, 0x20, 0x40, 0x80, 0x100, 0x1000, 0x1_0000, 0x8000_0000, 0xFFFF_FFFF] {
            let mut t = Thread::new(&mut w, &format!("ini flags {flags:08x}"));
            let hr = t.api("CoInitializeEx", &[0, flags]);
            t.line += &format!(" hr={hr:08x}");
            t.apt("a");
            t.co("again", flags);
            t.unwind("u", 2);
            t.check(ptr_size);
        }
        let mut t = Thread::new(&mut w, "ini reserved");
        let hr = t.api("CoInitializeEx", &[1, STA]);
        t.hr("coinitex", hr);
        t.apt("a");
        t.unwind("u", 1);
        let hr = t.api("CoInitialize", &[1]);
        t.hr("coinit", hr);
        t.apt("a");
        t.unwind("u", 1);
        let hr = t.api("OleInitialize", &[1]);
        t.hr("ole", hr);
        t.apt("a");
        t.ou("ou");
        t.check(ptr_size);
    }
}

/// ini_implicit: a thread in no apartment joins an STA and the MTA.
fn implicit(w: &mut World, label: &str, ptr_size: u32) {
    let mut t = Thread::new(w, label);
    t.apt("before");
    t.co("sta", STA);
    t.apt("a");
    t.unwind("u", 1);
    t.co("mta", MTA);
    t.apt("a");
    t.co("mta2", MTA);
    t.co("sta", STA);
    t.unwind("u", 3);
    t.check(ptr_size);
}

#[test]
fn a_thread_in_the_implicit_mta_joins_either_model_with_s_ok() {
    for ptr_size in [4, 8] {
        let (mut w, main) = world(ptr_size);
        main_in_sta(&mut w, main);
        let holder = crate::win32::tid::next_id();
        let mut h = Thread::on(&mut w, holder, "");
        h.co("", MTA);
        implicit(&mut w, "ini implicit", ptr_size);
        let mut h = Thread::on(&mut w, holder, "");
        h.un();
        h.check_ended();
        let mut t = Thread::new(&mut w, "ini holder-gone");
        t.apt("a");
        t.check(ptr_size);
        implicit(&mut w, "ini no-mta", ptr_size);
    }
}

#[test]
fn a_co_increment_mta_usage_cookie_keeps_the_implicit_mta_until_it_is_let_go() {
    for ptr_size in [4, 8] {
        let (mut w, main) = world(ptr_size);
        main_in_sta(&mut w, main);
        let mut t = Thread::new(&mut w, "ini usage-inc");
        t.apt("before");
        w_put_cookie(&mut t);
        t.apt("a");
        t.co("sta", STA);
        t.apt("a");
        t.unwind("u", 1);
        t.co("mta", MTA);
        t.apt("a");
        t.unwind("u", 1);
        t.check(ptr_size);
        let mut t = Thread::new(&mut w, "ini usage-other-thread");
        t.apt("a");
        t.check(ptr_size);
        implicit(&mut w, "ini usage-implicit", ptr_size);
        let cookie = w.get(COOKIE);
        let mut t = Thread::new(&mut w, "ini usage-dec");
        let hr = t.nt6("CoDecrementMTAUsage", &[cookie]) as u32;
        t.hr("dec", hr);
        t.apt("a");
        t.check(ptr_size);
    }
}

/// Where the probe keeps its CoIncrementMTAUsage cookie.
const COOKIE: u64 = 0x8F0;

fn w_put_cookie(t: &mut Thread) {
    t.w.put(COOKIE, 0);
    let hr = t.nt6("CoIncrementMTAUsage", &[COOKIE]);
    let set = t.w.get(COOKIE) != 0;
    t.line += &format!(" inc={hr:08x} cookie={}", if set { "set" } else { "null" });
}

impl Thread<'_> {
    /// The thread has returned (no line of its own).
    fn check_ended(self) {
        let ctx = self.w.ctx.clone();
        crate::win32::sync::new_thread_handle(&ctx, self.id);
        crate::win32::sync::thread_exited(&ctx, self.id, 0);
    }
}
