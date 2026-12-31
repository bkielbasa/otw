//! `__unDName` against Windows' answers with every flag, RTTI and thunk
//! names and names cut short (`cxx2327.c`, run 51922742538, #2391), and
//! names changed every which way, which must not break the reader.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::dbghelp::undname::*;
use crate::kernel::memory::read_cstr_at;
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::GuestMemory;

const KEPT: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/undname2391-windows.txt");

/// msvcrt.dll's junk for a `union` without a name and for a symbol read
/// as a type, which is not followed: the name, and the flags it is so
/// with.
const NOT_FOLLOWED: [(&str, u64); 6] = [
    ("?f@@YAXT@Z", 0),
    ("?f@@YAXP6AHH@Z@Z", 0x2000),
    ("?f@@YAXP6AHH@Z@Z", 0x2800),
    ("?f@@YAXPEAH@Z", 0x2000),
    ("?f@@YAXPEAH@Z", 0x2800),
    // (DBGHELP and the UCRT answer `void ` to the first.)
    ("?f@@YAXT@Z", u64::MAX),
];

/// (flags, name, answer) of `dll`'s `symbol` and `type` lines.
fn cases(dll: &str) -> Vec<(u64, &'static str, &'static str)> {
    let prefix = format!("undname {dll} ");
    KEPT.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix(prefix.as_str())?;
            let rest = rest.strip_prefix("symbol ").or_else(|| rest.strip_prefix("type "))?;
            let (flags, rest) = rest.split_once(" \"")?;
            let (name, text) = rest.strip_suffix('"')?.split_once("\" -> \"")?;
            Some((u64::from_str_radix(flags.trim_start_matches("0x"), 16).ok()?, name, text))
        })
        .collect()
}

/// msvcrt.dll's lines, and ucrtbase.dll's: the same but for its own.
fn measured() -> [(bool, Vec<(u64, &'static str, &'static str)>); 2] {
    let msvcrt = cases("msvcrt.dll");
    let own = cases("ucrtbase.dll");
    let mut ucrt = msvcrt.clone();
    for case in &own {
        let shared = ucrt.iter_mut().find(|c| (c.0, c.1) == (case.0, case.1)).expect("a line of msvcrt's");
        shared.2 = case.2;
    }
    assert!(msvcrt.len() > 600 && own.len() >= 17, "{} {}", msvcrt.len(), own.len());
    [(true, msvcrt), (false, ucrt)]
}

#[test]
fn every_flag_and_form_reads_as_on_windows_in_both_widths() {
    for wide in [false, true] {
        let (ctx, mut m) = if wide { x64() } else { x86() };
        let (buffer, name_at) = (0x10_0000u64, 0x10_4000u64);
        let mut read = 0;
        for (old, cases) in measured() {
            let _mark = old.then(|| crate::win32::ucrt::invalid::msvcrt(&ctx, crate::kernel::memory::GuestMemory::current_thread(&m)));
            for (flags, name, text) in cases {
                if NOT_FOLLOWED.contains(&(name, flags)) || (!old && NOT_FOLLOWED.contains(&(name, u64::MAX)) && flags == 0) {
                    continue;
                }
                m.write_bytes_at(name_at, &[name.as_bytes(), &[0]].concat()).unwrap();
                let at = crate::win32::ucrt::call(&ctx, &mut m, "__unDName", &[buffer, name_at, 4096, 0, 0, flags]).unwrap().wide.unwrap();
                assert_eq!(at & 0xFFFF_FFFF, buffer);
                assert_eq!(String::from_utf8_lossy(&read_cstr_at(&mut m, buffer)), text, "wide {wide} msvcrt {old}: {name} {flags:#x}");
                read += 1;
            }
        }
        assert!(read > 1250, "{read}");
    }
}

#[test]
fn dbghelp_answers_as_the_ucrt() {
    let mut read = 0;
    for line in KEPT.lines().filter_map(|line| line.strip_prefix("undname msvcrt.dll dbghelp \"")) {
        let (name, rest) = line.split_once("\" -> ").unwrap();
        let (length, text) = rest.split_once(" \"").unwrap();
        let text = text.strip_suffix('"').unwrap();
        if name == "?f@@YAXT@Z" {
            continue;
        }
        assert_eq!(undecorate(name, 0).as_deref(), Some(text), "{name}");
        assert_eq!(text.len().to_string(), length, "{name}");
        read += 1;
    }
    assert_eq!(read, 8);
}

/// Every name cut at each place, and with each character taken out,
/// doubled, or changed for one that means something.
fn changed(name: &str, mut each: impl FnMut(&str)) {
    let bytes: Vec<char> = name.chars().collect();
    let text = |chars: &[char]| chars.iter().collect::<String>();
    for i in 0..=bytes.len() {
        each(&text(&bytes[..i]));
        each(&text(&bytes[i..]));
        if i == bytes.len() {
            break;
        }
        let mut less = bytes.clone();
        less.remove(i);
        each(&text(&less));
        let mut more = bytes.clone();
        more.insert(i, bytes[i]);
        each(&text(&more));
        for c in "?@$_0123456789ABEIPQVWXYZ".chars() {
            let mut other = bytes.clone();
            other[i] = c;
            each(&text(&other));
        }
    }
}

fn read_every_way(name: &str) {
    for dialect in [Dialect::Old, Dialect::New] {
        for flags in [0, NAME_ONLY, 0x007F, NO_ECSU] {
            let text = undecorate_as(name, flags, dialect);
            assert!(text.is_none_or(|t| t.len() <= LONGEST + name.len()), "{name}");
        }
        for flags in [TYPE_ONLY, TYPE_ONLY | NAME_ONLY] {
            assert!(undecorate_type(name, flags, dialect).len() <= LONGEST + name.len(), "{name}");
        }
    }
}

#[test]
fn names_cut_short_or_changed_are_answered() {
    let mut names: Vec<&str> = cases("msvcrt.dll").iter().map(|c| c.1).collect();
    names.sort_unstable();
    names.dedup();
    assert!(names.len() > 150, "{}", names.len());
    for name in names {
        changed(name, read_every_way);
    }
}

#[test]
fn names_that_nest_or_repeat_without_end_stay_as_they_are() {
    let deep = [
        format!("?f@@YAX{}H@Z", "PA".repeat(100_000)),
        format!("?{}", "?$a@".repeat(100_000)),
        format!("?f@@YAX{}", "V?$a@".repeat(100_000)),
        format!("?f@@YAX{}", "P6AX".repeat(100_000)),
        format!("?f@@{}", "$$F".repeat(100_000)),
        String::from("?f@@YAXPAYPPPPPPPP@0@Z"),
    ];
    for name in &deep {
        read_every_way(name);
        assert_eq!(undecorate(name, 0).as_deref(), Some(name.as_str()));
    }
    // Each template argument names the one before twice.
    let mut doubling = String::from("V?$a@H@@");
    for _ in 0..40 {
        doubling = format!("V?$a@{doubling}0@@");
    }
    read_every_way(&format!("?f@@YAX{doubling}@Z"));
}
