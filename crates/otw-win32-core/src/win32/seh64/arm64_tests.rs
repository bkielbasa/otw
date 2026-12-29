//! Tests of the ARM64 lookup, unwind, dispatch and exceptions inside a callback.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

#[derive(Default)]
pub(super) struct Arm64Recorded {
    pub(super) bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) regs: FullRegisters,
    pub(super) resumed: Option<FullRegisters>,
    pub(super) calls: Vec<(u32, Vec<u64>)>,
    levels: Vec<u64>,
    handler_fn: u32,
    filter_fn: u32,
    /// The program's vectored handler, whether it continues, and the
    /// record and the context (their bytes) of each call of it.
    pub(super) vectored_fn: u32,
    pub(super) continues: bool,
    pub(super) seen: Vec<(Vec<u8>, Vec<u8>)>,
}

impl GuestMemory for Arm64Recorded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va.wrapping_add(i as u32), b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn is_arm64(&self) -> bool {
        true
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.regs = registers.clone();
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        if func == self.handler_fn {
            // Route guest language-handler call into __C_specific_handler,
            // simulating a callback frame with LR = SENTINEL_BASE!
            let saved_regs = self.regs.clone();
            let sp_at_call = self.regs.arm64_sp;
            self.levels.push(sp_at_call);
            self.regs.arm64_sp = sp_at_call - 0x80;
            self.regs.arm64_x[30] = SENTINEL_BASE as u64;
            let ctx = SHARED_TEST_CTX.with(|c| c.borrow().clone().unwrap());
            let res = c_specific_handler(&ctx, self, args[0], args[1], args[2], args[3]);
            self.levels.pop();
            self.regs = saved_regs;
            if self.resumed.is_some() {
                return None;
            }
            return Some(res);
        }
        if func == self.filter_fn {
            // Filter checks local variable at [x1 - 4] == 17!
            let fp = args[1];
            let local = self.read_u32((fp - 4) as u32).unwrap_or(0);
            return Some(if local == 17 { 1 } else { 0 });
        }
        if func == self.vectored_fn {
            let (record, context) = (rd64(self, args[0]), rd64(self, args[0] + 8));
            let record = rd_bytes(self, record, context_arm64::RECORD_SIZE as usize).unwrap();
            let context = rd_bytes(self, context, context_arm64::CONTEXT_SIZE as usize).unwrap();
            self.seen.push((record, context));
            return Some(if self.continues { 0xFFFF_FFFF } else { 0 });
        }
        Some(0)
    }
}

/// The headers of the program's image; the system's images as an ARM64
/// process has them (KERNELBASE's has RaiseException's frame, #1703).
pub(super) fn write_arm64_pe_header(mem: &mut Arm64Recorded, base: u32, image_size: u32, pdata_rva: u32, pdata_size: u32) {
    for (at, _, image) in crate::kernel::memory::system_images64_for(crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64) {
        mem.write_bytes(at, &image).unwrap();
    }
    mem.write_bytes(base, b"MZ").unwrap();
    mem.write_u32(base + 0x3C, 0x80).unwrap();
    let pe = base + 0x80;
    mem.write_bytes(pe, b"PE\0\0").unwrap();
    mem.write_bytes(pe + 4, &0xAA64u16.to_le_bytes()).unwrap(); // IMAGE_FILE_MACHINE_ARM64
    let opt = pe + 24;
    mem.write_bytes(opt, &0x020Bu16.to_le_bytes()).unwrap(); // PE32+
    mem.write_u64(opt + 24, base as u64).unwrap();
    mem.write_u32(opt + 56, image_size).unwrap();
    mem.write_u32(opt + 108, 16).unwrap();
    // Exception directory (index 3)
    mem.write_u32(opt + 112 + 3 * 8, pdata_rva).unwrap();
    mem.write_u32(opt + 112 + 3 * 8 + 4, pdata_size).unwrap();
}

