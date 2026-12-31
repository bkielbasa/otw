//! Tests of the function lookup and the virtual unwind on x64.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::memory::FullRegisters;
use crate::win32::seh64::*;
use crate::win32::seh64::test_support::*;
use crate::win32::{ApiContext, GuestMemory};

#[test]
fn bsearchs_machine_code_unwinds_to_its_caller() {
    // bsearch runs as OTW's machine code that calls the program's
    // comparison function (#256). An exception that function raises
    // (or a stack walk from it) must get through bsearch's frame to its
    // caller, as through msvcrt's own bsearch: its function table is
    // registered where the code is placed.
    const AT: u64 = 0x7_0000;
    const SP: u64 = 0x9_0000;
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    let native = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("bsearch").unwrap(), slow: true };
    memory.write_bytes(AT as u32, &crate::kernel::syscall::placed(native, AT, 0x6_0000)).unwrap();
    crate::win32::native::placed_at(&ctx, native, AT);
    // Inside its body, past the call to the comparison function.
    let return_from_compare = AT + 0x6B;
    let (base, entry) = lookup(&ctx, &mut memory, return_from_compare).expect("bsearch's function entry");
    assert_eq!((base, entry), (AT, AT + 0xBC));
    assert_eq!(lookup(&ctx, &mut memory, AT + 0x200), None, "past its code: not bsearch's");
    // Its frame: 0x20 of home space, then r14, r13, r12, rdi, rsi, rbp,
    // rbx as pushed, then the return address into its caller.
    let saved = [(14usize, 0xE14u64), (13, 0xE13), (12, 0xE12), (7, 0xED1), (6, 0xE51), (5, 0xEB9), (3, 0xEB3)];
    for (i, &(_, value)) in saved.iter().enumerate() {
        memory.write_bytes((SP + 0x20 + 8 * i as u64) as u32, &value.to_le_bytes()).unwrap();
    }
    memory.write_bytes((SP + 0x58) as u32, &0x14_0001_2345u64.to_le_bytes()).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = return_from_compare;
    regs.gpr[4] = SP;
    virtual_unwind(&mut memory, 1, base, entry, &mut regs);
    assert_eq!(regs.rip, 0x14_0001_2345, "back in bsearch's caller");
    assert_eq!(regs.gpr[4], SP + 0x60, "the caller's stack pointer");
    for (register, value) in saved {
        assert_eq!(regs.gpr[register], value, "register {register} as the caller had it");
    }
}

#[test]
fn qsorts_machine_code_unwinds_to_its_caller() {
    // qsort runs as OTW's machine code that calls the program's
    // comparison function (#261): an exception from that function
    // unwinds through qsort's frame to its caller.
    const AT: u64 = 0x7_0000;
    const SP: u64 = 0x9_0000;
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    let native = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("qsort").unwrap(), slow: true };
    memory.write_bytes(AT as u32, &crate::kernel::syscall::placed(native, AT, 0x6_0000)).unwrap();
    crate::win32::native::placed_at(&ctx, native, AT);
    // Inside its body, past a call to the comparison function.
    assert_eq!(memory.read_bytes(AT as u32 + 0xB0, 3).unwrap(), [0x41, 0xFF, 0xD4], "call r12");
    let return_from_compare = AT + 0xB3;
    let (base, entry) = lookup(&ctx, &mut memory, return_from_compare).expect("qsort's function entry");
    assert_eq!((base, entry), (AT, AT + 0x27C));
    // Its frame: 0x408 bytes (home space and the stack of parts), then
    // r15, r14, r13, r12, rdi, rsi, rbp, rbx as pushed, then the return
    // address into its caller.
    let saved = [(15usize, 0xE15u64), (14, 0xE14), (13, 0xE13), (12, 0xE12), (7, 0xED1), (6, 0xE51), (5, 0xEB9), (3, 0xEB3)];
    for (i, &(_, value)) in saved.iter().enumerate() {
        memory.write_bytes((SP + 0x408 + 8 * i as u64) as u32, &value.to_le_bytes()).unwrap();
    }
    memory.write_bytes((SP + 0x448) as u32, &0x14_0001_2345u64.to_le_bytes()).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = return_from_compare;
    regs.gpr[4] = SP;
    virtual_unwind(&mut memory, 1, base, entry, &mut regs);
    assert_eq!(regs.rip, 0x14_0001_2345, "back in qsort's caller");
    assert_eq!(regs.gpr[4], SP + 0x450, "the caller's stack pointer");
    for (register, value) in saved {
        assert_eq!(regs.gpr[register], value, "register {register} as the caller had it");
    }
    // Its exchange, after the function's range, is a leaf called from
    // the body (an element it cannot write faults there): one step
    // back into the body, then through the frame as above.
    let in_swap = AT + 0x230;
    assert_eq!(lookup(&ctx, &mut memory, in_swap), None);
    memory.write_bytes((SP - 8) as u32, &return_from_compare.to_le_bytes()).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = in_swap;
    regs.gpr[4] = SP - 8;
    let leaf = step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &regs, false, &mut Vec::new()).expect("a leaf's step");
    assert_eq!((leaf.next.rip, leaf.next.gpr[4]), (return_from_compare, SP));
    let body = step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &leaf.next, true, &mut Vec::new()).expect("qsort's step");
    assert_eq!((body.next.rip, body.next.gpr[4]), (0x14_0001_2345, SP + 0x450));
}

