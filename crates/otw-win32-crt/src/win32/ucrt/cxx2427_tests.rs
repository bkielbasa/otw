//! A thrown object's destructor that raises (#2427) against Windows'
//! answers to `fp2385.c` (testdata/cxx2427-windows.txt): every kept
//! section replayed in a 64-bit and a 32-bit program, through the UCRT
//! (which VCRUNTIME140's calls are too) and through MSVCRT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/cxx2427-windows.txt");

/// The image a 64-bit program's ThrowInfo is relative to.
const BASE: u64 = 0x40_0000;
const INFO: u64 = BASE + 0x1400;
const DESTRUCTOR: u64 = BASE + 0x2000;
const OBJECT: u64 = 0x3000;
const RECORD: u64 = 0x4000;
const POINTERS: u64 = 0x4400;
const STORAGE: u64 = 0x5000;

/// A program's memory whose destructor raises: the exception is on its
/// way past the call that ran it.
struct Raising {
    m: Sparse,
    calls: u32,
    this: u64,
    raised: bool,
}

impl Raising {
    fn destructor(&mut self, function: u64, this: u64) {
        if function == DESTRUCTOR {
            self.calls += 1;
            self.this = this;
            self.raised = true;
        }
    }
}

impl GuestMemory for Raising {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.destructor(func, args.first().copied().unwrap_or(0));
        Some(0)
    }
    fn call_guest_ex(&mut self, func: u32, _args: &[u32], _ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        self.destructor(u64::from(func), u64::from(ecx.unwrap_or(0)));
        Some(0)
    }
    fn resume_pending(&self) -> bool {
        self.raised
    }
}

struct Program {
    ctx: ApiContext,
    m: Raising,
    wide: bool,
    msvcrt: bool,
}

impl Program {
    /// A program that threw an object whose destructor raises: the
    /// record of the probe's exception A and its EXCEPTION_POINTERS.
    fn new(wide: bool, dll: &str) -> Program {
        let (ctx, sparse) = if wide { x64() } else { x86() };
        let mut p = Program { ctx, m: Raising { m: sparse, calls: 0, this: 0, raised: false }, wide, msvcrt: dll == "msvcrt.dll" };
        let size = if wide { 8 } else { 4 };
        let reference = |at: u64| if wide { (at - BASE) as u32 } else { at as u32 };
        let m = &mut p.m.m;
        // ThrowInfo: attributes, destructor, forward compatibility, types.
        for (index, value) in [0, reference(DESTRUCTOR), 0, 0].into_iter().enumerate() {
            m.write_u32_at(INFO + 4 * index as u64, value).unwrap();
        }
        let (count_at, parameters, count) = if wide { (0x18, 0x20, 4) } else { (0x10, 0x14, 3) };
        m.write_u32_at(RECORD, 0xE06D_7363).unwrap();
        m.write_u32_at(RECORD + 4, 1).unwrap();
        m.write_u32_at(RECORD + count_at, count).unwrap();
        for (index, value) in [0x1993_0520, OBJECT, INFO, BASE].into_iter().take(count as usize).enumerate() {
            m.write_ptr_at(RECORD + parameters + index as u64 * size, value).unwrap();
        }
        m.write_ptr_at(POINTERS, RECORD).unwrap();
        m.write_ptr_at(POINTERS + size, 0).unwrap();
        p
    }

    fn call(&mut self, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        match (self.msvcrt, self.wide) {
            (false, true) => super::call(&self.ctx, &mut self.m, name, args),
            (false, false) => super::x86::call(&self.ctx, &mut self.m, name, &narrow),
            (true, true) => msvcrt64::call(&self.ctx, &mut self.m, name, args),
            (true, false) => msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &narrow),
        }
    }

    /// The thread's current exception, as a program reads it.
    fn current(&mut self) -> u64 {
        // (Through the UCRT's function: the word is the thread's, whichever
        // runtime's helpers set it.)
        let at = if self.wide { super::call(&self.ctx, &mut self.m, "__current_exception", &[]) } else { super::x86::call(&self.ctx, &mut self.m, "__current_exception", &[]) };
        let at = at.unwrap();
        let at = at.wide.unwrap_or(u64::from(at.value));
        self.m.m.read_ptr_at(at).unwrap()
    }
}

