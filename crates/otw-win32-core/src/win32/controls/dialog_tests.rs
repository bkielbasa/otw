//! Tests of dialog boxes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

/// #732: a property sheet's keys: Ctrl+Tab and Ctrl+PgDn the next
/// page, Ctrl+Shift+Tab and Ctrl+PgUp the one before, round the
/// ends; Tab and PgDn alone are the dialog's.
#[test]
fn ctrl_tab_and_ctrl_page_keys_move_through_a_sheets_pages() {
    assert_eq!(sheet_key_step(0x09, true, false), Some(1));
    assert_eq!(sheet_key_step(0x09, true, true), Some(-1));
    assert_eq!(sheet_key_step(0x22, true, false), Some(1));
    assert_eq!(sheet_key_step(0x21, true, true), Some(-1));
    assert_eq!(sheet_key_step(0x09, false, false), None);
    assert_eq!(sheet_key_step(0x22, false, false), None);
    assert_eq!(sheet_key_step(0x0D, true, false), None);
    assert_eq!(next_sheet_page(0, 3, 1), 1);
    assert_eq!(next_sheet_page(2, 3, 1), 0, "round the end");
    assert_eq!(next_sheet_page(0, 3, -1), 2, "round the start");
}

#[test]
fn dialogs_inside_dialogs_have_no_caption() {
    // A wizard page: WS_CHILD | WS_CAPTION | DS_CONTROL | DS_SETFONT.
    let (style, ex) = dialog_styles(0x40c0_0440, 0);
    assert_eq!(style & user::WS_CAPTION, 0);
    assert_eq!(ex & 0x0001_0000, 0x0001_0000);
    // A top-level dialog keeps its caption and gets a frame.
    let (style, ex) = dialog_styles(0x10c8_0080, 0);
    assert_eq!(style & user::WS_CAPTION, user::WS_CAPTION);
    assert_eq!(style & WS_VISIBLE, 0);
    assert_eq!(ex & user::WS_EX_DLGMODALFRAME, user::WS_EX_DLGMODALFRAME);
}

/// #3036: which dialogs have WS_EX_CONTROLPARENT, as Windows gives it
/// (dlgex3036.c's templates, made again here).
#[test]
fn a_dialog_that_is_not_a_child_has_control_parent() {
    const FRAME: u32 = 0x86c8_0080; // WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME
    let cases: [(&str, u32, u32); 12] = [
        ("wx", FRAME, 0),
        ("wx-unowned", FRAME, 0),
        ("wx-items", FRAME, 0),
        ("wxex", FRAME, 0),
        ("caption", 0x80c0_0000, 0),
        ("popup", 0x8000_0000, 0),
        ("overlapped", 0x00cf_0000, 0),
        ("toolwindow", FRAME, 0x80),
        ("child", 0x4000_0000, 0),
        ("child-caption", 0x40c0_0000, 0),
        ("child-control", 0x4000_0400, 0),
        ("popup-control", FRAME | 0x400, 0),
    ];
    let windows = include_str!("testdata/dlgex3036-windows.txt");
    for (name, style, ex) in cases {
        let line = windows.lines().find(|l| l.split_whitespace().nth(1) == Some(name)).unwrap();
        let init = line.split_whitespace().find_map(|w| w.strip_prefix("init=")).unwrap();
        let init = u32::from_str_radix(init, 16).unwrap();
        assert_eq!(dialog_styles(style, ex).1 & 0x0001_0000, init & 0x0001_0000, "{name}");
    }
}

fn key(hwnd: u32, message: u32, wparam: u32) -> GuestMessage {
    GuestMessage { hwnd, message, wparam, lparam: user::key_lparam(wparam & 0xFF) | 1 << 29 }
}