#[test]
fn a_fault_in_a_machine_code_leaf_reaches_the_callers_handler() {
    // strlen(NULL) inside a __try: strlen is OTW's machine code, placed
    // outside every module and with no function entry. Windows unwinds
    // code with no entry as a leaf (the return address at RSP), so the
    // caller's handler is asked. The walk used to end there, the
    // exception unhandled (#262).
    const AT: u64 = 0x7_0000;
    const SP: u64 = 0x9_0000;
    const CONTEXT: u32 = 0x5000;
    let strlen = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("strlen").unwrap(), slow: false };
    let dispatched = |placed: bool| {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let mut memory = Recorded::default();
        module_with_a_handler(&mut memory);
        memory.write_bytes(AT as u32, strlen.code).unwrap();
        if placed {
            crate::win32::native::placed_at(&ctx, strlen, AT);
        }
        // Called from the module's function, past its prologue.
        memory.write_bytes(SP as u32, &(BASE + 0x1050).to_le_bytes()).unwrap();
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = AT + 3;
        regs.gpr[4] = SP;
        crate::kernel::context64::write(&mut memory, CONTEXT, &regs);
        dispatch_and_finish(&ctx, &mut memory, RECORD.into(), CONTEXT.into(), 4);
        memory.calls
    };
    let calls = dispatched(true);
    assert_eq!(calls.len(), 1, "the module's handler: {calls:x?}");
    let (handler, args) = &calls[0];
    assert_eq!(*handler, BASE + 0x1800);
    assert_eq!(args[0], RECORD as u64);
    assert_eq!(args[1], SP + 8, "the function's frame: its stack pointer, past the return address");
    assert_eq!(args[2], CONTEXT as u64);
    // Code that is not OTW's leaf, outside every module: the end of
    // the stack, as before.
    assert!(dispatched(false).is_empty());
    // BaseThreadInitThunk makes a frame and has no unwind data: a walk
    // ends there, as at the start of the stack.
    let ctx = ApiContext::default();
    let thunk = crate::win32::native::kernel_native("BaseThreadInitThunk").unwrap();
    crate::win32::native::placed_at(&ctx, thunk, AT);
    assert!(!crate::win32::native::is_leaf(&ctx, AT + 4));
}

