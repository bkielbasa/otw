//! The affinity masks as nana2588.cpp's `affinity` section printed them
//! (`testdata/nana2588-windows.txt`, a machine of four processors), in a
//! 64-bit and a 32-bit process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/nana2588-windows.txt");
const OWN: u32 = 0x2000;
const SYSTEM: u32 = 0x2010;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    pid: u32,
    first: u32,
}

impl Process {
    fn new(wide: bool, parent: u32) -> Self {
        let pid = kobj::with(|k| k.new_pid(parent, false));
        let first = tid::first_thread(pid);
        inherited(parent, pid);
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.x64, shared.pid, shared.processors) = (wide, pid, 4);
        }
        Process { ctx, m: Sparse::new(if wide { 8 } else { 4 }), pid, first }
    }

    fn wide(&self) -> bool {
        self.m.1 == 8
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let wide = self.wide();
        let args: Vec<u64> = args.iter().map(|&a| if wide { a } else { a & 0xFFFF_FFFF }).collect();
        let import = crate::win32::ImportName::ByName(name.into());
        self.ctx.shared.borrow_mut().last_error = 0xBAD;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(&args, wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.unwrap_or(outcome.value.into());
        (value, if value != 0 { 0 } else { self.ctx.shared.borrow().last_error })
    }

    /// The probe's lines.
    fn masks(&mut self, what: &str) -> String {
        for at in [OWN, SYSTEM] {
            self.m.write_ptr_at(at.into(), 0x77).unwrap();
        }
        let (ok, _) = self.call("GetProcessAffinityMask", &[u64::MAX, OWN.into(), SYSTEM.into()]);
        let mut read = |at: u32| self.m.read_ptr_at(at.into()).unwrap();
        format!("{what}: get={ok} own={:x} system={:x}", read(OWN), read(SYSTEM))
    }

    fn set(&mut self, what: &str, handle: u64, mask: u64) -> String {
        let (ok, error) = self.call("SetProcessAffinityMask", &[handle, mask]);
        format!("{what}: set({mask:x})={ok} error={error}")
    }

    fn thread(&mut self, what: &str, mask: u64) -> String {
        let (before, error) = self.call("SetThreadAffinityMask", &[u64::MAX - 1, mask]);
        format!("{what}: thread({mask:x})={before:x} error={error}")
    }
}

/// `line` is one Windows printed.
fn windows(wide: bool, line: &str) {
    let section = WINDOWS.split("== ").find(|s| s.starts_with(if wide { "affinity x64" } else { "affinity x86" })).expect("the section");
    assert!(section.lines().any(|l| l == line), "Windows did not print {line:?} (wide: {wide})");
}

#[test]
fn a_process_takes_any_of_the_systems_processors_and_nothing_else() {
    if !threads::can_restrict() {
        return; // (A macOS host: nothing keeps a thread to a processor there.)
    }
    for wide in [true, false] {
        let mut p = Process::new(wide, 0);
        windows(wide, &p.masks("at first"));
        let top = 1u64 << if wide { 63 } else { 31 };
        for (what, handle, mask) in [
            ("none", u64::MAX, 0),
            ("beyond", u64::MAX, top),
            ("beyond and one", u64::MAX, top | 1),
            ("bad handle", 0x1234, 1),
            ("null handle", 0, 1),
            ("a thread", u64::MAX - 1, 1),
        ] {
            windows(wide, &p.set(what, handle, mask));
        }
        windows(wide, &p.masks("after those"));
        windows(wide, &p.set("set right alone", u64::MAX, 2));
        windows(wide, &p.masks("after it"));
        windows(wide, &p.set("another", u64::MAX, 1));
        let mut child = Process::new(wide, p.pid);
        windows(wide, &child.masks("child"));
        windows(wide, &p.set("wider", u64::MAX, 3));
        windows(wide, &p.masks("wider"));
    }
}

