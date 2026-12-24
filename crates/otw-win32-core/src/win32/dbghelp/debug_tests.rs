//! The debugging API of a process no debugger is attached to, and of one
//! that debugs nothing, against Windows' answers (`dbg1613.c dbg`, run
//! 51344621535).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::dbghelp::test_support::{call, measured, process, Memory, DEBUG_X64, DEBUG_X86, ME};

const OUT: u64 = 0x9000;

#[test]
fn a_process_is_told_no_debugger_is_attached() {
    let (ctx, mut memory) = process(true);
    memory.put32(OUT, 7);
    assert_eq!(call(&ctx, &mut memory, "CheckRemoteDebuggerPresent", &[ME, OUT]), (1, 0xBEEF));
    assert_eq!(memory.u32_at(OUT), 0);
    memory.put32(OUT, 7);
    assert_eq!(call(&ctx, &mut memory, "CheckRemoteDebuggerPresent", &[0, OUT]), (0, 87));
    assert_eq!(memory.u32_at(OUT), 7, "left");
    assert_eq!(call(&ctx, &mut memory, "CheckRemoteDebuggerPresent", &[ME, 0]), (0, 87));
    assert_eq!(call(&ctx, &mut memory, "CheckRemoteDebuggerPresent", &[0x1234, OUT]), (0, 6));
    for text in [DEBUG_X64, DEBUG_X86] {
        for line in ["CheckRemoteDebuggerPresent(NULL) -> 0 err=87 out=7", "CheckRemoteDebuggerPresent(out NULL) -> 0 err=87", "CheckRemoteDebuggerPresent(bad) -> 0 err=6 out=7"] {
            assert!(measured(text, line), "{line}");
        }
    }
}

#[test]
fn nt_query_information_process_says_no_debug_port_object_or_inheritance() {
    // (class, buffer size): the status, the value, the length written.
    let query = |memory: &mut Memory, ctx: &ApiContext, class: u32, length: u32| {
        memory.put64(OUT, 0x77);
        memory.put32(OUT + 8, 0x77);
        let status = query_process(ctx, memory, ME, class, OUT, length, OUT + 8);
        (status, memory.u64_at(OUT), memory.u32_at(OUT + 8))
    };
    let (ctx, mut memory) = process(true);
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_PORT, 8), (Some(0), 0, 8));
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_OBJECT_HANDLE, 8), (Some(0xC000_0353), 0, 8), "the handle written 0");
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_FLAGS, 4), (Some(0), 1, 4), "PROCESS_NO_DEBUG_INHERIT");
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_PORT, 4), (Some(0xC000_0004), 0x77, 0x77), "length left");
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_FLAGS, 8), (Some(0xC000_0004), 0x77, 0x77));
    assert_eq!(query(&mut memory, &ctx, 0, 8).0, None, "not a debug class");
    assert!(measured(DEBUG_X64, "self isdebugger=0 remote=1,0 port=00000000,0 object=c0000353,0 flags=00000000,1 peb=0"));
    assert!(measured(DEBUG_X64, "NtQueryInformationProcess(7, 4 bytes) -> c0000004 len=119"));
    assert!(measured(DEBUG_X64, "NtQueryInformationProcess(31, 8 bytes) -> c0000004 len=119"));

    // 32-bit: four-byte pointers; the object handle left, its length said.
    let (ctx, mut memory) = process(false);
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_PORT, 4), (Some(0), 0, 4));
    assert_eq!(query(&mut memory, &ctx, PROCESS_DEBUG_OBJECT_HANDLE, 4), (Some(0xC000_0353), 0x77, 4));
    assert!(measured(DEBUG_X86, "self isdebugger=0 remote=1,0 port=00000000,0 object=c0000353,untouched flags=00000000,1 peb=0"));
    assert!(measured(DEBUG_X86, "NtQueryInformationProcess(7, 4 bytes) -> 00000000 len=4"));
    assert!(measured(DEBUG_X86, "NtQueryInformationProcess(30, 4 bytes) -> c0000353 len=4"));
}

#[test]
fn a_process_that_debugs_nothing_has_no_debug_object() {
    let (ctx, mut memory) = process(true);
    let me = u64::from(ctx.shared.borrow().pid);
    for (name, args) in [("WaitForDebugEvent", vec![OUT, 0]), ("WaitForDebugEventEx", vec![OUT, 0]), ("ContinueDebugEvent", vec![me, 1, 0x0001_0002]), ("DebugSetProcessKillOnExit", vec![0])] {
        assert_eq!(call(&ctx, &mut memory, name, &args), (0, 6), "{name}");
    }
    assert_eq!(call(&ctx, &mut memory, "DebugActiveProcess", &[me]), (0, 5), "itself");
    assert_eq!(call(&ctx, &mut memory, "DebugActiveProcess", &[0]), (0, 87));
    assert_eq!(call(&ctx, &mut memory, "DebugActiveProcess", &[0xFFFF_FFF0]), (0, 87), "no such process");
    assert_eq!(call(&ctx, &mut memory, "DebugActiveProcessStop", &[me]), (0, 5));
    assert_eq!(call(&ctx, &mut memory, "DebugBreakProcess", &[0x1234]), (0, 6));
    assert_eq!(call(&ctx, &mut memory, "DebugBreakProcess", &[ME]).0, 1, "no debugger: its break-in breaks nothing");
    for text in [DEBUG_X64, DEBUG_X86] {
        for line in [
            "WaitForDebugEvent(0) not a debugger -> 0 err=6",
            "WaitForDebugEventEx(0) not a debugger -> 0 err=6",
            "ContinueDebugEvent not a debugger -> 0 err=6",
            "DebugSetProcessKillOnExit not a debugger -> 0 err=6",
            "DebugActiveProcessStop(self) -> 0 err=5",
            "DebugActiveProcess(self) -> 0 err=5",
            "DebugActiveProcess(0) -> 0 err=87",
            "DebugActiveProcess(none) -> 0 err=87",
            "DebugBreakProcess(bad) -> 0 err=6",
        ] {
            assert!(measured(text, line), "{line}");
        }
    }
}

#[test]
fn debug_create_gives_no_engine_and_a_null_object() {
    // DBGENG's DebugCreate: Windows has the engine and answers
    // E_NOINTERFACE (0x80004002) for an interface it has not
    // ("DebugCreate(bogus) -> 80004002", icu1875.c, run 51530066778); OTW
    // has none, so every interface is one it has not (#1875).
    for wide in [true, false] {
        let (ctx, mut memory) = process(wide);
        memory.put64(OUT, 0x5555_5555_5555_5555);
        assert_eq!(call(&ctx, &mut memory, "DebugCreate", &[0x9100, OUT]).0, 0x8000_4002);
        if wide {
            assert_eq!(memory.u64_at(OUT), 0, "the object NULL");
        } else {
            assert_eq!(memory.u64_at(OUT), 0x5555_5555_0000_0000, "a 32-bit pointer NULL, the rest left");
        }
        assert_eq!(call(&ctx, &mut memory, "DebugCreate", &[0x9100, 0]).0, 0x8000_4002, "no out pointer");
    }
    assert_eq!(arg_count("DebugCreate"), Some(2));
}
