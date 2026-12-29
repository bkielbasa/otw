//! What an ARM64 program's handler sees of RaiseException,
//! RtlRaiseException and a C++ throw, and where its context unwinds to:
//! the lines Windows on ARM printed for `raise1703.c` (#1703).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::arm64_tests::*;
use super::test_support::*;
use crate::kernel::memory::{KERNELBASE_HANDLE64, KERNELBASE_SIZE64, RAISE_SITE64};

const WINDOWS: &str = include_str!("../testdata/raise1703-windows.txt");
/// The probe's code, and its raising function's stack pointer (and Fp).
const CODE: u32 = 0xE000_1703;
const RAISER_SP: u64 = 0x0070_E000;
/// The probe's `raiser` (24 instructions) and its return address there.
const RAISER: u64 = BASE + 0x2000;
const CALLER: u64 = RAISER + 0x20;
/// The vectored handler, and where the probe's records and arguments are.
const HANDLER: u32 = 0x40_3000;
const RECORD_AT: u32 = 0x0070_E040;
const CHAINED_AT: u32 = 0x0070_E0E0;
const ARGUMENTS_AT: u32 = 0x0070_E180;

/// A line of the probe's, its context flags without 0x20 (extended state,
/// which OTW's contexts do not have).
fn windows(start: &str) -> String {
    let line = WINDOWS.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{start}"));
    line.replace("ctxflags 0x20400027", "ctxflags 0x20400007")
}

/// The value after `key` in a line.
fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(' ').skip_while(|w| *w != key).nth(1).unwrap()
}

/// The probe's `place`.
fn place_name(at: u64) -> &'static str {
    let kernelbase = u64::from(KERNELBASE_HANDLE64);
    match at {
        0 => "0",
        0x5678 => "given",
        _ if (RAISER..RAISER + 0x60).contains(&at) => "raiser",
        _ if (kernelbase..kernelbase + u64::from(KERNELBASE_SIZE64)).contains(&at) => "KERNELBASE.dll",
        _ if (BASE..BASE + 0x1_0000).contains(&at) => "raise1703.exe",
        _ => "none",
    }
}

/// The program at `raiser`'s call: `raiser` with a frame of 368 bytes, its
/// {Fp, Lr} at the bottom, called from a function with a frame of 16.
fn program(continues: bool) -> (ApiContext, Arm64Recorded) {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    ctx.shared.borrow_mut().nt.vectored = vec![(1, u64::from(HANDLER))];
    let mut mem = Arm64Recorded::default();
    mem.vectored_fn = HANDLER;
    mem.continues = continues;
    let base = BASE as u32;
    write_arm64_pe_header(&mut mem, base, 0x1_0000, 0x5000, 16);
    // stp x29, x30, [sp, #-16 or -368]!; mov x29, sp.
    for (i, (begin, save)) in [(0x1000, 0x81), (0x2000, 0xAD)].into_iter().enumerate() {
        let (entry, xdata) = (0x5000 + 8 * i as u32, 0x6000 + 16 * i as u32);
        mem.write_u32(base + entry, begin).unwrap();
        mem.write_u32(base + entry + 4, xdata).unwrap();
        mem.write_u32(base + xdata, 24 | 1 << 27).unwrap();
        mem.write_bytes(base + xdata + 4, &[0xE1, save, 0xE4, 0xE3]).unwrap();
    }
    mem.write_u64(RAISER_SP as u32, RAISER_SP + 368).unwrap();
    mem.write_u64(RAISER_SP as u32 + 8, BASE + 0x1020).unwrap();
    mem.regs.arm64_sp = RAISER_SP;
    mem.regs.arm64_x[29] = RAISER_SP;
    mem.regs.arm64_x[30] = CALLER;
    mem.regs.arm64_x[19] = 0x1919;
    (ctx, mem)
}

