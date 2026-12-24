//! GdiplusStartup's contract as Windows keeps it (gdip1849.c, #1849), for
//! 32-bit and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::super::{dispatch, read_pointer, write_pointer, GENERIC_ERROR, INVALID_PARAMETER, OK};
use super::{HOOK, UNHOOK, UNSUPPORTED_VERSION};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const THUNKS: u32 = 0x7F00_0000;
const TOKEN: u64 = 0x1000;
const INPUT: u64 = 0x1100;
const OUTPUT: u64 = 0x1200;
/// What the program's variables hold before a call.
const FILL: u64 = 0x1111;

/// A process of one width calling GDI+ through its ABI.
struct P {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl P {
    fn new(wide: bool) -> P {
        let (mut ctx, m) = if wide { x64() } else { x86() };
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), THUNKS)].into_iter().collect());
        P { ctx, m, wide }
    }

    fn both() -> [P; 2] {
        [P::new(false), P::new(true)]
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        if self.wide {
            super::super::super::call(&self.ctx, &mut self.m, name, args).unwrap().wide.unwrap() as u32
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            dispatch(&self.ctx, &mut self.m, name, &narrow).unwrap().value
        }
    }

    fn size(&self) -> u64 {
        if self.wide {
            8
        } else {
            4
        }
    }

    /// GdiplusStartupInput(Ex): the version, no DebugEventCallback,
    /// SuppressBackgroundThread, SuppressExternalCodecs FALSE, no
    /// StartupParameters.
    fn input(&mut self, version: u32, suppress: bool) {
        let size = self.size();
        let _ = self.m.write_bytes_at(INPUT, &[0; 32]);
        let _ = self.m.write_bytes_at(INPUT, &version.to_le_bytes());
        let _ = self.m.write_bytes_at(INPUT + 2 * size, &u32::from(suppress).to_le_bytes());
    }

    /// The token and the output's two pointers as the program left them.
    fn fill(&mut self) {
        let size = self.size();
        for va in [TOKEN, OUTPUT, OUTPUT + size] {
            write_pointer(&mut self.m, va, FILL);
        }
    }

    fn at(&mut self, va: u64) -> u64 {
        read_pointer(&mut self.m, va)
    }

    fn output(&mut self) -> (u64, u64) {
        let size = self.size();
        (self.at(OUTPUT), self.at(OUTPUT + size))
    }

    /// The gdiplus.dll function a thunk handed out calls.
    fn thunk(&self, address: u64) -> (String, String) {
        let index = (address - u64::from(THUNKS)) / u64::from(crate::kernel::iat::THUNK_STRIDE);
        self.ctx.shared.borrow().dynamic_imports[index as usize].clone()
    }

    /// A start-up of `version` and its token (0 when it failed).
    fn start(&mut self, version: u32, suppress: bool) -> (u32, u64) {
        self.input(version, suppress);
        self.fill();
        let status = self.call("GdiplusStartup", &[TOKEN, INPUT, OUTPUT]);
        (status, self.at(TOKEN))
    }

    fn hook(&mut self, name: &str) -> (u32, u64) {
        write_pointer(&mut self.m, TOKEN + 0x80, FILL);
        let status = self.call(name, &[TOKEN + 0x80]);
        (status, self.at(TOKEN + 0x80))
    }
}

#[test]
fn sumatras_start_up_without_a_background_thread_gets_hooks_it_can_call() {
    // SumatraPDF's installer: GdiplusStartup(&token, &input, &output) with
    // version 1 and SuppressBackgroundThread, then output.NotificationHook
    // (&hookToken) at once; the NULL it found there was its crash.
    for mut p in P::both() {
        let (status, token) = p.start(1, true);
        assert_eq!(status, OK, "wide {}", p.wide);
        assert!(token != 0 && token != FILL);
        let (hook, unhook) = p.output();
        assert!(hook != 0 && unhook != 0 && hook != unhook);
        // Functions of their own, not the exports of the same names.
        assert_eq!(p.thunk(hook), ("gdiplus.dll".to_owned(), HOOK.to_owned()));
        assert_eq!(p.thunk(unhook), ("gdiplus.dll".to_owned(), UNHOOK.to_owned()));
        let (hook, unhook) = (p.thunk(hook).1, p.thunk(unhook).1);
        let (status, hooked) = p.hook(&hook);
        assert_eq!(status, OK);
        assert!(hooked != 0 && hooked != FILL && hooked != token);
        assert_eq!(p.call(&unhook, &[hooked]), OK);
        p.call("GdiplusShutdown", &[token]);
    }
}

