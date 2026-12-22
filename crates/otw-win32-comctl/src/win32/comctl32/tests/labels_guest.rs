#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// #717: a tree's items named past the code page (WinForms'
/// TreeView: TVM_INSERTITEMW) come back whole from TVM_GETITEMW, in
/// the code page's form from TVM_GETITEMA; the label's rectangle
/// (TVM_GETITEMRECT) is as wide as it measures, and it is drawn with
/// its own glyphs (measured before painting: linking fonts reads the
/// state the painter holds). Both layouts.
#[test]
fn a_trees_names_past_the_code_page_come_back_whole_and_are_drawn() {
    use crate::win32::{nt6::testing::wide, treeview::treeview_proc};
    let name = "Żółw ąę 😀 漢字.txt";
    for ptr_size in [4u32, 8] {
        let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
        let params = user::CreateParams { class: "SysTreeView32".into(), style: 0x5000_0000, parent: PARENT, y: 210, width: 300, height: 80, ..Default::default() };
        let tree = user::create_window(&ctx, &mut program, params);
        assert_ne!(tree, 0);
        let put_ptr = |program: &mut Program, va: u32, value: u32| {
            if ptr_size == 8 {
                let _ = program.write_u64(va, value as i32 as i64 as u64);
            } else {
                let _ = program.write_u32(va, value);
            }
        };
        // TVINSERTSTRUCTW: TVI_ROOT, TVI_LAST, a TVITEMW with TVIF_TEXT.
        let (insert, text) = (0x7_0000, 0x7_1000);
        program.write_bytes(text, &wide(name)).unwrap();
        put_ptr(&mut program, insert, 0xFFFF_0000);
        put_ptr(&mut program, insert + ptr_size, 0xFFFF_0002);
        let item_va = insert + 2 * ptr_size;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::TVITEM, item_va);
        view.set(&mut program, 0, 1);
        view.set(&mut program, 4, text);
        let item = treeview_proc(&ctx, &mut program, tree, 0x1132, 0, insert);
        assert_ne!(item, 0, "{ptr_size}");
        // TVM_GETITEMW and A: TVIF_TEXT | TVIF_HANDLE.
        let (get, buffer) = (0x7_2000, 0x7_3000);
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::TVITEM, get);
        for (field, value) in [(0, 0x11), (1, item), (4, buffer), (5, 64)] {
            view.set(&mut program, field, value);
        }
        treeview_proc(&ctx, &mut program, tree, 0x113E, 0, get);
        assert_eq!(unicode::read_wstr(&mut program, buffer), units(name), "{ptr_size}: TVM_GETITEMW");
        treeview_proc(&ctx, &mut program, tree, 0x110C, 0, get);
        let ansi = unicode::wide_to_ansi(&units(name));
        assert_eq!(crate::win32::read_cstr(&mut program, buffer), ansi, "TVM_GETITEMA");
        // TVM_GETITEMRECT (text only): the label's width and 4.
        let rect = 0x7_4000;
        put_ptr(&mut program, rect, item);
        assert_eq!(treeview_proc(&ctx, &mut program, tree, 0x1104, 1, rect), 1);
        let (left, right) = (program.read_u32(rect).unwrap() as i32, program.read_u32(rect + 8).unwrap() as i32);
        assert_eq!(right - left, ListFont::of(&ctx, tree).width(&units(name)) + 4);
        // Drawn whole: unlike the code page's form.
        if dejavu(&ctx).is_none() {
            continue;
        }
        let shot = |ctx: &ApiContext, program: &mut Program| {
            treeview_proc(ctx, program, tree, 0x000F, 0, 0);
            (0..16).flat_map(|y| (0..250).map(move |x| (x, y))).map(|(x, y)| list_pixel(ctx, tree, x, y)).collect::<Vec<u32>>()
        };
        let whole = shot(&ctx, &mut program);
        program.write_bytes(text, &[&ansi[..], b"\0"].concat()).unwrap();
        for (field, value) in [(0, 0x11), (1, item), (4, text)] {
            view.set(&mut program, field, value);
        }
        treeview_proc(&ctx, &mut program, tree, 0x110D, 0, get); // TVM_SETITEMA
        let code_page = shot(&ctx, &mut program);
        assert_ne!(whole, code_page, "{ptr_size}: the label drawn whole");
    }
}

/// What the LABELS and LABELS6 guests check (scripts/guests/labels.c,
/// #866, #885 to #887), as Windows answered them (windows-oracle
/// runs 50404809600 and 50410055111: LABELS 106 checks, LABELS6 151,
/// none failed): the check's name in the guest, and what it is in
/// comctl32 version 5 and in version 6: `D` DrawTextW's (the ink of
/// its kerned line, or DT_CALCRECT's width), `T` TextOutW's (or
/// GetTextExtentPoint32W's width), 0 not checked in that version.
/// The checks of numbers are in `LABELS_NUMBERS`, the ones other
/// tests hold in `LABELS_ELSEWHERE`.
const LABELS_CHECKS: [(&str, u8, u8); 39] = [
    ("TabbedTextOutW draws DrawTextW's line and returns its width", D, D),
    ("GetTabbedTextExtentW is DT_CALCRECT's width", D, D),
    ("DrawTextW kerns the text (DT_CALCRECT narrower than GetTextExtentPoint32W)", D, D),
    ("DrawTextW's ink is narrower than TextOutW's", D, D),
    ("the plain text is the same either way", D, D),
    ("a push button", D, D),
    ("a check box", D, D),
    ("a radio button", D, D),
    ("a group box", D, D),
    ("a static (SS_LEFT)", D, D),
    ("a static (SS_SIMPLE)", D, T),
    ("a static (SS_LEFTNOWORDWRAP)", D, D),
    ("a static (SS_CENTER)", D, D),
    ("a static (SS_NOPREFIX)", D, D),
    ("a static (SS_ENDELLIPSIS)", D, D),
    ("a list box's item", T, T),
    ("a list box's item (LBS_USETABSTOPS)", D, D),
    ("a drop-down list's field", T, D),
    ("a tab", T, D),
    ("a tab's width", T, D),
    ("a header item", T, D),
    ("a list view's column header", T, D),
    ("a list view's item", T, D),
    ("a list view's subitem", T, D),
    ("LVM_GETSTRINGWIDTHW", T, T),
    ("a column fitted to its items (LVSCW_AUTOSIZE)", T, T),
    ("a list-mode item's label (LVIR_LABEL)", D, D),
    ("a small-icon item's label (LVIR_LABEL)", D, D),
    ("a list-mode item", 0, D),
    ("a small-icon item", D, D),
    ("a tree item", T, T),
    ("a tree item's text rectangle", T, T),
    ("a toolbar button's text", D, D),
    ("a toolbar button's width", D, D),
    ("a status bar's text", T, D),
    ("a tool tip's text", T, D),
    ("a tool tip's width", T, D),
    ("a push button's ideal size (BCM_GETIDEALSIZE)", 0, D),
    ("a check box's ideal size (BCM_GETIDEALSIZE)", 0, D),
];
const D: u8 = 1;
const T: u8 = 2;