#[test]
fn a_cold_piece_of_a_function_is_looked_up_and_unwound_as_the_function() {
    // clr.dll keeps rarely run blocks away from their functions: the
    // block's .pdata entry has the low bit of UnwindData set and holds
    // the RVA of the function's entry. RtlLookupFunctionEntry gives the
    // function's entry, as Windows does: a handler that reads it
    // (__GSHandlerCheck_EH finds the frame's cookie through its frame
    // register) saw the block's entry and failed fast with 0xC0000409
    // when a C++ exception left the block (#443).
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    let mut memory = Recorded::default();
    module_with_a_handler(&mut memory);
    // A second entry: the block at 0x1A00..0x1A40, pointing at the first.
    memory.write_u32(BASE as u32 + 0x80 + 24 + 112 + 3 * 8 + 4, 24).unwrap();
    for (i, value) in [0x1A00u32, 0x1A40, 0x3000 | 1].into_iter().enumerate() {
        memory.write_u32(BASE as u32 + 0x300C + 4 * i as u32, value).unwrap();
    }
    assert_eq!(lookup(&ctx, &mut memory, BASE + 0x1A20), Some((BASE, BASE + 0x3000)));
    assert_eq!(lookup(&ctx, &mut memory, BASE + 0x1020), Some((BASE, BASE + 0x3000)));

    // Unwound from the block's second byte with the function's entry:
    // the whole frame (sub rsp, 0x28), not the function's prolog.
    const S: u64 = 0x8_0000;
    memory.write_u64((S + 0x28) as u32, BASE + 0x9999).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = BASE + 0x1A02;
    regs.gpr[4] = S;
    let (handler, data, frame) = virtual_unwind(&mut memory, 1, BASE, BASE + 0x3000, &mut regs);
    assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x9999, S + 0x30));
    assert_eq!((handler, data, frame), (BASE + 0x1800, BASE + 0x200C, S));
    // Given the block's own entry, RtlVirtualUnwind reads the
    // function's RUNTIME_FUNCTION (at an odd address) as unwind data,
    // as Windows does (scripts/windows-oracle/netfx443.c): here no
    // codes, so a leaf's return.
    memory.write_u64(S as u32, BASE + 0x7777).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = BASE + 0x1A02;
    regs.gpr[4] = S;
    virtual_unwind(&mut memory, 0, BASE, BASE + 0x300C, &mut regs);
    assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x7777, S + 8));

    // An exception in the block: the handler's dispatcher context
    // names the function's entry.
    const CONTEXT: u32 = 0x5000;
    memory.write_u32(RECORD, 0xE06D_7363).unwrap();
    regs.rip = BASE + 0x1A02;
    regs.gpr[4] = S;
    crate::kernel::context64::write(&mut memory, CONTEXT, &regs);
    dispatch_and_finish(&ctx, &mut memory, RECORD.into(), CONTEXT.into(), 4);
    let (handler, args) = memory.calls[0].clone();
    assert_eq!(handler, BASE + 0x1800);
    assert_eq!(args[1], S, "the frame");
    let dc = args[3] as u32;
    assert_eq!(memory.read_u64(dc + 0x10), Some(BASE + 0x3000), "FunctionEntry");
    assert_eq!(memory.read_u64(dc + 0x38), Some(BASE + 0x200C), "HandlerData");
}

#[test]
fn a_piece_in_an_added_table_is_looked_up_as_its_function() {
    // Windows, for a table of RtlAddFunctionTable (the oracle's
    // "added: piece 0x200-0x240 -> the function's entry").
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    const AT: u64 = 0x10_0000;
    for (i, value) in [0x100u32, 0x180, 0x2000, 0x200, 0x240, 0x1000 | 1].into_iter().enumerate() {
        memory.write_u32((AT + 0x1000) as u32 + 4 * i as u32, value).unwrap();
    }
    crate::win32::nt::call(&ctx, &mut memory, "RtlAddFunctionTable", &[AT + 0x1000, 2, AT]);
    assert_eq!(lookup(&ctx, &mut memory, AT + 0x220), Some((AT, AT + 0x1000)));
    assert_eq!(lookup(&ctx, &mut memory, AT + 0x120), Some((AT, AT + 0x1000)));
}

