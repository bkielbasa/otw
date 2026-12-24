//! A thread waiting for its messages or in a blocking read (#1602): it is
//! read in win32u's stub of its USER32 call (GetMessage, the MsgWait
//! calls, WaitMessage) or NTDLL's NtReadFile, with USER32's return
//! address at its stack pointer where Windows has it, a stack walk from
//! its context goes through the stub's function table entry to its
//! caller, and a context set while it waits lands as its wait ends;
//! replaying `ctx1108.c` round 1602 (testdata/ctx1602-windows.txt for x64,
//! ctx1602-x86-windows.txt for x86, Windows Server 2025), with the fake
//! runner of `unsuspended_tests` (a thread asleep on a CPU of its own,
//! read by another without SuspendThread first).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::asleep_tests::{kept_line, process, stub_of, Waiter};
use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;

const KEPT64: &str = include_str!("../testdata/ctx1602-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1602-x86-windows.txt");

const INFINITE: u32 = 0xFFFF_FFFF;
/// Where the waiting thread's call returns to, and its stack pointer at
/// the call (the return address there).
const BACK: u64 = 0x40_1800;
const SP: u64 = 0x2F_FC00;
const READER: u32 = 0x1602_0001;

fn size(wide: bool) -> u64 {
    if wide {
        8
    } else {
        4
    }
}

/// A waiting thread's registers where its call returns.
fn returning(wide: bool) -> FullRegisters {
    let mut full = FullRegisters { rip: BACK, eflags: 0x246, ..FullRegisters::default() };
    full.gpr[4] = SP + size(wide);
    full.gpr[3] = 0xDC;
    full
}

/// Its registers at the call's thunk.
fn at_thunk(wide: bool) -> FullRegisters {
    let mut full = FullRegisters { rip: 0x7000_0040, ..returning(wide) };
    full.gpr[4] = SP;
    full
}

/// A process whose system images' headers are there (as its runner maps
/// them) before NTDLL's and win32u's exports are written.
fn process_with_images(wide: bool, m: &mut Views) -> ApiContext {
    let images: Vec<(u32, u32, Vec<u8>)> = if wide { crate::kernel::memory::system_images64().into() } else { crate::kernel::memory::system_images32().into() };
    for (base, _, headers) in images {
        m.write_bytes(base, &headers).unwrap();
    }
    process(wide, m)
}

/// Thread `waiter` makes `wait` on a CPU of its own and sleeps in it
/// (its frames written from its registers at the call); then `READER`
/// is the calling thread, the runner reading `waiter` where its call
/// returns.
fn asleep_in(ctx: &ApiContext, w: &mut Waiter, wide: bool, waiter: u32, wait: &Wait) {
    let back = BACK.to_le_bytes();
    w.write_bytes(SP as u32, &back[..size(wide) as usize]).unwrap();
    w.m.thread = waiter;
    w.at_thunk = at_thunk(wide);
    asleep::frame(ctx, w, waiter, wait);
    asleep::sleeps(ctx, waiter, wait);
    w.m.thread = READER;
    w.off_cpu = Some((waiter, returning(wide)));
}

/// The kept line's PC (its module and function, the offset left out: a
/// stub of OTW's has its own length) and the module at its stack
/// pointer: ("win32u NtUserGetMessage", "USER32").
fn kept_where(kept: &str, kind: &str) -> (String, String) {
    let line = kept_line(kept, &format!("{kind}: pc "));
    let (pc, sp) = line.split(" pc ").nth(1).unwrap().split_once(" [sp] ").unwrap();
    (pc.split('+').next().unwrap().into(), sp.split(' ').next().unwrap().into())
}

/// OTW's answer in the same words.
fn read_where(ctx: &ApiContext, memory: &mut dyn GuestMemory, full: &FullRegisters) -> (String, String) {
    let at = memory.read_ptr(full.gpr[4] as u32);
    let sp = match at {
        Some(back) if back == BACK => "image",
        Some(back) if Some(back) == asleep::user32_return(ctx).map(u64::from) => "USER32",
        _ => "other",
    };
    (stub_of(ctx, full.rip), sp.into())
}