#[test]
fn alt_and_a_mnemonic_press_the_shown_control_of_a_window_driven_by_is_dialog_message() {
    // #36: WiX's installer window is a plain window (not a dialog)
    // that shows and hides pages of controls; its message loop hands
    // every message to IsDialogMessage. "&Close" is on several pages.
    let ctx = with_controls();
    let mut program = Program::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    add_children(
        &ctx,
        0x20,
        &[
            (0x21, "Button", WS_TABSTOP, "&Close", 10, false), // another page's
            (0x22, "Button", WS_TABSTOP, "&Install", 11, true),
            (0x23, "Button", WS_TABSTOP | 3, "I &agree", 12, true), // BS_AUTOCHECKBOX
            (0x24, "Button", WS_TABSTOP, "&Close", 13, true),
            (0x25, "Static", 0, "&Name:", 14, true),
            (0x26, "Edit", WS_TABSTOP, "", 15, true),
            (0x27, "Button", WS_TABSTOP | 0x0800_0000, "&Uninstall", 16, true),
        ],
    );
    ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x27).unwrap().disabled = true;
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;

    // Alt+C: the "&Close" on show is pressed; the focus stays where it
    // was (#2880).
    assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x22, WM_SYSCHAR, 'c' as u32)));
    assert_eq!(program.commands(), [(0x20, 13, BN_CLICKED, 0x24)]);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x22);
    // Alt+A ticks the check box.
    assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x22, WM_SYSCHAR, 'A' as u32)));
    assert_eq!(program.commands(), [(0x20, 12, BN_CLICKED, 0x23)]);
    assert_eq!(ctx.shared.borrow().gui.window(0x23).unwrap().control.check, 1);
    // A label's mnemonic: the focus goes to the control after it.
    assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x23, WM_SYSCHAR, 'n' as u32)));
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x26);
    assert!(program.commands().is_empty());
    // A disabled button's mnemonic, or no control's: nothing pressed
    // (DefWindowProc gets the WM_SYSCHAR: the menu bar's).
    assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x26, WM_SYSCHAR, 'u' as u32)));
    assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x26, WM_SYSCHAR, 'z' as u32)));
    assert!(program.commands().is_empty());
    // Without Alt, a letter is a mnemonic unless the focused control
    // takes characters: not in the edit box, but from a button.
    assert!(is_dialog_message(&ctx, &mut program, 0x20, GuestMessage { hwnd: 0x26, message: WM_CHAR, wparam: 'i' as u32, lparam: 0x0017_0001 }));
    assert!(program.commands().is_empty());
    assert_eq!(ctx.shared.borrow().gui.window(0x26).unwrap().text, b"i");
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x23;
    assert!(is_dialog_message(&ctx, &mut program, 0x20, GuestMessage { hwnd: 0x23, message: WM_CHAR, wparam: 'i' as u32, lparam: 0x0017_0001 }));
    assert_eq!(program.commands(), [(0x20, 11, BN_CLICKED, 0x22)]);
}

/// #691: IsDialogMessageA's character is in the code page (what
/// GetMessageA gave), IsDialogMessageW's UTF-16: a mnemonic the code
/// page has (Ž, 0x8E in 1252) is pressed from either, as on Windows.
#[test]
fn a_mnemonic_in_the_code_page_is_pressed_from_is_dialog_message_a_and_w() {
    let ctx = with_controls();
    let mut program = Program::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    add_children(&ctx, 0x20, &[(0x21, "Button", WS_TABSTOP, "&\u{17D}eton", 10, true), (0x22, "Button", WS_TABSTOP, "&Other", 11, true)]);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;
    // ž (0x9E) and Ž (0x8E) as IsDialogMessageA has them, and ž as
    // IsDialogMessageW has it.
    for ch in [0x9E, 0x8E, 0x017E] {
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x22, WM_SYSCHAR, ch)));
        assert_eq!(program.commands(), [(0x20, 10, BN_CLICKED, 0x21)], "{ch:#x}");
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;
    }
}