#[test]
fn arm64_capture_lookup_and_virtual_unwind_roundtrip() {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    let mut mem = Arm64Recorded::default();
    write_arm64_pe_header(&mut mem, BASE as u32, 0x10000, 0x5000, 16);

    // Function 0 at 0x1000..0x1050: packed Flag=1, len=20 insns, RegF=0, RegI=2, H=0, CR=3, FrameSize=32 (savsz=16, locsz=16)
    let packed_word = 1 | (20 << 2) | (2 << 16) | (3 << 21) | ((32 / 16) << 23);
    mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
    mem.write_u32(BASE as u32 + 0x5004, packed_word).unwrap();

    // Function 1 at 0x2000..0x2060: unpacked .xdata at 0x6000 (len=24 insns, X=1, E=1, CodeWords=1)
    mem.write_u32(BASE as u32 + 0x5008, 0x2000).unwrap();
    mem.write_u32(BASE as u32 + 0x500C, 0x6000).unwrap();
    mem.write_u32(BASE as u32 + 0x6000, 24 | (1 << 20) | (1 << 21) | (1 << 27)).unwrap();
    // prolog: mov fp, sp (0xE1); stp x29, x30, [sp, #-32]! (0x83); end (0xE4); nop (0xE3)
    mem.write_bytes(BASE as u32 + 0x6004, &[0xE1, 0x83, 0xE4, 0xE3]).unwrap();
    mem.write_u32(BASE as u32 + 0x6008, 0x7000).unwrap(); // handler RVA
    mem.write_u32(BASE as u32 + 0x600C, 0xABCD).unwrap(); // handler data

    // 1) RtlCaptureContext
    mem.regs.arm64_sp = 0x0070_F000;
    mem.regs.arm64_x[29] = 0x0070_F000;
    mem.regs.arm64_x[30] = BASE + 0x2020; // caller return PC inside Function 1
    mem.regs.arm64_x[19] = 0xCAFE_1919;
    let ctx_buf = 0x0020_0000u64;
    call(&ctx, &mut mem, "RtlCaptureContext", &[ctx_buf]).unwrap();
    let captured = crate::kernel::context_arm64::read(&mut mem, ctx_buf as u32);
    assert_eq!(captured.arm64_pc, BASE + 0x2020);
    assert_eq!(captured.arm64_sp, 0x0070_F000);
    assert_eq!(captured.arm64_x[19], 0xCAFE_1919);
    let flags = mem.read_u32(ctx_buf as u32).unwrap();
    assert_ne!(flags & crate::kernel::context_arm64::CONTEXT_ARM64, 0);
    assert_ne!(flags & crate::kernel::unwind_arm64::CONTEXT_UNWOUND_TO_CALL, 0);

    // 2) RtlLookupFunctionEntry on both functions + out-of-range
    let base_out = 0x0020_1000u64;
    let e0 = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x1020, base_out, 0]).unwrap();
    assert_eq!(e0.wide, Some(BASE + 0x5000));
    assert_eq!(mem.read_u64(base_out as u32), Some(BASE));

    let e1 = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x2020, base_out, 0]).unwrap();
    assert_eq!(e1.wide, Some(BASE + 0x5008));

    let miss = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x1060, base_out, 0]).unwrap();
    assert_eq!(miss.wide, Some(0));

    // 3) RtlVirtualUnwind on Function 1
    mem.write_u64(0x0070_F000, 0x0070_F800).unwrap(); // saved caller FP
    mem.write_u64(0x0070_F008, BASE + 0x1024).unwrap(); // saved caller LR
    let data_out = 0x0020_1010u64;
    let frame_out = 0x0020_1018u64;
    let handler = call(
        &ctx,
        &mut mem,
        "RtlVirtualUnwind",
        &[1, BASE, BASE + 0x2020, BASE + 0x5008, ctx_buf, data_out, frame_out, 0],
    )
    .unwrap();
    assert_eq!(handler.wide, Some(BASE + 0x7000));
    assert_eq!(mem.read_u64(data_out as u32), Some(BASE + 0x600C));
    assert_eq!(mem.read_u64(frame_out as u32), Some(0x0070_F020), "EstablisherFrame = caller SP");
    let unwound = crate::kernel::context_arm64::read(&mut mem, ctx_buf as u32);
    assert_eq!(unwound.arm64_sp, 0x0070_F020);
    assert_eq!(unwound.arm64_x[29], 0x0070_F800);
    assert_eq!(unwound.arm64_pc, BASE + 0x1024);
}

