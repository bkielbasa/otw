//! Where an item added at a menu's end goes, and what GetMenuItemInfo
//! says of a menu bar's buttons, against Windows' answers to
//! `gui2261b.c`'s `menu` part (testdata/gui2261b-windows.txt), as a
//! 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::end_place;
use crate::win32::gui2261b_lines::{api, both, c_hex, windows, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMenu, MenuItem};

const U32: &str = "USER32.dll";
const MF_BITMAP: u32 = 0x4;
const MF_RIGHTJUSTIFY: u32 = 0x4000;
const SC_CLOSE: u32 = 0xF060;
const SC_RESTORE: u32 = 0xF120;
const SC_MINIMIZE: u32 = 0xF020;
const TEXT: u32 = 0x2_0000;
const INFO: u32 = 0x3_0000;
const BUFFER: u32 = 0x4_0000;

fn append(ctx: &ApiContext, m: &mut Sparse, menu: u32, flags: u32, id: u32, item: Result<&str, u32>) {
    let what = match item {
        Ok(text) => {
            let _ = m.write_bytes(TEXT, &text.bytes().chain([0]).collect::<Vec<u8>>());
            TEXT
        }
        Err(bitmap) => bitmap,
    };
    assert_eq!(api(ctx, m, U32, "AppendMenuA", &[menu, flags, id, what]), 1);
}

/// GetMenuItemInfoA of item `place` by its parts (MIIM_FTYPE, STATE, ID,
/// BITMAP, STRING), as the probe prints it.
fn by_parts(ctx: &ApiContext, m: &mut Sparse, menu: u32, place: u32) -> String {
    let wide = m.1 == 8;
    let size = if wide { 80 } else { 48 };
    let (type_data, cch, bitmap) = if wide { (56, 64, 72) } else { (36, 40, 44) };
    let _ = m.write_bytes(INFO, &[0; 80]);
    let _ = m.write_bytes(BUFFER, &[0x55; 64]);
    let _ = m.write_u32(INFO, size);
    let _ = m.write_u32(INFO + 4, 0x100 | 0x1 | 0x2 | 0x80 | 0x40);
    let _ = m.write_u32(INFO + type_data, BUFFER);
    let _ = m.write_u32(INFO + cch, 64);
    let ok = api(ctx, m, U32, "GetMenuItemInfoA", &[menu, place, 1, INFO]);
    let read = |m: &mut Sparse, at: u32| m.read_u32(INFO + at).unwrap();
    let length = read(m, cch);
    let text = if length == 0 { String::new() } else { String::from_utf8_lossy(&m.read_bytes(BUFFER, length as usize).unwrap()).into_owned() };
    format!(
        "ok={ok} fType={} fState={} wID={:#x} hbmpItem={} text=\"{text}\" cch={length}",
        c_hex(read(m, 8)),
        c_hex(read(m, 12)),
        read(m, 16),
        read(m, bitmap)
    )
}

/// The item of user32's menu test that ended the program: text added
/// after a menu bar's close button goes before it, and the button is
/// told as a bitmap item with no text.
#[test]
fn text_appended_after_a_bars_close_button_goes_before_it() {
    const CASE: &str = "menu bar, right-justified system bitmap SC_CLOSE, then right-justified text";
    for (ctx, mut m) in both() {
        let menu = api(&ctx, &mut m, U32, "CreateMenu", &[]);
        append(&ctx, &mut m, menu, 0, 1, Ok("one"));
        append(&ctx, &mut m, menu, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, Err(1));
        append(&ctx, &mut m, menu, MF_RIGHTJUSTIFY, 2, Ok("two"));
        assert_eq!(format!("{} items", api(&ctx, &mut m, U32, "GetMenuItemCount", &[menu])), windows(CASE));
        for place in 0..3 {
            assert_eq!(by_parts(&ctx, &mut m, menu, place), windows(&format!("{CASE} item {place} by parts")), "item {place}");
        }
    }
}

#[test]
fn a_bars_buttons_stay_last_and_its_system_menu_first() {
    for (ctx, mut m) in both() {
        let menu = api(&ctx, &mut m, U32, "CreateMenu", &[]);
        append(&ctx, &mut m, menu, MF_BITMAP, SC_CLOSE, Err(1));
        append(&ctx, &mut m, menu, 0, 1, Ok("one"));
        append(&ctx, &mut m, menu, MF_BITMAP, SC_RESTORE, Err(2));
        append(&ctx, &mut m, menu, MF_BITMAP, SC_MINIMIZE, Err(3));
        append(&ctx, &mut m, menu, 0, 2, Ok("two"));
        append(&ctx, &mut m, menu, MF_BITMAP, SC_CLOSE, Err(5));
        append(&ctx, &mut m, menu, 0, 3, Ok("three"));
        assert_eq!(format!("{} items", api(&ctx, &mut m, U32, "GetMenuItemCount", &[menu])), windows("menu several"));
        for place in 0..7 {
            assert_eq!(by_parts(&ctx, &mut m, menu, place), windows(&format!("menu several item {place} by parts")), "item {place}");
        }
    }
}

/// The rule itself: a popup has none, nor have the other HBMMENU_ values
/// or a real bitmap; a button added goes last; the first item is never
/// passed.
#[test]
fn only_a_bars_trailing_buttons_are_passed() {
    let item = |bitmap: u64| MenuItem { flags: if bitmap != 0 { MF_BITMAP } else { 0 }, bitmap, ..Default::default() };
    let menu = |popup: bool, bitmaps: &[u64]| GuestMenu { items: bitmaps.iter().map(|&b| item(b)).collect(), popup };
    let text = item(0);
    assert_eq!(end_place(&menu(false, &[0, 1]), &text), 1);
    assert_eq!(end_place(&menu(true, &[0, 1]), &text), 2, "a popup menu");
    assert_eq!(end_place(&menu(false, &[0, 0, 2, 3, 5]), &text), 2);
    assert_eq!(end_place(&menu(false, &[0, 6]), &text), 1, "HBMMENU_MBAR_CLOSE_D");
    for other in [7, 8, 9, 10, 11, u64::MAX, 0x5_0000] {
        assert_eq!(end_place(&menu(false, &[0, other]), &text), 2, "bitmap {other:#x}");
    }
    assert_eq!(end_place(&menu(false, &[0, 5]), &item(2)), 2, "a button goes last");
    assert_eq!(end_place(&menu(false, &[1, 2, 5]), &text), 1, "not before the first item");
    assert_eq!(end_place(&menu(false, &[]), &text), 0);
    assert_eq!(end_place(&menu(false, &[0, 5]), &item(0x5_0000)), 1, "a real bitmap's item is passed back as text is");
}
