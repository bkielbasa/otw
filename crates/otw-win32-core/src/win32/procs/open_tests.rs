//! OpenProcess and GetExitCodeProcess of running, ended and
//! never-existing process ids against Windows' answers (`pid1931.c`,
//! #1931: KeePassXC's QLockFile judges its lock stale by them), for 32-
//! and 64-bit callers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/pid1931-windows.txt");
const LIMITED: u32 = 0x1000; // PROCESS_QUERY_LIMITED_INFORMATION
const OUT: u32 = 0x800;
const BEEF: u32 = 0xBEEF;

/// A call as a program's import makes it (its arguments as wide as the
/// program's pointers).
fn kernel32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::syscall::{Args, SystemCalls};
    let x64 = ctx.shared.borrow().x64;
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), x64);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// The OpenProcess line the probe printed for `key`, after the key.
fn measured(key: &str) -> &'static str {
    let prefix = format!("{key} open=");
    WINDOWS.lines().find(|l| l.starts_with(&prefix)).map(|l| &l[key.len() + 1..]).unwrap_or_else(|| panic!("{key} measured"))
}

/// SetLastError(BEEF): a 64-bit thread's is in its TEB.
fn beef(ctx: &ApiContext, memory: &mut Sparse) {
    ctx.shared.borrow_mut().last_error = BEEF;
    if ctx.shared.borrow().x64 {
        let teb = memory.current_tib();
        memory.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, BEEF).unwrap();
    }
}

/// What the probe printed for OpenProcess(LIMITED, FALSE, `pid`) and
/// GetExitCodeProcess of what it gave, done the same way here.
fn open_line(ctx: &ApiContext, memory: &mut Sparse, pid: u32) -> String {
    beef(ctx, memory);
    let handle = kernel32(ctx, memory, "OpenProcess", &[LIMITED, 0, pid]);
    let err = ctx.shared.borrow().last_error;
    if handle == 0 {
        return format!("open=fail err={err}");
    }
    let _ = memory.write_u32(OUT, 0xDEAD);
    beef(ctx, memory);
    let got = kernel32(ctx, memory, "GetExitCodeProcess", &[handle, OUT]);
    let code = memory.read_u32(OUT).unwrap();
    let code_err = if got != 0 { 0 } else { ctx.shared.borrow().last_error };
    kernel32(ctx, memory, "CloseHandle", &[handle]);
    format!("open=ok err={err} exitcode_ret={got} exitcode={code} exitcode_err={code_err}")
}

fn process(x64: bool) -> (ApiContext, Sparse, u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let pid = ctx.shared.borrow().pid;
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), pid)
}

#[test]
fn ids_no_process_has_are_err_invalid_parameter() {
    for x64 in [false, true] {
        let (ctx, mut memory, _) = process(x64);
        for (key, pid) in [("id-0", 0), ("id-1", 1), ("id-2", 2), ("id-3", 3), ("id-7ffffffc", 0x7FFF_FFFC), ("id-fffffffc", 0xFFFF_FFFC)] {
            assert_eq!(open_line(&ctx, &mut memory, pid), measured(key), "{key} x64={x64}");
        }
    }
}

/// The id's low two bits are not looked at: this process's id plus 1, 2
/// or 3 opens this process.
#[test]
fn an_id_is_read_without_its_low_two_bits() {
    for x64 in [false, true] {
        let (ctx, mut memory, me) = process(x64);
        for (key, pid) in [("self", me), ("self+1", me + 1), ("self+2", me + 2), ("self+3", me + 3)] {
            assert_eq!(open_line(&ctx, &mut memory, pid), measured(key), "{key} x64={x64}");
        }
    }
}

/// A child running answers STILL_ACTIVE; one that ended, its handles
/// still open (its parent's process or thread handle), its exit code.
#[test]
fn a_child_running_or_ended_opens_with_its_exit_code() {
    for x64 in [false, true] {
        let (ctx, mut memory, me) = process(x64);
        let child = kobj::with(|k| k.new_pid(me, false));
        assert!(child % 4 == 0 && child > 4 && child != me);
        assert_eq!(open_line(&ctx, &mut memory, child), measured("running"), "x64={x64}");
        kobj::with(|k| k.end(child, 3));
        assert_eq!(open_line(&ctx, &mut memory, child), measured("running-ended-handles-open"), "x64={x64}");
        let other = kobj::with(|k| k.new_pid(me, false));
        assert_ne!(other, child, "two children, two ids");
        kobj::with(|k| k.end(other, 7));
        assert_eq!(open_line(&ctx, &mut memory, other), measured("ended-handles-open"), "x64={x64}");
        assert_eq!(open_line(&ctx, &mut memory, other), measured("ended-thread-handle-open"), "x64={x64}");
    }
}