/// `main_fn`'s __try (its filter answering EXCEPTION_EXECUTE_HANDLER when
/// `local` is 17) round a call of `inner_fn`, whose __finally round its
/// call of RaiseException; the thread at that call. The context, the
/// memory, and main's SP and FP and inner's FP.
pub(super) fn arm64_finally_program(local: u32) -> (ApiContext, Arm64Recorded, u64, u64, u64) {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;

    let mut mem = Arm64Recorded::default();
    mem.handler_fn = (BASE + 0x8000) as u32;
    mem.filter_fn = (BASE + 0x8100) as u32;
    write_arm64_pe_header(&mut mem, BASE as u32, 0x10000, 0x5000, 16);

    // Outer function `main_fn` at RVA 0x1000..0x1080 (32 insns):
    //   sub sp, sp, #48; stp x29, x30, [sp, #16]; add x29, sp, #16
    //   caller_sp = 0x0070_F000 -> main_sp = 0x0070_EFD0, main_fp = 0x0070_EFE0
    //   local_var = 17 at [main_fp - 4] = 0x0070_EFDC
    //   __try [0x1018, 0x1030), filter = 0x8100, __except jump = 0x1060
    mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
    mem.write_u32(BASE as u32 + 0x5004, 0x6000).unwrap();
    mem.write_u32(BASE as u32 + 0x6000, 32 | (1 << 20) | (1 << 21) | (2 << 27)).unwrap();
    mem.write_bytes(BASE as u32 + 0x6004, &[0xE2, 0x02, 0x42, 0x03, 0xE4, 0xE3, 0xE3, 0xE3]).unwrap();
    mem.write_u32(BASE as u32 + 0x600C, 0x8000).unwrap(); // __C_specific_handler stub
    mem.write_u32(BASE as u32 + 0x6010, 1).unwrap(); // 1 scope
    mem.write_u32(BASE as u32 + 0x6014, 0x1018).unwrap(); // begin
    mem.write_u32(BASE as u32 + 0x6018, 0x1030).unwrap(); // end
    mem.write_u32(BASE as u32 + 0x601C, 0x8100).unwrap(); // filter RVA
    mem.write_u32(BASE as u32 + 0x6020, 0x1060).unwrap(); // __except target RVA

    // Inner function `inner_fn` at RVA 0x2000..0x2060 (24 insns):
    //   sub sp, sp, #64; stp x19, x20, [sp, #0]; stp x29, x30, [sp, #16]; str d8, [sp, #32]; add x29, sp, #16
    //   entry SP = main_sp = 0x0070_EFD0 -> inner_sp = 0x0070_EF90, inner_fp = 0x0070_EFA0
    //   __try [0x2018, 0x2030) where `bl RaiseException` is at 0x202C, so LR == BASE + 0x2030 == LabelEnd!
    //   __finally dtor = 0x8200, jump = 0
    mem.write_u32(BASE as u32 + 0x5008, 0x2000).unwrap();
    mem.write_u32(BASE as u32 + 0x500C, 0x6100).unwrap();
    mem.write_u32(BASE as u32 + 0x6100, 24 | (1 << 20) | (1 << 21) | (3 << 27)).unwrap();
    mem.write_bytes(
        BASE as u32 + 0x6104,
        &[
            0xE2, 0x02, // add fp, sp, #16
            0xDC, 0x04, // str d8, [sp, #32]
            0x42,       // stp x29, x30, [sp, #16]
            0xC8, 0x00, // stp x19, x20, [sp, #0]
            0x04,       // sub sp, #64
            0xE4, 0xE3, 0xE3, 0xE3,
        ],
    )
    .unwrap();
    mem.write_u32(BASE as u32 + 0x6110, 0x8000).unwrap(); // __C_specific_handler stub
    mem.write_u32(BASE as u32 + 0x6114, 1).unwrap(); // 1 scope
    mem.write_u32(BASE as u32 + 0x6118, 0x2018).unwrap(); // begin
    mem.write_u32(BASE as u32 + 0x611C, 0x2030).unwrap(); // end (== LR offset!)
    mem.write_u32(BASE as u32 + 0x6120, 0x8200).unwrap(); // finally dtor RVA
    mem.write_u32(BASE as u32 + 0x6124, 0).unwrap(); // jump = 0 (__finally)

    // Populate stack frames in memory
    let caller_sp = 0x0070_F000u64;
    let main_sp = caller_sp - 48; // 0x0070_EFD0
    let main_fp = main_sp + 16;   // 0x0070_EFE0
    let inner_sp = main_sp - 64;  // 0x0070_EF90
    let inner_fp = inner_sp + 16; // 0x0070_EFA0

    mem.write_u64(main_sp as u32 + 16, 0x0070_F900).unwrap(); // caller FP
    mem.write_u64(main_sp as u32 + 24, BASE + 0x0900).unwrap(); // caller LR
    mem.write_u32((main_fp - 4) as u32, local).unwrap(); // local_var == 17 so filter returns 1!

    mem.write_u64(inner_sp as u32, 0x7777_1919).unwrap(); // saved main X19
    mem.write_u64(inner_sp as u32 + 8, 0x7777_2020).unwrap(); // saved main X20
    mem.write_u64(inner_sp as u32 + 16, main_fp).unwrap(); // saved main FP (X29)
    mem.write_u64(inner_sp as u32 + 24, BASE + 0x1024).unwrap(); // saved LR inside main's __try [0x1018, 0x1030)
    mem.write_u64(inner_sp as u32 + 32, 0x8888_D8D8).unwrap(); // saved main D8

    // State at entry to RaiseException called via BL from 0x202C inside inner_fn:
    mem.regs.arm64_sp = inner_sp;
    mem.regs.arm64_x[29] = inner_fp;
    mem.regs.arm64_x[30] = BASE + 0x2030; // LR == LabelEnd!
    mem.regs.arm64_x[19] = 0xDEAD; // clobbered in inner_fn
    (ctx, mem, main_sp, main_fp, inner_fp)
}

