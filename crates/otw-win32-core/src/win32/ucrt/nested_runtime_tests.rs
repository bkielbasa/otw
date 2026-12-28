//! A call of one C runtime made from a callback of the other's function is
//! its own runtime's (#2481): MSVCRT.DLL has no invalid-parameter handler,
//! the UCRT calls the program's (#2424, `inv2424.c`: each DLL does its
//! own). The calls go in as a program's do, through `SystemCalls::call`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::invalid::FAST_FAIL;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const MSVCRT: &str = "msvcrt.dll";
const UCRT: &str = "api-ms-win-crt-string-l1-1-0.dll";
const COMPARE: u64 = 0x40_1000;
const HANDLER: u64 = 0x40_2000;
const ARRAY: u64 = 0x2000;

/// What a comparison does.
#[derive(Clone, Copy, Default)]
struct Comparison {
    /// The runtime it has refuse a `strcpy_s(NULL, ...)` first.
    first: &'static str,
    /// The thread that makes that call.
    on_thread: u32,
}

/// A program's memory, whose comparison function and handler run here.
struct Program<'a> {
    ctx: &'a ApiContext,
    m: Sparse,
    thread: u32,
    comparison: Comparison,
    compared: u32,
    handled: u32,
    /// The exit code of the call a comparison made, if it ended the program.
    ended: Option<u32>,
    /// Handler calls made by each runtime's refusals in the comparisons:
    /// the first call's, then MSVCRT's after it.
    seen: Vec<(u32, u32)>,
}

impl Program<'_> {
    fn import(&mut self, dll: &str, name: &str, args: &[u64]) -> ApiOutcome {
        let ctx = self.ctx;
        let args = Args::new(args.to_vec(), self.m.ptr_size() == 8);
        ctx.call(self, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{dll} {name}"))
    }

    /// `dll`'s `strcpy_s(NULL, 10, NULL)`: how often the handler ran.
    fn refuse(&mut self, dll: &str) -> u32 {
        let before = self.handled;
        let outcome = self.import(dll, "strcpy_s", &[0, 10, 0]);
        self.ended = self.ended.or(outcome.exit_code);
        self.handled - before
    }

    fn compare(&mut self) {
        self.compared += 1;
        let Comparison { first, on_thread } = self.comparison;
        let own = self.thread;
        self.thread = on_thread;
        let nested = self.refuse(first);
        self.thread = own;
        let after = self.refuse(MSVCRT);
        self.seen.push((nested, after));
    }

    fn guest(&mut self, function: u64) -> Option<u64> {
        match function {
            COMPARE => self.compare(),
            HANDLER => self.handled += 1,
            _ => panic!("call of {function:#x}"),
        }
        Some(0)
    }
}

impl GuestMemory for Program<'_> {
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
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn call_guest(&mut self, function: u32, _args: &[u32]) -> Option<u32> {
        self.guest(function.into()).map(|value| value as u32)
    }
    fn call_guest_wide(&mut self, function: u32, _args: &[u64]) -> Option<u64> {
        self.guest(function.into())
    }
    fn call_guest_at(&mut self, function: u64, _args: &[u64]) -> Option<u64> {
        self.guest(function)
    }
}

/// `outer`'s `qsort` of three, whose comparisons do `comparison`; then the
/// same `outer`'s refusal. Whether the UCRT's handler is set.
fn sort(wide: bool, outer: &str, comparison: Comparison, handler: bool) -> (Vec<(u32, u32)>, u32, Option<u32>) {
    let ctx = ApiContext::default();
    let mut p = Program {
        ctx: &ctx,
        m: Sparse::new(if wide { 8 } else { 4 }),
        thread: 1,
        comparison,
        compared: 0,
        handled: 0,
        ended: None,
        seen: Vec::new(),
    };
    if handler {
        p.import(UCRT, "_set_invalid_parameter_handler", &[HANDLER]);
    }
    p.import(outer, "qsort", &[ARRAY, 3, 4, COMPARE]);
    assert!(p.compared >= 2, "{} comparisons", p.compared);
    let after = p.refuse(outer);
    (p.seen, after, p.ended)
}

#[test]
fn a_ucrt_call_from_an_msvcrt_callback_has_the_ucrts_handler() {
    for wide in [false, true] {
        let comparison = Comparison { first: UCRT, on_thread: 1 };
        let (seen, after, ended) = sort(wide, MSVCRT, comparison, true);
        // The UCRT's call runs the handler; the comparison's own MSVCRT
        // call and the one after the sort run none.
        assert!(seen.iter().all(|&s| s == (1, 0)), "wide {wide}: {seen:?}");
        assert_eq!((after, ended), (0, None), "wide {wide}");
        // With no handler the UCRT's call ends the program.
        let (_, _, ended) = sort(wide, MSVCRT, comparison, false);
        assert_eq!(ended, Some(FAST_FAIL), "wide {wide}");
    }
}

#[test]
fn an_msvcrt_call_from_a_ucrt_callback_has_none_and_the_ucrts_keeps_its_own() {
    for wide in [false, true] {
        let comparison = Comparison { first: MSVCRT, on_thread: 1 };
        let (seen, after, ended) = sort(wide, UCRT, comparison, true);
        assert!(seen.iter().all(|&s| s == (0, 0)), "wide {wide}: {seen:?}");
        assert_eq!((after, ended), (1, None), "wide {wide}");
    }
}

#[test]
fn another_threads_ucrt_call_is_not_msvcrts() {
    for wide in [false, true] {
        let comparison = Comparison { first: UCRT, on_thread: 7 };
        let (seen, after, ended) = sort(wide, MSVCRT, comparison, true);
        assert!(seen.iter().all(|&s| s == (1, 0)), "wide {wide}: {seen:?}");
        assert_eq!((after, ended), (0, None), "wide {wide}");
    }
}

#[test]
fn a_mark_puts_back_what_was_said_before_it() {
    let ctx = ApiContext::default();
    let m = Sparse::new(8);
    let is = || super::invalid::is_msvcrt(&ctx, &m);
    let outer = super::invalid::msvcrt(&ctx, 1);
    // Left early, as an inner call that fails is.
    let inner = || -> Option<()> {
        let _call = super::invalid::program_call(&ctx, 1);
        assert!(!is());
        None
    };
    assert_eq!(inner(), None);
    assert!(is());
    drop(outer);
    assert!(!is());
}