#[test]
fn a_dialog_erases_with_the_brush_it_answers_wm_ctlcolordlg() {
    // Notepad++'s installer (NSIS with Modern UI): its wizard pages
    // answer WM_CTLCOLORDLG with a white brush, and DefDlgProc's
    // WM_ERASEBKGND fills the dialog with it, not with the class's
    // grey. A dialog that answers nothing leaves that to the class.
    struct Page {
        memory: Sparse,
        brush: u32,
        asked: Vec<(u32, u32, u32)>,
    }
    impl GuestMemory for Page {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            if args[1] == WM_CTLCOLORDLG {
                self.asked.push((args[0], args[2], args[3]));
                return Some(self.brush);
            }
            Some(0)
        }
    }
    let ctx = with_controls();
    let mut page = Page { memory: Sparse::default(), brush: 0, asked: Vec::new() };
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 4, height: 3, ..Default::default() });
    // A 4x3 memory bitmap that starts black, and a DC on it.
    let target = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(4, 3, 24), dib: None }));
    let call = |memory: &mut Page, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let hdc = call(&mut page, "CreateCompatibleDC", &[0]);
    call(&mut page, "SelectObject", &[hdc, target]);
    page.brush = call(&mut page, "CreateSolidBrush", &[0x00FF_FFFF]);
    assert_ne!(page.brush, 0);
    assert_eq!(def_dlg_proc(&ctx, &mut page, 0x30, WM_ERASEBKGND, hdc, 0), 1, "erased");
    assert_eq!(page.asked, [(0x30, hdc, 0x30)], "asked once: the DC and the dialog itself");
    let pixels: Vec<Option<u32>> = {
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        (0..3).flat_map(|y| (0..4).map(move |x| (x, y))).map(|(x, y)| s.get(x, y)).collect()
    };
    assert_eq!(pixels, [Some(0xFFFFFF); 12], "the whole client area, in the dialog's brush");
}

#[test]
fn mnemonics_skip_doubled_ampersands() {
    assert_eq!(mnemonic_of("Fish && &Chips"), Some('C'));
    assert_eq!(mnemonic_of("R&&D"), None);
    assert_eq!(mnemonic_of("&close"), Some('C'));
    assert_eq!(mnemonic_of("trailing &"), None);
}

#[test]
fn enter_presses_the_default_button_from_a_control_that_does_not_take_it() {
    // #36: NSIS's wizard is a dialog with its pages as dialogs inside
    // it (DS_CONTROL); Enter on the last page's check box presses
    // Finish (IDOK, the wizard's BS_DEFPUSHBUTTON), though nsDialogs
    // hands its messages to IsDialogMessage for the page.
    let ctx = with_controls();
    let mut program = Program::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    add_children(&ctx, 0x30, &[(0x31, "Page", DS_CONTROL, "", 0, true), (0x32, "Button", WS_TABSTOP | 1, "&Finish", 1, true), (0x33, "Button", WS_TABSTOP, "Cancel", 2, true)]);
    {
        let mut shared = ctx.shared.borrow_mut();
        let page = shared.gui.windows.iter_mut().find(|w| w.hwnd == 0x31).unwrap();
        page.wndproc = DEF_DLG_PROC;
        page.dlg_proc = PROGRAM_PROC;
    }
    add_children(
        &ctx,
        0x31,
        &[
            (0x34, "Button", WS_TABSTOP | 3, "&Run Notepad++", 1200, true),
            (0x35, "Edit", WS_TABSTOP | 0x4, "", 1201, true),           // ES_MULTILINE
            (0x36, "Edit", WS_TABSTOP | 0x4 | 0x1000, "", 1202, true), // and ES_WANTRETURN
        ],
    );
    let enter = |hwnd: u32| GuestMessage { hwnd, message: WM_KEYDOWN, wparam: 0x0D, lparam: user::key_lparam(0x0D) };
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x34;
    assert!(is_dialog_message(&ctx, &mut program, 0x31, enter(0x34)));
    assert_eq!(program.commands(), [(0x30, 1, BN_CLICKED, 0x32)], "Finish, from the check box");
    // From a multi-line edit box without ES_WANTRETURN too; with it the
    // box takes the Enter.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x35;
    assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x35)));
    assert_eq!(program.commands(), [(0x30, 1, BN_CLICKED, 0x32)]);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x36;
    assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x36)));
    assert!(program.commands().is_empty());
    // Escape from either is the dialog's: Cancel (#532: a control
    // wanting it, DLGC_WANTMESSAGE, would take it).
    let escape = |hwnd: u32| GuestMessage { hwnd, message: WM_KEYDOWN, wparam: 0x1B, lparam: user::key_lparam(0x1B) };
    assert!(is_dialog_message(&ctx, &mut program, 0x30, escape(0x36)));
    assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
    // A focused push button is pressed itself.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x33;
    assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x33)));
    assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
    // A disabled default button is not.
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x34;
    ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x32).unwrap().disabled = true;
    assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x34)));
    assert!(program.commands().is_empty());
    // DM_SETDEFID moves the default (and its look).
    assert_eq!(send(&ctx, &mut program, 0x30, DM_SETDEFID, 2, 0), 1);
    assert_eq!(send(&ctx, &mut program, 0x30, DM_GETDEFID, 0, 0), make_long(2, DC_HASDEFID as i32));
    assert_eq!(window_style(&ctx, 0x32) & 0xF, 0, "Finish: BS_PUSHBUTTON now");
    assert_eq!(window_style(&ctx, 0x33) & 0xF, 1, "Cancel: BS_DEFPUSHBUTTON");
    assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x34)));
    assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
}

