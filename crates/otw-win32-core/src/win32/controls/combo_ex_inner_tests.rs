//! Tests of the ComboBox a ComboBoxEx32 holds (#2343): Windows' lines
//! (`testdata/cbex2345-windows.txt`, `scripts/windows-oracle/filedlg2345.c`,
//! group cbex) replayed step by step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/cbex2345-windows.txt");
const TOP: u32 = 0x90;
const EX: u32 = 0x100;

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap()
}

/// `x,y WxH` after " at " in `line`.
fn rect(line: &str) -> (i32, i32, i32, i32) {
    let mut parts = line[line.find(" at ").unwrap() + 4..].split_whitespace();
    let (x, y) = parts.next().unwrap().split_once(',').unwrap();
    let (w, h) = parts.next().unwrap().split_once('x').unwrap();
    (x.parse().unwrap(), y.parse().unwrap(), w.parse().unwrap(), h.parse().unwrap())
}

/// The line of `round`'s `step` that holds `what`.
fn line(round: &str, step: &str, what: &str) -> Option<&'static str> {
    WINDOWS
        .lines()
        .skip_while(|l| !l.starts_with(&format!("round {round} ")))
        .skip(1)
        .take_while(|l| !l.starts_with("round "))
        .find(|l| l.starts_with(&format!("  {step}: ")) && l.contains(what))
}

/// A ComboBoxEx32 of `style`, id 77, at 10,10 246 x 241 in a window, as
/// the probe made it; in the dialogs' font (WM_SETFONT).
fn made(ptr: u32, style: u32) -> (ApiContext, Sparse) {
    let ctx = super::super::tests::classes_ctx();
    let mut memory = Sparse::new(ptr);
    ctx.shared.borrow_mut().x64 = ptr == 8;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, class: "top".into(), width: 400, height: 300, visible: true, ..Default::default() });
    let wndproc = super::super::tests::COMBO_EX_PROC;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: EX, class: "ComboBoxEx32".into(), wndproc, style, parent: TOP, id: 77, x: 10, y: 10, width: 246, height: 241, visible: true, ..Default::default() });
    let font = shell_dialog_font(&ctx);
    combo_ex_proc(&ctx, &mut memory, EX, 0x0030, font, 1);
    (ctx, memory)
}

fn place(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap()
}

/// OTW's control against the kept lines of `round`'s `step`.
fn compare(ctx: &ApiContext, memory: &mut Sparse, round: &str, step: &str, what: &str) {
    let ex = line(round, step, "ComboBoxEx32 id").unwrap();
    assert_eq!((ctx.shared.borrow().gui.window(EX).unwrap().id, place(ctx, EX)), (word(ex, "ComboBoxEx32 id ").parse().unwrap(), rect(ex)), "{what}: the control");
    let combo = line(round, step, "combo class").unwrap();
    let inner = combo_ex_proc(ctx, memory, EX, 0x0406, 0, 0);
    assert_ne!(inner, EX, "{what}: CBEM_GETCOMBOCONTROL is its child");
    {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(inner).unwrap();
        assert_eq!((window.class.as_str(), window.parent, window.id), (word(combo, "combo class "), EX, word(combo, "ComboBox id ").parse().unwrap()), "{what}: the ComboBox");
        assert_eq!((window.x, window.y, window.width, window.height), rect(combo), "{what}: the ComboBox");
        assert_eq!(window.style | if window.visible { user::WS_VISIBLE } else { 0 }, u32::from_str_radix(word(combo, " style "), 16).unwrap(), "{what}: the ComboBox's style");
    }
    assert_eq!(combo_ex_proc(ctx, memory, EX, 0x0154, u32::MAX, 0), word(combo, "field height ").parse().unwrap(), "{what}: CB_GETITEMHEIGHT -1");
    assert_eq!(combo_proc(ctx, memory, inner, 0x0154, u32::MAX, 0), word(combo, "field height ").parse().unwrap(), "{what}: CB_GETITEMHEIGHT -1 of the ComboBox");
    assert_eq!(inner_of(ctx, EX), inner);
    let children: Vec<u32> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.parent == EX && w.style & WS_CHILD != 0).map(|w| w.hwnd).collect();
    assert_eq!(children, [inner], "{what}: the ComboBox is its one child");
    let edit = combo_ex_proc(ctx, memory, EX, 0x0407, 0, 0);
    match line(round, step, "edit class") {
        Some(kept) => {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(edit).unwrap();
            assert_eq!((window.class.as_str(), window.parent, window.id), (word(kept, "edit class "), inner, word(kept, "Edit id ").parse().unwrap()), "{what}: the Edit");
            assert_eq!((window.x, window.y, window.width, window.height), rect(kept), "{what}: the Edit");
            assert_eq!(window.style | if window.visible { user::WS_VISIBLE } else { 0 }, u32::from_str_radix(word(kept, " style "), 16).unwrap(), "{what}: the Edit's style");
        }
        None => assert_eq!(edit, 0, "{what}: CBEM_GETEDITCONTROL none"),
    }
}