#[test]
fn arm64_raise_exception_runs_finally_with_fp_and_resumes_at_except_via_rtl_unwind_ex() {
    let (ctx, mut mem, main_sp, main_fp, inner_fp) = arm64_finally_program(17);
    let dtor_fn = (BASE + 0x8200) as u32;
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut mem, "RaiseException", &[0xE000_0001, 0, 0, 0]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert_eq!(outcome.exit_code, None);

    // Verify filter got main_fp in X1, and inner __finally dtor got inner_fp in X1!
    let filter_calls: Vec<_> = mem.calls.iter().filter(|(f, _)| *f == mem.filter_fn).collect();
    assert_eq!(filter_calls.len(), 1);
    assert_eq!(filter_calls[0].1[1], main_fp, "filter X1 must be main_fn's FP (X29)");

    let dtor_calls: Vec<_> = mem.calls.iter().filter(|(f, _)| *f == dtor_fn).collect();
    assert_eq!(dtor_calls.len(), 1);
    assert_eq!(dtor_calls[0].1, vec![1, inner_fp], "finally funclet X1 must be inner_fn's FP (X29)");

    // Verify resumed registers at main_fn's __except landing block!
    let resumed = mem.resumed.expect("RtlUnwindEx must request_resume_full");
    assert_eq!(resumed.arm64_pc, BASE + 0x1060);
    assert_eq!(resumed.arm64_x[0], 0xE000_0001);
    assert_eq!(resumed.arm64_sp, main_sp);
    assert_eq!(resumed.arm64_x[29], main_fp);
    assert_eq!(resumed.arm64_x[19], 0x7777_1919);
    assert_eq!(resumed.arm64_x[20], 0x7777_2020);
    assert_eq!(u64::from_le_bytes(resumed.v[8][..8].try_into().unwrap()), 0x8888_D8D8);
}