/// #510: DS_SETFONT's font is read from both template formats (the
/// point size and face of a DLGTEMPLATE; DLGTEMPLATEEX's weight,
/// italic and charset too), and the controls after it still are.
#[test]
fn a_dialog_template_names_its_font() {
    let plain = parsed(&dialog_template(DS_SHELLFONT, false, Some((8, 0, 0, 0, "MS Shell Dlg"))));
    assert_eq!(plain.font, Some(TemplateFont { point_size: 8, weight: 0, italic: false, charset: 1, face: b"MS Shell Dlg".to_vec() }));
    let extended = parsed(&dialog_template(DS_SETFONT, true, Some((9, 700, 1, 0xEE, "Segoe UI"))));
    assert_eq!(extended.font, Some(TemplateFont { point_size: 9, weight: 700, italic: true, charset: 0xEE, face: b"Segoe UI".to_vec() }));
    for template in [&plain, &extended] {
        assert_eq!((template.cx, template.cy, template.title.as_slice()), (100, 60, &b"Setup"[..]));
        let item = &template.items[0];
        assert_eq!((item.class.as_str(), item.id, item.x, item.y, item.cx, item.cy, item.title.as_slice()), ("Button", 1, 7, 7, 50, 14, &b"OK"[..]));
    }
    assert_eq!(parsed(&dialog_template(0, false, None)).font, None, "no DS_SETFONT");
    assert_eq!(parsed(&dialog_template(0, false, None)).items[0].id, 1);
}

/// #510: the LOGFONT a template's font makes, as Windows' dialog
/// manager creates it at 96 dpi: DS_SHELLFONT's "MS Shell Dlg" is "MS
/// Shell Dlg 2" (Tahoma), plain DS_SETFONT's stays "MS Shell Dlg"
/// (Microsoft Sans Serif); 8 points are an em of 11 pixels, 9 of 12;
/// 0x7FFF points ask for the message font.
#[test]
fn a_template_font_is_the_logfont_windows_makes_of_it() {
    let font = |points: u16, weight: u16, face: &str| TemplateFont { point_size: points, weight, italic: false, charset: 1, face: face.as_bytes().to_vec() };
    let shell = template_logfont(DS_SHELLFONT | 0x80, &font(8, 0, "MS Shell Dlg"));
    assert_eq!((shell.face.as_slice(), shell.height, shell.weight, shell.charset), (&b"MS Shell Dlg 2"[..], -11, 0, 1));
    assert_eq!(template_logfont(DS_SHELLFONT, &font(8, 0, "ms shell dlg")).face, b"MS Shell Dlg 2");
    assert_eq!(template_logfont(DS_SETFONT, &font(8, 0, "MS Shell Dlg")).face, b"MS Shell Dlg", "without DS_FIXEDSYS");
    assert_eq!(template_logfont(DS_SHELLFONT, &font(8, 0, "Tahoma")).face, b"Tahoma", "only MS Shell Dlg is mapped");
    let segoe = template_logfont(DS_SHELLFONT, &font(9, 400, "Segoe UI"));
    assert_eq!((segoe.face.as_slice(), segoe.height, segoe.weight), (&b"Segoe UI"[..], -12, 400));
    assert_eq!(template_logfont(DS_SETFONT, &font(10, 0, "MS Sans Serif")).height, -13);
    assert!(usable_template_font(&font(8, 0, "MS Shell Dlg")) && usable_template_font(&font(0x7FFF, 0, "")));
    assert!(!usable_template_font(&font(0x52A0, 400, "")), "IrfanView's setup");
    assert!(!usable_template_font(&font(8, 400, "")) && !usable_template_font(&font(0, 400, "Tahoma")));
    let message = template_logfont(DS_SETFONT, &font(0x7FFF, 0, "MS Shell Dlg"));
    assert_eq!((message.face.as_slice(), message.height, message.weight), (&b"Segoe UI"[..], -12, 400));
}

