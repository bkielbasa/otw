//! Tests of message boxes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

#[test]
fn a_task_modal_message_box_disables_the_threads_top_level_windows() {
    // Issue #113: MessageBox(NULL, ..., MB_TASKMODAL) disables every
    // enabled top-level window of the calling thread (not its child
    // windows, not other threads' windows, not ones already disabled,
    // which must stay disabled afterwards).
    let mut gui = crate::win32::GuiState::default();
    let window = |hwnd: u32, parent: u32, thread: u32, disabled: bool| crate::win32::GuestWindow { hwnd, parent, thread, disabled, visible: true, title: "w".into(), ..Default::default() };
    gui.windows = vec![
        window(0x10, 0, 7, false),
        window(0x11, 0x10, 7, false),
        window(0x20, 0, 7, false),
        window(0x30, 0, 8, false),
        window(0x40, 0, 7, true),
    ];
    let disabled = task_modal_windows(&gui, 7);
    assert_eq!(disabled, [0x10, 0x20]);
    set_windows_disabled(&mut gui, &disabled, true);
    let state = |gui: &crate::win32::GuiState| gui.windows.iter().map(|w| w.disabled).collect::<Vec<_>>();
    assert_eq!(state(&gui), [true, false, true, false, true]);
    // One of them destroyed while the box was up: the others come back.
    gui.windows.retain(|w| w.hwnd != 0x20);
    set_windows_disabled(&mut gui, &disabled, false);
    assert_eq!(state(&gui), [false, false, false, true]);
}

#[test]
fn a_message_box_without_a_window_is_unowned() {
    // Issue #104: MessageBox(NULL, ...) was owned by the active window,
    // so (since #100) it had no taskbar button, and the active window
    // was disabled behind it. On Windows such a box has no owner.
    let mut gui = crate::win32::GuiState::default();
    let window = |hwnd: u32, parent: u32, owner: u32| crate::win32::GuestWindow { hwnd, parent, owner, visible: true, title: "w".into(), ..Default::default() };
    gui.windows = vec![window(0x10, 0, 0), window(0x11, 0x10, 0), window(0x20, 0, 0x10)];
    gui.active_hwnd = 0x10;
    // NULL: no owner, centred on the active window.
    assert_eq!(message_box_owner(&gui, 0), (0, 0x10));
    // A window: owned by (and centred on) its top-level window.
    assert_eq!(message_box_owner(&gui, 0x11), (0x10, 0x10));
    assert_eq!(message_box_owner(&gui, 0x10), (0x10, 0x10));
    assert_eq!(message_box_owner(&gui, 0x20), (0x20, 0x20), "an owned popup is a top-level window");
    // Nothing active: centred on the screen.
    gui.active_hwnd = 0;
    assert_eq!(message_box_owner(&gui, 0), (0, 0));
    // The unowned box gets its own taskbar button, an owned one none.
    gui.windows.push(window(0x30, 0, 0));
    gui.windows.push(window(0x31, 0, 0x10));
    let buttons: Vec<u32> = user::taskbar_windows(&gui).map(|w| w.hwnd).collect();
    assert!(buttons.contains(&0x30) && !buttons.contains(&0x31));
}

/// #714: MessageBoxW's caption and text are kept whole (Polish
/// letters, an emoji), not through the code page; the box is a
/// Unicode window for it. MessageBoxA's go through the code page.
#[test]
fn a_message_box_keeps_its_unicode_caption_and_text() {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut memory = Sparse::default();
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    for (wide, caption, text, shown) in [
        (true, "Zażółć — 😀", "Plik „Żółw.txt” już istnieje.", ("Zażółć — 😀", "Plik „Żółw.txt” już istnieje.")),
        (false, "caf\u{e9}", "\u{20ac} 5", ("café", "€ 5")),
    ] {
        let (dialog, first) = make_message_box(&ctx, &mut memory, (0, 0), &units(text), &units(caption), 0x40, wide, &[(1, b"OK")]).unwrap();
        let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        assert_eq!(window(dialog).title, shown.0);
        let statics: Vec<String> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.parent == dialog && w.class == "Static" && w.style & 0x3 == 0).map(|w| w.title.clone()).collect();
        assert!(statics.contains(&shown.1.to_string()), "{statics:?}");
        assert_eq!(crate::win32::misc::is_window_unicode(&ctx, dialog), wide);
        assert_eq!(window(first).title, "OK");
    }
}

/// #740: a message box is as wide and high as its text in the font
/// it is drawn in (the common dialogs' TrueType font where there is
/// one): every line shows, none wraps again inside its static.
#[test]
fn a_message_box_fits_its_text_in_its_own_font() {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut memory = Sparse::default();
    let text: Vec<u16> = "three.txt already exists.\nDo you want to replace it?".encode_utf16().collect();
    let (dialog, _) = make_message_box(&ctx, &mut memory, (0, 0), &text, &[], 0x34, true, &[(6, b"&Yes"), (7, b"&No")]).unwrap();
    use_shell_font(&ctx, dialog);
    let label = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == dialog && w.class == "Static" && w.style & 0x3 == 0).cloned().unwrap();
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = label.font;
    }
    for line in ["three.txt already exists.", "Do you want to replace it?"] {
        let units: Vec<u16> = line.encode_utf16().collect();
        let (width, height) = units_extent(&ctx, hdc, &units);
        assert!(width <= label.width, "{line:?} {width} wide in a static {} wide", label.width);
        assert!(2 * height <= label.height, "two lines of {height} in a static {} high", label.height);
    }
}

