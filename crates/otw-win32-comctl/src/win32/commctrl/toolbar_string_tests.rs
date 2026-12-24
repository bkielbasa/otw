//! Tests of toolbar buttons whose iString is a string's number, replayed from Windows (#1184).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{font, item_rect, labelled_toolbar, size_of_buttons};

type Memory = crate::win32::nt6::testing::Sparse;

/// The UTF-16 at `va` up to its NUL (64 units at most), as tb1184.c
/// prints it.
fn text_at(memory: &mut Memory, va: u32) -> String {
    let mut out = String::from(" \"");
    for unit in unicode::read_wstr(memory, va).into_iter().take(64) {
        if unit < 0x80 {
            out.push(unit as u8 as char);
        } else {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out.push('"');
    out
}

/// tb1184.c's `size_of`: TB_GETBUTTONSIZE, then each button's rectangle,
/// its TBIF_SIZE and its label as TBIF_TEXT and TB_GETBUTTONTEXTW answer
/// it.
fn size_of(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, when: &str) -> String {
    let (w, h) = size_of_buttons(ctx, memory, hwnd);
    let mut line = format!("{when}: TB_GETBUTTONSIZE {w} x {h}");
    let count = toolbar_proc(ctx, memory, hwnd, 0x418, 0, 0);
    for i in 0..count.min(6) {
        let r = item_rect(ctx, memory, hwnd, i);
        unicode::write_wide(memory, 0x2_6000, &[0; 64], false);
        let view = crate::win32::x64::View::new(memory, &TBBUTTONINFO, 0x2_4000);
        for (field, value) in [(1, 0x8000_0000 | 0x40 | 0x2 | 0x20), (6, 0), (8, 0x2_6000), (9, 64)] {
            view.set(memory, field, value);
        }
        toolbar_proc(ctx, memory, hwnd, 0x43F, i, 0x2_4000);
        let (cx, command) = (view.get32(memory, 6) as i32, view.get32(memory, 2));
        let info = text_at(memory, 0x2_6000);
        unicode::write_wide(memory, 0x2_7000, &[0; 64], false);
        let length = toolbar_proc(ctx, memory, hwnd, 0x44B, command, 0) as i32;
        toolbar_proc(ctx, memory, hwnd, 0x44B, command, 0x2_7000);
        let text = text_at(memory, 0x2_7000);
        line += &format!("; button {i} {},{}..{},{} cx {cx} info{info} text {length}{text}", r.left, r.top, r.right, r.bottom);
    }
    line
}

/// tb1184.c's `add_strings`: "Str", or "Str" and "Longer label".
fn add_strings(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, two: bool) -> String {
    let units: Vec<u16> = if two { "Str\0Longer label\0\0" } else { "Str\0\0" }.encode_utf16().collect();
    unicode::write_wide(memory, 0x2_5000, &units, false);
    format!("TB_ADDSTRING -> {}", toolbar_proc(ctx, memory, hwnd, 0x44D, 0, 0x2_5000) as i32)
}

/// One TBBUTTON (iBitmap 1, command 9, BTNS_AUTOSIZE, iString `string`)
/// inserted at 0.
fn insert(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, string: u32) {
    crate::win32::x64::write_struct(memory, &TBBUTTON, 0x2_2000, &[1, 9, TBSTATE_ENABLED as u32, BTNS_AUTOSIZE as u32, 0, 0, string]);
    assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x443, 0, 0x2_2000), 1, "TB_INSERTBUTTONW");
}

/// TB_SETBUTTONINFOW of button `index` (TBIF_BYINDEX and `mask`).
fn set_info(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, index: u32, mask: u32, style: u8, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(memory, 0x2_5000, &units, true);
    let view = crate::win32::x64::View::new(memory, &TBBUTTONINFO, 0x2_4000);
    for (field, value) in [(1, 0x8000_0000 | mask), (5, style as u32), (6, 0), (8, 0x2_5000)] {
        view.set(memory, field, value);
    }
    assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x440, index, 0x2_4000), 1, "TB_SETBUTTONINFOW");
}