#[test]
fn generated_code_is_looked_up_through_the_programs_callback() {
    // The .NET runtime's JIT-compiled code: RtlInstallFunctionTableCallback
    // over its code heap; the callback finds the function's entry.
    let ctx = ApiContext::default();
    let mut memory = Recorded { verdict: 0x9000, ..Recorded::default() };
    crate::win32::nt6::call(&ctx, &mut memory, "RtlInstallFunctionTableCallback", &[0x7_0003, 0x7_0000, 0x1_0000, 0x8000, 0x42, 0]);
    assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), Some((0x7_0000, 0x9000)));
    assert_eq!(memory.calls, vec![(0x8000, vec![0x7_1234, 0x42])]);
    assert_eq!(lookup(&ctx, &mut memory, 0x9_0000), None, "outside its range: not asked");
    assert_eq!(memory.calls.len(), 1);
    // The callback finding nothing: no entry (a leaf function).
    memory.verdict = 0;
    assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), None);
    // Deleted: not asked any more.
    crate::win32::nt::call(&ctx, &mut memory, "RtlDeleteFunctionTable", &[0x7_0003]);
    assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), None);
    assert_eq!(memory.calls.len(), 2);
}

/// A function at BASE+0x5000 whose prolog is
///   push rbp; push rbx; push rsi; sub rsp, 0x40;
///   mov [rsp+0x30], rdi; movaps [rsp+0x20], xmm6; lea rbp, [rsp+0x10]
/// with its UNWIND_INFO at BASE+0x6000 and RUNTIME_FUNCTION at
/// BASE+0x7000. Returns the entry's address.
fn function_saving_registers(memory: &mut Recorded) -> u64 {
    let info = BASE as u32 + 0x6000;
    // Version 1, no handler; a 0x1C-byte prolog; 9 code slots; rbp
    // is the frame register, at offset 1 (*16).
    let mut unwind = vec![1u8, 0x1C, 9, 0x15];
    // The codes, last prolog instruction first: offset, op | info << 4.
    for code in [
        [0x1C, 0x03], // UWOP_SET_FPREG
        [0x18, 0x68], // UWOP_SAVE_XMM128 xmm6, at frame + 2 * 16
        [0x02, 0x00],
        [0x12, 0x74], // UWOP_SAVE_NONVOL rdi, at frame + 6 * 8
        [0x06, 0x00],
        [0x0D, 0x72], // UWOP_ALLOC_SMALL 0x40
        [0x03, 0x60], // UWOP_PUSH_NONVOL rsi
        [0x02, 0x30], // UWOP_PUSH_NONVOL rbx
        [0x01, 0x50], // UWOP_PUSH_NONVOL rbp
        [0x00, 0x00], // (padding to an even count)
    ] {
        unwind.extend_from_slice(&code);
    }
    memory.write_bytes(info, &unwind).unwrap();
    let entry = BASE as u32 + 0x7000;
    for (i, value) in [0x5000u32, 0x5100, 0x6000].into_iter().enumerate() {
        memory.write_u32(entry + i as u32 * 4, value).unwrap();
    }
    entry as u64
}

