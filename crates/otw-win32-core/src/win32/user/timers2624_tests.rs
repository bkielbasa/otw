//! `msg2392.c timers` (#2624): `SetTimer` and `KillTimer` without a window,
//! replayed in both widths, and the replacement and id-collision checks
//! Wine's `msg` test makes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::{x64, x86, Calls};
use crate::win32::GuestWindow;

const WINDOWS: &str = include_str!("../testdata/msg2392-timers-windows.txt");
const MARK: u32 = 0x1234;
const MSG: u32 = 0x5000;
const HWND: u32 = 0x200;
const PROC_A: u64 = 0x1_4000_5000;
const PROC_B: u64 = 0x1_4000_6000;
const PROC_C: u64 = 0x1_4000_7000;

struct Probe {
    ctx: ApiContext,
    memory: Calls,
}

impl Probe {
    fn new(width: u32) -> Self {
        let (ctx, sparse) = if width == 8 { x64() } else { x86() };
        Self {
            ctx,
            memory: Calls::new(sparse),
        }
    }

    fn wide(&self) -> bool {
        self.memory.ptr_size() == 8
    }

    fn proc_addr(&self, high: u64) -> u64 {
        if self.wide() {
            high
        } else {
            high as u32 as u64
        }
    }

    fn calls(&self) -> Vec<(u64, Vec<u64>)> {
        self.memory
            .calls
            .iter()
            .map(|(func, args)| (crate::win32::x64::code_target(&self.ctx, *func as u32), args.clone()))
            .collect()
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        if self.wide() {
            let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "USER32.dll", &import, &Args::new(args.to_vec(), true), 0)
                .unwrap_or_else(|| panic!("{name}"));
            outcome.wide.unwrap_or(u64::from(outcome.value))
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            u64::from(
                crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "USER32.dll", &import, &narrow, 0)
                    .unwrap_or_else(|| panic!("{name}"))
                    .value,
            )
        }
    }

    fn answer(&mut self, name: &str, args: &[u64]) -> String {
        let wide = self.wide();
        self.ctx.set_thread_error(&mut self.memory, wide, MARK);
        let ret = self.call(name, args);
        format!("ret {ret} err {}", self.ctx.shared.borrow().last_error)
    }

    fn pump_due(&mut self) {
        while self.call("PeekMessageW", &[u64::from(MSG), 0, 0, 0, 1]) != 0 {
            self.call("DispatchMessageW", &[u64::from(MSG)]);
        }
    }
}

#[test]
fn windowless_set_timer_and_kill_timer_replay_windows_in_both_widths() {
    let expected: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
    assert_eq!(expected.len(), 3);
    for width in [4, 8] {
        let mut p = Probe::new(width);
        let first = p.call("SetTimer", &[0, 0, 100_000, 0]);
        let again = p.call("SetTimer", &[0, first, 200_000, 0]);
        let other = p.call("SetTimer", &[0, 0, 100_000, 0]);
        let named = p.call("SetTimer", &[0, 0x4321, 100_000, 0]);
        let got = vec![
            format!(
                "timers SetTimer: first {}, its id again the same {}, another the same {}, an id of no timer kept {}",
                u32::from(first != 0),
                u32::from(again == first),
                u32::from(other == first),
                u32::from(named == 0x4321),
            ),
            format!("timers KillTimer first: {}", p.answer("KillTimer", &[0, first])),
            format!("timers KillTimer first again: {}", p.answer("KillTimer", &[0, first])),
        ];
        assert_eq!(got, expected, "width {width}");
        assert_ne!(other, 0, "width {width}");
        assert_ne!(named, 0, "width {width}");
        assert_ne!(named, other, "width {width}");

        // SetCoalescableTimer shares the same window-less id rules.
        let coalesced = p.call("SetCoalescableTimer", &[0, 0, 100_000, 0, 50]);
        assert_ne!(coalesced, 0, "width {width}");
        assert_eq!(p.call("SetCoalescableTimer", &[0, coalesced, 200_000, 0, 50]), coalesced, "width {width}");
        assert_eq!(p.call("KillTimer", &[0, coalesced]), 1, "width {width}");
        assert_eq!(p.call("KillTimer", &[0, coalesced]), 0, "width {width}");
    }
}

