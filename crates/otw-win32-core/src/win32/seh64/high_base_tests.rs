//! A 64-bit program mapped at its base above 4 GiB and low as well
//! (#129): its function entries are looked up, and its handlers found and
//! called, at the high address it runs at, its DISPATCHER_CONTEXT's
//! ImageBase its high base, as on Windows (#1470).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;
use crate::win32::vmem::images::public_base_tests::{lay_out_program, HIGH, LOW};

fn program() -> (ApiContext, Recorded) {
    let mut ctx = ApiContext::default();
    ctx.image_base = LOW;
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "vlc-cache-gen.exe".into(), image_base: LOW, size: 0x6000, ..Default::default() });
    let mut memory = Recorded::default();
    lay_out_program(&mut memory, LOW, HIGH);
    (ctx, memory)
}

#[test]
fn rtl_lookup_function_entry_answers_in_the_view_asked() {
    let (ctx, mut memory) = program();
    const OUT: u32 = 0x8000;
    for view in [HIGH, u64::from(LOW)] {
        let entry = call(&ctx, &mut memory, "RtlLookupFunctionEntry", &[view + 0x1050, u64::from(OUT), 0]).unwrap().wide.unwrap();
        assert_eq!(entry, view + 0x3000, "RUNTIME_FUNCTION at {view:#x}");
        assert_eq!(memory.read_u64(OUT), Some(view), "ImageBase at {view:#x}");
        assert_eq!(rd32(&mut memory, entry + 8), 0x2000, "read through the entry given");
    }
    // Past the function: none.
    assert_eq!(call(&ctx, &mut memory, "RtlLookupFunctionEntry", &[HIGH + 0x1300, u64::from(OUT), 0]).unwrap().wide, Some(0));
}

#[test]
fn a_fault_at_the_high_address_finds_its_handler_there() {
    const SP: u64 = 0x9_0000;
    const CONTEXT: u32 = 0x5000;
    let (ctx, mut memory) = program();
    memory.write_u32(RECORD, 0xC000_0005).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = HIGH + 0x1050;
    regs.gpr[4] = SP;
    crate::kernel::context64::write(&mut memory, CONTEXT, &regs);
    dispatch_and_finish(&ctx, &mut memory, RECORD.into(), CONTEXT.into(), 4);
    assert_eq!(memory.calls.len(), 1, "the program's handler: {:x?}", memory.calls);
    let (handler, args) = memory.calls[0].clone();
    assert_eq!(handler, HIGH + 0x1800, "called where the program runs");
    assert_eq!((args[0], args[1], args[2]), (u64::from(RECORD), SP, u64::from(CONTEXT)));
    // DISPATCHER_CONTEXT: ControlPc, ImageBase, FunctionEntry, the
    // language handler.
    let dc = args[3] as u32;
    assert_eq!(memory.read_u64(dc), Some(HIGH + 0x1050));
    assert_eq!(memory.read_u64(dc + 8), Some(HIGH), "ImageBase: its HMODULE");
    assert_eq!(memory.read_u64(dc + 16), Some(HIGH + 0x3000));
    assert_eq!(memory.read_u64(dc + 48), Some(HIGH + 0x1800));
}
