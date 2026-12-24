//! A thread asleep in a wait on a CPU of its own, read and set by
//! another without SuspendThread first, or suspended but not yet stopped
//! (#1603): its runner reads it in its call at once (the bare-metal
//! kernel's, here `Waiter::off_cpu`), and it answers in its wait's stub,
//! as Windows does (`ctx1108.c` round 1603, testdata/ctx1603-windows.txt
//! for x64, ctx1603-x86-windows.txt for x86, Windows Server 2025).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::asleep_tests::{kept_line, kept_pc, process, stub_of, Waiter};
use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;

const KEPT64: &str = include_str!("../testdata/ctx1603-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1603-x86-windows.txt");

const INFINITE: u32 = 0xFFFF_FFFF;
/// Where the waiting thread's call returns to, and its stack pointer at
/// the call (the return address there).
const BACK: u64 = 0x40_1800;
const SP: u64 = 0x2F_FC00;

/// A waiting thread's registers where its call returns.
fn returning(wide: bool) -> FullRegisters {
    let mut full = FullRegisters { rip: BACK, eflags: 0x246, ..FullRegisters::default() };
    full.gpr[4] = SP + if wide { 8 } else { 4 };
    full.gpr[3] = 0xDC;
    full
}

/// Its registers at the call's thunk.
fn at_thunk(wide: bool) -> FullRegisters {
    let mut full = FullRegisters { rip: 0x7000_0040, ..returning(wide) };
    full.gpr[4] = SP;
    full
}

/// A reader (`reader`) of a process with threads on CPUs of their own,
/// thread `waiter` asleep in `wait` on its own, read by the runner in its
/// call (where it returns).
fn asleep<'a>(m: &'a mut Views, wide: bool, reader: u32, waiter: u32, wait: &Wait) -> (ApiContext, Waiter<'a>) {
    m.thread = reader;
    let ctx = process(wide, m);
    let mut w = Waiter::new(m, FullRegisters::default(), true);
    let back = BACK.to_le_bytes();
    w.write_bytes(SP as u32, &back[..if wide { 8 } else { 4 }]).unwrap();
    asleep::sleeps(&ctx, waiter, wait);
    w.off_cpu = Some((waiter, returning(wide)));
    (ctx, w)
}

#[test]
fn a_thread_asleep_in_a_wait_it_was_not_suspended_in_is_read_in_its_stub() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        for (n, (kind, wait)) in [
            ("nosusp event:", Wait { handles: vec![0x40], ..Wait::default() }),
            ("nosusp multi:", Wait { handles: vec![0x40, 0x44], ..Wait::default() }),
            ("nosusp alert:", Wait { alertable: true, ..Wait::default() }),
        ]
        .into_iter()
        .enumerate()
        {
            let waiter = 0x1603_0010 + n as u32 + if wide { 0 } else { 8 };
            let mut m = Views::new(if wide { 8 } else { 4 });
            let (ctx, mut w) = asleep(&mut m, wide, 0x1603_0001, waiter, &wait);
            let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
            assert_eq!(stub_of(&ctx, full.rip), kept_pc(kept, kind), "{kind} wide {wide}");
            assert_eq!(full.gpr[4], SP, "at the return address");
            assert_eq!(full.gpr[3], 0xDC, "the other registers as they are");
            assert_eq!(full.gpr[0] == 0, !wide, "x64's Rax the service number, x86's Eax 0");
            // Not left suspended, not stopped: its wait goes on.
            assert!(kept_line(kept, kind).ends_with("then suspend -> 0 resume -> 1"));
            assert_eq!(crate::kernel::suspend::count(waiter), 0);
            assert_eq!(crate::kernel::suspend::parked(waiter), None);
            if wait.handles.len() == 1 {
                assert_eq!(kept_line(kept, &format!("{kind} exit")), format!("{kind} exit 100"));
            }
        }
        // A wait for messages is in win32u's stub of its call (#1602,
        // `win32u_waits_tests`).
        let waiter = 0x1603_0020 + u32::from(wide);
        let mut m = Views::new(if wide { 8 } else { 4 });
        let (ctx, mut w) = asleep(&mut m, wide, 0x1603_0001, waiter, &Wait { messages: true, win32u: Some(asleep::GET_MESSAGE), ..Wait::default() });
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        assert_eq!(stub_of(&ctx, full.rip), kept_pc(kept, "nosusp message:"));
        asleep::woke(&ctx, waiter);
    }
}

#[test]
fn a_thread_that_has_not_yet_seen_its_suspension_is_read_where_it_then_stops() {
    for wide in [true, false] {
        let waiter = 0x1603_0030 + u32::from(wide);
        let wait = Wait { handles: vec![0x40], ..Wait::default() };
        let mut m = Views::new(if wide { 8 } else { 4 });
        let (ctx, mut w) = asleep(&mut m, wide, 0x1603_0002, waiter, &wait);
        // SuspendThread: the waiting thread is asked to stop, still asleep.
        assert_eq!(crate::kernel::suspend::suspend(waiter), Some(0));
        let read = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        assert_eq!(stub_of(&ctx, read.rip), kept_pc(KEPT64, "nosusp event:"));
        // It wakes, sees its suspension and stops in its wait, from its
        // registers at the call: the same.
        asleep::woke(&ctx, waiter);
        w.off_cpu = None;
        w.m.thread = waiter;
        w.at_thunk = at_thunk(wide);
        asleep::note_parked(&ctx, &mut w, waiter, &wait);
        let parked = crate::kernel::suspend::parked(waiter).expect("stopped");
        assert_eq!((parked.registers.rip, parked.registers.gpr), (read.rip, read.gpr));
        w.m.thread = 0x1603_0002;
        assert_eq!(super::stopped_registers(&ctx, &mut w, waiter).map(|f| f.rip), Some(read.rip));
        crate::kernel::suspend::resume(waiter);
        crate::kernel::suspend::forget(waiter);
    }
}

