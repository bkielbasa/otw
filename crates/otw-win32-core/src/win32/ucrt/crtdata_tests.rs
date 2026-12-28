//! MSVCRT's variables of `crtdata` against Windows' answers to
//! `crt2256.c` (testdata/crt2256-windows.txt, its `data` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::crtdata::{self, NAMES};
use super::invalid2424_tests::{Program, Runtime};
use crate::kernel::syscall::DataImport;
use crate::win32::{msvcrt, GuestMemory, GuestMemoryAt};

/// The probe's hash of a table's members.
fn hash(members: impl Iterator<Item = (u32, u32)>) -> (u32, u32) {
    members.filter(|&(_, value)| value != 0).fold((0, 2_166_136_261), |(count, hash), (index, value)| {
        let hash = (hash ^ index).wrapping_mul(16_777_619);
        (count + 1, (hash ^ value).wrapping_mul(16_777_619))
    })
}

fn variable(p: &mut Program, name: &str) -> u32 {
    msvcrt::variable(&p.ctx, &mut p.m, name).unwrap_or_else(|| panic!("no {name}"))
}

fn word(p: &mut Program, name: &str) -> u32 {
    let at = variable(p, name);
    p.m.read_u32(at).unwrap()
}

fn unit(p: &mut Program, at: u32) -> u16 {
    p.m.read_u16_at(at.into()).unwrap()
}

/// The table a pointer variable holds, entry by entry.
fn entry(p: &mut Program, name: &str, index: u32) -> u16 {
    let at = variable(p, name);
    let table = p.m.read_ptr(at).unwrap() as u32;
    unit(p, table + 2 * index)
}

fn setlocale(p: &mut Program, name: &str) {
    let name = p.literal(format!("{name}\0").as_bytes());
    assert_ne!(p.value("setlocale", &[0, name]), 0);
}

fn both() -> [Program; 2] {
    [false, true].map(|wide| Program::new(wide, Runtime::Msvcrt))
}

#[test]
fn every_variable_has_room_from_the_loader_and_is_filled_in_at_the_first_call() {
    for name in NAMES {
        let size = crtdata::size(name).unwrap();
        assert_eq!(msvcrt::data_import(name), Some(DataImport::Zeroed { before: 0, size }), "{name}");
        assert!(msvcrt::fills_at_first_call(name));
    }
    assert_eq!(msvcrt::data_import("_amblksiz"), None, "not exported");
    for mut p in both() {
        // Room for each, 0x400 bytes apart.
        let place = |index: usize| 0x2_0000 + 0x400 * index as u32;
        let mut builtin: ::std::collections::HashMap<String, u32> = (*p.ctx.builtin).clone();
        builtin.insert(msvcrt::IMPORTED_BLOCKS.to_string(), 1);
        for (index, name) in NAMES.iter().enumerate() {
            builtin.insert(format!("__variable_{name}"), place(index));
        }
        p.ctx.builtin = ::std::rc::Rc::new(builtin);
        p.value("_tzset", &[]);
        for (index, name) in NAMES.iter().enumerate() {
            assert_eq!(variable(&mut p, name), place(index), "{name}: the program's own");
        }
        // `stdout`, as `&_iob[1]`, is what `__iob_func` indexes.
        let iob = place(0);
        assert_eq!(p.value("__iob_func", &[]), u64::from(iob));
        let size = if p.wide { 48 } else { 32 };
        for index in 0..3 {
            assert_eq!(p.value("_fileno", &[u64::from(iob + index * size)]), u64::from(index));
        }
        assert_eq!(word(&mut p, "_fileinfo"), u32::MAX);
        assert_ne!(entry(&mut p, "_pctype", 0x41), 0);
    }
}

