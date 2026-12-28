//! The narrow character-type tables and functions of both C runtimes
//! against Windows' answers to `crt2388.c` (testdata/crt2388-windows.txt,
//! #2388): a letter has no _ALPHA (0x100) in the "C" locale.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/crt2388-windows.txt");
const TEXT: u64 = 0x2000;

fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let x64 = m.ptr_size() == 8;
    let outcome = ctx.call(m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{dll} {name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// The values for -1 to 255 (or to `end`) as the probe writes them: runs
/// "from-to:value" of those that are not 0.
fn runs(end: i32, mut value: impl FnMut(i32) -> u64) -> String {
    let values: Vec<u64> = (-1..end).map(&mut value).collect();
    let mut out = String::new();
    let mut from = 0;
    for at in 1..=values.len() {
        if at < values.len() && values[at] == values[from] {
            continue;
        }
        if values[from] != 0 {
            out += &format!(" {}-{}:{:x}", from as i32 - 1, at as i32 - 2, values[from]);
        }
        from = at;
    }
    out
}

/// The kept line of `what`, cut to the characters below `end`.
fn answer(what: &str, end: i32) -> String {
    let prefix = format!("{what}:");
    let line = WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {what}"));
    line.split_inclusive(|c: char| c.is_ascii_hexdigit())
        .collect::<String>()
        .split_whitespace()
        .filter(|run| run.split('-').next().and_then(|from| from.parse::<i32>().ok()).unwrap_or(-1) < end)
        .map(|run| format!(" {run}"))
        .collect()
}

fn entry(m: &mut Sparse, table: u64, c: i32) -> u64 {
    u64::from(m.read_u16_at(table.wrapping_add_signed(i64::from(c) * 2)).unwrap())
}

#[test]
fn the_c_locales_table_and_functions_are_windows() {
    for (ctx, mut m) in [x86(), x64()] {
        let bits = m.ptr_size() * 8;
        for dll in ["msvcrt.dll", "ucrtbase.dll"] {
            let table = call(&ctx, &mut m, dll, "__pctype_func", &[]);
            let got = runs(256, |c| entry(&mut m, table, c));
            assert_eq!(got, answer(&format!("{dll} start __pctype_func"), 256), "{bits}-bit");
            for name in ["isalpha", "isupper", "islower", "isdigit", "isxdigit", "isspace", "isalnum"] {
                let got = runs(256, |c| call(&ctx, &mut m, dll, name, &[u64::from(c as u32)]));
                assert_eq!(got, answer(&format!("{dll} start {name}"), 256), "{bits}-bit {dll} {name}");
            }
            for mask in [0x103u64, 0xFFFF] {
                let got = runs(256, |c| call(&ctx, &mut m, dll, "_isctype", &[u64::from(c as u32), mask]));
                assert_eq!(got, answer(&format!("{dll} start _isctype {mask:x}"), 256), "{bits}-bit _isctype {mask:x}");
            }
        }
        let table = u64::from(msvcrt::variable(&ctx, &mut m, "_ctype").unwrap()) + 2;
        assert_eq!(runs(256, |c| entry(&mut m, table, c)), answer("msvcrt.dll start _ctype", 256), "{bits}-bit");
    }
}

#[test]
fn a_named_locales_letters_have_alpha_too() {
    for (ctx, mut m) in [x86(), x64()] {
        let bits = m.ptr_size() * 8;
        m.write_bytes_at(TEXT, b".1252\0").unwrap();
        assert_ne!(call(&ctx, &mut m, "msvcrt.dll", "setlocale", &[0, TEXT]), 0);
        // (ASCII: the narrow functions know no other characters.)
        for name in ["isalpha", "isalnum"] {
            let got = runs(128, |c| call(&ctx, &mut m, "msvcrt.dll", name, &[u64::from(c as u32)]));
            assert_eq!(got, answer(&format!("msvcrt.dll 1252 {name}"), 128), "{bits}-bit {name}");
        }
    }
}