/// #510, #544: a font's dialog base units, as GdiGetCharDimensions
/// measures them: Tahoma 8 (Wine's, with Tahoma's metrics) is 6 x 13,
/// as Windows' MS Shell Dlg 2 8 is; MS Sans Serif 8 and plain MS Shell
/// Dlg 8 (Liberation Sans with Microsoft Sans Serif's widths, #1261) are 6 x
/// 13 as on Windows; Segoe UI 9 (Selawik with Segoe UI's cell, #1083)
/// is 7 x 15, as Windows' is (tmHeight 15 and tmAveCharWidth 6 for
/// lfHeight -12: ttfont/testdata/segoe1083-windows.txt).
#[test]
fn a_dialog_font_gives_the_base_units_windows_measures() {
    let ctx = ApiContext::default();
    let units = |face: &str, height: i32| {
        let handle = font_handle(&ctx, face, height);
        font_base_units(&ctx.shared.borrow(), handle)
    };
    assert_eq!(units("MS Shell Dlg 2", -11), (6, 13));
    assert_eq!(units("Tahoma", -11), (6, 13));
    assert_eq!(units("MS Shell Dlg", -11), (6, 13));
    assert_eq!(units("MS Sans Serif", -11), (6, 13));
    // The system font: 8 x 16 at 96 dpi.
    assert_eq!(units("System", 16), (8, 16));
    assert_eq!(base_units(), (8, 16));
    assert_eq!(units("Segoe UI", -12), (7, 15));
    // The rounding of MapDialogRect (MulDiv): half away from zero.
    assert_eq!(map_dialog_units(7, 7, (6, 13)), (11, 11));
    assert_eq!(map_dialog_units(50, 14, (6, 13)), (75, 23));
    assert_eq!(map_dialog_units(50, 14, (7, 16)), (88, 28));
    assert_eq!(map_dialog_units(-7, -7, (6, 13)), (-11, -11));
}

/// #549: OTW's own dialogs (message box, file dialog, progress window,
/// ChooseColor) give themselves and every control in them, nested ones
/// too, DEFAULT_GUI_FONT, so they keep MS Sans Serif 8 where a
/// program's control without a font draws in the System font (a
/// message box's text, laid out in that face, was cut off in Paint);
/// a control with a font keeps it, other windows are left alone.
#[test]
fn otws_own_dialogs_keep_default_gui_font() {
    let ctx = ApiContext::default();
    let raster = font_handle(&ctx, "MS Sans Serif", -11);
    for (hwnd, parent, font) in [(0x10, 0, 0), (0x20, 0x10, 0), (0x21, 0x10, raster), (0x30, 0x20, 0), (0x40, 0, 0), (0x41, 0x40, 0)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent, font, class: "Static".into(), ..Default::default() });
    }
    use_default_gui_font(&ctx, 0x10);
    use_default_gui_font(&ctx, 0);
    let font = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().font;
    assert_eq!([font(0x10), font(0x20), font(0x21), font(0x30)], [gdi::DEFAULT_GUI_FONT, gdi::DEFAULT_GUI_FONT, raster, gdi::DEFAULT_GUI_FONT]);
    assert_eq!([font(0x40), font(0x41)], [0, 0], "other windows keep no font");
    assert_eq!(control_face(&ctx, 0x30).height, 13, "MS Sans Serif 8's face");
}

