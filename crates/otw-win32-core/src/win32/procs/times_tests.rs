//! GetProcessTimes of a child that runs and of one that ended, its
//! handles still open, against what Windows printed for `pt2046.c`
//! (testdata/pt2046-windows.txt, #2046: Chromium's ProcessMetrics CHECKs
//! that it answers for a child that ended, and VS Code's main process
//! stopped there), for 32- and 64-bit callers. The kernel and user times
//! are what the processes spent (Windows' differ run to run): not
//! compared.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/pt2046-windows.txt");
const SEED: u64 = 0x1122_3344_5566_7788;
const TIMES: u32 = 0x800;
const OUT: u32 = 0x900;
const ALL: u32 = 0x1F_FFFF; // PROCESS_ALL_ACCESS
const LIMITED: u32 = 0x1000; // PROCESS_QUERY_LIMITED_INFORMATION
const SYNCHRONIZE: u32 = 0x10_0000;

/// A call as a program's import makes it (its arguments as wide as the
/// program's pointers; -1 as such a program passes it).
fn kernel32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::syscall::{Args, SystemCalls};
    let x64 = ctx.shared.borrow().x64;
    let wide = |a: u32| if x64 && a == u32::MAX { u64::MAX } else { u64::from(a) };
    let args = Args::new(args.iter().map(|&a| wide(a)).collect(), x64);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

fn error(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    if ctx.shared.borrow().x64 {
        let teb = memory.current_tib();
        return memory.read_u32(teb + crate::win32::native::TEB_LAST_ERROR).unwrap();
    }
    ctx.shared.borrow().last_error
}

fn set_error(ctx: &ApiContext, memory: &mut Sparse, value: u32) {
    ctx.shared.borrow_mut().last_error = value;
    if ctx.shared.borrow().x64 {
        let teb = memory.current_tib();
        memory.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, value).unwrap();
    }
}

/// The probe's `times`: its line, the kernel and user times as `*`.
fn times(ctx: &ApiContext, memory: &mut Sparse, label: &str, process: u32) -> String {
    for i in 0..4 {
        memory.write_bytes(TIMES + 8 * i, &SEED.to_le_bytes()).unwrap();
    }
    set_error(ctx, memory, 0);
    let r = kernel32(ctx, memory, "GetProcessTimes", &[process, TIMES, TIMES + 8, TIMES + 16, TIMES + 24]);
    let e = error(ctx, memory);
    let value = |memory: &mut Sparse, i: u32| u64::from_le_bytes(memory.read_bytes(TIMES + 8 * i, 8).unwrap().try_into().unwrap());
    let (c, x) = (value(memory, 0), value(memory, 1));
    let what = |v: u64| if v == SEED { "seed" } else if v == 0 { "0" } else { "set" };
    let mut line = format!("{label}: ret {r} err {e} creation {} exit {} kernel * user *", what(c), what(x));
    if r != 0 && x != SEED && x != 0 {
        line += &format!(" exit>=creation {}", u32::from(x >= c));
    }
    line
}

/// Windows' line, the kernel and user times as `*`.
fn windows(line: &str) -> String {
    let words: Vec<&str> = line.split(' ').collect();
    match words.iter().position(|&w| w == "kernel") {
        Some(at) => [&words[..at], &["kernel", "*", "user", "*"], &words[at + 4..]].concat().join(" "),
        None => line.to_owned(),
    }
}

fn duplicate(ctx: &ApiContext, memory: &mut Sparse, handle: u32, access: u32, options: u32) -> u32 {
    memory.write_u32(OUT, 0).unwrap();
    assert_eq!(kernel32(ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, access, 0, options]), 1);
    memory.read_u32(OUT).unwrap()
}

#[test]
fn a_child_s_times_answer_while_it_runs_and_after_it_ended() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let me = ctx.shared.borrow().pid;
        let child = kobj::with(|k| k.new_pid(me, true));
        let process = kernel32(&ctx, &mut m, "OpenProcess", &[ALL, 0, child]);
        assert_ne!(process, 0);
        let mut out = vec![times(&ctx, &mut m, "suspended", process)];
        let limited = duplicate(&ctx, &mut m, process, LIMITED, 0);
        let none = duplicate(&ctx, &mut m, process, SYNCHRONIZE, 0);
        out.push(times(&ctx, &mut m, "running", process));
        kobj::with(|k| k.end(child, 3));
        out.push(format!("wait: {}", kernel32(&ctx, &mut m, "WaitForSingleObject", &[process, 0])));
        kernel32(&ctx, &mut m, "GetExitCodeProcess", &[process, OUT]);
        out.push(format!("exit code: {}", m.read_u32(OUT).unwrap()));
        out.push(times(&ctx, &mut m, "ended", process));
        out.push(times(&ctx, &mut m, "ended limited copy", limited));
        out.push(times(&ctx, &mut m, "ended synchronize copy", none));
        // (No thread handle here: the probe's closing of it changes
        // nothing.)
        out.push(times(&ctx, &mut m, "ended thread closed", process));
        let again = duplicate(&ctx, &mut m, process, 0, 2); // DUPLICATE_SAME_ACCESS
        kernel32(&ctx, &mut m, "CloseHandle", &[process]);
        out.push(times(&ctx, &mut m, "ended copy after original closed", again));
        kernel32(&ctx, &mut m, "CloseHandle", &[limited]);
        out.push(times(&ctx, &mut m, "closed handle", limited));
        out.push(times(&ctx, &mut m, "null", 0));
        out.push(times(&ctx, &mut m, "self", u32::MAX));
        let windows: Vec<String> = WINDOWS.lines().map(windows).collect();
        assert_eq!(out, windows, "x64={x64}");
    }
}
