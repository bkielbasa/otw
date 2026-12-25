//! The C library's console functions (`conio.h`: `_getch`, `_kbhit`,
//! `_putch`, `_cputs`, ...), on the console of the process: keys read one
//! at a time without echo, straight from the console's input.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::input::Record;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// The functions and how many arguments each takes.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_getch" | "_getwch" | "_getche" | "_getwche" | "_kbhit" | "_getch_nolock" | "_getwch_nolock" => 0,
        "_putch" | "_putwch" | "_cputs" | "_cputws" | "_ungetch" | "_ungetwch" | "_putch_nolock" | "_putwch_nolock" => 1,
        _ => return None,
    })
}

/// What a key typed: its character, if any (keys going up, and those with
/// no character, give none).
fn character(record: &Record) -> Option<u16> {
    match record {
        Record::Key(key) if key.down && key.ch != 0 => Some(key.ch),
        _ => None,
    }
}

/// The next character typed (waiting for one), or `None` without a
/// console. A character put back with `_ungetch` comes first.
fn next_char(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u16> {
    let me = ctx.shared.borrow().pid;
    let console = super::console_of(me)?;
    loop {
        let got = super::with(|s| {
            let c = s.consoles.get_mut(&console)?;
            if let Some(unit) = c.ready.pop_front() {
                return Some(unit);
            }
            while let Some(record) = c.input.pop_front() {
                if let Some(unit) = character(&record) {
                    return Some(unit);
                }
            }
            None
        });
        if got.is_some() {
            return got;
        }
        if memory.stopping() || crate::win32::kobj::terminated(me) {
            return None;
        }
        super::nap(ctx, memory, 10);
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let me = ctx.shared.borrow().pid;
    let console = super::console_of(me);
    let ok = |value: u64| Some(ApiOutcome { value: value as u32, wide: Some(value), arg_count: 0, exit_code: None });
    let _ = count;
    let wide = name.contains('w');
    let base = name.trim_end_matches("_nolock");
    match base {
        "_kbhit" => {
            let waiting = console.is_some_and(|c| {
                super::with(|s| s.consoles.get(&c).is_some_and(|c| !c.ready.is_empty() || c.input.iter().any(|r| character(r).is_some())))
            });
            ok(u64::from(waiting))
        }
        "_getch" | "_getwch" | "_getche" | "_getwche" => {
            let Some(unit) = next_char(ctx, memory) else { return ok(if wide { 0xFFFF } else { u32::MAX as u64 }) };
            if base.ends_with('e') {
                super::write_std(ctx, memory, 1, &super::codepage::encode(super::codepage::OEM, &[unit]));
            }
            let value = if wide { unit as u64 } else { super::codepage::encode_unit(super::codepage::OEM, unit) as u64 };
            ok(value)
        }
        "_ungetch" | "_ungetwch" => {
            let unit = a.first().copied().unwrap_or(0) as u16;
            if let Some(c) = console {
                super::with(|s| {
                    if let Some(c) = s.consoles.get_mut(&c) {
                        c.ready.push_front(unit);
                    }
                });
            }
            ok(unit as u64)
        }
        "_putch" | "_putwch" => {
            let unit = a.first().copied().unwrap_or(0) as u16;
            let units = [unit];
            if !write_units(ctx, memory, &units) {
                use std::io::Write;
                let _ = std::io::stdout().write_all(String::from_utf16_lossy(&units).as_bytes());
            }
            ok(unit as u64)
        }
        "_cputs" | "_cputws" => {
            // (The text whole: above 4 GiB it was read at its low half,
            // #2247.)
            let va = a.first().copied().unwrap_or(0);
            let units = if wide { crate::win32::unicode::read_wstr_at(memory, va) } else { crate::win32::unicode::ansi_to_wide(&crate::win32::ucrt::cstr(memory, va)) };
            if !write_units(ctx, memory, &units) {
                use std::io::Write;
                let _ = std::io::stdout().write_all(String::from_utf16_lossy(&units).as_bytes());
            }
            ok(0)
        }
        _ => None,
    }
}

/// Text to the console's active screen buffer: false without a console.
fn write_units(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: &[u16]) -> bool {
    let me = ctx.shared.borrow().pid;
    let Some(target) = super::with(|s| s.target(me, super::STD_OUTPUT)) else { return false };
    let super::Target::Screen(console, screen) = target else { return false };
    super::write_units(ctx, memory, console, screen, units);
    true
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    fn process() -> (ApiContext, Sparse, u32) {
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = super::super::with(|s| {
            let id = s.create("conio");
            s.attach(pid, id);
            id
        });
        (ctx, Sparse::new(8), console)
    }

    fn value(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        call(ctx, memory, name, args).unwrap().wide.unwrap()
    }

    #[test]
    fn keys_one_at_a_time_without_echo() {
        let (ctx, mut memory, console) = process();
        assert_eq!(value(&ctx, &mut memory, "_kbhit", &[]), 0);
        super::super::with(|s| s.consoles.get_mut(&console).unwrap().type_text(&[b'y' as u16, b'n' as u16]));
        assert_eq!(value(&ctx, &mut memory, "_kbhit", &[]), 1);
        assert_eq!(value(&ctx, &mut memory, "_getch", &[]), b'y' as u64);
        assert_eq!(value(&ctx, &mut memory, "_ungetch", &[b'q' as u64]), b'q' as u64);
        assert_eq!(value(&ctx, &mut memory, "_getwch", &[]), b'q' as u64);
        assert_eq!(value(&ctx, &mut memory, "_getche", &[]), b'n' as u64);
        let screen = |y| super::super::with(|s| s.consoles[&console].screen().line_text(y));
        assert_eq!(screen(0), "n", "only _getche echoes");
        assert_eq!(value(&ctx, &mut memory, "_putch", &[b'!' as u64]), b'!' as u64);
        assert_eq!(screen(0), "n!");
    }
}
