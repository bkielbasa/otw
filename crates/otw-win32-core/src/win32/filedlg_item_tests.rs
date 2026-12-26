//! Tests of the file dialogs' size, place and File name control (#2253):
//! an item dialog (the shell's IFileOpenDialog / IFileSaveDialog) at its
//! own size, its controls placed for it; an Explorer-style dialog at its
//! owner's client corner; File name as cmb13, which a hook measures the
//! dialog's rows by (Inkscape's Save As); no Read only box in Save As.
//! What Windows does: `scripts/windows-oracle/filedlg2253.c`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// A listener that hears and answers nothing: the dialog it is given to
/// is an item dialog.
fn hear(_: &ApiContext, _: &mut dyn GuestMemory, _: u32, _: u32, _: &Event<'_>) -> u32 {
    0
}

/// A top-level window of the program's at `rect`, to own a dialog.
fn owner_at(ctx: &ApiContext, memory: &mut Memory, (x, y, width, height): (i32, i32, i32, i32)) -> u32 {
    user::create_window(
        ctx,
        memory,
        CreateParams { class: "#32770".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, width, height, ..CreateParams::default() },
    )
}

/// The item dialog a program with `owner` gets: its window.
fn item_dialog(ctx: &ApiContext, memory: &mut Memory, owner: u32, save: bool) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, OFN_EXPLORER | OFN_HIDEREADONLY);
    View::new(memory, &OPENFILENAME, OFN).set(memory, 1, owner);
    listen(ctx, OFN, hear, 7);
    let request = read_request(ctx, memory, OFN, save, true);
    open(ctx, memory, &request, owner).unwrap().0
}

/// The standard controls of a dialog whose client area is `(cw, ch)`,
/// where a sizable dialog has them: the list filling it, File name and
/// the types as wide as it leaves them, the buttons at its right.
fn assert_laid_out(ctx: &ApiContext, dialog: u32, what: &str) {
    let (cw, ch) = client(ctx, dialog);
    let (dx, dy) = (cw - 555, ch - 385);
    let item = |id: u32| place(ctx, controls::dialog_item_of(ctx, dialog, id));
    // (The folder view; lst1 under it, hidden, stays as it was made.)
    assert_eq!(item(view::VIEW_ID), (99, 36, 450 + dx, 283 + dy), "{what}: the list fills the dialog");
    assert_eq!(item(FILE_COMBO_ID), (195, 328 + dy, 246 + dx, 22), "{what}: File name");
    assert_eq!(item(1), (474 + dx, 328 + dy, 75, 23), "{what}: Save");
    assert_eq!(item(2), (474 + dx, 354 + dy, 75, 23), "{what}: Cancel");
    let types = item(TYPE_ID);
    assert_eq!((types.0, types.1, types.2), (195, 356 + dy, 246 + dx), "{what}: the types");
    assert_eq!(item(LOOK_IN_ID), (99, 7, 261, 22), "{what}: Look in stays at the top");
    // Both combo boxes still drop a list with rows after the sizing.
    for id in [FILE_COMBO_ID, TYPE_ID] {
        let room = ctx.shared.borrow().gui.window(controls::dialog_item_of(ctx, dialog, id)).unwrap().control.drop_height;
        assert!(room >= 100, "{what}: the list of {id:#x} has {room} to drop into");
    }
    // Nothing reaches past the client area, and the last row ends 8
    // above its bottom, as in the dialog's own size.
    for control in user::children(&ctx.shared.borrow().gui, dialog) {
        let (x, y, w, _) = place(ctx, control);
        assert!(x >= 0 && y >= 0 && x + w <= cw, "{what}: a control at {x},{y} {w} wide in {cw}");
    }
    assert_eq!(item(2).1 + item(2).3, ch - 8, "{what}: the last row");
}