#[test]
fn resetting_a_windowless_timer_replaces_its_period_and_procedure_and_kill_timer_ends_it() {
    crate::win32::clock::hold_uptime();
    for width in [4, 8] {
        let mut p = Probe::new(width);
        let (proc_a, proc_b) = (p.proc_addr(PROC_A), p.proc_addr(PROC_B));
        let id = p.call("SetTimer", &[0, 0, 50, proc_a]);
        assert_ne!(id, 0, "width {width}");

        crate::win32::clock::pass(30);
        let again = p.call("SetTimer", &[0, id, 200, proc_b]);
        assert_eq!(again, id, "width {width}: setting the timer again returns its id");
        assert_eq!(p.ctx.shared.borrow().gui.timers.len(), 1, "width {width}: one timer, not two");

        // Past the original 50 ms deadline, still before 30 + 200 = 230 ms.
        crate::win32::clock::pass(70);
        p.pump_due();
        assert!(p.calls().is_empty(), "width {width}: the replaced 50 ms timer does not fire");

        // Past the new 230 ms deadline: only proc_b runs, with id.
        crate::win32::clock::pass(150);
        p.pump_due();
        let calls = p.calls();
        assert_eq!(calls.len(), 1, "width {width}: fired once");
        assert_eq!(calls[0].0, proc_b, "width {width}: new procedure called");
        assert_eq!(&calls[0].1[..3], &[0, u64::from(WM_TIMER), id], "width {width}");

        // KillTimer ends the single timer; nothing fires afterwards.
        p.memory.calls.clear();
        assert_eq!(p.call("KillTimer", &[0, id]), 1, "width {width}");
        assert!(p.ctx.shared.borrow().gui.timers.is_empty(), "width {width}");
        crate::win32::clock::pass(500);
        p.pump_due();
        assert!(p.calls().is_empty(), "width {width}: no timer left running after KillTimer");
    }
}

#[test]
fn killing_an_earlier_windowless_timer_does_not_give_its_neighbours_id_away() {
    crate::win32::clock::hold_uptime();
    for width in [4, 8] {
        let mut p = Probe::new(width);
        let (proc_a, proc_b, proc_c) = (p.proc_addr(PROC_A), p.proc_addr(PROC_B), p.proc_addr(PROC_C));
        let a = p.call("SetTimer", &[0, 0, 50, proc_a]);
        let b = p.call("SetTimer", &[0, 0, 50, proc_b]);
        assert_ne!(a, b, "width {width}");
        assert_eq!(p.call("KillTimer", &[0, a]), 1, "width {width}");

        let c = p.call("SetTimer", &[0, 0, 50, proc_c]);
        assert_ne!(c, 0, "width {width}");
        assert_ne!(c, b, "width {width}: live timer b keeps its id");
        assert_eq!(p.ctx.shared.borrow().gui.timers.len(), 2, "width {width}: both b and c remain");

        crate::win32::clock::pass(60);
        p.pump_due();
        let fired: Vec<(u64, u64)> = p.calls().iter().map(|(proc_va, args)| (*proc_va, args[2])).collect();
        assert_eq!(fired, vec![(proc_b, b), (proc_c, c)], "width {width}: both b and c fire");
    }
}

#[test]
fn an_id_no_windowless_timer_has_is_not_kept_nor_mistaken_for_anothers() {
    for width in [4, 8] {
        let mut p = Probe::new(width);
        // Even if the caller asks for 0x7000 before any timer exists, no
        // timer has that id yet so it is not kept.
        let first = p.call("SetTimer", &[0, 0x7000, 50, 0]);
        assert_ne!(first, 0, "width {width}");
        assert_ne!(first, 0x7000, "width {width}");

        // A window's timer id is not a window-less timer's id.
        p.ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
            hwnd: HWND,
            thread: 1,
            style: WS_POPUP,
            ..Default::default()
        });
        assert_eq!(p.call("SetTimer", &[u64::from(HWND), 0x55, 50, 0]), 0x55, "width {width}");
        let second = p.call("SetTimer", &[0, 0x55, 50, 0]);
        assert_ne!(second, 0, "width {width}");
        assert_ne!(second, 0x55, "width {width}");
        assert!(
            p.ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == HWND && t.id == 0x55),
            "width {width}: the window's timer stays",
        );

        if width == 8 {
            // A 64-bit id whose low 32 bits match `first` is not `first`.
            let high_same_low = (1u64 << 32) | first;
            let third = p.call("SetTimer", &[0, high_same_low, 50, 0]);
            assert_ne!(third, first);
            assert_ne!(third, high_same_low);
            assert_eq!(p.call("KillTimer", &[0, high_same_low]), 0);
            assert!(p.ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == 0 && t.id == first));
        }
    }
}