const MESSAGE_WAITS: [(&str, &str); 5] = [
    ("r1602 message", asleep::GET_MESSAGE),
    ("r1602 msgwait", asleep::MSG_WAIT),
    ("r1602 msgwait0", asleep::MSG_WAIT),
    ("r1602 msgwaitold", asleep::MSG_WAIT),
    ("r1602 waitmessage", asleep::WAIT_MESSAGE),
];

#[test]
fn a_thread_waiting_for_messages_is_in_win32us_stub_of_its_call() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        for (n, (kind, win32u)) in MESSAGE_WAITS.into_iter().enumerate() {
            let waiter = 0x1602_0010 + n as u32 + if wide { 0 } else { 8 };
            let wait = Wait { messages: true, win32u: Some(win32u), timeout: INFINITE, ..Wait::default() };
            let mut m = Views::new(size(wide) as u32);
            let ctx = process(wide, &mut m);
            let mut w = Waiter::new(&mut m, FullRegisters::default(), true);
            asleep_in(&ctx, &mut w, wide, waiter, &wait);
            let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
            assert_eq!(read_where(&ctx, &mut w, &full), kept_where(kept, kind), "{kind} wide {wide}");
            // Past USER32's frame (or at once) the program's call.
            let user32 = kept_where(kept, kind).1 == "USER32";
            assert_eq!(full.gpr[4], SP - if user32 { size(wide) } else { 0 });
            assert_eq!(w.read_ptr(SP as u32), Some(BACK));
            // x64's Rax the service number, of win32k's table ("rax
            // 0x1004", "0x14d3", "0x100a"); x86's Eax 0.
            let flags = kept_line(kept, &format!("{kind}: flags"));
            if wide {
                let rax = flags.split(" rax 0x").nth(1).and_then(|v| u64::from_str_radix(v.split(' ').next()?, 16).ok()).expect("rax");
                assert_eq!((rax & !0xFFF, full.gpr[0] & !0xFFF), (0x1000, 0x1000), "{kind}");
            } else {
                assert!(flags.contains(" eax 0 "));
                assert_eq!(full.gpr[0], 0);
            }
            assert_eq!(full.gpr[3], 0xDC, "the other registers as they are");
            assert_eq!(crate::kernel::suspend::count(waiter), 0, "not left suspended");
            asleep::woke(&ctx, waiter);
        }
    }
}

#[test]
fn a_thread_off_the_cpu_waiting_for_messages_is_read_in_its_stub() {
    // Taking turns: its wait kept for when it runs again, its frames
    // written as it came off the CPU.
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        let waiter = 0x1602_0030 + u32::from(wide);
        let wait = Wait { messages: true, win32u: Some(asleep::GET_MESSAGE), timeout: INFINITE, ..Wait::default() };
        let mut m = Views::new(size(wide) as u32);
        let ctx = process(wide, &mut m);
        let mut w = Waiter::new(&mut m, FullRegisters::default(), false);
        asleep_in(&ctx, &mut w, wide, waiter, &wait);
        asleep::woke(&ctx, waiter);
        ctx.shared.borrow_mut().sync.waits.insert(waiter, wait);
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        assert_eq!(read_where(&ctx, &mut w, &full), kept_where(kept, "r1602 message"));
    }
}

