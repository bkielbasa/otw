//! The named UxTheme functions a program built with the Windows SDK
//! imports by ordinal (#2069): uxtheme.lib has DrawThemeBackgroundEx as
//! #47 and OpenThemeDataEx as #61 (`testdata/uxord2069-windows.txt`,
//! uxord2069.c, Server 2025; Server 2022 the same). Qt 6.11's
//! windowsvista style (OBS Studio 33) draws every theme part through #47.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::Class;
use super::radio_tests::{section, themed};
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/uxord2069-windows.txt");

/// Windows' `lib NAME ordinal N` lines: uxtheme.lib's ordinal members.
fn lib_ordinals() -> Vec<(&'static str, u16)> {
    WINDOWS
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("lib ").filter(|_| !line.ends_with(':'))?;
            let (name, ordinal) = rest.split_once(" ordinal ")?;
            Some((name, ordinal.parse().unwrap()))
        })
        .collect()
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "UxTheme.dll", name, args, 0)
        .unwrap_or_else(|| panic!("{name:?} not handled"))
        .value
}

#[test]
fn the_libs_ordinal_imports_are_the_named_functions() {
    let lib = lib_ordinals();
    assert_eq!(lib, [("DrawThemeBackgroundEx", 47), ("OpenThemeDataEx", 61)]);
    for (name, ordinal) in &lib {
        // A program's import of the ordinal is the named one's: the
        // export at that ordinal has that name on Windows.
        assert!(WINDOWS.contains(&format!("import {name} ordinal {ordinal}\n")), "{name}");
        assert!(WINDOWS.contains(&format!("export ordinal {ordinal} name {name}; GetProcAddress by ordinal == by name")), "{name}");
        for dll in ["UxTheme.dll", "uxtheme.dll", "UXTHEME.DLL"] {
            assert_eq!(named_ordinal(dll, *ordinal), Some(*name));
            assert_eq!(crate::win32::ole::import_as_named(dll, &ImportName::Ordinal(*ordinal)).as_str(), Some(*name));
            assert_eq!(crate::win32::arg_count(dll, &ImportName::Ordinal(*ordinal)), arg_count(name), "{name}");
        }
    }
    // No others: every other function the program imported came by name.
    assert_eq!((1..=400).filter(|&n| named_ordinal("UxTheme.dll", n).is_some()).count(), lib.len());
    assert_eq!(WINDOWS.lines().filter(|l| l.starts_with("import ") && l.contains(" ordinal ")).count(), lib.len());
    // Another DLL's 47 is not uxtheme's, and the dark mode ordinals stay
    // ordinal-only.
    assert_eq!(named_ordinal("COMCTL32.dll", 47), None);
    assert_eq!(named_ordinal("UxTheme.dll", 132), None);
}

/// Qt's drawBackgroundThruNativeBuffer: DrawThemeBackgroundEx (#47) of
/// BP_RADIOBUTTON into a cleared 13x13 32-bit section, DTBG_CLIPRECT.
/// It draws as the call by name does; the stub that stood for #47 drew
/// nothing and OBS Studio's wizard had no radio circles.
#[test]
fn ordinal_47_draws_the_part_as_draw_theme_background_ex() {
    let ctx = themed();
    let mut m = Sparse::new(4);
    let draw = |m: &mut Sparse, name: &ImportName, part: u32, state: u32| {
        let (dc, bits) = section(&ctx, m, 0);
        gdi::write_rect(m, 0x300, Rect::new(0, 0, 13, 13));
        m.write_u32(0x320, 24).unwrap();
        m.write_u32(0x324, 1).unwrap(); // DTBG_CLIPRECT
        gdi::write_rect(m, 0x328, Rect::new(0, 0, 13, 13));
        assert_eq!(call(&ctx, m, name, &[handle(Class::Button), dc, part, state, 0x300, 0x320]), S_OK);
        (0..169).map(|i| m.read_u32(bits + 4 * i).unwrap()).collect::<Vec<u32>>()
    };
    for (part, state) in [(2, 1), (2, 5), (3, 1), (3, 5)] {
        let by_ordinal = draw(&mut m, &ImportName::Ordinal(47), part, state);
        assert!(by_ordinal.iter().any(|p| p >> 24 == 255), "part {part} state {state}: nothing drawn");
        assert_eq!(by_ordinal, draw(&mut m, &ImportName::ByName("DrawThemeBackgroundEx".into()), part, state), "part {part} state {state}");
    }
}

#[test]
fn ordinal_61_opens_the_theme_as_open_theme_data_ex() {
    let ctx = themed();
    let mut m = Sparse::new(4);
    let units: Vec<u16> = "BUTTON".encode_utf16().collect();
    unicode::write_wide(&mut m, 0x100, &units, true);
    assert_eq!(call(&ctx, &mut m, &ImportName::Ordinal(61), &[0, 0x100, 0]), handle(Class::Button));
}
