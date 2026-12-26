//! The messages OTW sends for a 64-bit program carry their parameters
//! whole themselves (#2379): SetWindowText's and SetDlgItemText's
//! WM_SETTEXT, GetWindowText's and GetDlgItemText's WM_GETTEXT. Their
//! text or buffer is the function's own argument, taken by its place,
//! never another argument of the call that has its low half: an id or a
//! count is 32 bits wide, and its upper half is whatever was in its
//! register or stack slot (#2307).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;
/// What a 32-bit argument's upper half may hold: anything (#2307's was
/// 0x5348). Memory is there too, so that a value taken for a pointer
/// with it shows.
const STALE: u64 = 0x5348_0000_0000;
/// The test's frame (`unicode_ctx`), the items' dialog.
const DIALOG: u64 = 0x20;
const ID: u64 = 7;
const WS_CHILD: u64 = 0x4000_0000;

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

fn text_of(ctx: &ApiContext, edit: u64) -> String {
    String::from_utf8_lossy(&ctx.shared.borrow().gui.window(edit as u32).expect("the edit").text).into_owned()
}

/// A 64-bit process whose frame has an EDIT item `id`.
fn x64(id: u64) -> (ApiContext, High, u64) {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let class = ansi(&mut m, HEAP + 0xF000, "Edit");
    let edit = user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, WS_CHILD, 0, 0, 200, 20, DIALOG, id, 0, 0]);
    assert_ne!(edit, 0);
    (ctx, m, edit)
}

#[test]
fn set_dlg_item_text_takes_no_text_for_an_id_of_0_with_something_above_it() {
    // SetDlgItemText(dialog, id, text): an id of 0 and a NULL text have
    // the same low half.
    for name in ["SetDlgItemTextA", "SetDlgItemTextW"] {
        let (ctx, mut m, edit) = x64(0);
        ansi(&mut m, STALE, "wrong");
        wide(&mut m, STALE + 0x100, "wrong");
        let before = ansi(&mut m, HEAP + 0x100, "before");
        assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[DIALOG, 0, before]), 1);
        assert_eq!(text_of(&ctx, edit), "before");
        assert_eq!(user32(&ctx, &mut m, name, &[DIALOG, STALE, 0]), 1, "{name}");
        assert_eq!(text_of(&ctx, edit), "", "{name}: no text, not what the id's upper half points at");
    }
}

#[test]
fn set_dlg_item_text_takes_its_text_beside_an_id_with_its_low_half() {
    let (ctx, mut m, edit) = x64(ID);
    // The text above 4 GiB at a low half that is the id, the id with
    // something above it.
    ansi(&mut m, STALE | ID, "wrong");
    let text = ansi(&mut m, HEAP + ID, "Nazwa");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[DIALOG, STALE | ID, text]), 1);
    assert_eq!(text_of(&ctx, edit), "Nazwa");
    wide(&mut m, STALE | (ID + 1), "wrong");
    let text = wide(&mut m, HEAP + 0x200 + ID + 1, "Plik");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextW", &[DIALOG, STALE | ID, text]), 1);
    assert_eq!(text_of(&ctx, edit), "Plik");
}

#[test]
fn get_dlg_item_text_fills_its_buffer_beside_an_id_and_a_count_with_its_low_half() {
    let (ctx, mut m, _) = x64(ID);
    let text = ansi(&mut m, HEAP + 0x100, "Nazwa");
    assert_eq!(user32(&ctx, &mut m, "SetDlgItemTextA", &[DIALOG, ID, text]), 1);
    // GetDlgItemText(dialog, id, buffer, count): a buffer whose low half
    // is the count's, then the id's; both ints with something above.
    for (name, low) in [("GetDlgItemTextA", 0x20), ("GetDlgItemTextA", ID), ("GetDlgItemTextW", 0x20), ("GetDlgItemTextW", ID)] {
        let (buffer, count) = (HEAP + low, if low == 0x20 { STALE | 0x20 } else { STALE | 0x40 });
        ansi(&mut m, STALE | low, "untouched!!!");
        m.write_bytes_at(buffer, &[0xEE; 32]).unwrap();
        assert_eq!(user32(&ctx, &mut m, name, &[DIALOG, STALE | ID, buffer, count]), 5, "{name} {low:#x}");
        let got = if name.ends_with('W') { wide_at(&mut m, buffer) } else { ansi_at(&mut m, buffer) };
        assert_eq!(got, "Nazwa", "{name} {low:#x}");
        assert_eq!(ansi_at(&mut m, STALE | low), "untouched!!!", "{name} {low:#x}");
    }
}

#[test]
fn get_window_text_fills_its_buffer_beside_a_count_with_its_low_half() {
    let (ctx, mut m, edit) = x64(ID);
    // SetWindowText(window, text): a text whose low half is the window.
    let text = ansi(&mut m, HEAP + edit, "Okno");
    assert_eq!(user32(&ctx, &mut m, "SetWindowTextA", &[edit, text]), 1);
    assert_eq!(text_of(&ctx, edit), "Okno");
    let text = wide(&mut m, HEAP + 0x400 + edit, "Ramka");
    assert_eq!(user32(&ctx, &mut m, "SetWindowTextW", &[edit, text]), 1);
    assert_eq!(text_of(&ctx, edit), "Ramka");
    // GetWindowText(window, buffer, count): the count is an int.
    for name in ["GetWindowTextA", "GetWindowTextW"] {
        let buffer = HEAP + 0x2040;
        ansi(&mut m, STALE | 0x40, "untouched!!!");
        m.write_bytes_at(buffer, &[0xEE; 32]).unwrap();
        assert_eq!(user32(&ctx, &mut m, name, &[edit, buffer, STALE | 0x40]), 5, "{name}");
        let got = if name.ends_with('W') { wide_at(&mut m, buffer) } else { ansi_at(&mut m, buffer) };
        assert_eq!(got, "Ramka", "{name}");
        assert_eq!(ansi_at(&mut m, STALE | 0x40), "untouched!!!", "{name}");
    }
    // No buffer beside a count of 0 with something above it: nothing.
    assert_eq!(user32(&ctx, &mut m, "GetWindowTextA", &[edit, 0, STALE]), 0);
    assert_eq!(text_of(&ctx, edit), "Ramka");
}