#[test]
fn a_thread_in_a_blocking_read_is_in_nt_read_files_stub() {
    for (wide, kept) in [(true, KEPT64), (false, KEPT32)] {
        let waiter = 0x1602_0040 + u32::from(wide);
        let mut m = Views::new(size(wide) as u32);
        let ctx = process(wide, &mut m);
        let mut w = Waiter::new(&mut m, FullRegisters::default(), true);
        // A blocking pipe read (or a console's) naps until data comes.
        let nap = Wait { deadline: Some(0), timeout: 5, ..Wait::default() };
        asleep::reads(&ctx, waiter);
        asleep_in(&ctx, &mut w, wide, waiter, &nap);
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        for kind in ["r1602 read", "r1602 conread"] {
            assert_eq!(stub_of(&ctx, full.rip), kept_where(kept, kind).0, "{kind} wide {wide}");
        }
        assert_eq!(full.gpr[4], SP, "at the return address");
        asleep::woke(&ctx, waiter);
        // Off the CPU in its nap, the same.
        ctx.shared.borrow_mut().sync.waits.insert(waiter, nap.clone());
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        assert_eq!(stub_of(&ctx, full.rip), "ntdll NtReadFile");
        ctx.shared.borrow_mut().sync.waits.remove(&waiter);
        // The read over, a nap is Sleep's.
        asleep::read_over(&ctx, waiter);
        asleep_in(&ctx, &mut w, wide, waiter, &nap);
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        assert_eq!(stub_of(&ctx, full.rip), "ntdll NtDelayExecution");
        asleep::woke(&ctx, waiter);
    }
}

/// An x64 call by `memory`'s thread to `dll`: its result.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> u64 {
    let wide = memory.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, memory, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_stack_walk_from_a_thread_waiting_for_messages_reaches_its_caller() {
    // "walk message: pc win32u NtUserGetMessage+0x14 pdata 1 walk USER32
    // image": RtlLookupFunctionEntry finds the stub's entry, RtlVirtualUnwind
    // from it reaches USER32's return address; that one has none (a leaf),
    // its return address is the program's call.
    const CONTEXT: u32 = 0x1_0000;
    const BASE_OUT: u32 = 0x1_1000;
    for (n, (kind, win32u)) in [("r1602 walk message", asleep::GET_MESSAGE), ("r1602 walk msgwait0", asleep::MSG_WAIT), ("r1602 walk waitmessage", asleep::WAIT_MESSAGE)].into_iter().enumerate() {
        let waiter = 0x1602_0050 + n as u32;
        let wait = Wait { messages: true, win32u: Some(win32u), timeout: INFINITE, ..Wait::default() };
        let mut m = Views::new(8);
        let ctx = process_with_images(true, &mut m);
        let mut w = Waiter::new(&mut m, FullRegisters::default(), true);
        asleep_in(&ctx, &mut w, true, waiter, &wait);
        let full = super::stopped_registers(&ctx, &mut w, waiter).expect("read");
        asleep::woke(&ctx, waiter);
        let kept = kept_line(KEPT64, &format!("{kind}: pc "));
        assert!(kept.contains(&format!("pc win32u {win32u}+")) && kept.contains(" pdata 1 walk "), "{kept}");
        let entry = call(&ctx, &mut w, "ntdll.dll", "RtlLookupFunctionEntry", &[full.rip, u64::from(BASE_OUT), 0]);
        assert_ne!(entry, 0, "the stub has a function table entry (pdata 1)");
        let base = w.read_u64(BASE_OUT).unwrap();
        assert_eq!(base, u64::from(crate::kernel::memory::WIN32U_HANDLE64));
        w.write_bytes(CONTEXT, &[0; 0x4D0]).unwrap();
        w.write_u64(CONTEXT + 0x98, full.gpr[4]).unwrap();
        w.write_u64(CONTEXT + 0xF8, full.rip).unwrap();
        call(&ctx, &mut w, "ntdll.dll", "RtlVirtualUnwind", &[0, base, full.rip, entry, u64::from(CONTEXT), 0, 0, 0]);
        let mut walk = Vec::new();
        let (mut pc, mut sp) = (w.read_u64(CONTEXT + 0xF8).unwrap(), w.read_u64(CONTEXT + 0x98).unwrap());
        while walk.len() < 4 {
            let named = if pc == BACK { "image" } else if Some(pc) == asleep::user32_return(&ctx).map(u64::from) { "USER32" } else { "other" };
            walk.push(named);
            if named != "USER32" {
                break;
            }
            // A frame with no entry: a leaf, its return address at the stack pointer.
            assert_eq!(call(&ctx, &mut w, "ntdll.dll", "RtlLookupFunctionEntry", &[pc, u64::from(BASE_OUT), 0]), 0, "USER32's return: a leaf");
            pc = w.read_u64(sp as u32).unwrap();
            sp += 8;
        }
        assert_eq!(format!("walk {}", walk.join(" ")), kept.split(" pdata 1 ").nth(1).unwrap(), "{kind}");
        assert_eq!(sp, SP + 8, "the program's stack pointer past its call");
    }
}

