//! A 64-bit program's dialog item calls with their strings and buffers
//! above 4 GiB (#2169): SetDlgItemTextA/W hand the text to the control's
//! WM_SETTEXT whole, GetDlgItemTextA/W give the text to a whole buffer
//! (an item that is not there: an empty string there), GetDlgItemInt
//! writes lpTranslated whole, MapDialogRect maps a RECT up there,
//! SendDlgItemMessageA/W relay their lParam whole and IsDialogMessageW
//! reads its MSG whole. Every address's low half is under 0x10000;
//! nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// The test's frame (`unicode_ctx`), the items' dialog.
const DIALOG: u64 = 0x20;
const ID: u64 = 7;
const WS_CHILD: u64 = 0x4000_0000;
const WM_SETTEXT: u64 = 0x000C;
const WM_GETTEXT: u64 = 0x000D;

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ansi(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    at
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn ansi_at(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

fn wide_at(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A 64-bit process whose frame has an EDIT item `ID`.
fn x64() -> (ApiContext, High, u64) {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let class = ansi(&mut m, HEAP + 0xF000, "Edit");
    let edit = user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, WS_CHILD, 0, 0, 200, 20, DIALOG, ID, 0, 0]);
    assert_ne!(edit, 0);
    (ctx, m, edit)
}

#[test]
fn dialog_item_texts_above_4_gib_are_set_and_got_whole() {
    let (ctx, mut m, edit) = x64();
    // (At HEAP + 0x100: its low half would be read as an empty string.)
    let text = ansi(&mut m, HEAP + 0x100, "Nazwa pliku");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[DIALOG, ID, text]), 1);
    assert_eq!(ctx.shared.borrow().gui.window(edit as u32).map(|w| w.text.clone()), Some(b"Nazwa pliku".to_vec()));
    let buffer = HEAP + 0x200;
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemTextA", &[DIALOG, ID, buffer, 32]), 11);
    assert_eq!(ansi_at(&mut m, buffer), "Nazwa pliku");
    // The W forms: a text at HEAP itself (its low half 0, NULL if cut).
    let text = wide(&mut m, HEAP, "Żółw 😀");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextW", &[DIALOG, ID, text]), 1);
    assert_ne!(user32(&ctx, &mut m, "GetDlgItemTextW", &[DIALOG, ID, buffer + 0x100, 32]), 0);
    assert_eq!(wide_at(&mut m, buffer + 0x100), "Żółw 😀");
    // No such item: 0, and an empty string in the buffer.
    ansi(&mut m, buffer + 0x200, "xyz");
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemTextA", &[DIALOG, 99, buffer + 0x200, 32]), 0);
    assert_eq!(ansi_at(&mut m, buffer + 0x200), "");
    nothing_low(&m);
}

#[test]
fn get_dlg_item_int_writes_lp_translated_above_4_gib() {
    let (ctx, mut m, _) = x64();
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemInt", &[DIALOG, ID, (-42i32) as u32 as u64, 1]), 1);
    let translated = HEAP + 0x500;
    m.write_bytes_at(translated, &[0xEE; 4]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemInt", &[DIALOG, ID, translated, 1]) as u32, (-42i32) as u32);
    assert_eq!(m.read_u32_at(translated), Some(1), "translated");
    let text = ansi(&mut m, HEAP + 0x600, "nie liczba");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[DIALOG, ID, text]), 1);
    assert_eq!(user32(&ctx, &mut m, "GetDlgItemInt", &[DIALOG, ID, translated, 0]), 0);
    assert_eq!(m.read_u32_at(translated), Some(0), "not translated");
    nothing_low(&m);
}

#[test]
fn map_dialog_rect_maps_a_rect_above_4_gib_as_a_low_one() {
    let (ctx, mut m, _) = x64();
    let rect: Vec<u8> = [4i32, 8, 54, 22].iter().flat_map(|v| v.to_le_bytes()).collect();
    let (high, low) = (HEAP + 0x700, 0x2_0000u64);
    m.write_bytes_at(high, &rect).unwrap();
    m.write_bytes_at(low, &rect).unwrap();
    assert_eq!(user32(&ctx, &mut m, "MapDialogRect", &[DIALOG, high]), 1);
    assert_eq!(user32(&ctx, &mut m, "MapDialogRect", &[DIALOG, low]), 1);
    let mapped = m.read_bytes_at(high, 16).unwrap();
    assert_eq!(mapped, m.read_bytes_at(low, 16).unwrap());
    assert_ne!(mapped, rect, "mapped to pixels");
    nothing_low(&m);
}

#[test]
fn send_dlg_item_message_relays_an_lparam_above_4_gib_whole() {
    let (ctx, mut m, _) = x64();
    let text = ansi(&mut m, HEAP + 0x800, "abc");
    assert_eq!(user32(&ctx, &mut m, "SendDlgItemMessageA", &[DIALOG, ID, WM_SETTEXT, 0, text]), 1);
    let buffer = HEAP + 0x900;
    assert_eq!(user32(&ctx, &mut m, "SendDlgItemMessageW", &[DIALOG, ID, WM_GETTEXT, 16, buffer]), 3);
    assert_eq!(wide_at(&mut m, buffer), "abc");
    let text = wide(&mut m, HEAP + 0xA00, "Kot");
    assert_eq!(user32(&ctx, &mut m, "SendDlgItemMessageW", &[DIALOG, ID, WM_SETTEXT, 0, text]), 1);
    assert_eq!(user32(&ctx, &mut m, "SendDlgItemMessageA", &[DIALOG, ID, WM_GETTEXT, 16, buffer + 0x100]), 3);
    assert_eq!(ansi_at(&mut m, buffer + 0x100), "Kot");
    nothing_low(&m);
}

/// IsDialogMessageW of a message for the dialog's item (a MSG in the x64
/// layout at a low half of 0xB00): the dialog's, so TRUE; its low half
/// would be no message of the dialog's.
#[test]
fn is_dialog_message_w_reads_its_msg_above_4_gib() {
    let (ctx, mut m, edit) = x64();
    let msg = HEAP + 0xB00;
    let mut bytes = vec![0u8; 48];
    bytes[0..8].copy_from_slice(&edit.to_le_bytes());
    bytes[8..12].copy_from_slice(&0x0200u32.to_le_bytes());
    m.write_bytes_at(msg, &bytes).unwrap();
    assert_eq!(user32(&ctx, &mut m, "IsDialogMessageW", &[DIALOG, msg]), 1);
    assert_eq!(user32(&ctx, &mut m, "IsDialogMessageA", &[DIALOG, msg]), 1);
    nothing_low(&m);
}