/// #1184: buttons whose iString numbers a string, added before the
/// strings, after them or with none, then one message more, replayed
/// from Windows Server 2025, comctl32 versions 5 and 6
/// (`scripts/windows-oracle/tb1184.c`, run 50819001280, kept as
/// `testdata/tb1184-windows.txt` and `tb1184v6-windows.txt`; Server 2022
/// the same). Labels in DejaVu Sans 16 there and here: every line the
/// probe printed is compared whole (TB_ADDSTRING's answers,
/// TB_GETBUTTONSIZE, each button's rectangle, TBIF_SIZE, TBIF_TEXT and
/// TB_GETBUTTONTEXTW).
#[test]
fn numbered_labels_follow_the_strings_as_on_windows() {
    let mut checked = 0;
    let mut wrong: Vec<String> = Vec::new();
    for (oracle, v6) in [(include_str!("../testdata/tb1184-windows.txt"), false), (include_str!("../testdata/tb1184v6-windows.txt"), true)] {
        let mut cases: Vec<(&str, Vec<&str>)> = Vec::new();
        for line in oracle.lines().skip(2) {
            if let Some(step) = line.strip_prefix("    ") {
                cases.last_mut().unwrap().1.push(step);
            } else if let Some(name) = line.strip_prefix("  ") {
                cases.push((name, Vec::new()));
            }
        }
        assert_eq!(cases.len(), 2 * 2 * (12 + 12 + 3), "v6 {v6}");
        for (name, want) in &cases {
            let parts: Vec<&str> = name.split(", ").collect();
            let list = parts[0] == "TBSTYLE_LIST";
            let numbered = parts[1] == "iString 0 to 3";
            let (when, action) = (parts[2], parts[3]);
            let (ctx, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 });
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let (f16, f24) = (font(&ctx, "DejaVu Sans", -16), font(&ctx, "DejaVu Sans", -24));
            if crate::win32::ttfont::handle_font(&ctx.shared.borrow(), f16).is_none_or(|font| font.face.win_family != "DejaVu Sans") {
                eprintln!("skipping: DejaVu Sans is not in the fonts folder");
                return;
            }
            let small = new_image_list(&ctx, &mut memory, 16, 16);
            let blank = IconImage { width: 16, height: 16, pixels: vec![None; 256] };
            ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&small).unwrap().push(vec![blank; 3]);
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, f16, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, small);
            let mut got: Vec<String> = Vec::new();
            if when == "strings before" {
                got.push(add_strings(&ctx, &mut memory, hwnd, true));
            }
            // Buttons 1 to 3 BTNS_AUTOSIZE, button 4 not; iString 0
            // for all or 0 to 3.
            let size = button_size(&mut memory);
            for i in 0..4u32 {
                let style = if i < 3 { BTNS_AUTOSIZE as u32 } else { 0 };
                let string = if numbered { i } else { 0 };
                crate::win32::x64::write_struct(&mut memory, &TBBUTTON, 0x2_2000 + i * size, &[i % 3, 1 + i, TBSTATE_ENABLED as u32, style, 0, 0, string]);
            }
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x444, 4, 0x2_2000), 1, "TB_ADDBUTTONSW");
            got.push(size_of(&ctx, &mut memory, hwnd, "after the buttons"));
            if when == "strings after" {
                got.push(add_strings(&ctx, &mut memory, hwnd, false));
                got.push(size_of(&ctx, &mut memory, hwnd, "after TB_ADDSTRING"));
            }
            let send = |memory: &mut Memory, msg: u32, wparam: u32, lparam: u32| toolbar_proc(&ctx, memory, hwnd, msg, wparam, lparam);
            match action {
                "nothing" => {}
                "TB_ADDSTRING" => got.push(add_strings(&ctx, &mut memory, hwnd, false)),
                "TB_ADDSTRING two" => got.push(add_strings(&ctx, &mut memory, hwnd, true)),
                "WM_SETFONT DejaVu Sans 24" => drop(send(&mut memory, user::WM_SETFONT, f24, 0)),
                "TB_SETMAXTEXTROWS 1" => drop(send(&mut memory, 0x43C, 1, 0)),
                "TB_SETBUTTONWIDTH 0 0" => drop(send(&mut memory, 0x43B, 0, 0)),
                "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE" => set_info(&ctx, &mut memory, hwnd, 0, 0x8, BTNS_AUTOSIZE, ""),
                "TB_SETBUTTONINFO button 1 TBIF_SIZE 0" => set_info(&ctx, &mut memory, hwnd, 1, 0x40, 0, ""),
                "TB_SETBUTTONINFO button 0 TBIF_TEXT New" => set_info(&ctx, &mut memory, hwnd, 0, 0x2, 0, "New"),
                "TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 0" => insert(&ctx, &mut memory, hwnd, 0),
                "TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 1" => insert(&ctx, &mut memory, hwnd, 1),
                "TB_DELETEBUTTON 3" => drop(send(&mut memory, 0x416, 3, 0)),
                other => panic!("{other}"),
            }
            got.push(size_of(&ctx, &mut memory, hwnd, "after it"));
            send(&mut memory, 0x421, 0, 0);
            got.push(size_of(&ctx, &mut memory, hwnd, "after TB_AUTOSIZE"));
            assert_eq!(got.len(), want.len(), "v6 {v6}, {name}: {got:#?}");
            for (got, want) in got.iter().zip(want) {
                if got != want {
                    wrong.push(format!("v6 {v6}, {name}\n  ours {got}\n  want {want}"));
                }
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} lines:\n{}", wrong.len(), wrong.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(checked, 2 * 492, "{checked}");
}

/// #1184 in any font: a label by number comes with its string, added
/// later; version 5 measures a BTNS_AUTOSIZE button with it, version 6
/// does not; a number past the strings answers -1.
#[test]
fn a_string_added_later_labels_the_buttons_that_number_it() {
    for v6 in [false, true] {
        let (ctx, mut memory, hwnd) = labelled_toolbar(8, 0);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        let size = button_size(&mut memory);
        for i in 0..2u32 {
            crate::win32::x64::write_struct(&mut memory, &TBBUTTON, 0x2_2000 + i * size, &[0, 1 + i, TBSTATE_ENABLED as u32, BTNS_AUTOSIZE as u32, 0, 0, i]);
        }
        toolbar_proc(&ctx, &mut memory, hwnd, 0x444, 2, 0x2_2000);
        let before = item_rect(&ctx, &mut memory, hwnd, 0).width();
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 1, 0) as i32, -1, "v6 {v6}: no string 0 yet");
        add_strings(&ctx, &mut memory, hwnd, false);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 1, 0x2_7000), 3, "v6 {v6}");
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_7000), "Str".encode_utf16().collect::<Vec<u16>>());
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 2, 0) as i32, -1, "v6 {v6}: no string 1");
        let after = item_rect(&ctx, &mut memory, hwnd, 0).width();
        let label = 2 * 2 + with_toolbar(&ctx, hwnd, |t| t.buttons[0].label_width);
        assert_eq!(after, if v6 { before } else { label.max(16) + 7 }, "v6 {v6}: {before} before");
        // Its own label afterwards is measured in both.
        set_info(&ctx, &mut memory, hwnd, 0, 0x2, 0, "Str");
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0).width(), label.max(16) + 7, "v6 {v6}: TBIF_TEXT");
    }
}