/// An ARM64 program whose `main_fn` (RVA 0x1000, the frame of
/// `arm64_raise_exception_runs_finally_...`: FP at its SP + 16, a
/// local of 17 the filter checks at FP - 4, `__try` [0x1018, 0x1030)
/// with its `__except` at 0x1060) called an API with `bl` at 0x101C
/// from its stack pointer `ARM64_MAIN_SP`, the callback level (#560).
/// The runner left the caller's frame record {FP, LR} under the level;
/// the callback started with the caller's X19-X29 and LR the sentinel,
/// its stack `ARM64_CALLBACK_SP`. `record` false: as before #560, no
/// record (the walk could not go on past the level).
const ARM64_MAIN_SP: u64 = 0x0070_F000 - 48;
const ARM64_MAIN_FP: u64 = ARM64_MAIN_SP + 16;
const ARM64_CALLBACK_SP: u64 = ARM64_MAIN_SP - 0x80;

fn arm64_called_back(mem: &mut Arm64Recorded, record: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    mem.handler_fn = (BASE + 0x8000) as u32;
    mem.filter_fn = (BASE + 0x8100) as u32;
    write_arm64_pe_header(mem, BASE as u32, 0x10000, 0x5000, 16);
    // main_fn: sub sp, sp, #48; stp x29, x30, [sp, #16]; add x29, sp, #16.
    mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
    mem.write_u32(BASE as u32 + 0x5004, 0x6000).unwrap();
    mem.write_u32(BASE as u32 + 0x6000, 32 | (1 << 20) | (1 << 21) | (2 << 27)).unwrap();
    mem.write_bytes(BASE as u32 + 0x6004, &[0xE2, 0x02, 0x42, 0x03, 0xE4, 0xE3, 0xE3, 0xE3]).unwrap();
    mem.write_u32(BASE as u32 + 0x600C, 0x8000).unwrap();
    mem.write_u32(BASE as u32 + 0x6010, 1).unwrap();
    mem.write_u32(BASE as u32 + 0x6014, 0x1018).unwrap();
    mem.write_u32(BASE as u32 + 0x6018, 0x1030).unwrap();
    mem.write_u32(BASE as u32 + 0x601C, 0x8100).unwrap();
    mem.write_u32(BASE as u32 + 0x6020, 0x1060).unwrap();
    // cb_fn (RVA 0x3000, 16 instructions): stp x29, x30, [sp, #-16]!;
    // mov x29, sp; ... bl RaiseException at 0x3010.
    mem.write_u32(BASE as u32 + 0x5008, 0x3000).unwrap();
    mem.write_u32(BASE as u32 + 0x500C, 0x6200).unwrap();
    mem.write_u32(BASE as u32 + 0x6200, 16 | (1 << 21) | (1 << 27)).unwrap();
    mem.write_bytes(BASE as u32 + 0x6204, &[0xE1, 0x81, 0xE4, 0xE3]).unwrap();
    // main_fn's frame: its caller's FP and LR, the local.
    mem.write_u64(ARM64_MAIN_SP as u32 + 16, 0x0070_F900).unwrap();
    mem.write_u64(ARM64_MAIN_SP as u32 + 24, BASE + 0x0900).unwrap();
    mem.write_u32((ARM64_MAIN_FP - 4) as u32, 17).unwrap();
    mem.levels = vec![ARM64_MAIN_SP];
    if record {
        let mut caller = FullRegisters::default();
        caller.arm64_x[29] = ARM64_MAIN_FP;
        caller.arm64_x[30] = BASE + 0x1020;
        let at = crate::kernel::levels::arm64_level_record(ARM64_MAIN_SP);
        mem.write_bytes(at as u32, &crate::kernel::levels::arm64_level_record_bytes(&caller)).unwrap();
    }
    ctx
}

fn arm64_filter_saw(mem: &Arm64Recorded) -> Vec<u64> {
    mem.calls.iter().filter(|(f, _)| *f == mem.filter_fn).map(|(_, args)| args[1]).collect()
}