/// #714: the file dialogs and message boxes are in the common
/// dialogs' font, MS Shell Dlg 2 8 (Tahoma): TrueType, so their
/// Unicode text is drawn whole, not as the bitmap face's '?'. One
/// font a process; made again if a program deleted it.
#[test]
fn otws_common_dialogs_are_in_the_shell_font() {
    let ctx = ApiContext::default();
    for (hwnd, parent) in [(0x10, 0), (0x20, 0x10), (0x30, 0x20)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent, class: "Static".into(), ..Default::default() });
    }
    use_shell_font(&ctx, 0x10);
    let font = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().font;
    let shell = shell_dialog_font(&ctx);
    assert_eq!([font(0x10), font(0x20), font(0x30)], [shell; 3]);
    assert_eq!(ctx.shared.borrow().gdi.font(shell).face, b"MS Shell Dlg 2");
    assert_eq!(ctx.shared.borrow().gdi.font(shell).height, -11);
    assert_eq!(font_base_units(&ctx.shared.borrow(), shell), (6, 13), "laid out as MS Sans Serif 8 is");
    ctx.shared.borrow_mut().gdi.objects.remove(&shell);
    assert_ne!(shell_dialog_font(&ctx), shell);
}

/// The built-in procedures a dialog and its controls use, and the
/// program's dialog procedure.
fn with_dialog_procs() -> ApiContext {
    let procs = [(BUTTON_PROC, "OTW_ButtonProc"), (STATIC_PROC, "OTW_StaticProc"), (EDIT_PROC, "OTW_EditProc"), (DEF_DLG_PROC, "DefDlgProcA")];
    ApiContext {
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    }
}

/// A dialog made from `template` (at 0x1000) with the program's
/// procedure; its window and its button.
fn make_dialog(ctx: &ApiContext, program: &mut Program, template: &[u8]) -> (u32, u32) {
    program.memory.write_bytes(0x1000, template).unwrap();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let dialog = create_dialog(ctx, program, 0x40_0000, 0x1000, 0, PROGRAM_PROC, 0);
    assert_ne!(dialog, 0);
    (dialog, dialog_item(ctx, dialog, 1))
}

/// #510: a dialog takes its template's font: the dialog is sent it
/// (WM_SETFONT, before WM_INITDIALOG) and so is each control; its
/// controls are placed and sized in its base units, and MapDialogRect
/// on it uses them.
#[test]
fn a_dialog_gives_its_controls_its_template_font_and_lays_them_out_by_it() {
    for (style, face, points, size) in [
        // Tahoma 8: 6 x 13 base units.
        (DS_SHELLFONT, "MS Shell Dlg", 8, (11, 11, 75, 23)),
        // Segoe UI 9: 7 x 15 (its cell is 15 high, #1083).
        (DS_SETFONT, "Segoe UI", 9, (12, 13, 88, 26)),
    ] {
        let ctx = with_dialog_procs();
        let mut program = Program::default();
        let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(style, false, Some((points, 0, 0, 0, face))));
        let font = ctx.shared.borrow().gui.window(dialog).unwrap().font;
        let expected = template_logfont(style | DS_SETFONT, &TemplateFont { point_size: points, weight: 0, italic: false, charset: 1, face: face.as_bytes().to_vec() });
        assert_eq!(ctx.shared.borrow().gdi.font(font).face, expected.face);
        assert_eq!(ctx.shared.borrow().gdi.font(font).height, expected.height);
        // The dialog's procedure was sent the font before WM_INITDIALOG.
        let setfont = program.sent.iter().position(|m| m.0 == dialog && m.1 == WM_SETFONT && m.2 == font);
        let init = program.sent.iter().position(|m| m.0 == dialog && m.1 == WM_INITDIALOG);
        assert!(setfont.is_some() && setfont < init, "{face}: {:?}", program.sent);
        let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
        assert_eq!(w.font, font, "{face}: the button was given the font");
        assert_eq!((w.x, w.y, w.width, w.height), size, "{face}");
        let units = font_base_units(&ctx.shared.borrow(), font);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_base_units, Some(units));
        // MapDialogRect(dialog, {7, 7, 57, 21}).
        let _ = gdi::write_rect(&mut program, 0x3000, Rect::new(7, 7, 57, 21));
        dispatch(&ctx, &mut program, "MapDialogRect", &[dialog, 0x3000], 2, 0).unwrap();
        let rect = gdi::read_rect(&mut program, 0x3000).unwrap();
        assert_eq!((rect.left, rect.top, rect.width(), rect.height()), size, "{face}: MapDialogRect");
    }
}