/// An item dialog comes up half the screen each way (625 x 480 at
/// least), sizable, its controls placed for that size: without an owner
/// at the screen's corner, with one at its client area's corner, also
/// when the owner is smaller than the dialog; on 1920 x 1080 at 100 %
/// and at 125 % (a DPI aware program, and one that is not and sees
/// 1536 x 864). Never as tall as the screen.
#[test]
fn an_item_dialog_comes_up_at_its_own_size_with_its_controls_placed_for_it() {
    // (screen, DPI aware at 120, the owner's window, the dialog's size)
    let cases: [((i32, i32), bool, Option<(i32, i32, i32, i32)>, (i32, i32)); 7] = [
        ((1024, 768), false, None, (625, 480)),
        ((1024, 768), false, Some((60, 80, 300, 200)), (625, 480)),
        ((1920, 1080), false, None, (960, 540)),
        ((1920, 1080), false, Some((60, 80, 300, 200)), (960, 540)),
        ((1920, 1080), false, Some((700, 320, 1200, 700)), (960, 540)),
        ((1920, 1080), true, Some((700, 320, 1000, 600)), (960, 600)),
        ((1536, 864), false, Some((100, 50, 1200, 700)), (768, 480)),
    ];
    for (screen, aware, owner_rect, size) in cases {
        let what = format!("{screen:?} aware {aware} owner {owner_rect:?}");
        let (ctx, _drive) = context();
        let mut memory = Memory::new(8);
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().gui.screen = screen;
        if aware {
            crate::win32::dpi::set_system_dpi(120);
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_aware();
        }
        let owner = owner_rect.map_or(0, |rect| owner_at(&ctx, &mut memory, rect));
        for save in [true, false] {
            let dialog = item_dialog(&ctx, &mut memory, owner, save);
            let (x, y, w, h) = place(&ctx, dialog);
            assert_eq!((w, h), size, "{what}");
            assert!(h < screen.1 && y + h <= screen.1, "{what}: not as tall as the screen");
            let corner = if owner == 0 { (0, 0) } else { user::client_screen_origin(&ctx.shared.borrow().gui, owner) };
            assert_eq!((x, y), corner, "{what}: at its owner's client corner");
            if let Some((ox, oy, _, _)) = owner_rect {
                assert!(x > ox && y > oy, "{what}: inside the owner's frame");
            }
            assert_ne!(ctx.shared.borrow().gui.window(dialog).unwrap().style & user::WS_THICKFRAME, 0, "{what}: it can be sized");
            assert_laid_out(&ctx, dialog, &what);
            // Sized by the user: the controls follow.
            user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 40, h + 30, SWP_NOZORDER | SWP_NOACTIVATE);
            assert_laid_out(&ctx, dialog, &what);
        }
        crate::win32::dpi::set_system_dpi(96);
    }
}

/// An item dialog whose owner is in the screen's corner is moved back
/// inside the work area; one on a screen smaller than its smallest size
/// is as large as the work area.
#[test]
fn an_item_dialog_stays_in_the_work_area() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ctx.shared.borrow_mut().gui.screen = (1920, 1080);
    let work = user::work_area(&ctx.shared.borrow().gui);
    let owner = owner_at(&ctx, &mut memory, (1500, 720, 400, 300));
    let dialog = item_dialog(&ctx, &mut memory, owner, true);
    assert_eq!(place(&ctx, dialog), (960, work.bottom - 540, 960, 540));
    assert_laid_out(&ctx, dialog, "in the corner");

    ctx.shared.borrow_mut().gui.screen = (640, 480);
    let work = user::work_area(&ctx.shared.borrow().gui);
    let dialog = item_dialog(&ctx, &mut memory, 0, true);
    assert_eq!(place(&ctx, dialog), (0, 0, 625, work.height()));
}

/// An Explorer-style dialog of GetOpenFileName / GetSaveFileName keeps
/// its own size and comes up at its owner's client corner (the screen's
/// without an owner), not in the middle of the screen; pulled back into
/// the work area from an owner in the corner (4 above its bottom); a
/// template's rows make it taller where it is.
#[test]
fn an_explorer_style_dialog_comes_up_at_its_owners_client_corner() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ctx.shared.borrow_mut().gui.screen = (1920, 1080);
    let work = user::work_area(&ctx.shared.borrow().gui);
    // (OFN_ENABLEHOOK, here with no hook: without it the dialog is the
    // item dialog, #2346.)
    let request = Request { wide: true, file: "C:\\Dokumenty\\".into(), flags: OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY, ..Request::default() };
    let (plain, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let (x, y, w, h) = place(&ctx, plain);
    assert_eq!((x, y), (0, 0), "no owner: the screen's corner");
    assert_eq!((client(&ctx, plain), (w, h)), ((555, 385), (571, 424)), "Windows' size");

    let owner = owner_at(&ctx, &mut memory, (700, 320, 1200, 700));
    let corner = user::client_screen_origin(&ctx.shared.borrow().gui, owner);
    let (dialog, _) = open(&ctx, &mut memory, &Request { owner, ..request.clone() }, owner).unwrap();
    assert_eq!(place(&ctx, dialog), (corner.0, corner.1, w, h));
    // An owner the program did not name (the active window stands in
    // for it while the dialog is up) does not place it.
    let (dialog, _) = open(&ctx, &mut memory, &request, owner).unwrap();
    assert_eq!(place(&ctx, dialog), (0, 0, w, h));

    let small = owner_at(&ctx, &mut memory, (60, 80, 300, 200));
    let corner = user::client_screen_origin(&ctx.shared.borrow().gui, small);
    let (dialog, _) = open(&ctx, &mut memory, &Request { owner: small, ..request.clone() }, small).unwrap();
    assert_eq!(place(&ctx, dialog), (corner.0, corner.1, w, h), "an owner smaller than the dialog");

    let far = owner_at(&ctx, &mut memory, (1700, 880, 200, 150));
    let (dialog, _) = open(&ctx, &mut memory, &Request { owner: far, ..request.clone() }, far).unwrap();
    assert_eq!(place(&ctx, dialog), (work.right - w, work.bottom - 4 - h, w, h), "pulled back into the work area");
}