/// A KERNEL32 call by `memory`'s thread: its result.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let wide = memory.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, memory, "kernel32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// "nosusp own control" (and "nosusp set control" of another process's
/// thread, answered alike): SetThreadContext of a thread asleep in its
/// wait, `suspended` first or not, its PC moved; it runs there once its
/// wait has taken the event, as its call returns. The landing's line in
/// `ctx1108.c`'s words.
fn moved(wide: bool, waiter: u32, suspended: bool) -> String {
    const PLANTED: u64 = 0x60_0000;
    let reader = 0x1603_0003;
    let mut m = Views::new(if wide { 8 } else { 4 });
    m.thread = reader;
    let ctx = process(wide, &mut m);
    let mut w = Waiter::new(&mut m, FullRegisters::default(), true);
    let event = call(&ctx, &mut w, "CreateEventW", &[0, 0, 0, 0]);
    let wait = Wait { handles: vec![event as u32], timeout: INFINITE, ..Wait::default() };
    let back = BACK.to_le_bytes();
    w.write_bytes(SP as u32, &back[..if wide { 8 } else { 4 }]).unwrap();
    asleep::sleeps(&ctx, waiter, &wait);
    w.off_cpu = Some((waiter, returning(wide)));
    if suspended {
        crate::kernel::suspend::suspend(waiter);
    }
    let mut reported = None;
    let set = super::set_stopped_registers(&ctx, &mut w, waiter, |full| {
        reported = Some(full.clone());
        full.rip = PLANTED;
    });
    let reported = reported.expect("given its registers");
    assert!(set, "set -> 1 error 0");
    assert_eq!(stub_of(&ctx, reported.rip), kept_pc(KEPT64, "nosusp event:"), "set from its registers in the stub");
    // Not left suspended by the set ("suspend -> 0"); not gone there yet.
    assert_eq!(crate::kernel::suspend::count(waiter), u32::from(suspended));
    assert!(w.resumed.is_none(), "early 0");
    if suspended {
        // It sees its suspension: it stops, the registers set kept.
        asleep::woke(&ctx, waiter);
        w.off_cpu = None;
        w.m.thread = waiter;
        w.at_thunk = at_thunk(wide);
        asleep::note_parked(&ctx, &mut w, waiter, &wait);
        assert_eq!(crate::kernel::suspend::parked(waiter).map(|p| p.registers.rip), Some(PLANTED));
        w.m.thread = reader;
        crate::kernel::suspend::resume(waiter);
    }
    call(&ctx, &mut w, "SetEvent", &[event]);
    // It wakes: its wait, made again, takes the event and the call
    // returns where it was moved.
    asleep::woke(&ctx, waiter);
    w.off_cpu = None;
    w.m.thread = waiter;
    w.at_thunk = at_thunk(wide);
    assert_eq!(call(&ctx, &mut w, "WaitForSingleObject", &[event, u64::from(INFINITE)]), 0);
    let landed = w.resumed.take().expect("landed 1");
    assert_eq!(crate::kernel::suspend::parked(waiter), None, "no longer kept");
    let names = |v: u64| if v == 0 { "0".to_string() } else if v == PLANTED { "other".into() } else { format!("{v:#x}") };
    assert_eq!(landed.rip, PLANTED);
    format!(
        "nosusp own control: early 0 landed 1 rax {} rcx {} sp-same {} rbx-same {} rbx * rdx {} event {} exit *",
        names(landed.gpr[0]),
        names(landed.gpr[1]),
        u8::from(landed.gpr[4] == reported.gpr[4]),
        u8::from(landed.gpr[3] == 0xDC),
        names(landed.gpr[2] & if wide { u64::MAX } else { 0xFFFF_FFFF }),
        if call(&ctx, &mut w, "WaitForSingleObject", &[event, 0]) == 0x102 { "consumed" } else { "unconsumed" },
    )
}

#[test]
fn a_thread_asleep_in_a_wait_is_moved_without_suspension_as_its_wait_ends() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        let line = moved(wide, 0x1603_0040 + u32::from(wide), false);
        assert_eq!(line, super::remote_thread_tests::without(&kept_line(kept, "nosusp own control: early"), &["rbx", "exit"]), "wide {wide}");
        assert!(kept_line(kept, "nosusp own control: set").starts_with("nosusp own control: set -> 1 error 0 suspend -> 0"));
    }
}

#[test]
fn a_thread_moved_before_it_has_seen_its_suspension_keeps_the_registers_set() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        let line = moved(wide, 0x1603_0050 + u32::from(wide), true);
        assert_eq!(line, super::remote_thread_tests::without(&kept_line(kept, "nosusp own control: early"), &["rbx", "exit"]), "wide {wide}");
    }
}