/// #510, #544: a template naming MS Sans Serif 8, or plain MS Shell
/// Dlg 8, or one no dialog can take (no face, thousands of points),
/// gets 6 x 13 base units, as Windows' MS Sans Serif 8 has; all but MS
/// Shell Dlg the bitmap face for MS Sans Serif.
#[test]
fn a_dialog_in_ms_sans_serif_is_laid_out_as_on_windows() {
    for (extended, font) in [
        (false, Some((8, 0, 0, 0, "MS Sans Serif"))),
        (false, Some((8, 0, 0, 0, "MS Shell Dlg"))),
        // IrfanView's setup: DS_SETFONT, 0x52A0 points, no face.
        (true, Some((0x52A0, 400, 0, 0, ""))),
    ] {
        let ctx = with_dialog_procs();
        let mut program = Program::default();
        let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(0x8000_0080 | DS_SETFONT, extended, font));
        let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
        assert_ne!(w.font, 0, "{font:?}: the button was given a font");
        // 6 x 13 base units: 7, 7, 50, 14 dialog units.
        assert_eq!((w.x, w.y, w.width, w.height), (11, 11, 75, 23), "{font:?}");
        // (MS Shell Dlg is TrueType, Microsoft Sans Serif: #1261.)
        let truetype = font.is_some_and(|f| f.4 == "MS Shell Dlg");
        assert_eq!(crate::win32::ttfont::handle_font(&ctx.shared.borrow(), w.font).is_some(), truetype, "{font:?}: the bitmap face");
        let client = user::client_size(ctx.shared.borrow().gui.window(dialog).unwrap());
        assert_eq!(client, (150, 98), "{font:?}: 100 x 60 dialog units");
    }
}

/// #545: a dialog whose template names no font (no DS_SETFONT) is in
/// the system font, as on Windows: laid out by its base units (8 x 16,
/// what GetDialogBaseUnits gives), and neither it nor its controls
/// are sent WM_SETFONT (WM_GETFONT on it gives 0).
#[test]
fn a_dialog_without_a_font_is_laid_out_in_the_system_fonts_units() {
    let ctx = with_dialog_procs();
    let mut program = Program::default();
    let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(0x8000_0080, false, None));
    let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
    // 7, 7, 50, 14 dialog units at 8 x 16.
    assert_eq!((w.x, w.y, w.width, w.height), (14, 14, 100, 28));
    assert_eq!(w.font, 0, "no WM_SETFONT to the button");
    assert!(!program.sent.iter().any(|m| m.1 == WM_SETFONT), "{:?}", program.sent);
    let d = ctx.shared.borrow().gui.window(dialog).cloned().unwrap();
    assert_eq!((d.font, d.dlg_base_units), (0, Some((8, 16))));
    assert_eq!(user::client_size(&d), (200, 120), "100 x 60 dialog units");
    let units = dispatch(&ctx, &mut program, "GetDialogBaseUnits", &[], 0, 0).unwrap().value;
    assert_eq!((units & 0xFFFF, units >> 16), (8, 16));
}