/// The probe's `veh` and `frame` lines for what the handler saw: the
/// unwinds through RtlLookupFunctionEntry and RtlVirtualUnwind, as the
/// program makes them.
fn printed(ctx: &ApiContext, mem: &mut Arm64Recorded, case: &str, frames: usize) -> Vec<String> {
    let (record, context) = mem.seen[0].clone();
    let u32_at = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(record[at..at + 8].try_into().unwrap());
    let c = context_arm64::decode(&context);
    let relative = |value: u64| (value as i64).wrapping_sub(RAISER_SP as i64);
    let code = u32_at(0);
    let mut params = format!("{}", u32_at(0x18));
    if code == CODE {
        for i in 0..u32_at(0x18) as usize {
            params += &format!(" {:#x}", u64_at(0x20 + 8 * i));
        }
    }
    let address = u64_at(0x10);
    let mut lines = vec![format!(
        "{case} veh: code 0x{code:08X} flags 0x{:X} params {params} chain {} addr {} addr-pc {:+} ctxflags 0x{:X} pc {} sp {:+} fp {:+} lr {} lr-pc {:+}",
        u32_at(4),
        u8::from(u64_at(8) != 0),
        place_name(address),
        address.wrapping_sub(c.arm64_pc) as i64,
        u32::from_le_bytes(context[..4].try_into().unwrap()),
        place_name(c.arm64_pc),
        relative(c.arm64_sp),
        relative(c.arm64_x[29]),
        place_name(c.arm64_x[30]),
        c.arm64_x[30].wrapping_sub(c.arm64_pc) as i64,
    )];
    const AT: u32 = 0x20_0000;
    const OUT: u64 = 0x20_1000;
    mem.write_bytes(AT, &context).unwrap();
    for frame in 1..=frames {
        let pc = context_arm64::read(mem, AT).arm64_pc - 4;
        let entry = call(ctx, mem, "RtlLookupFunctionEntry", &[pc, OUT, 0]).unwrap().wide.unwrap();
        let base = rd64(mem, OUT);
        call(ctx, mem, "RtlVirtualUnwind", &[0, base, pc, entry, AT.into(), OUT + 8, OUT + 16, 0]).unwrap();
        let u = context_arm64::read(mem, AT);
        lines.push(format!(
            "{case} frame {frame}: entry {} pc {} sp {:+} fp {:+} lr {} ctxflags 0x{:X}",
            u8::from(entry != 0),
            place_name(u.arm64_pc),
            relative(u.arm64_sp),
            relative(u.arm64_x[29]),
            place_name(u.arm64_x[30]),
            rd32(mem, AT.into()),
        ));
    }
    lines
}

/// The probe's lines of `case` but "returned".
fn kept(case: &str) -> Vec<String> {
    let mut lines = vec![windows(&format!("{case} veh:"))];
    let frames = WINDOWS.lines().filter(|l| l.starts_with(&format!("{case} frame"))).count();
    lines.extend((1..=frames).map(|i| windows(&format!("{case} frame {i}:"))));
    lines
}

/// The thread going on at `at`: KERNELBASE's code there (`add sp, sp,
/// #160; ldp x29, x30, [sp], #16; ret`), run.
fn returned(mem: &mut Arm64Recorded, at: FullRegisters) -> FullRegisters {
    assert_eq!(at.arm64_pc, u64::from(RAISE_SITE64));
    let code = [0, 4, 8].map(|i| rd32(mem, at.arm64_pc + i));
    assert_eq!(code, [0x9102_83FF, 0xA8C1_7BFD, 0xD65F_03C0]);
    let record = at.arm64_sp + 160;
    let mut after = at;
    after.arm64_x[29] = rd64(mem, record);
    after.arm64_x[30] = rd64(mem, record + 8);
    after.arm64_sp = record + 16;
    after.arm64_pc = after.arm64_x[30];
    after
}

#[test]
fn an_arm64_raise_exceptions_record_and_context_are_kernelbases_and_unwind_to_the_call() {
    for (case, flags, count) in [("kb_go", 0, 0), ("kb_ff", 0xFFFF_FFFF, 2)] {
        let (ctx, mut mem) = program(case == "kb_go");
        mem.write_u64(ARGUMENTS_AT, 0x11).unwrap();
        mem.write_u64(ARGUMENTS_AT + 8, 0x22).unwrap();
        let outcome = call(&ctx, &mut mem, "RaiseException", &[CODE.into(), flags, count, ARGUMENTS_AT.into()]).unwrap();
        assert_eq!(printed(&ctx, &mut mem, case, 2), kept(case));
        if case == "kb_ff" {
            assert_eq!(outcome.exit_code, Some(CODE), "no frame takes it");
            continue;
        }
        // Continued, the call returns, the caller's registers its own.
        let resumed = mem.resumed.clone().expect("goes on");
        let back = returned(&mut mem, resumed);
        assert_eq!((back.arm64_pc, back.arm64_sp, back.arm64_x[29], back.arm64_x[19]), (CALLER, RAISER_SP, RAISER_SP, 0x1919));
    }
}