/// The guest's checks of the numbers controls work out (#885 to
/// #887; its `padding`, `equal` and the checks beside them): the
/// check's name and how often comctl32 version 5's and version 6's
/// run makes it.
const LABELS_NUMBERS: [(&str, u8, u8); 33] = [
    ("a column fitted to its items (LVSCW_AUTOSIZE) is its text and 8 wide", 1, 1),
    ("a list-mode item's label (LVIR_LABEL) is its text and 12 wide", 1, 1),
    ("a small-icon item's label (LVIR_LABEL) is its text and 4 wide", 1, 1),
    ("a list toolbar's button without an image is its text and 11 wide", 1, 1),
    ("a tool tip is its text and 6 wide", 1, 0),
    ("a tool tip is its text and 13 wide", 0, 1),
    ("a tool tip's height, a line and 4 (5 in version 6)", 1, 1),
    ("TTM_ADJUSTRECT of (100,100)-(200,120)", 1, 1),
    ("a push button's ideal size (BCM_GETIDEALSIZE) is its text and 8 wide", 0, 1),
    ("a check box's ideal size (BCM_GETIDEALSIZE) is its text and 20 wide", 0, 1),
    ("a status bar's height in its font, a line and 7 (4 in version 6)", 1, 1),
    ("BCM_GETIDEALSIZE of version 5's button", 8, 0),
    ("version 5's button leaves BCM_GETIDEALSIZE's SIZE alone", 8, 0),
    ("BCM_GETIDEALSIZE of version 6's button", 0, 8),
    ("push", 0, 4),
    ("default push", 0, 4),
    ("check box", 0, 4),
    ("radio", 0, 4),
    ("3-state", 0, 4),
    ("group", 0, 4),
    ("push-like check", 0, 4),
    ("a button without text: BCM_GETIDEALSIZE is the size it has", 0, 7),
    ("a column fitted to a short text", 4, 4),
    ("the only column fitted to its header", 4, 4),
    ("a column fitted to its header", 4, 4),
    ("the last column fitted to its header", 4, 4),
    ("the last column fitted to its header after one 40 wide", 4, 4),
    ("a column fitted to its item \"x\"", 4, 4),
    ("a column fitted to empty subitems", 4, 4),
    ("a list toolbar's text button", 4, 4),
    ("a list toolbar's button \"x\"", 4, 4),
    ("a list toolbar's button height", 4, 4),
    ("a list toolbar's TB_GETBUTTONSIZE", 4, 4),
];

