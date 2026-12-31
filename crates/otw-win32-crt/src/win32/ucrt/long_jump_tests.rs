//! An ARM64 program's longjmp through `__try` blocks (#2733), as Windows on
//! ARM's `flow` and `zero` lines (testdata/jump2733-windows-arm64.txt) say:
//! the `__finally` blocks between run once each, abnormally, the target's
//! own too when the jump leaves it, an `__except` between is not asked, and
//! `setjmp` returns with the buffer's registers. The system's longjmp, and
//! that of a VCRUNTIME140 the program brings, which calls RtlUnwindEx.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::context64;
use crate::win32::seh64::*;
use crate::win32::seh64::test_support::*;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const BUFFER: u64 = 0x0021_0000;
const RECORD: u64 = 0x0021_1000;
/// Where setjmp returned to, in `main_fn` outside its `__try`.
const RETURN: u64 = BASE + 0x1014;
const FILTER: u32 = (BASE + 0x8100) as u32;
const FINALLY: u32 = (BASE + 0x8200) as u32;

/// `main_fn` (its frame at `main_sp`, `main_fp`) called setjmp, and its
/// `__try` calls `inner_fn`, whose `__finally` is round its call of
/// longjmp(BUFFER, 7).
struct Jump {
    ctx: ApiContext,
    mem: Arm64Recorded,
    main_sp: u64,
    main_fp: u64,
    inner_fp: u64,
}

impl Jump {
    /// `local`: 17 for a filter that would take an exception.
    fn new(local: u32) -> Jump {
        let (ctx, mut mem, main_sp, main_fp, inner_fp) = arm64_finally_program(local);
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.x64, shared.arm64) = (true, true);
        }
        let at_call = mem.regs.clone();
        mem.regs.arm64_sp = main_sp;
        mem.regs.arm64_x[19] = 0x1919;
        mem.regs.arm64_x[29] = main_fp;
        mem.regs.arm64_x[30] = RETURN;
        // The frame the compiler gives: the stack pointer main_fn started with.
        let stored = crate::win32::msvcrt64::call(&ctx, &mut mem, "_setjmpex", &[BUFFER, main_sp + 48]).unwrap();
        assert_eq!(stored.wide, Some(0));
        mem.regs = at_call;
        Jump { ctx, mem, main_sp, main_fp, inner_fp }
    }

    /// longjmp, the system's or the program's own.
    fn leap(&mut self, own: bool) -> ApiOutcome {
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(self.ctx.clone()));
        let outcome = if own {
            self.mem.write_bytes_at(RECORD, &context64::record(STATUS_LONGJUMP, 0, 0, &[BUFFER])).unwrap();
            let frame = self.mem.read_u64_at(BUFFER).unwrap();
            call(&self.ctx, &mut self.mem, "RtlUnwindEx", &[frame, RETURN, RECORD, 7, 0, 0])
        } else {
            crate::win32::msvcrt64::call(&self.ctx, &mut self.mem, "longjmp", &[BUFFER, 7])
        };
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        outcome.unwrap()
    }

    /// setjmp returned 7 with the buffer's registers.
    fn check_returned(&self, outcome: ApiOutcome) {
        assert_eq!(outcome.exit_code, None);
        let resumed = self.mem.resumed.as_ref().expect("setjmp returns again");
        assert_eq!((resumed.arm64_pc, resumed.arm64_sp, resumed.arm64_x[29]), (RETURN, self.main_sp, self.main_fp));
        assert_eq!((resumed.arm64_x[0], resumed.arm64_x[19]), (7, 0x1919));
    }

    /// The arguments of each call of a block: for a `__finally`, whether
    /// abnormally, and the frame.
    fn calls_of(&self, block: u32) -> Vec<Vec<u64>> {
        self.mem.calls.iter().filter(|(at, _)| *at == block).map(|(_, args)| args.clone()).collect()
    }
}

#[test]
fn the_finally_between_runs_and_the_except_between_is_not_asked() {
    for own in [false, true] {
        let mut jump = Jump::new(17);
        let outcome = jump.leap(own);
        jump.check_returned(outcome);
        assert_eq!(jump.calls_of(FINALLY), [vec![1, jump.inner_fp]]);
        assert!(jump.calls_of(FILTER).is_empty(), "no filter in an unwind");
    }
}

#[test]
fn a_finally_of_the_target_s_own_runs_after_the_inner_ones() {
    for own in [false, true] {
        let mut jump = Jump::new(17);
        // main_fn's scope made a __finally: its block for the filter, no target.
        jump.mem.write_u32(BASE as u32 + 0x601C, 0x8200).unwrap();
        jump.mem.write_u32(BASE as u32 + 0x6020, 0).unwrap();
        let outcome = jump.leap(own);
        jump.check_returned(outcome);
        assert_eq!(jump.calls_of(FINALLY), [vec![1, jump.inner_fp], vec![1, jump.main_fp]]);
    }
}

#[test]
fn a_jump_to_a_frame_of_0_raises_once_the_finally_blocks_have_run() {
    for own in [false, true] {
        // main_fn's __except takes it: its __finally ran in the unwind and
        // runs again in the exception's.
        let mut jump = Jump::new(17);
        jump.mem.write_u64_at(BUFFER, 0).unwrap();
        assert_eq!(jump.leap(own).exit_code, None);
        assert_eq!(jump.mem.resumed.as_ref().map(|regs| (regs.arm64_pc, regs.arm64_x[0])), Some((BASE + 0x1060, 0xC000_00FF)));
        assert_eq!(jump.calls_of(FINALLY), vec![vec![1, jump.inner_fp]; 2]);
        // Nothing takes it: the process ends.
        let mut jump = Jump::new(0);
        jump.mem.write_u64_at(BUFFER, 0).unwrap();
        assert_eq!(jump.leap(own).exit_code, Some(0xC000_00FF));
        assert!(jump.mem.resumed.is_none());
    }
}