#[test]
fn a_thread_waiting_for_messages_is_moved_as_its_wait_ends() {
    // SetThreadContext of a thread asleep in MsgWaitForMultipleObjectsEx,
    // without SuspendThread first, its PC moved: it goes there once its
    // wait has taken the event, as from the other waits (rounds 1570 and
    // 1603: "early 0 landed 1 rax 0 rcx other ... rdx 0 event consumed").
    const PLANTED: u64 = 0x60_0000;
    const HANDLES: u32 = 0x5000;
    for wide in [true, false] {
        let waiter = 0x1602_0060 + u32::from(wide);
        let mut m = Views::new(size(wide) as u32);
        m.thread = READER;
        let ctx = process(wide, &mut m);
        let mut w = Waiter::new(&mut m, FullRegisters::default(), true);
        let event = call(&ctx, &mut w, "kernel32.dll", "CreateEventW", &[0, 0, 0, 0]);
        w.write_bytes(HANDLES, &event.to_le_bytes()[..size(wide) as usize]).unwrap();
        let wait = Wait { handles: vec![event as u32], messages: true, win32u: Some(asleep::MSG_WAIT), timeout: INFINITE, ..Wait::default() };
        asleep_in(&ctx, &mut w, wide, waiter, &wait);
        let mut reported = None;
        let set = super::set_stopped_registers(&ctx, &mut w, waiter, |full| {
            reported = Some(full.clone());
            full.rip = PLANTED;
        });
        let reported = reported.expect("given its registers");
        assert!(set, "set -> 1");
        assert_eq!(stub_of(&ctx, reported.rip), format!("win32u {}", asleep::MSG_WAIT), "set from its registers in the stub");
        assert!(w.resumed.is_none(), "early 0");
        call(&ctx, &mut w, "kernel32.dll", "SetEvent", &[event]);
        // It wakes: its wait, made again, takes the event and the call
        // returns where it was moved.
        asleep::woke(&ctx, waiter);
        w.off_cpu = None;
        w.m.thread = waiter;
        w.at_thunk = at_thunk(wide);
        let args = [1, u64::from(HANDLES), u64::from(INFINITE), 0x4FF, 0];
        assert_eq!(call(&ctx, &mut w, "user32.dll", "MsgWaitForMultipleObjectsEx", &args), 0);
        let landed = w.resumed.take().expect("landed 1");
        assert_eq!(crate::kernel::suspend::parked(waiter), None, "no longer kept");
        let mask = if wide { u64::MAX } else { 0xFFFF_FFFF };
        assert_eq!((landed.rip, landed.gpr[0], landed.gpr[1] & mask, landed.gpr[2] & mask), (PLANTED, 0, PLANTED, 0), "rax 0 rcx other rdx 0");
        assert_eq!((landed.gpr[4], landed.gpr[3]), (reported.gpr[4], 0xDC), "sp-same rbx-same");
        assert_eq!(call(&ctx, &mut w, "kernel32.dll", "WaitForSingleObject", &[event, 0]), 0x102, "event consumed");
    }
}