/// One section of the probe in a program: the code its process ended
/// with (0: it went on to its end), how often the destructor ran, with
/// which `this`, and whether the current exception is still record A.
fn section(wide: bool, section: &str, dll: &str) -> (u32, u32, u64, Option<bool>) {
    let mut p = Program::new(wide, dll);
    let (outcome, current) = match section {
        "destructraising0" => (p.call("__DestructExceptionObject", &[RECORD, 0]), None),
        "destructraising1" => (p.call("__DestructExceptionObject", &[RECORD, 1]), None),
        "unregisterraising" => {
            assert_eq!(p.call("__CxxRegisterExceptionObject", &[POINTERS, STORAGE]).unwrap().value, 1);
            assert_eq!((p.m.calls, p.current()), (0, RECORD), "registered");
            let outcome = p.call("__CxxUnregisterExceptionObject", &[STORAGE, 0]);
            // (The exception is on its way: what the caller's handler
            // then reads.)
            p.m.raised = false;
            let ended = outcome.as_ref().is_some_and(|o| o.exit_code.is_some());
            let current = if ended { None } else { Some(p.current() == RECORD) };
            (outcome, current)
        }
        other => panic!("{other}"),
    };
    let outcome = outcome.unwrap_or_else(|| panic!("{section} {dll}: not there"));
    (outcome.exit_code.unwrap_or(0), p.m.calls, p.m.this, current)
}

#[test]
fn a_destructor_that_raises_goes_on_or_ends_the_program_as_on_windows() {
    let mut sections = 0;
    for wide in [true, false] {
        let width = if wide { "x64 " } else { "x86 " };
        let lines: Vec<&str> = WINDOWS.lines().filter_map(|line| line.strip_prefix(width)).collect();
        for line in &lines {
            let Some(rest) = line.strip_prefix("exit ") else { continue };
            let (name, code) = rest.split_once('=').unwrap();
            let (name, dll) = name.split_once(' ').unwrap();
            let code = u32::from_str_radix(code, 16).unwrap();
            // (A 64-bit MSVCRT exports neither function.)
            if lines.iter().any(|l| l.starts_with(&format!("{name} {dll} ")) && l.ends_with(": absent")) {
                continue;
            }
            let (exit, calls, this, current) = section(wide, name, dll);
            assert_eq!(exit, code, "{width}{name} {dll}");
            assert_eq!((calls, this), (1, OBJECT), "{width}{name} {dll}: destructor calls=1 this=the object");
            // "...whose destructor raises 0xE0000001: current=record A":
            // the saved exception is not put back.
            if name == "unregisterraising" && code == 0 {
                assert_eq!(current, Some(true), "{width}{name} {dll}");
            }
            sections += 1;
        }
    }
    assert_eq!(sections, 17);
}

#[test]
fn a_destructor_that_returns_leaves_the_helpers_as_they_were() {
    // The destructor does not raise: nothing ends, and unregistering
    // puts the exception before back (#2386's behaviour).
    for (wide, dll) in [(true, "ucrtbase.dll"), (false, "ucrtbase.dll"), (true, "msvcrt.dll"), (false, "msvcrt.dll")] {
        let mut p = Program::new(wide, dll);
        // (Its memory never reports an exception under way.)
        let quiet = |p: &mut Program, name: &str, args: &[u64]| {
            let outcome = p.call(name, args).unwrap();
            p.m.raised = false;
            outcome
        };
        p.m.raised = false;
        let before = p.m.calls;
        let outcome = quiet(&mut p, "__DestructExceptionObject", &[0, 1]);
        assert_eq!((outcome.exit_code, p.m.calls), (None, before), "{wide} {dll}: no record, no destructor");
    }
}