#[test]
fn rtl_virtual_unwind_says_where_each_restored_register_was_saved() {
    // CoreCLR resumes after a catch with the nonvolatile registers it
    // finds by walking the stack with RtlVirtualUnwind's
    // KNONVOLATILE_CONTEXT_POINTERS (FixNonvolatileRegisters): each
    // frame's saved registers, where the frame put them (#450, #451).
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    let entry = function_saving_registers(&mut memory);
    // The body's stack: rsp = S; rbp = S + 0x10 (frame = S).
    const S: u64 = 0x8_0000;
    let mut regs = FullRegisters::default();
    regs.rip = BASE + 0x5040;
    regs.gpr[4] = S;
    regs.gpr[5] = S + 0x10;
    memory.write_u64((S + 0x30) as u32, 0xD1).unwrap(); // rdi
    memory.write_bytes((S + 0x20) as u32, &[0x66; 16]).unwrap(); // xmm6
    memory.write_u64((S + 0x40) as u32, 0x51).unwrap(); // rsi
    memory.write_u64((S + 0x48) as u32, 0xB3).unwrap(); // rbx
    memory.write_u64((S + 0x50) as u32, 0xB9).unwrap(); // rbp
    memory.write_u64((S + 0x58) as u32, BASE + 0x9999).unwrap(); // return address
    const CONTEXT: u32 = 0x1_0000;
    const POINTERS: u32 = 0x2_0000;
    ctx_write(&mut memory, CONTEXT, &regs, false);
    // Pointers the caller had: kept for the registers the frame did not save.
    memory.write_u64(POINTERS + 0x80 + 12 * 8, 0x1212).unwrap();
    let args = [0, BASE, regs.rip, entry, CONTEXT as u64, 0, 0, POINTERS as u64];
    call(&ctx, &mut memory, "RtlVirtualUnwind", &args).unwrap();
    let unwound = ctx_read(&mut memory, CONTEXT);
    assert_eq!((unwound.rip, unwound.gpr[4]), (BASE + 0x9999, S + 0x60));
    assert_eq!([unwound.gpr[3], unwound.gpr[5], unwound.gpr[6], unwound.gpr[7]], [0xB3, 0xB9, 0x51, 0xD1]);
    let pointer = |memory: &mut Recorded, reg: u32| memory.read_u64(POINTERS + 0x80 + reg * 8).unwrap();
    assert_eq!(pointer(&mut memory, 3), S + 0x48, "rbx: where it was pushed");
    assert_eq!(pointer(&mut memory, 5), S + 0x50, "rbp: where it was pushed");
    assert_eq!(pointer(&mut memory, 6), S + 0x40, "rsi: where it was pushed");
    assert_eq!(pointer(&mut memory, 7), S + 0x30, "rdi: where it was stored");
    assert_eq!(memory.read_u64(POINTERS + 6 * 8).unwrap(), S + 0x20, "xmm6: where it was stored");
    assert_eq!(pointer(&mut memory, 12), 0x1212, "r12: not this frame's, left as it was");
    assert_eq!(pointer(&mut memory, 13), 0, "r13: not written");
    assert_eq!(pointer(&mut memory, 4), 0, "no pointer for rsp");
    // Without a pointers block (CoreCLR passes NULL now and then) nothing is written there.
    let mut memory2 = Recorded::default();
    let entry = function_saving_registers(&mut memory2);
    ctx_write(&mut memory2, CONTEXT, &regs, false);
    call(&ctx, &mut memory2, "RtlVirtualUnwind", &[0, BASE, regs.rip, entry, CONTEXT as u64, 0, 0, 0]).unwrap();
    assert!(memory2.bytes.keys().all(|&at| at < 0x1000 || at >= CONTEXT), "nothing written at address 0");
}

#[test]
fn rtl_virtual_unwind_writes_only_the_registers_into_the_context() {
    // Free Pascal's runtime (Double Commander) unwinds into a context
    // buffer shorter than a CONTEXT, with its function's return address
    // right after it; a whole CONTEXT written back sent the program to 0.
    // Windows writes only the registers (unwind1874.c, run 51534452806).
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    let entry = function_saving_registers(&mut memory);
    const S: u64 = 0x8_0000;
    let mut regs = FullRegisters::default();
    regs.rip = BASE + 0x5040;
    regs.gpr[4] = S;
    regs.gpr[5] = S + 0x10;
    memory.write_u64((S + 0x48) as u32, 0xB3).unwrap(); // rbx
    memory.write_u64((S + 0x58) as u32, BASE + 0x9999).unwrap(); // return address
    const CONTEXT: u32 = 0x1_0000;
    memory.write_bytes(CONTEXT, &[0xCD; 0x5D0]).unwrap();
    let encoded = crate::kernel::context64::encode(&regs);
    memory.write_bytes(CONTEXT + 0x78, &encoded[0x78..0x100]).unwrap();
    memory.write_bytes(CONTEXT + 0x1A0, &encoded[0x1A0..0x2A0]).unwrap();
    call(&ctx, &mut memory, "RtlVirtualUnwind", &[0, BASE, regs.rip, entry, CONTEXT as u64, 0, 0, 0]).unwrap();
    let after = memory.read_bytes(CONTEXT, 0x5D0).unwrap();
    assert!(after[..0x78].iter().all(|&b| b == 0xCD), "the header and the debug registers are left alone");
    assert!(after[0x100..0x1A0].iter().all(|&b| b == 0xCD), "FltSave's header");
    assert!(after[0x2A0..].iter().all(|&b| b == 0xCD), "past the XMM registers: nothing");
    let unwound = crate::kernel::context64::decode(&after);
    assert_eq!((unwound.rip, unwound.gpr[4], unwound.gpr[3]), (BASE + 0x9999, S + 0x60, 0xB3));
}

