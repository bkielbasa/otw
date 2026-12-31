//! Tests of File name's windows in an Explorer-style file dialog
//! (#2343): cmb13 is a ComboBoxEx32 holding a ComboBox holding the Edit,
//! all three with cmb13's id, where Windows has them
//! (`testdata/filedlg2345-windows.txt`, rounds b1 and b3 of
//! `scripts/windows-oracle/filedlg2345.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2345-windows.txt");

/// A window of File name's: depth, class, place in the dialog, style.
type Part = (usize, String, (i32, i32, i32, i32), u32);

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap()
}

/// cmb13's three lines after `round`'s line `from`.
fn parts(round: &str, from: &str) -> Vec<Part> {
    WINDOWS
        .lines()
        .skip_while(|l| !l.starts_with(&format!("round {round}")))
        .skip_while(|l| !l.starts_with(from))
        .skip(1)
        .take_while(|l| l.starts_with("    child "))
        .filter(|l| word(l, "id=") == "1148")
        .map(|l| {
            let (x, y) = word(l, " at ").split_once(',').unwrap();
            let (w, h) = l[l.find(" at ").unwrap()..].split_whitespace().nth(2).unwrap().split_once('x').unwrap();
            (word(l, "depth=").parse().unwrap(), word(l, "class=").to_string(), (x.parse().unwrap(), y.parse().unwrap(), w.parse().unwrap(), h.parse().unwrap()), u32::from_str_radix(word(l, "style="), 16).unwrap())
        })
        .collect()
}

/// OTW's windows from cmb13 down: `GetDlgItem(dialog, cmb13)`, then
/// `GetDlgItem` of each with the same id, as a hook walks them.
fn ours(ctx: &ApiContext, dialog: u32) -> Vec<Part> {
    let mut all = Vec::new();
    let (mut parent, mut at) = (dialog, (0, 0));
    for depth in 0..3 {
        let hwnd = controls::dialog_item_of(ctx, parent, FILE_COMBO_ID);
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { break };
        at = (at.0 + w.x, at.1 + w.y);
        // (The kinds of window compared: the ComboBoxEx32's WS_TABSTOP
        // and combo style, the inner two whole.)
        let style = w.style | if w.visible { WS_VISIBLE } else { 0 };
        all.push((depth, w.class.clone(), (at.0, at.1, w.width, w.height), if depth == 0 { style & 0x5001_FFFF } else { style }));
        parent = hwnd;
    }
    all
}

/// As the dialog comes up, and sized by 100 x 50: the ComboBoxEx32, the
/// ComboBox covering it and the Edit inside are Windows', for 32- and
/// 64-bit programs.
#[test]
fn file_name_is_a_comboex_holding_a_combobox_holding_the_edit() {
    let (first, sized) = (parts("b1 open", "  shown:"), parts("b3 open", "  sized by 100 x 50"));
    assert_eq!(first.iter().map(|p| (p.0, p.1.as_str(), p.2)).collect::<Vec<_>>(), [(0, "ComboBoxEx32", (195, 328, 246, 22)), (1, "ComboBox", (195, 328, 246, 22)), (2, "Edit", (198, 333, 224, 14))]);
    assert_eq!(sized.len(), 3);
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, 0x88_0024);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
        assert_eq!(ours(&ctx, dialog), first, "ptr {ptr}: as it comes up");
        let chain = ours(&ctx, dialog);
        assert_eq!(chain.len(), 3);
        // File name is that Edit; CBEM_GETCOMBOCONTROL and
        // CBEM_GETEDITCONTROL answer the two inside.
        let combo = controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID);
        let inner = controls::dialog_item_of(&ctx, combo, FILE_COMBO_ID);
        assert_eq!(controls::dialog_item_of(&ctx, inner, FILE_COMBO_ID), edit, "ptr {ptr}");
        assert_eq!((user::send(&ctx, &mut memory, combo, 0x0406, 0, 0), user::send(&ctx, &mut memory, combo, 0x0407, 0, 0)), (inner, edit), "ptr {ptr}");
        let (x, y, w, h) = place(&ctx, dialog);
        user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 50, SWP_NOZORDER | SWP_NOACTIVATE);
        resized(&ctx, &mut memory, dialog, 0);
        assert_eq!(ours(&ctx, dialog), sized, "ptr {ptr}: sized by 100 x 50");
        // What is typed in it is the dialog's File name.
        set_file_name(&ctx, dialog, "Żaba.txt");
        assert_eq!(file_name(&ctx, dialog), "Żaba.txt");
        finish(&ctx, dialog);
        user::destroy_window(&ctx, &mut memory, dialog);
    }
}