#[test]
fn an_arm64_exception_raised_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it() {
    // cb_fn, called back with main_fn's FP, saved it in its frame
    // record and raises: the walk unwinds cb_fn to the sentinel, goes
    // on at main_fn's return address from the level's record (it used
    // to end there, #560), and main_fn's unwind (sp = fp - 16) finds
    // its frame from the FP cb_fn gave back. Its filter takes it, the
    // unwind ends at its __except.
    for record in [false, true] {
        let mut mem = Arm64Recorded::default();
        let ctx = arm64_called_back(&mut mem, record);
        let entry = ARM64_CALLBACK_SP - 16;
        mem.write_u64(entry as u32, ARM64_MAIN_FP).unwrap();
        mem.write_u64(entry as u32 + 8, SENTINEL_BASE as u64).unwrap();
        mem.regs.arm64_sp = entry;
        mem.regs.arm64_x[29] = entry;
        mem.regs.arm64_x[30] = BASE + 0x3014;
        mem.regs.arm64_x[19] = 0x1919;
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let outcome = call(&ctx, &mut mem, "RaiseException", &[0xE000_0001, 0, 0, 0]).unwrap();
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        if !record {
            assert!(arm64_filter_saw(&mem).is_empty(), "no frame above the level without its record");
            assert_eq!(outcome.exit_code, Some(0xE000_0001));
            continue;
        }
        assert_eq!(outcome.exit_code, None);
        assert_eq!(arm64_filter_saw(&mem), [ARM64_MAIN_FP], "main_fn's filter, with its FP");
        let resumed = mem.resumed.expect("on at the __except");
        assert_eq!(
            (resumed.arm64_pc, resumed.arm64_sp, resumed.arm64_x[29], resumed.arm64_x[0], resumed.arm64_x[19]),
            (BASE + 0x1060, ARM64_MAIN_SP, ARM64_MAIN_FP, 0xE000_0001, 0x1919)
        );
    }
}

#[test]
fn an_arm64_fault_at_0_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it() {
    // The system called the program through a function pointer of 0
    // (NULLCB.EXE on ARM64): the fault's context at 0, LR the
    // sentinel, the callback's stack and main_fn's FP. A leaf, then
    // the level, then main_fn's __except.
    const CONTEXT: u32 = 0x5000;
    let mut mem = Arm64Recorded::default();
    let ctx = arm64_called_back(&mut mem, true);
    let mut regs = FullRegisters::default();
    regs.arm64_sp = ARM64_CALLBACK_SP;
    regs.arm64_x[29] = ARM64_MAIN_FP;
    regs.arm64_x[30] = SENTINEL_BASE as u64;
    regs.arm64_x[19] = 0x1919;
    crate::kernel::context_arm64::write(&mut mem, CONTEXT, &regs);
    mem.write_u32(RECORD, 0xC000_0005).unwrap();
    // The program's dispatcher calls in below the fault's stack.
    mem.regs.arm64_sp = ARM64_CALLBACK_SP - 0x800;
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut mem, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert_eq!(outcome.exit_code, None);
    assert_eq!(arm64_filter_saw(&mem), [ARM64_MAIN_FP]);
    let resumed = mem.resumed.expect("on at the __except");
    assert_eq!(
        (resumed.arm64_pc, resumed.arm64_sp, resumed.arm64_x[29], resumed.arm64_x[0], resumed.arm64_x[19]),
        (BASE + 0x1060, ARM64_MAIN_SP, ARM64_MAIN_FP, 0xC000_0005, 0x1919)
    );
}

#[test]
fn an_arm64_exception_no_frame_takes_runs_the_finally_before_the_process_ends() {
    // The same dispatch as x64's (#1573): the filter declines, no
    // top-level filter, so the frames are unwound before the process
    // ends: inner's __finally runs (abnormally, with its FP), once.
    let (ctx, mut mem, _, _, inner_fp) = arm64_finally_program(0);
    let dtor_fn = (BASE + 0x8200) as u32;
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut mem, "RaiseException", &[0xE000_0001, 0, 0, 0]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert_eq!(outcome.exit_code, Some(0xE000_0001));
    assert!(mem.resumed.is_none());
    let filter = mem.calls.iter().position(|(f, _)| *f == mem.filter_fn).expect("the filter is asked");
    let dtor: Vec<usize> = mem.calls.iter().enumerate().filter(|(_, (f, _))| *f == dtor_fn).map(|(i, _)| i).collect();
    assert_eq!(dtor.len(), 1);
    assert!(dtor[0] > filter, "after the dispatch");
    assert_eq!(mem.calls[dtor[0]].1, vec![1, inner_fp]);
}