#[test]
fn rtl_capture_context_writes_what_windows_writes_and_no_more() {
    // Free Pascal's fpc_RaiseException captures into a TContext 0x60
    // bytes shorter than a CONTEXT, its return address after it. Windows
    // writes 0x30-0x48, 0x78-0x1A0 and 0x200-0x2A0 (unwind1874.c round 2,
    // run 51565746780), with ContextFlags 0x10000F; XMM0 to XMM5
    // (0x1A0-0x200) held the probe's fill, so OTW writes them too.
    let ctx = ApiContext::default();
    let mut memory = Recorded::default();
    const CONTEXT: u32 = 0x1_0000;
    memory.write_bytes(CONTEXT, &[0xCD; 0x5D0]).unwrap();
    call(&ctx, &mut memory, "RtlCaptureContext", &[CONTEXT as u64]).unwrap();
    let after = memory.read_bytes(CONTEXT, 0x5D0).unwrap();
    let written: Vec<bool> = after.iter().map(|&b| b != 0xCD).collect();
    for (from, to, expected) in
        [(0, 0x30, false), (0x48, 0x78, false), (0x2A0, 0x5D0, false), (0x78, 0x100, true), (0x1A0, 0x2A0, true)]
    {
        assert!(written[from..to].iter().all(|&w| w == expected), "{from:#x}-{to:#x}");
    }
    assert_eq!(memory.read_u32(CONTEXT + 0x30).unwrap(), 0x10_000F);
}

#[test]
fn an_epilogs_pops_say_where_the_registers_were() {
    // Inside an epilog the unwind reads the pops' slots: those are
    // the registers' places too.
    let mut memory = Recorded::default();
    let entry = function_saving_registers(&mut memory);
    // At BASE+0x5080: add rsp, 0x40; pop rsi; pop rbx; pop rbp; ret
    memory.write_bytes(BASE as u32 + 0x5080, &[0x48, 0x83, 0xC4, 0x40, 0x5E, 0x5B, 0x5D, 0xC3]).unwrap();
    const S: u64 = 0x8_0000;
    for (i, value) in [0x51u64, 0xB3, 0xB9, BASE + 0x9999].into_iter().enumerate() {
        memory.write_u64((S + 0x40 + i as u64 * 8) as u32, value).unwrap();
    }
    let mut regs = FullRegisters::default();
    regs.rip = BASE + 0x5080;
    regs.gpr[4] = S;
    let mut saved = Saved::default();
    virtual_unwind_saved(&mut memory, 0, BASE, entry, &mut regs, &mut saved);
    assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x9999, S + 0x60));
    assert_eq!([regs.gpr[6], regs.gpr[3], regs.gpr[5]], [0x51, 0xB3, 0xB9]);
    assert_eq!([saved.gpr[6], saved.gpr[3], saved.gpr[5]], [Some(S + 0x40), Some(S + 0x48), Some(S + 0x50)]);
    assert_eq!(saved.gpr[7], None, "rdi is not popped in this epilog");
}
