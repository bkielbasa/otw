//! `_except_handler4_common` (#2551): a 32-bit function's `__try` blocks
//! by the scope table code built with /GS has, with its two cookies.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::layout::TIB_BASE;
use crate::win32::{msvcrt, ImportName};

const COOKIE_AT: u32 = 0x40_3000;
const COOKIE: u32 = 0xBB40_E64E;
const CHECK: u32 = 0x40_1000;
const RECORD: u32 = 0x5000;
const CONTEXT: u32 = 0x6000;
const EBP: u32 = 0x9000;
/// The frame's exception registration.
const FRAME: u32 = EBP - 16;
const TABLE: u32 = 0x40_2000;
const FILTER: u32 = 0x40_1100;
const EXCEPT: u32 = 0x40_1200;
const FINALLY: u32 = 0x40_1300;

/// A 32-bit program: each function answers what `answers` says, else 0.
#[derive(Default)]
struct Program {
    bytes: std::collections::BTreeMap<u32, u8>,
    answers: std::collections::BTreeMap<u32, u32>,
    /// (function, EBP, ECX, the frame's level then)
    calls: Vec<(u32, Option<u32>, Option<u32>, i32)>,
    resumed: Option<Resume>,
}

impl GuestMemory for Program {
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
        4
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        assert!(args.is_empty());
        let level = self.level();
        self.calls.push((func, ebp, ecx, level));
        Some(self.answers.get(&func).copied().unwrap_or(0))
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resumed = Some(resume);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
}

impl Program {
    /// A frame at `level` of a function whose scopes are (the level
    /// outside, filter, handler); `gs`: where its GS cookie is, from EBP.
    fn new(level: i32, gs: i32, scopes: &[(i32, u32, u32)]) -> Self {
        let mut p = Program::default();
        p.write_u32(COOKIE_AT, COOKIE).unwrap();
        p.write_u32(RECORD, 0xC000_0005).unwrap();
        // The XOR offsets are 0 in what compilers write; other ones count.
        for (i, value) in [gs, 8, -0x1C, 4].into_iter().enumerate() {
            p.write_u32(TABLE + 4 * i as u32, value as u32).unwrap();
        }
        for (i, &(outside, filter, handler)) in scopes.iter().enumerate() {
            for (k, value) in [outside as u32, filter, handler].into_iter().enumerate() {
                p.write_u32(TABLE + 16 + 12 * i as u32 + 4 * k as u32, value).unwrap();
            }
        }
        p.write_u32(EBP - 0x1C, COOKIE ^ (EBP + 4)).unwrap();
        if gs != -2 {
            p.write_u32(EBP.wrapping_add_signed(gs), COOKIE ^ (EBP + 8)).unwrap();
        }
        // [ebp-0x18] the stack pointer, the registration (the only one of
        // the thread), its table and level.
        p.write_u32(EBP - 0x18, 0x8F00).unwrap();
        p.write_u32(FRAME, u32::MAX).unwrap();
        p.write_u32(FRAME + 8, TABLE ^ COOKIE).unwrap();
        p.write_u32(FRAME + 12, level as u32).unwrap();
        p.write_u32(TIB_BASE, FRAME).unwrap();
        p
    }

    fn level(&mut self) -> i32 {
        self.read_u32(FRAME + 12).unwrap() as i32
    }

    /// What the program's `_except_handler4` does: the common part.
    fn handle(&mut self) -> u32 {
        let ctx = ApiContext::default();
        let name = ImportName::ByName("_except_handler4_common".into());
        let outcome = msvcrt::call(&ctx, self, &name, &[COOKIE_AT, CHECK, RECORD, FRAME, CONTEXT, 0]).unwrap();
        assert_eq!(outcome.arg_count, 0, "cdecl");
        outcome.value
    }

    fn functions(&self) -> Vec<u32> {
        self.calls.iter().map(|call| call.0).collect()
    }
}

#[test]
fn both_cookies_of_the_frame_are_given_to_the_programs_check() {
    let mut p = Program::new(-2, -0x20, &[]);
    assert_eq!(p.handle(), CONTINUE_SEARCH);
    assert_eq!(p.calls, vec![(CHECK, None, Some(COOKIE), -2); 2], "in ECX, whole again");
    // -2: a function with no buffer has no GS cookie.
    let mut p = Program::new(-2, -2, &[]);
    assert_eq!(p.handle(), CONTINUE_SEARCH);
    assert_eq!(p.calls.len(), 1);
}

#[test]
fn an_except_block_is_entered_after_the_finally_blocks_inside_it() {
    // __try { __try { fault } __finally {} } __except (filter) {}
    let mut p = Program::new(1, -2, &[(-2, FILTER, EXCEPT), (0, 0, FINALLY)]);
    p.answers.insert(FILTER, 1);
    p.handle();
    // (The cookie once more before the block, eh2551.cpp's `seh4`.)
    assert_eq!(p.functions(), vec![CHECK, FILTER, FINALLY, CHECK]);
    assert!(p.calls[1..3].iter().all(|call| call.1 == Some(EBP)), "in the function's frame");
    let resume = p.resumed.expect("on in the __except block");
    assert_eq!((resume.eip, resume.esp, resume.ebp), (EXCEPT, 0x8F00, EBP));
    assert_eq!(p.level(), -2, "outside that __try");
}

#[test]
fn filters_are_asked_from_the_inside_out() {
    let scopes = [(-2, FILTER, EXCEPT), (0, FILTER + 8, EXCEPT + 8)];
    // 0: none takes it.
    let mut p = Program::new(1, -2, &scopes);
    assert_eq!(p.handle(), CONTINUE_SEARCH);
    assert_eq!(p.functions(), vec![CHECK, FILTER + 8, FILTER, CHECK]);
    assert!(p.resumed.is_none());
    assert_eq!(p.level(), 1);
    // -1: go on where it was raised.
    let mut p = Program::new(1, -2, &scopes);
    p.answers.insert(FILTER + 8, u32::MAX);
    assert_eq!(p.handle(), CONTINUE_EXECUTION);
    assert_eq!(p.functions(), vec![CHECK, FILTER + 8, CHECK]);
}

#[test]
fn an_unwind_runs_the_finally_blocks_left() {
    let mut p = Program::new(1, -2, &[(-2, 0, FINALLY), (0, 0, FINALLY + 8)]);
    p.write_u32(RECORD + 4, EH_UNWINDING).unwrap();
    assert_eq!(p.handle(), CONTINUE_SEARCH);
    // (Each with the level it leaves to: one that raises is not run again.)
    assert_eq!(p.calls[1..3], [(FINALLY + 8, Some(EBP), None, 0), (FINALLY, Some(EBP), None, -2)]);
}