/// What Inkscape's Save As does (GetSaveFileNameW with a hook, not the
/// item dialog): at WM_INITDIALOG it measures a row as the distance
/// from File name (cmb13) to the types (cmb1), makes the file dialog
/// that much taller and a pixel wider, and puts a row of its own below
/// the types. Windows has cmb13 there and no edt1; without cmb13 the row
/// was the types' place on the screen and the dialog as tall as the
/// screen. The standard controls stay where they were, the dialog where
/// it was, and the Read only box is not in the row's way.
#[test]
fn a_hook_that_measures_a_row_by_cmb13_makes_the_dialog_a_row_taller() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().gui.screen = (1024, 700);
        let mut memory = Memory::new(ptr);
        let owner = owner_at(&ctx, &mut memory, (0, 0, 1024, 660));
        let corner = user::client_screen_origin(&ctx.shared.borrow().gui, owner);
        let flags = OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_EXPLORER | OFN_ENABLESIZING;
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 1, owner);
        // (OFN_ENABLEHOOK with no hook yet: the Explorer-style dialog
        // as it is, #2346.)
        set_flags(&mut memory, flags | OFN_ENABLEHOOK);
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        let (plain, _) = open(&ctx, &mut memory, &request, owner).unwrap();
        let (_, _, plain_w, plain_h) = place(&ctx, plain);
        let plain_types = place(&ctx, controls::dialog_item_of(&ctx, plain, TYPE_ID));

        set_flags(&mut memory, flags | OFN_ENABLEHOOK);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let row = std::rc::Rc::new(std::cell::Cell::new(0));
        {
            let (ctx, row) = (ctx.clone(), row.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, _lparam]| {
                if msg == user::WM_INITDIALOG {
                    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                    let (types, name) = (controls::dialog_item_of(&ctx, parent, TYPE_ID), controls::dialog_item_of(&ctx, parent, FILE_COMBO_ID));
                    assert_ne!(name, 0, "File name is cmb13");
                    assert_eq!(controls::dialog_item_of(&ctx, parent, FILE_EDIT_ID), 0, "and there is no edt1");
                    let (types, name) = {
                        let shared = ctx.shared.borrow();
                        (user::window_screen_origin(&shared.gui, types), user::window_screen_origin(&shared.gui, name))
                    };
                    row.set(types.1 - name.1);
                    let (x, y, w, h) = place(&ctx, parent);
                    user::set_window_pos(&ctx, memory, parent, 0, x, y, w + 1, h + row.get(), SWP_NOZORDER | SWP_NOACTIVATE);
                }
                0
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        let (dialog, _) = open(&ctx, &mut memory, &request, owner).unwrap();
        // (Windows: "the row is 28; MoveWindow to 572x452",
        // testdata/filedlg2253-windows.txt.)
        assert_eq!(row.get(), 28, "a row of the dialog: File name's top to the types'");
        assert_eq!(place(&ctx, dialog), (corner.0, corner.1, plain_w + 1, plain_h + 28), "ptr {ptr}: a row taller, where it was");
        assert_eq!((plain_w + 1, plain_h + 28), (572, 452), "as on Windows");
        let types = place(&ctx, controls::dialog_item_of(&ctx, dialog, TYPE_ID));
        assert_eq!(types, plain_types, "the standard controls stay");
        assert_eq!(types, (195, 356, 246, 21), "the types' box is a row high, not its list");
        // The row below the types is free: nothing of the dialog's shows there.
        let (_, ch) = client(&ctx, dialog);
        assert!(types.1 + 28 + types.3 <= ch, "room for the program's row");
        let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
        assert!(check != 0 && !ctx.shared.borrow().gui.window(check).unwrap().visible, "Read only is there, not shown");
        // Sized later, the controls follow from the grown size.
        let (x, y, w, h) = place(&ctx, dialog);
        user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 50, SWP_NOZORDER | SWP_NOACTIVATE);
        let moved = place(&ctx, controls::dialog_item_of(&ctx, dialog, TYPE_ID));
        assert_eq!(moved, (types.0, types.1 + 50, types.2 + 100, types.3), "ptr {ptr}");
    }
}

