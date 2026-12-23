//! Tests of the unwind after the top-level filter: a 64-bit process's frames are unwound before it ends, as `rtl1445.c` rounds 3 and 4 measured on Windows (#1573).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::collided_tests::*;
use super::test_support::*;
use super::*;

/// Windows' lines of round 3 (x64) and round 4 (x64, Server 2025; 2022's
/// differ only in a dispatching call's TargetIp, which is left over).
const ROUND3: &str = include_str!("../testdata/rtl1445-round3-x64-windows.txt");
const ROUND4: &str = include_str!("../testdata/rtl1445-round4-x64-windows.txt");

const FILTER: u64 = BASE + 0x8100;
const OUTER_FINALLY: u64 = BASE + 0x8300;
const INNER_FINALLY: u64 = BASE + 0x8400;
/// The language handler of the generated function between the two (the
/// probe's H): one of its own, not `__C_specific_handler`.
const RAW: u64 = BASE + 0x8800;
const VEH: u64 = BASE + 0x8A00;
const VCH: u64 = BASE + 0x8B00;
const THUNKS: u32 = 0x7F00_0000;

/// The probe's stack: `outer` (a `__try`/`__finally`, C) called `middle`
/// (the function whose language handler is RAW), which called `inner`
/// (a `__try`/`__finally`, A), which raises `code`; a vectored handler and
/// a vectored continue handler, and a top-level filter answering
/// EXCEPTION_EXECUTE_HANDLER when `filter`. The program's memory, the
/// context, and the outcome of the raise.
fn run(code: u32, filter: bool, setup: impl FnOnce(&mut Nested)) -> (Nested, ApiContext, Option<u32>) {
    let mut memory = Nested::default();
    let finally = |begin, end, handler| CScope { begin, end, handler, jump: 0 };
    x64_image_with(
        &mut memory,
        &[
            (0x1000, 0x1100, NESTED_HANDLER, &[finally(0x1010, 0x1020, 0x8300)]),
            (0x2000, 0x2100, RAW, &[]),
            (0x3000, 0x3100, NESTED_HANDLER, &[finally(0x3010, 0x3020, 0x8400)]),
        ],
    );
    memory.raw = RAW;
    memory.filters = vec![FILTER];
    memory.watchers = vec![VEH, VCH];
    collided_stack(&mut memory);
    setup(&mut memory);
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    ctx.builtin = Rc::new(HashMap::from([("__dynamic_base".to_string(), THUNKS)]));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.nt.vectored = vec![(1, VEH)];
        shared.nt.continue_handlers = vec![(2, VCH)];
        shared.unhandled_filter = if filter { FILTER } else { 0 };
    }
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut memory, "RaiseException", &[code as u64, 0, 0, 0]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    (memory, ctx, outcome.exit_code)
}

/// A case's handler calls in the probe's words, (who, code, flags), and
/// the process's exit code.
fn windows(lines: &str, case: &str) -> (Vec<(String, u32, u32)>, u32) {
    let hex = |word: &str| u32::from_str_radix(word.trim_start_matches("0x"), 16).unwrap();
    let mut calls = Vec::new();
    let mut exit = None;
    for line in lines.lines() {
        let Some(rest) = line.strip_prefix(case).and_then(|rest| rest.strip_prefix(' ')) else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        match words.as_slice() {
            ["exit:", code] => exit = Some(hex(code)),
            [who, "finally", "abnormal", "1"] => calls.push((format!("{who} finally"), 0, 0)),
            [_, "finally", "done"] => {}
            [who, .., "code", code, "flags", flags] => calls.push((who.trim_end_matches(':').to_string(), hex(code), hex(flags))),
            [who, number, "code", code, "flags", flags, ..] if *who == "uef" && number.ends_with(':') => calls.push(("uef".into(), hex(code), hex(flags))),
            [who, "code", code, "flags", flags, ..] => calls.push((who.trim_end_matches(':').to_string(), hex(code), hex(flags))),
            _ => panic!("{line}"),
        }
    }
    (calls, exit.unwrap_or_else(|| panic!("no exit line of {case}")))
}

/// OTW's calls in the probe's words; RAW's left out for round 3, whose
/// program has no such frame.
fn ours(memory: &Nested, with_raw: bool) -> Vec<(String, u32, u32)> {
    memory
        .log
        .iter()
        .filter(|&&(func, _, _)| with_raw || func != RAW)
        .map(|&(func, code, flags)| {
            let who = match func {
                VEH => "veh",
                VCH => "vch",
                FILTER => "uef",
                RAW => "h",
                INNER_FINALLY => "inner finally",
                OUTER_FINALLY => "outer finally",
                _ => panic!("{func:#x}"),
            };
            (who.to_string(), code, flags)
        })
        .collect()
}

fn replay(lines: &str, case: &str, code: u32, filter: bool, setup: impl FnOnce(&mut Nested)) -> Nested {
    let (memory, ctx, exit) = run(code, filter, setup);
    let (calls, windows_exit) = windows(lines, case);
    assert_eq!(ours(&memory, lines == ROUND4), calls, "{case}");
    assert_eq!(exit.or(memory.exit), Some(windows_exit), "{case}: the exit code");
    let shared = ctx.shared.borrow();
    assert!(shared.seh.collided.is_empty(), "{case}: no unwind left running");
    memory
}