#[test]
fn a_thread_takes_any_of_its_processes_and_is_told_the_one_before() {
    if !threads::can_restrict() {
        return; // (A macOS host: nothing keeps a thread to a processor there.)
    }
    for wide in [true, false] {
        let mut p = Process::new(wide, 0);
        p.set("", u64::MAX, 2);
        for (what, mask) in [("not of the process's", 1), ("in and out", 3), ("none", 0), ("own", 2)] {
            windows(wide, &p.thread(what, mask));
        }
        p.set("", u64::MAX, 3);
        windows(wide, &p.thread("then", 3));
        windows(wide, &p.thread("bound", 1));
        // The process's next mask is the thread's too.
        windows(wide, &p.set("without it", u64::MAX, 2));
        windows(wide, &p.thread("then", 2));
        windows(wide, &p.set("both", u64::MAX, 3));
        windows(wide, &p.thread("then", 3));
    }
}

/// What the threads are kept to: those there are, those made later and a
/// child's, until they end; all the processors are no restriction.
#[test]
fn every_thread_of_the_process_is_kept_to_its_mask() {
    if !threads::can_restrict() {
        return; // (A macOS host: nothing keeps a thread to a processor there.)
    }
    let mut p = Process::new(true, 0);
    let worker = tid::new_thread(p.pid);
    p.set("", u64::MAX, 2);
    let later = tid::new_thread(p.pid);
    let child = Process::new(true, p.pid);
    let kept = |id| of_thread(&p.ctx, tid::process_of(id).unwrap(), id, true);
    assert_eq!([p.first, worker, later, child.first].map(kept), [2; 4]);
    assert_eq!(set_thread(&p.ctx, p.pid, worker, 1, true), Err(ERROR_INVALID_PARAMETER));
    set_process(&p.ctx, p.pid, 0xF, true).unwrap();
    assert_eq!(set_thread(&p.ctx, p.pid, worker, 4, true), Ok(0xF));
    assert_eq!([p.first, worker, later, child.first].map(kept), [0xF, 4, 0xF, 2]);
    assert_eq!(processes()[&p.pid].kept(0xF), 0, "all of them: no restriction");
    // `ended: get=1 own=1`: its mask stays, not its threads'.
    set_process(&p.ctx, child.pid, 1, true).unwrap();
    tid::process_ended(child.pid);
    assert_eq!(given(child.pid), Some(1));
    // Another process of that number has none of it.
    inherited(0, child.pid);
    assert_eq!(given(child.pid), None);
}

#[test]
fn the_group_forms_tell_and_set_the_same_mask() {
    if !threads::can_restrict() {
        return; // (A macOS host: nothing keeps a thread to a processor there.)
    }
    for wide in [true, false] {
        let mut p = Process::new(wide, 0);
        let size = u64::from(p.m.1);
        p.m.write_bytes(0x3000, &[0; 16]).unwrap();
        p.m.write_ptr_at(0x3000, 2).unwrap();
        assert_eq!(p.call("SetThreadGroupAffinity", &[u64::MAX - 1, 0x3000, 0x3100]).0, 1);
        assert_eq!(p.m.read_ptr_at(0x3100), Some(0xF), "the one before");
        p.m.write_bytes(0x3200, &[0xFF; 20]).unwrap();
        assert_eq!(p.call("GetThreadGroupAffinity", &[u64::MAX - 1, 0x3200]).0, 1);
        assert_eq!(p.m.read_ptr_at(0x3200), Some(2));
        let tail = p.m.read_bytes(0x3200 + size as u32, 12).unwrap();
        assert_eq!((&tail[..8], &tail[8..]), (&[0; 8][..], &[0xFF; 4][..]), "group 0, and nothing past the structure");
        // The one group there is.
        p.m.write_bytes(0x3000 + size as u32, &[1, 0]).unwrap();
        assert_eq!(p.call("SetThreadGroupAffinity", &[u64::MAX - 1, 0x3000, 0]), (0, ERROR_INVALID_PARAMETER));
    }
}
