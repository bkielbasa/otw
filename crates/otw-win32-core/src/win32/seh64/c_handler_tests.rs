//! Tests of __C_specific_handler: finally blocks, filters and handlers above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

#[test]
fn finally_blocks_run_while_unwinding() {
    // MinGW's code names msvcrt!__C_specific_handler for its __finally.
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, EH_UNWINDING);
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0, DC.into()), 1);
    assert_eq!(memory.calls, vec![(BASE + 0x500, vec![1, 0x7000])]);
    assert_eq!(memory.read_u32(DC + 0x48), Some(1), "the scope is done");
    // Outside the range: nothing runs.
    let mut memory = Recorded::default();
    setup(&mut memory, 0x210, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, EH_UNWINDING);
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0, DC.into()), 1);
    assert!(memory.calls.is_empty());
}

#[test]
fn filters_decide_while_dispatching() {
    let ctx = ApiContext::default();
    // The filter says EXCEPTION_CONTINUE_SEARCH (0): look further out.
    let mut memory = Recorded::default();
    setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }, 0);
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into()), 1);
    assert_eq!(memory.calls.len(), 1);
    assert_eq!(memory.calls[0].0, BASE + 0x600);
    assert_eq!(memory.calls[0].1[1], 0x7000, "the frame goes second");
    // EXCEPTION_CONTINUE_EXECUTION (-1): resume where it happened.
    let mut memory = Recorded { verdict: u32::MAX as u64, ..Recorded::default() };
    setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }, 0);
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into()), 0);
    // A __finally is not asked while dispatching.
    let mut memory = Recorded::default();
    setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, 0);
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0, DC.into()), 1);
    assert!(memory.calls.is_empty());
}

#[test]
fn handlers_and_filters_above_4_gib_are_called_at_their_whole_address() {
    // #271: each was called at the low 32 bits of its address.
    // A __finally and a filter of a module above 4 GiB (base + RVA).
    let ctx = ApiContext::default();
    let high_base = HIGH & !0xFFFF;
    for (flags, scope) in [
        (EH_UNWINDING, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }),
        (0, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }),
    ] {
        let mut memory = Recorded::default();
        setup(&mut memory, 0x110, scope, flags);
        memory.write_u64(DC, high_base + 0x110).unwrap();
        memory.write_u64(DC + 8, high_base).unwrap();
        c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into());
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].0, high_base + scope.handler as u64);
    }

    // A vectored handler, then the top-level filter.
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    crate::win32::nt::call(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, HIGH]);
    let set = call(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[HIGH + 0x40]).unwrap();
    assert_eq!(set.wide, Some(0), "no filter before");
    assert_eq!(arg_count("SetUnhandledExceptionFilter"), Some(1));
    memory.write_u32(RECORD, 0xE043_4352).unwrap();
    dispatch_and_finish(&ctx, &mut memory, RECORD.into(), 0x4000, 4);
    let called: Vec<u64> = memory.calls.iter().map(|(f, _)| *f).collect();
    assert_eq!(called, vec![HIGH, HIGH + 0x40]);
    // The previous filter comes back whole.
    let again = call(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[0]).unwrap();
    assert_eq!(again.wide, Some(HIGH + 0x40));

    // The callback that finds a function entry in generated code.
    let ctx = ApiContext::default();
    let mut memory = Recorded { verdict: 0x9000, ..Recorded::default() };
    crate::win32::nt6::call(&ctx, &mut memory, "RtlInstallFunctionTableCallback", &[0x7_0003, 0x7_0000, 0x1_0000, HIGH, 0x42, 0]);
    assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), Some((0x7_0000, 0x9000)));
    assert_eq!(memory.calls, vec![(HIGH, vec![0x7_1234, 0x42])]);
}