#[test]
fn the_hooks_take_one_pointer_and_a_32_bit_caller_pops_it() {
    for name in [HOOK, UNHOOK, "GdiplusNotificationHook", "GdiplusNotificationUnhook"] {
        assert_eq!(super::super::super::arg_count(name), Some(1), "{name}");
    }
}

#[test]
fn versions_1_to_3_start_and_the_others_are_unsupported_with_nothing_written() {
    for mut p in P::both() {
        for version in [0, 4, 5] {
            assert_eq!(p.start(version, false), (UNSUPPORTED_VERSION, FILL), "version {version}");
            assert_eq!(p.output(), (FILL, FILL));
        }
        for version in 1..=3 {
            let (status, token) = p.start(version, false);
            assert_eq!(status, OK, "version {version}");
            // No background thread suppressed: the output is not written.
            assert_eq!(p.output(), (FILL, FILL));
            p.call("GdiplusShutdown", &[token]);
            let (status, token) = p.start(version, true);
            assert_eq!(status, OK, "version {version}");
            assert_ne!(p.output(), (FILL, FILL));
            p.call("GdiplusShutdown", &[token]);
        }
    }
}

#[test]
fn null_arguments_are_invalid_before_the_version_is_looked_at() {
    for mut p in P::both() {
        p.input(1, false);
        p.fill();
        assert_eq!(p.call("GdiplusStartup", &[0, INPUT, OUTPUT]), INVALID_PARAMETER);
        assert_eq!(p.call("GdiplusStartup", &[TOKEN, 0, OUTPUT]), INVALID_PARAMETER);
        assert_eq!(p.at(TOKEN), FILL);
        // No output: fine with a background thread, not without one, and
        // that before a version 0 is refused.
        assert_eq!(p.call("GdiplusStartup", &[TOKEN, INPUT, 0]), OK);
        let token = p.at(TOKEN);
        p.call("GdiplusShutdown", &[token]);
        for version in [1, 0] {
            p.input(version, true);
            p.fill();
            assert_eq!(p.call("GdiplusStartup", &[TOKEN, INPUT, 0]), INVALID_PARAMETER, "version {version}");
            assert_eq!(p.at(TOKEN), FILL);
        }
        // A NULL hook token faults on Windows; a status here.
        p.start(1, true);
        assert_eq!(p.call(HOOK, &[0]), INVALID_PARAMETER);
    }
}

#[test]
fn every_start_up_and_hook_has_a_token_of_its_own() {
    for mut p in P::both() {
        let (_, first) = p.start(1, false);
        let (_, second) = p.start(1, false);
        assert_ne!(first, second);
        assert_eq!(p.call("GdiplusShutdown", &[first]), OK);
        assert_eq!(p.call("GdiplusShutdown", &[second]), OK);
        // Shut down again: nothing happens.
        assert_eq!(p.call("GdiplusShutdown", &[second]), OK);
        let (_, quiet) = p.start(1, true);
        let (status, one) = p.hook(HOOK);
        let (status2, two) = p.hook(HOOK);
        assert_eq!((status, status2), (OK, OK));
        assert!(one != two && one != quiet && two != quiet);
        assert_eq!(p.call(UNHOOK, &[two]), OK);
        assert_eq!(p.call(UNHOOK, &[one]), OK);
        // A token never handed out: Unhook returns all the same.
        assert_eq!(p.call(UNHOOK, &[0x1234]), OK);
        // A start-up with the thread beside it, shut down: the quiet one
        // still hooks.
        let (_, normal) = p.start(1, false);
        p.call("GdiplusShutdown", &[normal]);
        assert_eq!(p.hook(HOOK).0, OK);
        p.call("GdiplusShutdown", &[quiet]);
    }
}

#[test]
fn the_hook_without_a_quiet_start_up_is_a_generic_error_with_no_token() {
    for mut p in P::both() {
        // The export, called by a program that has the background thread.
        let (_, plain) = p.start(1, false);
        assert_eq!(p.hook("GdiplusNotificationHook"), (GENERIC_ERROR, FILL));
        p.call("GdiplusShutdown", &[plain]);
        // And once the quiet start-up is shut down.
        let (_, quiet) = p.start(1, true);
        assert_eq!(p.hook("GdiplusNotificationHook").0, OK);
        p.call("GdiplusShutdown", &[quiet]);
        assert_eq!(p.hook(HOOK), (GENERIC_ERROR, FILL));
    }
}