/// The guest's checks that other unit tests hold: the name, how
/// often in each version, and the test.
const LABELS_ELSEWHERE: [(&str, u8, u8, &str); 15] = [
    ("a message box's text control measures as DT_CALCRECT", 1, 1, "otw-win32-core: a_message_boxes_text_control_is_as_wide_as_its_label_measures"),
    ("comctl32 exports TaskDialog and TaskDialogIndirect in version 6 only", 1, 1, "otw-win32-core: the_task_dialog_is_comctl32_version_6s_alone"),
    ("TaskDialog returns the button pressed (IDNO)", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
    ("a TaskDialog with no buttons named has OK", 0, 1, "taskdialog: a_task_dialogs_buttons_and_defaults"),
    ("closing a TaskDialog with a Cancel button is IDCANCEL", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
    ("TaskDialogIndirect returns the button, the radio button and the verification box", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("a callback's S_FALSE to TDN_BUTTON_CLICKED keeps the dialog open", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("the callback's notifications in Windows' order", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("the callback is told TDN_CREATED", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("the callback is told of the verification box, the radio button and the button", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("the callback's last word is TDN_DESTROYED", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
    ("the default radio button and TDF_VERIFICATION_FLAG_CHECKED are what an untouched dialog returns", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
    ("TaskDialogIndirect with a wrong cbSize is E_INVALIDARG, its button 0", 0, 1, "taskdialog: a_task_dialogs_configuration_is_read_packed_in_both_layouts"),
    ("TaskDialogIndirect without a configuration is E_INVALIDARG", 0, 1, "taskdialog: a_task_dialogs_configuration_is_read_packed_in_both_layouts"),
    ("TDM_CLICK_BUTTON of an id no button has ends the dialog with that id", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
];

/// The guest's run, on OTW's controls themselves: each control made
/// in a window, given "AVATAR To office" in DejaVu Sans 16 and
/// painted, its label's ink compared with DrawTextW's and TextOutW's
/// of the same text, and the widths it works out from its label with
/// DT_CALCRECT's and GetTextExtentPoint32W's, less the padding a
/// text that does not kern ("nnnnn mm nnnnnn") shows.
struct LabelsRun {
    ctx: ApiContext,
    memory: Sparse,
    v6: bool,
    font: u32,
    /// DT_CALCRECT, GetTextExtentPoint32W, DrawTextW's ink, TextOutW's.
    kerned: [i32; 4],
    plain: [i32; 4],
    done: Vec<&'static str>,
    failed: Vec<String>,
}

const LABELS_TOP: u32 = 0x20;
const KERNED_AT: u32 = 0xA_0000;
const PLAIN_AT: u32 = 0xA_0100;
const KERNED_ANSI: u32 = 0xA_0200;
const LABEL_LEN: u32 = 16;

impl LabelsRun {
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        user::send(&self.ctx, &mut self.memory, hwnd, msg, wparam, lparam)
    }

    fn rect_at(&mut self, at: u32) -> crate::win32::gfx::Rect {
        let mut v = |o: u32| self.memory.read_u32(at + o).unwrap() as i32;
        crate::win32::gfx::Rect::new(v(0), v(4), v(8), v(12))
    }

    fn set_rect(&mut self, at: u32, r: [i32; 4]) {
        for (i, v) in r.iter().enumerate() {
            self.memory.write_u32(at + 4 * i as u32, *v as u32);
        }
    }

    /// The guest's `dark` and `ink_of`: from the first to the last
    /// dark column of a rectangle.
    fn ink_of(s: &crate::win32::gfx::Surface, x0: i32, y0: i32, x1: i32, y1: i32) -> i32 {
        let dark = |c: u32| (((c >> 16) & 0xFF) * 2 + ((c >> 8) & 0xFF) * 5 + (c & 0xFF)) / 8 < 0x70;
        let columns: Vec<i32> = (x0..x1).filter(|&x| (y0..y1).any(|y| s.get(x, y).is_some_and(dark))).collect();
        columns.first().map_or(0, |first| columns.last().unwrap() - first + 1)
    }

    /// The guest's `measure`.
    fn measure(&mut self, text: u32) -> [i32; 4] {
        let (rect, n) = (0xA_1000, LABEL_LEN - if text == PLAIN_AT { 1 } else { 0 });
        let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
        let bitmap = self.call("GDI32.dll", "CreateBitmap", &[600, 60, 1, 32, 0]);
        self.call("GDI32.dll", "SelectObject", &[dc, bitmap]);
        let font = self.font;
        self.call("GDI32.dll", "SelectObject", &[dc, font]);
        self.call("GDI32.dll", "SetBkMode", &[dc, 1]);
        self.call("GDI32.dll", "SetTextColor", &[dc, 0]);
        self.set_rect(rect, [0; 4]);
        self.call("USER32.dll", "DrawTextW", &[dc, text, n, rect, 0x400 | 0x20 | 0x800]);
        let calc = self.rect_at(rect).right;
        self.call("GDI32.dll", "GetTextExtentPoint32W", &[dc, text, n, rect]);
        let extent = self.rect_at(rect).left;
        let mut ink = [0; 3];
        for k in 0..3 {
            self.call("GDI32.dll", "PatBlt", &[dc, 0, 0, 600, 60, 0x00FF_0062]);
            match k {
                0 => {
                    self.set_rect(rect, [10, 10, 600, 60]);
                    self.call("USER32.dll", "DrawTextW", &[dc, text, n, rect, 0x20 | 0x800 | 0x100]);
                }
                1 => {
                    self.call("GDI32.dll", "TextOutW", &[dc, 10, 10, text, n]);
                }
                _ => {
                    // TabbedTextOutW, the list box's and the menu's call.
                    let out = self.call("USER32.dll", "TabbedTextOutW", &[dc, 10, 10, text, n, 0, 0, 0]);
                    let tabbed = self.call("USER32.dll", "GetTabbedTextExtentW", &[dc, text, n, 0, 0]);
                    if text == KERNED_AT {
                        let drawn = Self::ink_of(self.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap(), 0, 0, 600, 60);
                        self.check("TabbedTextOutW draws DrawTextW's line and returns its width", drawn == ink[0] && (out & 0xFFFF) as i32 == calc, format!("ink {drawn}, returned {}", out & 0xFFFF));
                        self.check("GetTabbedTextExtentW is DT_CALCRECT's width", (tabbed & 0xFFFF) as i32 == calc, format!("{}", tabbed & 0xFFFF));
                    }
                }
            }
            ink[k] = Self::ink_of(self.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap(), 0, 0, 600, 60);
        }
        self.call("GDI32.dll", "DeleteDC", &[dc]);
        self.call("GDI32.dll", "DeleteObject", &[bitmap]);
        [calc, extent, ink[0], ink[1]]
    }

    /// A check's row: its name and what it is in this version (a
    /// label's or a width's kind, or how often a number is checked).
    fn row(&self, what: &str) -> (&'static str, u8) {
        let rows = LABELS_CHECKS.iter().chain(LABELS_NUMBERS.iter());
        let row = rows.clone().find(|row| row.0 == what).unwrap_or_else(|| panic!("{what}: not one of the guest's checks"));
        (row.0, if self.v6 { row.2 } else { row.1 })
    }

    fn check(&mut self, what: &str, ok: bool, got: String) {
        let (what, times) = self.row(what);
        assert!(times != 0, "{what}: not checked in this version");
        self.done.push(what);
        if !ok {
            self.failed.push(format!("{what}: {got} (DT_CALCRECT {}, GetTextExtentPoint32W {}, DrawTextW's ink {}, TextOutW's {})", self.kerned[0], self.kerned[1], self.kerned[2], self.kerned[3]));
        }
    }

    fn expected(&self, what: &str) -> u8 {
        self.row(what).1
    }

    /// The guest's `equal`: a number a control works out.
    fn equal(&mut self, what: &str, got: i32, expect: i32) {
        self.check(what, got == expect, format!("{got}, not {expect}"));
    }

    /// The guest's `padding`: what a control adds to the plain text.
    fn padding(&mut self, what: &str, of_plain: i32, expect: i32) {
        let more = of_plain - self.plain[1];
        self.check(&format!("{what} is its text and {expect} wide"), more == expect, format!("its text and {more}"));
    }

    /// GetTextExtentPoint32W of a text in a font.
    fn extent(&mut self, font: u32, text: u32, n: u32) -> i32 {
        let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
        self.call("GDI32.dll", "SelectObject", &[dc, font]);
        self.call("GDI32.dll", "GetTextExtentPoint32W", &[dc, text, n, 0xA_1000]);
        self.call("GDI32.dll", "DeleteDC", &[dc]);
        self.memory.read_u32(0xA_1000).unwrap() as i32
    }

    /// The guest's `line_of`: a font's tmHeight.
    fn line_of(&mut self, font: u32) -> i32 {
        let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
        self.call("GDI32.dll", "SelectObject", &[dc, font]);
        self.call("GDI32.dll", "GetTextMetricsW", &[dc, 0xA_1100]);
        self.call("GDI32.dll", "DeleteDC", &[dc]);
        self.memory.read_u32(0xA_1100).unwrap() as i32
    }

    /// The guest's `measure` of another font.
    fn measure_in(&mut self, font: u32, text: u32) -> [i32; 4] {
        let own = std::mem::replace(&mut self.font, font);
        let measured = self.measure(text);
        self.font = own;
        measured
    }

    /// A window of the guest's that is not shown (its probes').
    fn hidden(&mut self, class: &str, text: &str, style: u32, width: i32, height: i32) -> u32 {
        let params = user::CreateParams { class: class.into(), title: text.as_bytes().to_vec(), style: 0x4000_0000 | style, width, height, parent: LABELS_TOP, wide: true, ..Default::default() };
        let hwnd = user::create_window(&self.ctx, &mut self.memory, params);
        assert_ne!(hwnd, 0, "{class}");
        hwnd
    }

    fn window_size(&self, hwnd: u32) -> (i32, i32) {
        self.ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height)).unwrap()
    }

    /// BCM_GETIDEALSIZE with the SIZE given: what it returns and
    /// the SIZE afterwards.
    fn ideal(&mut self, button: u32, size: (i32, i32)) -> (u32, (i32, i32)) {
        let at = 0xA_1200;
        self.memory.write_u32(at, size.0 as u32);
        self.memory.write_u32(at + 4, size.1 as u32);
        let result = self.send(button, 0x1601, 0, at);
        (result, (self.memory.read_u32(at).unwrap() as i32, self.memory.read_u32(at + 4).unwrap() as i32))
    }

    /// The guest's `label`: a label's ink is DrawTextW's or TextOutW's.
    fn label(&mut self, what: &str, ink: i32) {
        match self.expected(what) {
            0 => {}
            expect => self.check(what, ink == self.kerned[if expect == D { 2 } else { 3 }], format!("ink {ink}")),
        }
    }

    /// The guest's `width`: a width worked out from the kerned label
    /// and from the plain one.
    fn width(&mut self, what: &str, of_kerned: i32, of_plain: i32) {
        let text = of_kerned - (of_plain - self.plain[1]);
        let expect = self.expected(what);
        self.check(what, text == self.kerned[if expect == D { 0 } else { 1 }], format!("{of_kerned} for the kerned text, {of_plain} for the plain one: the text {text}"));
    }

    /// The guest's `child`.
    fn child(&mut self, class: &str, text: &str, style: u32, at: [i32; 4]) -> u32 {
        let params = user::CreateParams { class: class.into(), title: text.as_bytes().to_vec(), style: 0x5000_0000 | style, x: at[0], y: at[1], width: at[2], height: at[3], parent: LABELS_TOP, wide: true, ..Default::default() };
        let hwnd = user::create_window(&self.ctx, &mut self.memory, params);
        assert_ne!(hwnd, 0, "{class}");
        let font = self.font;
        self.send(hwnd, user::WM_SETFONT, font, 1);
        hwnd
    }

    /// The guest's `window_ink`: the window painted, and the ink of
    /// its client area in the rectangle given (a right or bottom of 0
    /// or less: from that edge).
    fn window_ink(&mut self, hwnd: u32, x0: i32, y0: i32, mut x1: i32, mut y1: i32) -> i32 {
        let (w, h) = user::client_size(self.ctx.shared.borrow().gui.window(hwnd).unwrap());
        {
            let mut shared = self.ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(hwnd).unwrap();
            window.update = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, w, h));
            window.erase = true;
        }
        self.send(hwnd, 0x000F, 0, 0);
        if x1 <= 0 {
            x1 += w;
        }
        if y1 <= 0 {
            y1 += h;
        }
        let mut shared = self.ctx.shared.borrow_mut();
        let (ox, oy) = user::with_painter(&mut shared, hwnd, true, |p| (p.ox, p.oy)).unwrap();
        // (A tool tip is a window of its own.)
        let top = user::dc_geometry(&shared.gui, hwnd, true).unwrap().0;
        Self::ink_of(&shared.gdi.surfaces[&top], ox + x0, oy + y0, ox + x1.min(w), oy + y1.min(h))
    }
}

fn labels_guest(v6: bool) -> Option<usize> {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    // lfQuality NONANTIALIASED_QUALITY, as the guest's font.
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 3, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return None;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.uxtheme.themed = v6;
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: LABELS_TOP, wndproc: procs[0].0, class: "LabelsTop".into(), width: 720, height: 640, visible: true, ..Default::default() });
        shared.gui.active_hwnd = LABELS_TOP;
        // A white window, as the guest's.
        let shared = &mut *shared;
        user::ensure_surface(shared, LABELS_TOP);
        let surface = shared.gdi.surfaces.get_mut(&LABELS_TOP).unwrap();
        for (x, y) in (0..720).flat_map(|x| (0..640).map(move |y| (x, y))) {
            surface.put(x, y, 0xFF_FFFF);
        }
    }
    let mut run = LabelsRun { ctx, memory: Sparse::default(), v6, font, kerned: [0; 4], plain: [0; 4], done: Vec::new(), failed: Vec::new() };
    let (kerned_text, plain_text) = ("AVATAR To office", "nnnnn mm nnnnnn");
    run.memory.write_bytes(KERNED_AT, &crate::win32::nt6::testing::wide(kerned_text));
    run.memory.write_bytes(PLAIN_AT, &crate::win32::nt6::testing::wide(plain_text));
    run.memory.write_bytes(KERNED_ANSI, b"AVATAR To office\0");
    run.plain = run.measure(PLAIN_AT);
    let kerned = run.measure(KERNED_AT);
    run.kerned = kerned;
    let (kerned, plain) = (run.kerned, run.plain);
    run.check("DrawTextW kerns the text (DT_CALCRECT narrower than GetTextExtentPoint32W)", kerned[0] < kerned[1], String::new());
    run.check("DrawTextW's ink is narrower than TextOutW's", kerned[2] < kerned[3], String::new());
    run.check("the plain text is the same either way", plain[0] == plain[1] && plain[2] == plain[3], format!("{plain:?}"));

    // user32's controls.
    let push = run.child("Button", kerned_text, 0, [10, 10, 220, 30]);
    let checkbox = run.child("Button", kerned_text, 3, [10, 45, 220, 24]);
    let radio = run.child("Button", kerned_text, 9, [10, 72, 220, 24]);
    let group = run.child("Button", kerned_text, 7, [10, 100, 220, 44]);
    let statics = [("a static (SS_LEFT)", 0), ("a static (SS_SIMPLE)", 0xB), ("a static (SS_LEFTNOWORDWRAP)", 0xC), ("a static (SS_CENTER)", 1), ("a static (SS_NOPREFIX)", 0x80), ("a static (SS_ENDELLIPSIS)", 0x4000)];
    let statics: Vec<(&'static str, u32)> = statics.iter().enumerate().map(|(k, &(what, style))| (what, run.child("Static", kerned_text, style, [10, 150 + 25 * k as i32, 220, 22]))).collect();
    // LBS_NOINTEGRALHEIGHT; LBS_USETABSTOPS.
    let list = run.child("ListBox", "", 0x100, [10, 300, 220, 30]);
    run.send(list, 0x0180, 0, KERNED_ANSI);
    let tabbed = run.child("ListBox", "", 0x100 | 0x80, [10, 335, 220, 30]);
    run.send(tabbed, 0x0180, 0, KERNED_ANSI);
    // CBS_DROPDOWNLIST.
    let combo = run.child("ComboBox", "", 3, [10, 370, 220, 200]);
    run.send(combo, 0x0143, 0, KERNED_ANSI);
    run.send(combo, 0x014E, 0, 0);
    // comctl32's.
    let (item, rect, rect2) = (0xA_2000, 0xA_3000, 0xA_3010);
    let tab = run.child("SysTabControl32", "", 0, [250, 10, 420, 40]);
    for (index, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
        run.memory.write_u32(item, 1); // TCIF_TEXT
        run.memory.write_u32(item + 12, text);
        run.send(tab, 0x133E, index as u32, item); // TCM_INSERTITEMW
    }
    let header = run.child("SysHeader32", "", 0, [250, 55, 420, 26]);
    for (offset, value) in [(0, 1 | 2 | 4), (4, 300), (8, KERNED_AT), (12, 0), (16, 0), (20, 0x4000)] {
        run.memory.write_u32(item + offset, value); // HDI_WIDTH | HDI_TEXT | HDI_FORMAT, HDF_STRING
    }
    run.send(header, 0x120A, 0, item); // HDM_INSERTITEMW
    let column = |run: &mut LabelsRun, list: u32, index: u32, text: u32, width: u32| {
        for (offset, value) in [(0, 2 | 4 | 8), (4, 0), (8, width), (12, text), (16, 0), (20, index)] {
            run.memory.write_u32(item + offset, value); // LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM
        }
        run.send(list, 0x1061, index, item) // LVM_INSERTCOLUMNW
    };
    let set_item = |run: &mut LabelsRun, list: u32, sub: u32, text: u32| {
        for (offset, value) in [(0, 1), (4, 0), (8, sub), (12, 0), (16, 0), (20, text)] {
            run.memory.write_u32(item + offset, value); // LVIF_TEXT
        }
        run.send(list, if sub == 0 { 0x104D } else { 0x104C }, 0, item) // LVM_INSERTITEMW, LVM_SETITEMW
    };
    run.memory.write_bytes(0xA_0300, &crate::win32::nt6::testing::wide("x"));
    let lv = run.child("SysListView32", "", LVS_REPORT, [250, 90, 420, 70]);
    column(&mut run, lv, 0, KERNED_AT, 200);
    column(&mut run, lv, 1, 0xA_0300, 200);
    set_item(&mut run, lv, 0, KERNED_AT);
    set_item(&mut run, lv, 1, KERNED_AT);
    // A list of kerned items and one of plain ones, for the fitted
    // column and the icon labels.
    let (mut lvs, mut icons, mut smalls) = ([0; 2], [0; 2], [0; 2]);
    for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
        let x = 250 + k as i32 * 215;
        lvs[k] = run.child("SysListView32", "", LVS_REPORT, [x, 165, 205, 50]);
        column(&mut run, lvs[k], 0, text, 30);
        set_item(&mut run, lvs[k], 0, text);
        icons[k] = run.child("SysListView32", "", 3, [x, 220, 205, 40]); // LVS_LIST
        set_item(&mut run, icons[k], 0, text);
        smalls[k] = run.child("SysListView32", "", 2, [x, 265, 205, 40]); // LVS_SMALLICON
        set_item(&mut run, smalls[k], 0, text);
    }
    let tree = run.child("SysTreeView32", "", 0, [250, 310, 420, 50]);
    let mut tree_items = [0; 2];
    for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
        for (offset, value) in [(0, 0), (4, 0xFFFF_0002), (8, 1), (12, 0), (16, 0), (20, 0), (24, text)] {
            run.memory.write_u32(item + offset, value); // TVI_LAST, TVIF_TEXT
        }
        tree_items[k] = run.send(tree, 0x1132, 0, item); // TVM_INSERTITEMW
    }
    // TBSTYLE_LIST | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER.
    let bar = run.child("ToolbarWindow32", "", 0x1000 | 0x8 | 0x4 | 0x40, [250, 365, 420, 34]);
    run.send(bar, 0x41E, 20, 0); // TB_BUTTONSTRUCTSIZE
    for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
        let at = item + 20 * k as u32;
        // I_IMAGENONE; TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT.
        for (offset, value) in [(0, -2i32 as u32), (4, 100 + k as u32), (8, 0x04 | 0x50 << 8), (12, 0), (16, text)] {
            run.memory.write_u32(at + offset, value);
        }
    }
    run.send(bar, 0x444, 2, item); // TB_ADDBUTTONSW
    run.send(bar, 0x421, 0, 0); // TB_AUTOSIZE
    let status = run.child("msctls_statusbar32", "", 0, [0, 0, 0, 0]);
    run.send(status, 0x0005, 0, 0);
    run.send(status, 0x040B, 0, KERNED_AT); // SB_SETTEXTW
    // A tool tip shown where it is told to be: WS_EX_TOPMOST;
    // WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP; TTF_TRACK | TTF_ABSOLUTE.
    let tool = 0xA_4000;
    let tip = {
        let params = user::CreateParams { ex_style: 8, class: "tooltips_class32".into(), style: 0x8000_0000 | 3, parent: LABELS_TOP, wide: true, ..Default::default() };
        user::create_window(&run.ctx, &mut run.memory, params)
    };
    assert_ne!(tip, 0, "the tool tip");
    for (offset, value) in [(0, 40), (4, 0x20 | 0x80), (8, LABELS_TOP), (12, 1), (16, 0), (20, 0), (24, 0), (28, 0), (32, 0), (36, KERNED_AT)] {
        run.memory.write_u32(tool + offset, value);
    }
    run.send(tip, user::WM_SETFONT, font, 1);
    run.send(tip, 0x432, 0, tool); // TTM_ADDTOOLW
    run.send(tip, 0x412, 0, 300 | 470 << 16); // TTM_TRACKPOSITION
    run.send(tip, 0x411, 1, tool); // TTM_TRACKACTIVATE

    let ink = run.window_ink(push, 5, 4, -5, -4);
    run.label("a push button", ink);
    let ink = run.window_ink(checkbox, 15, 0, 0, 0);
    run.label("a check box", ink);
    let ink = run.window_ink(radio, 15, 0, 0, 0);
    run.label("a radio button", ink);
    let ink = run.window_ink(group, 7, 0, -4, 18);
    run.label("a group box", ink);
    for (what, hwnd) in statics {
        let ink = run.window_ink(hwnd, 0, 0, 0, 0);
        run.label(what, ink);
    }
    let ink = run.window_ink(list, 0, 0, 0, 0);
    run.label("a list box's item", ink);
    let ink = run.window_ink(tabbed, 0, 0, 0, 0);
    run.label("a list box's item (LBS_USETABSTOPS)", ink);
    let ink = run.window_ink(combo, 2, 2, -22, -2);
    run.label("a drop-down list's field", ink);
    {
        run.send(tab, 0x130A, 0, rect); // TCM_GETITEMRECT
        run.send(tab, 0x130A, 1, rect2);
        let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
        let ink = run.window_ink(tab, a.left + 2, a.top + 2, a.right - 2, a.bottom - 1);
        run.label("a tab", ink);
        run.width("a tab's width", a.width(), b.width());
    }
    let ink = run.window_ink(header, 2, 2, 298, -2);
    run.label("a header item", ink);
    // (#885) In the font WM_SETFONT gave it.
    let ink = run.window_ink(status, 2, 2, -24, -1);
    run.label("a status bar's text", ink);
    {
        let columns = run.send(lv, 0x101F, 0, 0); // LVM_GETHEADER
        assert_ne!(columns, 0, "LVM_GETHEADER");
        run.set_rect(rect, [0; 4]); // LVIR_BOUNDS
        run.send(lv, 0x100E, 0, rect); // LVM_GETITEMRECT
        let row = run.rect_at(rect);
        run.set_rect(rect, [0, 1, 0, 0]);
        run.send(lv, 0x1038, 0, rect); // LVM_GETSUBITEMRECT
        let sub = run.rect_at(rect);
        // (The list paints its rows; its header is a window of its own.)
        let item_ink = run.window_ink(lv, 0, row.top, 199, row.bottom);
        let sub_ink = run.window_ink(lv, sub.left + 1, sub.top, sub.right, sub.bottom);
        let ink = run.window_ink(columns, 2, 2, 198, -2);
        run.label("a list view's column header", ink);
        run.label("a list view's item", item_ink);
        run.label("a list view's subitem", sub_ink);
        let (of_kerned, of_plain) = (run.send(lv, 0x1057, 0, KERNED_AT) as i32, run.send(lv, 0x1057, 0, PLAIN_AT) as i32); // LVM_GETSTRINGWIDTHW
        run.width("LVM_GETSTRINGWIDTHW", of_kerned, of_plain);
        let (mut fitted, mut list_label, mut small_label) = ([0; 2], [0; 2], [0; 2]);
        for k in 0..2 {
            run.send(lvs[k], 0x101E, 0, u32::MAX); // LVM_SETCOLUMNWIDTH, LVSCW_AUTOSIZE
            fitted[k] = run.send(lvs[k], 0x101D, 0, 0) as i32; // LVM_GETCOLUMNWIDTH
            run.set_rect(rect, [2, 0, 0, 0]); // LVIR_LABEL
            run.send(icons[k], 0x100E, 0, rect);
            list_label[k] = run.rect_at(rect).width();
            run.set_rect(rect, [2, 0, 0, 0]);
            run.send(smalls[k], 0x100E, 0, rect);
            small_label[k] = run.rect_at(rect).width();
        }
        run.width("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[0], fitted[1]);
        run.padding("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[1], 8);
        run.padding("a list-mode item's label (LVIR_LABEL)", list_label[1], 12);
        run.padding("a small-icon item's label (LVIR_LABEL)", small_label[1], 4);
        run.width("a list-mode item's label (LVIR_LABEL)", list_label[0], list_label[1]);
        run.width("a small-icon item's label (LVIR_LABEL)", small_label[0], small_label[1]);
        let ink = run.window_ink(icons[0], 0, 0, 0, 0);
        run.label("a list-mode item", ink);
        let ink = run.window_ink(smalls[0], 0, 0, 0, 0);
        run.label("a small-icon item", ink);
    }
    {
        let mut rects = [crate::win32::gfx::Rect::new(0, 0, 0, 0); 2];
        for k in 0..2 {
            run.set_rect(rect, [tree_items[k] as i32, 0, 0, 0]);
            assert_ne!(run.send(tree, 0x1104, 1, rect), 0, "TVM_GETITEMRECT");
            rects[k] = run.rect_at(rect);
        }
        let ink = run.window_ink(tree, 0, rects[0].top, 0, rects[0].bottom);
        run.label("a tree item", ink);
        run.width("a tree item's text rectangle", rects[0].width(), rects[1].width());
    }
    {
        run.send(bar, 0x41D, 0, rect); // TB_GETITEMRECT
        run.send(bar, 0x41D, 1, rect2);
        let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
        let ink = run.window_ink(bar, a.left + 2, a.top + 2, a.right - 2, a.bottom - 2);
        run.label("a toolbar button's text", ink);
        run.width("a toolbar button's width", a.width(), b.width());
        // (#886) A TBSTYLE_LIST button without an image (I_IMAGENONE).
        run.padding("a list toolbar's button without an image", b.width(), 11);
    }
    let line = run.line_of(font);
    {
        // (#885) In the font WM_SETFONT gave it.
        let a = run.window_size(tip);
        let shown = run.ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible);
        let ink = if shown { run.window_ink(tip, 2, 2, -2, -2) } else { 0 };
        run.memory.write_u32(tool + 36, PLAIN_AT);
        run.send(tip, 0x439, 0, tool); // TTM_UPDATETIPTEXTW
        let b = run.window_size(tip);
        run.label("a tool tip's text", ink);
        run.width("a tool tip's width", a.0, b.0);
        run.padding("a tool tip", b.0, if v6 { 13 } else { 6 });
        run.equal("a tool tip's height, a line and 4 (5 in version 6)", b.1, line + if v6 { 5 } else { 4 });
        run.set_rect(rect, [100, 100, 200, 120]);
        run.send(tip, 0x41F, 1, rect); // TTM_ADJUSTRECT
        let adjusted = run.rect_at(rect);
        let wanted = if v6 { crate::win32::gfx::Rect::new(94, 98, 205, 121) } else { crate::win32::gfx::Rect::new(97, 98, 202, 121) };
        run.check("TTM_ADJUSTRECT of (100,100)-(200,120)", adjusted == wanted, format!("{adjusted:?}"));
        run.send(tip, 0x411, 0, tool);
    }
    if v6 {
        // (#887)
        for (what, button, more) in [("a push button's ideal size (BCM_GETIDEALSIZE)", push, 8), ("a check box's ideal size (BCM_GETIDEALSIZE)", checkbox, 20)] {
            let a = run.ideal(button, (0, 0)).1;
            run.call("USER32.dll", "SetWindowTextW", &[button, PLAIN_AT]);
            let b = run.ideal(button, (0, 0)).1;
            run.width(what, a.0, b.0);
            run.padding(what, b.0, more);
        }
    }
    // The guest's `probes`: the sizes controls work out from their
    // font and text (#885, #886, #887).
    let (empty, x, zero) = (0xA_0310, 0xA_0300, 0xA_0340);
    run.memory.write_bytes(empty, &crate::win32::nt6::testing::wide(""));
    run.memory.write_bytes(0xA_0320, &crate::win32::nt6::testing::wide("nn"));
    run.memory.write_bytes(0xA_0330, &crate::win32::nt6::testing::wide("nnn"));
    run.memory.write_bytes(zero, &crate::win32::nt6::testing::wide("0"));
    let status_height = run.window_size(status).1;
    run.equal("a status bar's height in its font, a line and 7 (4 in version 6)", status_height, line + if v6 { 4 } else { 7 });
    {
        // BCM_GETIDEALSIZE of each kind of button, in two fonts.
        let lf = crate::win32::gdi::LogFont { height: -24, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
        let big = run.ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        let big_plain = run.measure_in(big, PLAIN_AT);
        let (zero, big_zero, big_line) = (run.extent(font, zero, 1), run.extent(big, zero, 1), run.line_of(big));
        // BS_PUSHBUTTON, BS_DEFPUSHBUTTON, BS_AUTOCHECKBOX,
        // BS_AUTORADIOBUTTON, BS_AUTO3STATE, BS_GROUPBOX, BS_PUSHLIKE,
        // BS_MULTILINE.
        let kinds = [("push", 0), ("default push", 1), ("check box", 3), ("radio", 9), ("3-state", 6), ("group", 7), ("push-like check", 3 | 0x1000), ("multiline push", 0x2000)];
        for (k, (name, style)) in kinds.into_iter().enumerate() {
            let button = run.hidden("Button", plain_text, style, 50, 20);
            run.send(button, user::WM_SETFONT, font, 1);
            let (result, s) = run.ideal(button, (-1, -1));
            run.send(button, user::WM_SETFONT, big, 1);
            let g = run.ideal(button, (-1, -1)).1;
            run.call("USER32.dll", "SetWindowTextW", &[button, empty]);
            let e = run.ideal(button, (-1, -1)).1;
            if !v6 {
                run.equal("BCM_GETIDEALSIZE of version 5's button", result as i32, 0);
                run.check("version 5's button leaves BCM_GETIDEALSIZE's SIZE alone", s == (-1, -1), format!("{s:?}"));
            } else {
                // A push button: its text and 8 each way; a check box
                // or a radio button: its text and 2, its mark's 13
                // and half a "0", a line and 2 high; a push-like one
                // both; a three-state box and a group box: the size
                // they have.
                let (mark, push, own) = (k == 2 || k == 3 || k == 6, k < 2 || k == 6, k == 4 || k == 5);
                let more = if push { 8 } else { 2 };
                run.equal("BCM_GETIDEALSIZE of version 6's button", result as i32, 1);
                if k < 7 {
                    run.equal(name, s.0, if own { 50 } else { plain[0] + more + if mark { 13 + zero / 2 } else { 0 } });
                    run.equal(name, s.1, if own { 20 } else { line + more });
                    run.equal(name, g.0, if own { 50 } else { big_plain[0] + more + if mark { 13 + big_zero / 2 } else { 0 } });
                    run.equal(name, g.1, if own { 20 } else { big_line + more });
                    run.check("a button without text: BCM_GETIDEALSIZE is the size it has", e == (50, 20), format!("{e:?}"));
                }
            }
            run.call("USER32.dll", "DestroyWindow", &[button]);
        }
        run.call("GDI32.dll", "DeleteObject", &[big]);
    }
    // A fitted column in lists of two widths, with a border and
    // without (LVSCW_AUTOSIZE -1, LVSCW_AUTOSIZE_USEHEADER -2).
    for k in 0..4 {
        let wide = if k & 1 != 0 { 300 } else { 205 };
        let list = run.hidden("SysListView32", "", LVS_REPORT | if k & 2 != 0 { 0x0080_0000 } else { 0 }, wide, 60);
        run.send(list, user::WM_SETFONT, font, 1);
        column(&mut run, list, 0, PLAIN_AT, 30);
        set_item(&mut run, list, 0, x);
        let set_text = |run: &mut LabelsRun, text: u32| {
            for (offset, value) in [(0, 1), (4, 0), (8, 0), (12, 0), (16, 0), (20, text)] {
                run.memory.write_u32(item + offset, value);
            }
            run.send(list, 0x1074, 0, item); // LVM_SETITEMTEXTW
        };
        let fitted = |run: &mut LabelsRun, column: u32, how: i32| {
            run.send(list, 0x101E, column, how as u32); // LVM_SETCOLUMNWIDTH
            run.send(list, 0x101D, column, 0) as i32 // LVM_GETCOLUMNWIDTH
        };
        if k == 0 {
            // How narrow a fitted column gets: its text and 8; no
            // narrower than 25 in version 6.
            for text in [empty, x, 0xA_0320, 0xA_0330] {
                set_text(&mut run, text);
                let width = fitted(&mut run, 0, -1);
                let text = run.send(list, 0x1057, 0, text) as i32;
                run.equal("a column fitted to a short text", width, if v6 && text + 8 < 25 { 25 } else { text + 8 });
            }
            set_text(&mut run, x);
        }
        let only = fitted(&mut run, 0, -2);
        let items = fitted(&mut run, 0, -1);
        column(&mut run, list, 1, KERNED_AT, 30);
        let first = fitted(&mut run, 0, -2);
        let last = fitted(&mut run, 1, -2);
        let last_items = fitted(&mut run, 1, -1);
        run.send(list, 0x101E, 0, 40);
        let narrow = fitted(&mut run, 1, -2);
        // The only (the last) column: the rest of the list's window,
        // its border included; another: its header's text and 12;
        // the last no narrower than that. An empty subitem column:
        // 12 (25 in version 6).
        let x_wide = run.extent(font, x, 1);
        run.equal("the only column fitted to its header", only, wide);
        run.equal("a column fitted to its header", first, plain[1] + 12);
        run.equal("the last column fitted to its header", last, (wide - first).max(kerned[1] + 12));
        run.equal("the last column fitted to its header after one 40 wide", narrow, wide - 40);
        run.equal("a column fitted to its item \"x\"", items, if v6 { 25 } else { x_wide + 8 });
        run.equal("a column fitted to empty subitems", last_items, if v6 { 25 } else { 12 });
        run.call("USER32.dll", "DestroyWindow", &[list]);
    }
    // A TBSTYLE_LIST toolbar's text buttons with and without images.
    for k in 0..4 {
        let bar = run.hidden("ToolbarWindow32", "", 0x1000 | 0x8 | 0x4 | 0x40, 600, 40);
        run.send(bar, 0x41E, 20, 0); // TB_BUTTONSTRUCTSIZE
        run.send(bar, user::WM_SETFONT, font, 1);
        let mut images = 0;
        if k & 1 != 0 {
            images = run.call("COMCTL32.dll", "ImageList_Create", &[16, 16, 0x20, 1, 1]);
            assert_ne!(images, 0, "ImageList_Create");
            let bitmap = run.call("GDI32.dll", "CreateBitmap", &[16, 16, 1, 32, 0]);
            run.call("COMCTL32.dll", "ImageList_Add", &[images, bitmap, 0]);
            run.call("GDI32.dll", "DeleteObject", &[bitmap]);
            run.send(bar, 0x430, 0, images); // TB_SETIMAGELIST
        }
        for n in 0..3u32 {
            // I_IMAGENONE or image 0; TBSTATE_ENABLED, BTNS_AUTOSIZE
            // (| BTNS_SHOWTEXT).
            let style = 0x10 | if n < 2 { 0x40 } else { 0 };
            for (offset, value) in [(0, if k & 2 != 0 { 0 } else { -2i32 as u32 }), (4, 200 + n), (8, 0x04 | style << 8), (12, 0), (16, if n == 1 { x } else { PLAIN_AT })] {
                run.memory.write_u32(item + 20 * n + offset, value);
            }
        }
        run.send(bar, 0x444, 3, item); // TB_ADDBUTTONSW
        run.send(bar, 0x421, 0, 0); // TB_AUTOSIZE
        let x_wide = run.extent(font, x, 1);
        run.send(bar, 0x41D, 0, rect); // TB_GETITEMRECT
        run.send(bar, 0x41D, 1, rect2);
        let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
        let size = run.send(bar, 0x43A, 0, 0); // TB_GETBUTTONSIZE
        // A button whose image is I_IMAGENONE: its text and 11; one
        // with an image (an image list or none): 31;
        // TB_GETBUTTONSIZE: 27.
        let more = if k & 2 != 0 { 31 } else { 11 };
        run.equal("a list toolbar's text button", a.width(), plain[1] + more);
        run.equal("a list toolbar's button \"x\"", b.width(), x_wide + more);
        run.equal("a list toolbar's button height", a.height(), line + 6);
        run.equal("a list toolbar's TB_GETBUTTONSIZE", (size & 0xFFFF) as i32, plain[1] + 27);
        run.call("USER32.dll", "DestroyWindow", &[bar]);
        if images != 0 {
            run.call("COMCTL32.dll", "ImageList_Destroy", &[images]);
        }
    }
    assert!(run.failed.is_empty(), "comctl32 version {}: {:#?}", if v6 { 6 } else { 5 }, run.failed);
    // Every check of the guest's for this version was made, as
    // often as the guest makes it.
    let wanted = LABELS_CHECKS.iter().map(|row| (row.0, (row.1 != 0) as u8, (row.2 != 0) as u8)).chain(LABELS_NUMBERS.iter().copied());
    for (what, v5s, v6s) in wanted {
        assert_eq!(run.done.iter().filter(|done| **done == what).count(), if v6 { v6s } else { v5s } as usize, "{what}");
    }
    // DT_CALCRECT, GetTextExtentPoint32W, DrawTextW's ink and
    // TextOutW's: 128, 136, 127 and 135 on Windows, and the plain
    // text 150 by both (run 50410055111). The widths are Windows'
    // since #888 and the ink since #904: the glyphs are drawn from
    // the outlines the font's instructions fit, which the widths
    // come from, so the ink is inside them.
    assert_eq!((kerned[0], kerned[1], plain[0], plain[1]), (128, 136, 150, 150), "{kerned:?} {plain:?}");
    assert_eq!((kerned[2], kerned[3]), (127, 135), "{kerned:?}");
    Some(run.done.len())
}

/// The guest's checks held elsewhere, in comctl32 version 5 and 6.
fn labels_elsewhere() -> (usize, usize) {
    LABELS_ELSEWHERE.iter().fold((0, 0), |(a, b), row| (a + row.1 as usize, b + row.2 as usize))
}

/// #893: the LABELS guest's checks (LABELS.EXE: 106, with the two
/// other tests hold) on OTW's controls, without the guest.
#[test]
fn the_labels_guests_checks_hold_in_comctl32_version_5() {
    assert!(labels_guest(false).is_none_or(|checks| checks + labels_elsewhere().0 == 106));
}

/// #893: LABELS6.EXE's 151 (a list-mode item's ink, the ideal sizes
/// and the task dialog too).
#[test]
fn the_labels_guests_checks_hold_in_comctl32_version_6() {
    assert!(labels_guest(true).is_none_or(|checks| checks + labels_elsewhere().1 == 151));
}