#[test]
fn mb_rtlreading_mirrors_a_message_box_and_mb_right_justifies_its_text() {
    // (#811: Microsoft's "Window layout and mirroring": MB_RTLREADING
    // mirrors a message box; MB_RIGHT right-justifies its text.)
    let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
    // 0x00010101, as Windows (#844, run 50324295889).
    const FRAME: u32 = 0x0001_0101;
    assert_eq!(message_box_ex_style(0), FRAME);
    assert_eq!(message_box_text_style(0), 0x5002_2080);
    assert_eq!(message_box_text_style(MB_RIGHT), 0x5002_2082);
    assert_eq!(message_box_text_ex_style(0), 0x4);
    assert_eq!(message_box_text_ex_style(MB_RIGHT), 0x1004);
    assert_eq!(message_box_text_ex_style(MB_RTLREADING | MB_RIGHT), 0x4, "the mirrored box's text inherits its layout alone");
    // (As Windows Server 2022 and 2025 make them, #828: run
    // 50311576625 of the MIRROR guest.)
    assert_eq!(message_box_ex_style(MB_RTLREADING), FRAME | layout_rtl, "mirrored, without WS_EX_RTLREADING");
    assert_eq!(message_box_ex_style(MB_RTLREADING | MB_RIGHT), FRAME | layout_rtl);
    assert_eq!(message_box_ex_style(MB_RIGHT), FRAME | WS_EX_RIGHT, "MB_RIGHT alone does not mirror it");
    assert_eq!(message_box_text_style(0) & 0x3, 0, "SS_LEFT");
    assert_eq!(message_box_text_style(MB_RIGHT) & 0x3, 0x2, "SS_RIGHT");
    assert_eq!(message_box_text_style(MB_RTLREADING) & 0x3, 0x2, "SS_RIGHT in the mirrored box: its left");
    assert_eq!(message_box_text_style(MB_RTLREADING | MB_RIGHT) & 0x3, 0, "SS_LEFT in the mirrored box: its right");
    assert_ne!(message_box_text_style(MB_RIGHT) & 0x80, 0, "SS_NOPREFIX kept");
}

#[test]
fn message_boxes_show_the_icon_their_type_names() {
    // Issue #97: MB_ICONSTOP and the others left the icon's room empty.
    // MB_OKCANCEL | MB_ICONSTOP is Firefox's stub installer's.
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    for (kind, idi) in [(0x10 | 1, 32513), (0x20 | 4, 32514), (0x30, 32515), (0x40, 32516)] {
        let (params, id) = message_box_icon_params(0x700, kind).expect("an icon");
        assert_eq!(id, idi, "kind {kind:#x}");
        assert_eq!((params.class.as_str(), params.style, params.parent, params.menu), ("Static", 0x5000_0003, 0x700, 20));
        assert_eq!((params.x, params.y, params.width, params.height), (18, 16, 32, 32));
        // The icon the static is given is the system one.
        let handle = user::load_icon(&ctx, &mut memory, 0, id);
        let shared = ctx.shared.borrow();
        let icon = shared.gui.icons.get(&handle).expect("a system icon");
        assert_eq!(icon.large.pixels, crate::win32::icon::system_icon(idi).unwrap().large.pixels);
    }
    // No icon asked for (or MB_USERICON, which this box does not do):
    // no static, and the text keeps the left edge.
    assert!(message_box_icon_params(0x700, 1).is_none());
    assert!(message_box_icon_params(0x700, 0x80).is_none());
}

/// The LABELS guest's message box check (scripts/guests/labels.c,
/// #866; Windows, runs 50367668728 and 50375896949: "a message box's
/// text control measures as DT_CALCRECT"): the box's text control is
/// as wide as `label_extent` measures its text in the box's font,
/// with the same padding for a text that kerns and one that does
/// not. (`label_extent` in a TrueType font is DrawText's kerned
/// line, DT_CALCRECT's width: the dwrite crate's
/// `a_controls_draw_text_line_is_kerned_and_the_tabbed_functions_are_it`,
/// where Uniscribe is there to shape it.)
#[test]
fn a_message_boxes_text_control_is_as_wide_as_its_label_measures() {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut memory = Sparse::default();
    let mut padding = Vec::new();
    for text in ["AVAVAVAVAVAV To To To To", "nnnnnnnnnnnn mm mm mm mm"] {
        let units: Vec<u16> = text.encode_utf16().collect();
        let (dialog, _) = make_message_box(&ctx, &mut memory, (0, 0), &units, &"LabelsBox".encode_utf16().collect::<Vec<u16>>(), 0, true, &[(1, b"OK")]).unwrap();
        use_shell_font(&ctx, dialog);
        // GetDlgItem(box, 0xFFFF), as the guest finds it.
        let label = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == dialog && w.id == 0xFFFF).cloned().unwrap();
        assert_eq!((label.class.as_str(), label.font), ("Static", shell_dialog_font(&ctx)));
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = label.font;
        }
        padding.push(user::client_size(&label).0 - label_extent(&ctx, hdc, &units).0);
    }
    assert_eq!(padding, [8, 8], "the kerned text's control and the plain one's");
}