#[test]
fn the_tables_are_windows_own() {
    for mut p in both() {
        let map = variable(&mut p, "_mbcasemap");
        let bytes = p.m.read_bytes(map, 256).unwrap();
        assert_eq!(hash((0..).zip(bytes.iter().map(|&b| u32::from(b)))), (125, 0xb35c_60d3));
        assert_eq!((bytes[usize::from(b'A')], bytes[usize::from(b'a')], bytes[0xDF], bytes[0xD7]), (b'a', b'A', 0xDF, 0));

        // `_ctype` and `_wctype` have an entry for EOF first.
        let types = variable(&mut p, "_ctype");
        let at = |p: &mut Program, table: u32, c: u32| unit(p, table + 2 * (c + 1));
        assert_eq!(unit(&mut p, types), 0);
        assert_eq!([0x41, 0x20, 0xE9].map(|c| at(&mut p, types, c)), [0x81, 0x48, 0]);
        let members: Vec<(u32, u32)> = (0..256).map(|c| (c, u32::from(at(&mut p, types, c)))).collect();
        assert_eq!(hash(members.into_iter()), (128, 0x1203_4b71));
        let wide = variable(&mut p, "_wctype");
        let members: Vec<(u32, u32)> = (0..256).map(|c| (c, u32::from(at(&mut p, wide, c)))).collect();
        assert_eq!(hash(members.into_iter()), (256, 0x38d9_cdfd));
        let pointer = variable(&mut p, "_pwctype");
        assert_eq!(p.m.read_ptr(pointer), Some(u64::from(wide) + 2));
        assert_eq!(p.value("__pwctype_func", &[]), u64::from(wide) + 2);

        let huge = variable(&mut p, "_HUGE");
        assert_eq!(p.m.read_u64(huge), Some(f64::INFINITY.to_bits()));
    }
    // The UCRT's wide table: a tab is no blank.
    for wide in [false, true] {
        let mut p = Program::new(wide, Runtime::Ucrt);
        let table = p.value("__pwctype_func", &[]) as u32;
        let members: Vec<(u32, u32)> = (0..256).map(|c| (c, u32::from(unit(&mut p, table + 2 * c)))).collect();
        assert_eq!(hash(members.into_iter()), (256, 0xd7e2_6393));
    }
}

#[test]
fn the_locales_variables_follow_setlocale() {
    for mut p in both() {
        let handles = |p: &mut Program| -> Vec<u32> {
            let at = variable(p, "__lc_handle");
            (0..6).map(|i| p.m.read_u32(at + 4 * i).unwrap()).collect()
        };
        let pages = |p: &mut Program| ["__lc_codepage", "__lc_collate_cp", "__mb_cur_max"].map(|name| word(p, name));
        let types = |p: &mut Program| [0x41, 0x20, 0xE9].map(|c| entry(p, "_pctype", c));
        assert_eq!(pages(&mut p), [0, 0, 1]);
        assert_eq!(handles(&mut p), [0; 6]);

        setlocale(&mut p, ".1252");
        assert_eq!(pages(&mut p), [1252, 1252, 1]);
        assert_eq!(handles(&mut p), [0, 0x409, 0x409, 0x409, 0x409, 0x409]);
        assert_eq!(types(&mut p), [0x381, 0x248, 0x302]);

        setlocale(&mut p, ".932");
        assert_eq!(pages(&mut p), [932, 932, 2]);
        assert_eq!(types(&mut p), [0x381, 0x248, 0x8000]);
        let pointer = variable(&mut p, "_pctype");
        let table = p.m.read_ptr(pointer).unwrap();
        assert_eq!(p.value("__pctype_func", &[]), table);

        setlocale(&mut p, "C");
        assert_eq!(pages(&mut p), [0, 0, 1]);
        assert_eq!(handles(&mut p), [0; 6]);
        assert_eq!(types(&mut p)[2], 0);
    }
}

#[test]
fn the_functions_of_a_32_bit_program_give_the_variables_addresses() {
    let mut p = Program::new(false, Runtime::Msvcrt);
    for name in [
        "_osver", "_winver", "_winmajor", "_winminor", "_mbctype", "_iob", "_tzname", "_pwctype", "_pctype", "_mbcasemap",
        "_fileinfo", "_timezone", "_daylight", "_dstbias",
    ] {
        let at = variable(&mut p, name);
        assert_eq!(p.value(&format!("__p_{name}"), &[]), u64::from(at), "{name}");
    }
    let at = p.value("__p__amblksiz", &[]) as u32;
    assert_eq!(p.m.read_u32(at), Some(0));
}

#[test]
fn fileinfo_is_set_and_read() {
    for mut p in both() {
        assert_eq!(p.value("_set_fileinfo", &[1]), 0);
        assert_eq!(word(&mut p, "_fileinfo"), 1);
        assert_eq!(p.value("_get_fileinfo", &[0x3400]), 0);
        assert_eq!(p.m.read_u32(0x3400), Some(1));
        assert_eq!(p.value("_get_fileinfo", &[0]), 22);
    }
}

#[test]
fn the_zone_has_two_names() {
    for mut p in both() {
        let names = variable(&mut p, "_tzname");
        let size = p.m.ptr_size();
        for index in 0..2 {
            let name = p.m.read_ptr(names + index * size).unwrap() as u32;
            assert_ne!(name, 0);
            assert_ne!(p.m.read_bytes(name, 1), Some(vec![0]));
        }
    }
}