/// A CBS_DROPDOWN ComboBoxEx32 in the dialogs' font, then 50 wider, its
/// id changed, its field set 20 high: every kept step of round c2, for
/// 32- and 64-bit programs.
#[test]
fn a_drop_down_comboex_holds_a_combobox_holding_its_edit() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = made(ptr, 0x0001_0042);
        compare(&ctx, &mut memory, "c2", "with the font", &format!("ptr {ptr}, the font"));
        // MoveWindow 50 wider, WM_SIZE.
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(EX) {
            w.width = 296;
        }
        combo_ex_proc(&ctx, &mut memory, EX, user::WM_SIZE, 0, 0);
        compare(&ctx, &mut memory, "c2", "50 wider", &format!("ptr {ptr}, wider"));
        // SetWindowLong(GWL_ID): the ComboBox and the Edit keep theirs.
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(EX) {
            w.id = 99;
        }
        compare(&ctx, &mut memory, "c2", "id 99", &format!("ptr {ptr}, id 99"));
        // CB_SETITEMHEIGHT -1 20.
        combo_ex_proc(&ctx, &mut memory, EX, 0x0153, u32::MAX, 20);
        // (The WM_SIZE its new height brings: these windows have no
        // procedure for SetWindowPos to send it to.)
        combo_ex_proc(&ctx, &mut memory, EX, user::WM_SIZE, 0, 0);
        compare(&ctx, &mut memory, "c2", "CB_SETITEMHEIGHT -1 20", &format!("ptr {ptr}, the field 20 high"));
    }
}

/// A CBS_DROPDOWNLIST one holds the ComboBox and no Edit (round c3).
#[test]
fn a_drop_down_list_comboex_holds_a_combobox_and_no_edit() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = made(ptr, 0x0000_0003);
        compare(&ctx, &mut memory, "c3", "with the font", &format!("ptr {ptr}"));
    }
}

/// The ComboBox is the combo box that works (#2362): an item inserted in
/// the control is one of its list's, CB_GETCOUNT and CB_SETCURSEL sent to
/// it are the control's count and selection.
#[test]
fn the_inner_combobox_is_the_combo_box() {
    let (ctx, mut memory) = made(4, 0x0001_0042);
    let inner = inner_of(&ctx, EX);
    assert_ne!(inner, 0);
    // CBEM_INSERTITEMW of "C:\" at the end.
    let (item, text) = (0x2_1000, 0x2_1100);
    let units: Vec<u8> = "C:\\".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(text, &units);
    for (offset, value) in [(0, 0x1), (4, u32::MAX), (8, text)] {
        memory.write_u32(item + offset, value);
    }
    assert_eq!(combo_ex_proc(&ctx, &mut memory, EX, 0x040B, 0, item), 0);
    assert_eq!(combo_proc(&ctx, &mut memory, inner, 0x0146, 0, 0), 1, "CB_GETCOUNT of the ComboBox");
    assert_eq!(combo_proc(&ctx, &mut memory, inner, 0x014E, 0, 0), 0, "CB_SETCURSEL of the ComboBox");
    assert_eq!(combo_ex_proc(&ctx, &mut memory, EX, 0x0147, 0, 0), 0, "the control's selection");
    let list = ctx.shared.borrow().gui.window(inner).unwrap().control.combo_list;
    assert!(list != 0 && list != inner, "the list is the ComboBox's own");
    assert_eq!(ctx.shared.borrow().gui.window(EX).unwrap().control.combo_list, list, "and the control knows it");
}

