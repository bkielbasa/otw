//! GetBrushOrgEx and GetTextCharacterExtra against Windows' answers to
//! `conf2229.c` (testdata/conf2229-windows-x64.txt; x86's the same), as
//! a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../testdata/conf2229-windows-x64.txt");
const GDI: &str = "GDI32.dll";
const POINT: u32 = 0x2000;
const OLD: u32 = 0x2100;

/// Windows' answer of a `gdi` line.
fn windows(case: &str) -> &'static str {
    let prefix = format!("gdi {case}: ");
    WINDOWS.lines().find_map(|l| l.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

#[test]
fn the_brush_origin_and_character_extra_are_what_the_dc_was_given() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        assert_ne!(dc, 0);
        let origin =|m: &mut super::super::testing::Sparse, dc: u32| {
            let _ = m.write_bytes(POINT, &[77, 0, 0, 0, 77, 0, 0, 0]);
            let ok = api(&ctx, m, GDI, "GetBrushOrgEx", &[dc, POINT]);
            format!("ok={ok} {},{}", m.read_u32(POINT).unwrap() as i32, m.read_u32(POINT + 4).unwrap() as i32)
        };
        assert_eq!(origin(&mut m, dc), windows("GetBrushOrgEx new"));
        api(&ctx, &mut m, GDI, "SetBrushOrgEx", &[dc, 3, -4i32 as u32, OLD]);
        let old = format!("old={},{}", m.read_u32(OLD).unwrap() as i32, m.read_u32(OLD + 4).unwrap() as i32);
        assert_eq!(format!("{} {old}", origin(&mut m, dc)), windows("GetBrushOrgEx set"));
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        let ok = api(&ctx, &mut m, GDI, "GetBrushOrgEx", &[0, POINT]);
        assert_eq!(format!("ok={ok} error={}", ctx.shared.borrow().last_error), windows("GetBrushOrgEx null"));

        let extra = |m: &mut super::super::testing::Sparse, name: &str, args: &[u32]| (api(&ctx, m, GDI, name, args) as i32).to_string();
        assert_eq!(extra(&mut m, "GetTextCharacterExtra", &[dc]), windows("GetTextCharacterExtra new"));
        assert_eq!(extra(&mut m, "SetTextCharacterExtra", &[dc, 5]), windows("SetTextCharacterExtra 5"));
        assert_eq!(extra(&mut m, "GetTextCharacterExtra", &[dc]), windows("GetTextCharacterExtra set"));
        assert_eq!(extra(&mut m, "SetTextCharacterExtra", &[dc, -3i32 as u32]), windows("SetTextCharacterExtra -3"));
        assert_eq!(extra(&mut m, "GetTextCharacterExtra", &[dc]), windows("GetTextCharacterExtra neg"));
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        let none = api(&ctx, &mut m, GDI, "GetTextCharacterExtra", &[0]);
        assert_eq!(format!("{none:#x} error={}", ctx.shared.borrow().last_error), windows("GetTextCharacterExtra null"));
    }
}