/// The MIRROR guest's dialog checks (scripts/guests/mirror.c,
/// `dialog_checks`, #811; Windows Server 2022 and 2025, runs
/// 50309224593 and 50310332519: "RTL dialog: LAYOUTRTL 1, its button
/// 1; ..."): a DLGTEMPLATEEX whose exStyle has WS_EX_LAYOUTRTL makes
/// a mirrored dialog whose controls are mirrored too; its button is
/// where the template puts it in the dialog's own mirrored
/// coordinates (MapDialogRect of 7, 7, 50 x 14), that far from the
/// client area's right edge on the screen.
#[test]
fn a_dlgtemplateexs_ws_ex_layoutrtl_mirrors_the_dialog_and_its_controls() {
    let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
    let ctx = with_dialog_procs();
    let mut program = Program::default();
    // WS_POPUP | WS_VISIBLE | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME.
    let mut template = dialog_template(0x90C8_0080, true, None);
    template[8..12].copy_from_slice(&layout_rtl.to_le_bytes());
    let (dialog, button) = make_dialog(&ctx, &mut program, &template);
    let shared = ctx.shared.borrow();
    let ex_style = |hwnd: u32| shared.gui.window(hwnd).unwrap().ex_style & layout_rtl;
    assert_eq!((ex_style(dialog), ex_style(button)), (layout_rtl, layout_rtl), "the dialog and its button");
    let base = dialog_base_units(&shared, dialog);
    let (want, want_end) = (map_dialog_units(7, 7, base), map_dialog_units(57, 21, base));
    // GetWindowRect, then MapWindowPoints(0, dialog, &rect, 2).
    let on_screen = user::window_screen_rect(&shared.gui, button);
    let mut points = [(on_screen.left, on_screen.top), (on_screen.right, on_screen.bottom)];
    crate::win32::user::rtl::map_points(&shared.gui, 0, dialog, &mut points);
    assert_eq!(points, [want, want_end], "where its template puts it, in mirrored coordinates");
    // ClientToScreen(dialog, (0, 0)) is the client area's right edge.
    let origin = crate::win32::user::rtl::client_to_screen(&shared.gui, dialog, 0, 0);
    assert_eq!(origin.0 - on_screen.right, want.0, "its x measured from the dialog's right edge");
}

/// The MIRROR guest's "Escape closes the dialog" (`dialog_checks`,
/// #811, #901; Windows Server 2022 and 2025, run 50310332519): the
/// mirrored dialog's one button is IDCANCEL; Escape, taken by
/// IsDialogMessage, sends the dialog's procedure WM_COMMAND IDCANCEL
/// with the button, on which the guest's procedure destroys it.
#[test]
fn escape_cancels_a_mirrored_dialog() {
    let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
    let ctx = with_dialog_procs();
    let mut program = Program::default();
    let mut template = dialog_template(0x90C8_0080, true, None);
    template[8..12].copy_from_slice(&layout_rtl.to_le_bytes());
    // The button's id (before its class, 0xFFFF 0x0080): IDCANCEL.
    let id = template.windows(8).rposition(|w| w == [1, 0, 0, 0, 0xFF, 0xFF, 0x80, 0]).expect("the button's id");
    template[id] = 2;
    let (dialog, _) = make_dialog(&ctx, &mut program, &template);
    let cancel = dialog_item(&ctx, dialog, 2);
    assert_ne!(cancel, 0);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().ex_style & layout_rtl, layout_rtl);
    program.sent.clear();
    let escape = GuestMessage { hwnd: cancel, message: WM_KEYDOWN, wparam: 0x1B, lparam: 0 };
    assert!(is_dialog_message(&ctx, &mut program, dialog, escape), "IsDialogMessage takes it");
    let commands: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_COMMAND).copied().collect();
    assert_eq!(commands, [(dialog, WM_COMMAND, 2, cancel)]);
    // A key that is another window's is not the dialog's.
    assert!(!is_dialog_message(&ctx, &mut program, dialog, GuestMessage { hwnd: 0x7777, ..escape }));
}

/// The MIRROR guest's "Enter is OK" (`message_box_checks`, #811,
/// #901; Windows Server 2022 and 2025, run 50310332519): MessageBoxW
/// with MB_OK | MB_ICONINFORMATION | MB_RTLREADING | MB_RIGHT is a
/// mirrored box, and Enter on it ends it with IDOK.
#[test]
fn enter_ends_a_mirrored_message_box_with_idok() {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut memory = Sparse::default();
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    let kind = 0x40 | MB_RTLREADING | MB_RIGHT;
    let (dialog, ok) = make_message_box(&ctx, &mut memory, (0, 0), &units("A mirrored message box"), &units("MirrorBox"), kind, true, &[(1, b"OK")]).unwrap();
    let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().ex_style & layout_rtl, layout_rtl, "MB_RTLREADING mirrors the message box");
    show_window(&ctx, &mut memory, dialog, 5);
    set_focus(&ctx, &mut memory, ok);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None);
    let enter = GuestMessage { hwnd: ok, message: WM_KEYDOWN, wparam: 0x0D, lparam: 0 };
    assert!(is_dialog_message(&ctx, &mut memory, dialog, enter));
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1), "IDOK");
}