/// "Open as read-only" is shown in an Open dialog unless
/// OFN_HIDEREADONLY, with a row of its own; an Explorer-style Save As
/// has the box but never shows it and has no row for it.
#[test]
fn save_as_never_shows_the_read_only_box() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { wide: true, file: "C:\\Dokumenty\\".into(), flags: OFN_EXPLORER | OFN_ENABLEHOOK | OFN_READONLY, ..Request::default() };
    let shown = |dialog: u32| {
        let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
        (check != 0, ctx.shared.borrow().gui.window(check).is_some_and(|w| w.visible))
    };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    assert_eq!((shown(dialog), client(&ctx, dialog)), ((true, true), (555, 382)), "Open");
    let (dialog, _) = open(&ctx, &mut memory, &Request { save: true, ..request.clone() }, 0).unwrap();
    assert_eq!((shown(dialog), client(&ctx, dialog)), ((true, false), (555, 385)), "Save As");
    accept_named(&ctx, &mut memory, dialog);
    let (dialog, _) = open(&ctx, &mut memory, &Request { save: true, flags: OFN_EXPLORER | OFN_ENABLEHOOK | OFN_SHOWHELP, ..request.clone() }, 0).unwrap();
    assert_eq!((shown(dialog), client(&ctx, dialog)), ((true, false), (555, 385)), "Save As with Help: Help's row");
}

/// Save As's hidden box still carries OFN_READONLY through.
fn accept_named(ctx: &ApiContext, memory: &mut Memory, dialog: u32) {
    set_file_name(ctx, dialog, "nowy.txt");
    accept(ctx, memory, dialog);
    assert!(finish(ctx, dialog).unwrap().read_only, "OFN_READONLY comes back as it was given");
}

/// File name is cmb13 in an Explorer-style dialog (a hook's
/// CDM_SETCONTROLTEXT and CDM_HIDECONTROL of edt1 reach it) and edt1 in
/// an old-style one.
#[test]
fn file_name_is_cmb13_in_an_explorer_style_dialog_and_edt1_in_an_old_one() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { wide: true, file: "C:\\Dokumenty\\".into(), flags: OFN_EXPLORER, ..Request::default() };
    let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
    // cmb13 is a ComboBoxEx32, File name the edit control inside it.
    let combo = controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID);
    let class_and_parent = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.class.clone(), w.parent)).unwrap();
    assert_eq!(class_and_parent(combo), ("ComboBoxEx32".to_string(), dialog));
    // (The ComboBoxEx32 holds a ComboBox, and that the Edit, #2343.)
    let inner = controls::combo_ex_inner_of(&ctx, combo);
    assert_eq!(class_and_parent(inner), ("ComboBox".to_string(), combo));
    assert_eq!(class_and_parent(edit), ("Edit".to_string(), inner));
    // (CBEM_GETEDITCONTROL: what a program asks cmb13 for.)
    assert_eq!(user::send(&ctx, &mut memory, combo, 0x0407, 0, 0), edit);
    assert_eq!((controls::dialog_item_of(&ctx, dialog, FILE_EDIT_ID), name_edit(&ctx, dialog)), (0, edit));
    memory.write_bytes(0x4_8000, &"wynik.txt\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    for id in [FILE_EDIT_ID, FILE_COMBO_ID] {
        set_file_name(&ctx, dialog, "");
        assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_SETCONTROLTEXT, id, 0x4_8000), Some(1));
        assert_eq!(file_name(&ctx, dialog), "wynik.txt", "id {id:#x}");
    }
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_HIDECONTROL, FILE_EDIT_ID, 0), Some(1));
    assert!(!ctx.shared.borrow().gui.window(combo).unwrap().visible);

    let old = Request { flags: OFN_ENABLEHOOK, ..request };
    let (dialog, edit) = open(&ctx, &mut memory, &old, 0).unwrap();
    assert_eq!(controls::dialog_item_of(&ctx, dialog, FILE_EDIT_ID), edit);
    assert_eq!(controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID), 0);
}