#[test]
fn an_arm64_rtl_raise_exceptions_record_and_context_are_the_calls() {
    for (case, given, flags, chained) in [("rtl_0_go", 0, 0, 0), ("rtl_given_go", 0x5678, 0, 0), ("rtl_chain", 0, 1, u64::from(CHAINED_AT))] {
        let (ctx, mut mem) = program(case != "rtl_chain");
        let mut record = context64::record(CODE, flags, given, &[]);
        record.resize(context64::RECORD_SIZE as usize, 0);
        record[8..16].copy_from_slice(&chained.to_le_bytes());
        mem.write_bytes(RECORD_AT, &record).unwrap();
        mem.write_u32(CHAINED_AT, 0xE000_1704).unwrap();
        call(&ctx, &mut mem, "RtlRaiseException", &[RECORD_AT.into()]).unwrap();
        assert_eq!(printed(&ctx, &mut mem, case, 1), kept(case));
        if case == "rtl_chain" {
            assert!(mem.resumed.is_none());
            continue;
        }
        let back = mem.resumed.clone().expect("goes on");
        assert_eq!(back.arm64_pc, CALLER);
        let (left, address) = (rd32(&mut mem, u64::from(RECORD_AT) + 4), rd64(&mut mem, u64::from(RECORD_AT) + 0x10));
        let line = format!(
            "{case} returned: record flags 0x{left:X} addr {} sp {:+} fp {:+}",
            place_name(address),
            back.arm64_sp as i64 - RAISER_SP as i64,
            back.arm64_x[29] as i64 - RAISER_SP as i64
        );
        assert_eq!(line, windows(&format!("{case} returned:")), "the caller's own record");
    }
}

#[test]
fn an_arm64_throw_is_raised_from_kernelbase() {
    // Windows' runtime calls RaiseException from a frame of its own (96
    // bytes); OTW's raises as if called from the program.
    let (ctx, mut mem) = program(false);
    cxx_call(&ctx, &mut mem, "_CxxThrowException", &[0x9000, 0]).unwrap();
    let kept = kept("throw");
    let own = word(&kept[1], "sp").parse::<i64>().unwrap();
    let seen = printed(&ctx, &mut mem, "throw", 1);
    for key in ["code", "flags", "params", "chain", "addr", "addr-pc", "ctxflags", "pc", "lr", "lr-pc"] {
        assert_eq!(word(&seen[0], key), word(&kept[0], key), "{key}");
    }
    for key in ["sp", "fp"] {
        assert_eq!(word(&seen[0], key).parse::<i64>().unwrap(), word(&kept[0], key).parse::<i64>().unwrap() - own, "{key}");
    }
    assert_eq!(seen[1], "throw frame 1: entry 1 pc raiser sp +0 fp +0 lr raiser ctxflags 0x20400007");
}

#[test]
fn an_arm64_context_in_raise_exceptions_epilog_unwinds_to_the_call_too() {
    // A debugger's or a profiler's look at the thread as it returns: each
    // instruction left of the function's end.
    let (ctx, mut mem) = program(true);
    call(&ctx, &mut mem, "RaiseException", &[CODE.into(), 0, 0, 0]).unwrap();
    let at = context_arm64::decode(&mem.seen[0].1);
    let mut popped = at.clone();
    popped.arm64_sp += 160;
    popped.arm64_pc += 4;
    let mut left = returned(&mut mem, at.clone());
    left.arm64_pc = at.arm64_pc + 8;
    for regs in [at, popped, left] {
        const AT: u32 = 0x20_0000;
        context_arm64::write(&mut mem, AT, &regs);
        let (base, entry) = lookup(&ctx, &mut mem, regs.arm64_pc).expect("a function table entry");
        call(&ctx, &mut mem, "RtlVirtualUnwind", &[0, base, regs.arm64_pc, entry, AT.into(), 0, 0, 0]).unwrap();
        let u = context_arm64::read(&mut mem, AT);
        assert_eq!((u.arm64_pc, u.arm64_sp, u.arm64_x[29]), (CALLER, RAISER_SP, RAISER_SP), "at {:#x}", regs.arm64_pc);
    }
}

#[test]
fn the_exception_output_debug_string_raises_has_the_software_flag_on_arm64() {
    let (ctx, mut mem) = program(true);
    let done = raise_to_vectored(&ctx, &mut mem, "OutputDebugStringA", 0x4001_0006, &[10, 0x9000], [0, 0]);
    assert_eq!(done, Raise::Done(true));
    let ods = windows("ods veh:");
    let record = &mem.seen[0].0;
    let field = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
    assert_eq!(format!("0x{:08X}", field(0)), word(&ods, "code"));
    assert_eq!(format!("0x{:X}", field(4)), word(&ods, "flags"));
    assert_eq!(field(0x18).to_string(), word(&ods, "params"));
}
