//! MSVCRT's `_mbstok` (#2425) against Windows' answers to `fp2385.c`
//! (testdata/mbstok2425-windows.txt): a 32-bit MSVCRT's goes on from
//! strtok's place and faults on a NULL it reads; a 64-bit one's keeps
//! its own place and answers NULL with EINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, ApiOutcome, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/mbstok2425-windows.txt");

const TEXT: u64 = 0x3000;
const OTHER: u64 = 0x3040;
const DELIMITERS: u64 = 0x3100;
const CONTEXT: u64 = 0x3300;

/// A program of one width calling MSVCRT.DLL.
struct Program {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Program {
    fn new(wide: bool) -> Program {
        let (ctx, m) = if wide { x64() } else { x86() };
        let mut p = Program { ctx, m, wide };
        p.text(TEXT, b"a b c");
        p.text(OTHER, b"x y z");
        p.text(DELIMITERS, b" ");
        p.m.write_bytes_at(CONTEXT, &[0; 8]).unwrap();
        p
    }

    fn outcome(&mut self, name: &str, args: &[u64]) -> ApiOutcome {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let outcome = if self.wide {
            msvcrt64::call(&self.ctx, &mut self.m, name, args)
        } else {
            msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &narrow)
        };
        outcome.unwrap_or_else(|| panic!("no {name}"))
    }

    fn text(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes_at(at, &[bytes, &[0]].concat()).unwrap();
    }

    /// The call as the probe prints it: what it answered, errno after
    /// (0 before) and the exception it raised. (A test's thread has no
    /// exception dispatcher: an exception raised ends it with its code.)
    fn said(&mut self, name: &str, args: &[u64]) -> String {
        let at = super::errno_block(&self.ctx, &mut self.m);
        self.m.write_u32(at, 0).unwrap();
        let outcome = self.outcome(name, args);
        let errno = self.m.read_u32(at).unwrap();
        match outcome.exit_code {
            Some(code) => format!("nothing errno={errno} invalid=0 fault={code:x}"),
            None if outcome.wide.unwrap_or(u64::from(outcome.value)) == 0 => format!("NULL errno={errno} invalid=0 fault=0"),
            None => format!("a token errno={errno} invalid=0 fault=0"),
        }
    }

    fn token(&mut self, name: &str, args: &[u64]) -> String {
        let outcome = self.outcome(name, args);
        let at = outcome.wide.unwrap_or(u64::from(outcome.value));
        String::from_utf8(super::cstr(&mut self.m, at)).unwrap()
    }
}

/// What Windows printed after `what` in a program of the width.
fn windows(wide: bool, what: &str) -> &'static str {
    let width = if wide { "x64 mbstok msvcrt.dll " } else { "x86 mbstok msvcrt.dll " };
    let line = WINDOWS.lines().filter_map(|line| line.strip_prefix(width)).find(|line| line.starts_with(what));
    line.unwrap_or_else(|| panic!("no line {what}")).rsplit_once(": ").unwrap().1
}

#[test]
fn msvcrts_mbstok_reads_a_null_as_windows_does_in_each_width() {
    for wide in [true, false] {
        let mut p = Program::new(wide);
        assert_eq!(p.said("_mbstok", &[0, DELIMITERS]), windows(wide, "_mbstok(NULL, \",\") first of all"), "{wide}");
        // (Something kept by then, as in the probe.)
        let mut p = Program::new(wide);
        assert_eq!(p.token("_mbstok", &[TEXT, DELIMITERS]), "a");
        assert_eq!(p.said("_mbstok", &[TEXT, 0]), windows(wide, "_mbstok(text, NULL)"), "{wide}");
        // The forms with a context of the caller's answer in both.
        let mut p = Program::new(wide);
        assert_eq!(p.said("_mbstok_s", &[0, DELIMITERS, CONTEXT]), windows(wide, "_mbstok_s(NULL, \",\", &NULL)"), "{wide}");
        assert_eq!(p.said("_mbstok_s", &[TEXT, 0, CONTEXT]), windows(wide, "_mbstok_s(text, NULL, &context)"), "{wide}");
        assert_eq!(p.said("_mbstok_s", &[TEXT, DELIMITERS, 0]), windows(wide, "_mbstok_s(text, \",\", NULL)"), "{wide}");
        assert_eq!(p.said("_mbstok_s_l", &[0, DELIMITERS, CONTEXT, 0]), windows(wide, "_mbstok_s_l(NULL, \",\", &NULL, NULL)"), "{wide}");
        assert_eq!(p.m.read_bytes_at(TEXT, 6).unwrap(), b"a b c\0", "the text is not touched");
    }
}

#[test]
fn a_32_bit_msvcrts_mbstok_goes_on_from_strtoks_place() {
    for wide in [true, false] {
        let mut p = Program::new(wide);
        assert_eq!(p.token("strtok", &[TEXT, DELIMITERS]), "a");
        assert_eq!(p.token("_mbstok", &[OTHER, DELIMITERS]), "x");
        assert_eq!(p.token("strtok", &[0, DELIMITERS]), windows(wide, "strtok(\"a b c\"), _mbstok(\"x y z\"), strtok(NULL)"), "{wide}");
        assert_eq!(p.token("_mbstok", &[0, DELIMITERS]), windows(wide, "then _mbstok(NULL)"), "{wide}");
    }
    // Used up by either, both answer NULL from then on, without a fault.
    let mut p = Program::new(false);
    assert_eq!(p.token("_mbstok", &[TEXT, DELIMITERS]), "a");
    assert_eq!(p.token("strtok", &[0, DELIMITERS]), "b");
    assert_eq!(p.token("_mbstok", &[0, DELIMITERS]), "c");
    for name in ["strtok", "_mbstok", "strtok", "_mbstok"] {
        let outcome = p.outcome(name, &[0, DELIMITERS]);
        assert_eq!((outcome.value, outcome.exit_code), (0, None), "{name}");
    }
}
