//! `wctype` (#2003) against what Windows' UCRT answered
//! (`testdata/wctype2003-windows.txt`, from `d2d2003.cpp`, x64, Server
//! 2025 and 2022 alike): each name's mask, and what iswctype makes of it
//! for "A", "a", "1", a space and "!". Inkscape's GTK called it ten
//! times while OTW stubbed it with 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/wctype2003-windows.txt");

/// Above 4 GiB, its low half 0.
const AT: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) & if m.ptr_size() == 4 { 0xFFFF_FFFF } else { u64::MAX }
}

/// Each line: the name, its mask and the five characters' iswctype.
fn lines() -> Vec<(String, u64, [u64; 5])> {
    WINDOWS
        .lines()
        .map(|line| {
            let rest = line.strip_prefix("wctype \"").expect(line);
            let (name, rest) = rest.split_once("\"=").expect(line);
            let mut words = rest.split(' ');
            let mask = u64::from_str_radix(words.next().unwrap(), 16).unwrap();
            let values: Vec<u64> = words.map(|w| u64::from_str_radix(w.split_once('=').unwrap().1, 16).unwrap()).collect();
            (name.to_string(), mask, values.try_into().unwrap())
        })
        .collect()
}

#[test]
fn each_name_gives_windows_mask_and_iswctype_classifies_with_it() {
    let all = lines();
    assert_eq!(all.len(), 17);
    let mut high = High::new();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    for (name, mask, classes) in &all {
        let _ = high.write_bytes_at(AT, &[name.as_bytes(), &[0]].concat());
        assert_eq!(run(&ctx, &mut high, "wctype", &[AT]), *mask, "wctype({name:?})");
        for (c, want) in ['A', 'a', '1', ' ', '!'].into_iter().zip(classes) {
            assert_eq!(run(&ctx, &mut high, "iswctype", &[c as u64, *mask]), *want, "iswctype({c:?}, wctype({name:?}))");
        }
    }
    // A 32-bit caller's string.
    let ctx = ApiContext::default();
    let mut low = Sparse::new(4);
    let _ = low.write_bytes(0x7000_0000, b"graph\0");
    assert_eq!(run(&ctx, &mut low, "wctype", &[0x7000_0000]), 0x117);
}

/// Upper case, a trailing space, the empty name and a name longer than
/// any class are no class; so is a NULL name (Windows' would fault).
#[test]
fn only_the_exact_lower_case_names_are_classes() {
    for name in ["Alpha", "ALPHA", "alpha ", "", "foo"] {
        assert!(lines().iter().any(|(n, mask, _)| n == name && *mask == 0), "{name:?} is measured as 0");
    }
    assert_eq!(super::wctype(b"alphabetical"), 0);
    let ctx = ApiContext::default();
    let mut low = Sparse::new(4);
    assert_eq!(run(&ctx, &mut low, "wctype", &[0]), 0);
    assert_eq!(super::arg_count("wctype"), Some(1));
}
