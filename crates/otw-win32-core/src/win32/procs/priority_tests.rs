//! GetPriorityClass and SetPriorityClass (#1853) as `api1884.c` round
//! `prio-*` printed (`testdata/api1884-windows.txt`; Server 2025 and 2022
//! alike but for the class the runner started with), in a 32-bit and a
//! 64-bit process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/api1884-windows.txt");
const DEAD: u32 = 0xdead;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let pid = kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        Process { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let widen = |a: u32| if a >= 0xFFFF_FFF0 { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) };
        let args = if self.x64 { Args::new(args.iter().map(|&a| widen(a)).collect(), true) } else { Args::narrow(args) };
        self.ctx.shared.borrow_mut().last_error = DEAD;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.map_or(outcome.value, |w| w as u32), self.ctx.shared.borrow().last_error)
    }

    /// The line `prio-get LABEL` would print.
    fn get(&mut self, label: &str, handle: u32) -> String {
        let (v, e) = self.call("GetPriorityClass", &[handle]);
        format!("prio-get {label} v={v:#x} gle={}", if v != 0 { 0 } else { e })
    }

    fn set(&mut self, class: u32) -> u32 {
        self.call("SetPriorityClass", &[u32::MAX, class]).0
    }
}

fn windows(label: &str) -> &'static str {
    let head = format!("prio-get {label} ");
    WINDOWS.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{label}"))
}

#[test]
fn the_class_set_is_the_class_got_and_the_rest_leave_it() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        assert_eq!(p.get("normal", u32::MAX), "prio-get normal v=0x20 gle=0");
        for (class, label) in [(0x4000, "below"), (0x40, "idle"), (0x80, "high"), (0x8000, "above")] {
            assert_eq!(p.set(class), 1);
            assert_eq!(p.get(label, u32::MAX), windows(label));
        }
        assert_eq!(p.set(0x20), 1);
        // An unknown class and the background modes: TRUE, the class kept.
        assert_eq!(p.set(0x12345), 1);
        assert!(WINDOWS.contains("prio-set bad ret=1 gle=0"));
        for (class, label) in [(0x0010_0000, "bg"), (0x0020_0000, "bgend")] {
            assert_eq!(p.set(class), 1, "{label}");
            assert_eq!(p.get(label, u32::MAX), windows(label));
        }
        // INVALID_HANDLE_VALUE is the process's own pseudo handle.
        assert_eq!(p.get("invalid", u32::MAX), windows("invalid"));
    }
}

#[test]
fn handles_that_are_no_process_fail_with_invalid_handle() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        assert_eq!(p.get("null", 0), windows("null"));
        let event = p.call("CreateEventW", &[0, 1, 0, 0]).0;
        assert_eq!(p.get("event", event), windows("event"));
        p.call("CloseHandle", &[event]);
        assert_eq!(p.get("thread", u32::MAX - 1), windows("thread"));
    }
}

#[test]
fn a_process_handle_needs_the_right_to_query() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        let me = p.ctx.shared.borrow().pid;
        // PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZE.
        let limited = p.call("OpenProcess", &[0x1000, 0, me]).0;
        assert_ne!(limited, 0);
        assert_eq!(p.get("limited", limited), windows("limited"));
        p.call("CloseHandle", &[limited]);
        let sync = p.call("OpenProcess", &[0x0010_0000, 0, me]).0;
        assert_ne!(sync, 0);
        assert_eq!(p.get("sync-only", sync), windows("sync-only"));
        p.call("CloseHandle", &[sync]);
    }
}

#[test]
fn a_child_gets_the_class_its_flags_name_or_an_idle_or_below_normal_parents() {
    let parent = kobj::with(|k| k.new_pid(0, false));
    // The flags: BELOW_NORMAL (`child-below` 0x4000), IDLE (0x40).
    let child = kobj::with(|k| k.new_pid(parent, false));
    created(child, 0x4000 | 0x4);
    assert_eq!(of(child), 0x4000);
    created(child, 0x40);
    assert_eq!(of(child), 0x40);
    // None: an IDLE parent's (`in-child` 0x40), a HIGH one's not (0x20).
    kobj::with(|k| k.priorities.insert(parent, 0x40));
    let child = kobj::with(|k| k.new_pid(parent, false));
    created(child, 0);
    assert_eq!(of(child), 0x40);
    kobj::with(|k| k.priorities.insert(parent, 0x80));
    let child = kobj::with(|k| k.new_pid(parent, false));
    assert_eq!(of(child), 0x20);
    let shown: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("prio-get in-child") || l.starts_with("prio-get high")).collect();
    assert_eq!(shown[..3], ["prio-get in-child v=0x40 gle=0", "prio-get high v=0x80 gle=0", "prio-get in-child v=0x20 gle=0"]);
}