#[test]
fn after_the_filter_the_finally_blocks_run_innermost_first_then_the_process_ends() {
    // r3_uef and r3_uef_default: both __finally blocks, abnormally, after
    // the filter (or with none), and no continue handler.
    replay(ROUND3, "r3_uef", 0xE000_1447, true, |_| {});
    replay(ROUND3, "r3_uef_default", 0xE000_1447, false, |_| {});
}

#[test]
fn each_frames_language_handler_is_called_unwinding_with_the_exceptions_own_record() {
    for (case, filter) in [("r4_lang", true), ("r4_lang_default", false)] {
        let memory = replay(ROUND4, case, 0xE000_1449, filter, |_| {});
        // The record the frames saw dispatching, its flags now
        // EXCEPTION_UNWINDING alone (0x80 gone); the frame's own context
        // (its Rip the return into it); a TargetIp in NTDLL (the thread
        // start's __except block): an unwind to that frame, not an exit
        // unwind.
        let [(dispatching, _, _), (unwinding, target, rip)] = memory.raw_calls[..] else { panic!("{:x?}", memory.raw_calls) };
        assert_eq!(unwinding, dispatching, "{case}: rec first");
        assert_eq!(rip, BASE + 0x2015, "{case}");
        assert!(target >= THUNKS as u64, "{case}: TargetIp {target:#x} is NTDLL's");
    }
}

#[test]
fn an_exception_raised_in_a_finally_while_unwinding_ends_the_process_with_its_code() {
    // r4_raise / r4_raise_default: the second exception is dispatched from
    // the frame being unwound (collided: A does not run again), the filter
    // is asked again, its own unwind runs the rest, and the process ends
    // with its code.
    for (case, filter) in [("r4_raise", true), ("r4_raise_default", false)] {
        let memory = replay(ROUND4, case, 0xE000_1449, filter, |memory| {
            memory.raiser = INNER_FINALLY;
            memory.raise = Some(0xE000_144A);
        });
        let records: Vec<u32> = memory.raw_calls.iter().map(|call| call.0).collect();
        assert_eq!(records.len(), 3, "{case}");
        assert_ne!(records[1], records[0], "{case}: rec other");
        assert_eq!(records[2], records[1], "{case}: the second exception's own record unwinds");
    }
}

#[test]
fn a_handler_answering_otherwise_while_unwinding_gets_status_invalid_disposition() {
    // r4_hret0: ExceptionContinueExecution while unwinding.
    // STATUS_INVALID_DISPOSITION (0x81) is raised: the frames see it with
    // EXCEPTION_NESTED_CALL (0x91), the filter is not asked, the continue
    // handler sees it (0x81), and the process ends with it; the outer
    // __finally never runs.
    let mut memory = replay(ROUND4, "r4_hret0", 0xE000_1449, true, |memory| memory.raw_unwinding = Some(0));
    let records: Vec<u32> = memory.raw_calls.iter().map(|call| call.0).collect();
    assert_eq!(records.len(), 3);
    assert_ne!(records[2], records[0], "rec other");
    assert_eq!(memory.read_u64(records[2] + 0x10).map(|address| address >= THUNKS as u64), Some(true), "raised from NTDLL");
}

#[test]
fn an_exception_a_frame_takes_is_not_unwound_at_exit() {
    // The hot path: a frame's __except takes it; the unwind goes to that
    // frame alone (as before), no exit unwind, the program goes on.
    let mut memory = Nested::default();
    x64_image_with(
        &mut memory,
        &[
            (0x1000, 0x1100, NESTED_HANDLER, &[CScope { begin: 0x1010, end: 0x1020, handler: 0x8100, jump: 0x1080 }]),
            (0x2000, 0x2100, RAW, &[]),
            (0x3000, 0x3100, NESTED_HANDLER, &[CScope { begin: 0x3010, end: 0x3020, handler: 0x8400, jump: 0 }]),
        ],
    );
    memory.raw = RAW;
    memory.filters = vec![FILTER];
    let (_, _, outer) = collided_stack(&mut memory);
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut memory, "RaiseException", &[E1 as u64, 0, 0, 0]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert_eq!(outcome.exit_code, None);
    let flags: Vec<u32> = memory.log.iter().map(|call| call.2).collect();
    assert_eq!(memory.ran, vec![(FILTER, E1), (INNER_FINALLY, 0)]);
    assert_eq!(
        flags,
        [EH_SOFTWARE_ORIGINATE, EH_SOFTWARE_ORIGINATE, 0, EH_SOFTWARE_ORIGINATE | EH_UNWINDING],
        "RAW dispatching, the __except's filter, A, RAW unwinding to the __except's frame"
    );
    let resumed = memory.resumed.expect("resumes at the __except block");
    assert_eq!((resumed.rip, resumed.gpr[4]), (BASE + 0x1080, outer));
}