/// A CBS_SIMPLE ComboBoxEx32 holds a CBS_SIMPLE ComboBox, and no Edit of
/// its own (#2362).
#[test]
fn a_simple_comboex_holds_a_simple_combobox() {
    let (ctx, mut memory) = made(4, 0x0000_0001);
    let inner = inner_of(&ctx, EX);
    assert_ne!(inner, 0);
    assert_eq!(combo_ex_proc(&ctx, &mut memory, EX, 0x0406, 0, 0), inner);
    assert_eq!(combo_ex_proc(&ctx, &mut memory, EX, 0x0407, 0, 0), 0, "CBEM_GETEDITCONTROL");
    assert_eq!(ctx.shared.borrow().gui.window(inner).unwrap().style & 0xFFFF, 0x0411);
}

/// The field's height from the font's cell, and the Edit's place in
/// version 5.82 and in version 6.
#[test]
fn the_field_and_the_edit_are_windows() {
    let (small, none) = (FieldCell::Given(13), FieldCell::System(16));
    assert_eq!((small.field(), none.field()), (16, 18));
    assert_eq!(edit_rect(246, 16, small, 0, false), Rect::sized(3, 5, 224, 14));
    assert_eq!(edit_rect(246, 18, none, 0, false), Rect::sized(3, 5, 224, 16));
    assert_eq!(edit_rect(296, 20, small, 0, false), Rect::sized(3, 9, 274, 14));
    assert_eq!(edit_rect(300, 16, small, 20, false), Rect::sized(23, 5, 258, 14), "right of an image list's images");
    assert_eq!(edit_rect(246, 16, small, 0, true), Rect::sized(4, 5, 222, 13));
    assert_eq!(edit_rect(246, 16, small, 20, true), Rect::sized(24, 5, 202, 13));
    assert_eq!(edit_rect(296, 20, small, 0, true), Rect::sized(4, 7, 272, 13));
}

/// The field in five faces at the ems from 6 to 48, each "em:tmHeight:field"
/// (`scripts/windows-oracle/width1377.c` 1261 `comboex`, #1261); MS Shell
/// Dlg's and Microsoft Sans Serif's cells are OTW's own.
#[test]
fn the_field_is_the_fonts_cell_and_three_as_on_windows() {
    let ctx = ApiContext::default();
    let (mut fields, mut cells) = (0, 0);
    for line in include_str!("testdata/comboex1261-windows.txt").lines().filter(|l| !l.starts_with('#')) {
        let (face, sizes) = line.strip_prefix("ex \"").unwrap().split_once("\": ").unwrap();
        for size in sizes.split(' ') {
            let v: Vec<i32> = size.split(':').map(|n| n.parse().unwrap()).collect();
            assert_eq!(FieldCell::Given(v[1]).field(), v[2], "{face} {size}");
            fields += 1;
            if matches!(face, "MS Shell Dlg" | "Microsoft Sans Serif") {
                let font = super::super::tests::font_handle(&ctx, face, -v[0]);
                assert_eq!(super::super::combo::font_cell_height(&ctx.shared.borrow(), font), v[1], "{face} {size}");
                cells += 1;
            }
        }
    }
    assert_eq!((fields, cells), (215, 86));
}
