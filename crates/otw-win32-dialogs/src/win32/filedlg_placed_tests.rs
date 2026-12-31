//! Tests of the item dialogs' kept places and least sizes (#2315) with
//! the dialogs themselves: what `filedlg_place_tests` replays from
//! Windows' lines (`testdata/filedlg2315-windows.txt`) reaches the
//! window, the registry and the next program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;
use crate::win32::security::{Sid, Token};

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

fn hear(_: &ApiContext, _: &mut dyn GuestMemory, _: u32, _: u32, _: &Event<'_>) -> u32 {
    0
}

fn owner_at(ctx: &ApiContext, memory: &mut Memory, (x, y, width, height): (i32, i32, i32, i32)) -> u32 {
    user::create_window(
        ctx,
        memory,
        CreateParams { class: "#32770".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, width, height, ..CreateParams::default() },
    )
}

/// An item dialog of a program with `owner`, under `client` (a GUID
/// given to SetClientGuid, or none): its window, not closed.
fn item_dialog(ctx: &ApiContext, memory: &mut Memory, owner: u32, save: bool, client: Option<[u8; 16]>) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, OFN_EXPLORER | OFN_HIDEREADONLY);
    View::new(memory, &OPENFILENAME, OFN).set(memory, 1, owner);
    listen_as(ctx, OFN, hear, 7, ItemAsk { client, ..ItemAsk::default() });
    let request = read_request(ctx, memory, OFN, save, true);
    open(ctx, memory, &request, owner).unwrap().0
}

/// The user closes it (cancelled) where it is.
fn close(ctx: &ApiContext, memory: &mut Memory, dialog: u32) {
    assert!(finish(ctx, dialog).is_none());
    user::destroy_window(ctx, memory, dialog);
}

/// Show an item dialog, see where it comes up, put it at `to` (if any)
/// and close it.
fn round(ctx: &ApiContext, memory: &mut Memory, owner: u32, save: bool, client: Option<[u8; 16]>, to: Option<(i32, i32, i32, i32)>) -> (i32, i32, i32, i32) {
    let dialog = item_dialog(ctx, memory, owner, save, client);
    let shown = place(ctx, dialog);
    if let Some((x, y, w, h)) = to {
        user::set_window_pos(ctx, memory, dialog, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        assert_eq!(place(ctx, dialog), (x, y, w, h));
    }
    close(ctx, memory, dialog);
    shown
}

/// The rounds seq-1 to seq-9 of the measurement with OTW's dialogs, for
/// 32- and 64-bit programs: the first one at its owner's client corner
/// at 625 x 480; where it was put when it was closed (cancelled) the
/// next Save As and Open come up; a client GUID has a place of its own,
/// a new GUID none; without an owner the place is kept, with another
/// owner the size only.
#[test]
fn an_item_dialog_is_where_the_last_one_was_closed() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut memory = Memory::new(ptr);
        let owner = owner_at(&ctx, &mut memory, (20, 10, 874, 648));
        let corner = user::client_screen_origin(&ctx.shared.borrow().gui, owner);
        let (one, two) = (Some([1; 16]), Some([2; 16]));
        let first = (corner.0, corner.1, 625, 480);
        assert_eq!(round(&ctx, &mut memory, owner, true, None, Some((10, 10, 700, 500))), first, "seq-1");
        assert_eq!(round(&ctx, &mut memory, owner, true, None, None), (10, 10, 700, 500), "seq-2");
        assert_eq!(round(&ctx, &mut memory, owner, false, None, None), (10, 10, 700, 500), "seq-3: Open after Save As");
        assert_eq!(round(&ctx, &mut memory, owner, true, one, Some((200, 150, 640, 480))), first, "seq-4: a GUID's first");
        assert_eq!(round(&ctx, &mut memory, owner, true, one, None), (200, 150, 640, 480), "seq-5");
        assert_eq!(round(&ctx, &mut memory, owner, true, two, None), first, "seq-6: another GUID");
        assert_eq!(round(&ctx, &mut memory, owner, true, None, None), (10, 10, 700, 500), "seq-7");
        assert_eq!(round(&ctx, &mut memory, 0, true, None, None), (10, 10, 700, 500), "seq-8: no owner");
        let other = owner_at(&ctx, &mut memory, (300, 100, 600, 500));
        let others = user::client_screen_origin(&ctx.shared.borrow().gui, other);
        assert_eq!(round(&ctx, &mut memory, other, true, None, None), (others.0, others.1, 700, 500), "another owner: the size only");
        // The first owner again: its corner; and a Save As closed low
        // leaves Open's place alone.
        assert_eq!(round(&ctx, &mut memory, owner, true, None, Some((40, 60, 640, 300))), (corner.0, corner.1, 700, 500));
        assert_eq!(round(&ctx, &mut memory, 0, false, None, None), (others.0, others.1, 700, 500), "Open: the last high one");
        assert_eq!(round(&ctx, &mut memory, 0, true, None, None), (40, 60, 640, 300), "Save As: its own");
    }
}

/// The place is the user's and the program's, and still there when the
/// program is started again: another program and another user get a
/// first dialog.
#[test]
fn a_kept_place_outlives_the_program_and_is_one_users() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let user = |ctx: &ApiContext, name: &str, rid: u32| {
        ctx.shared.borrow_mut().token = Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), false, &format!("C:\\Users\\{name}"), false);
    };
    user(&ctx, "Alice", 1000);
    ctx.shared.borrow_mut().program_path = b"C:\\Apps\\Edit.exe".to_vec();
    let first = round(&ctx, &mut memory, 0, true, None, Some((120, 90, 800, 420)));
    assert_eq!((first.0, first.1), (0, 0));

    // The program started again (a process of its own, the same drive).
    let again = started_again(&ctx);
    user(&again, "Alice", 1000);
    again.shared.borrow_mut().program_path = b"D:\\Other\\EDIT.EXE".to_vec();
    let mut memory = Memory::new(4);
    assert_eq!(round(&again, &mut memory, 0, false, None, None), (120, 90, 800, 420), "the file name, wherever it is");
    again.shared.borrow_mut().program_path = b"C:\\Apps\\Write.exe".to_vec();
    assert_eq!(round(&again, &mut memory, 0, true, None, None), first, "another program");
    again.shared.borrow_mut().program_path = b"C:\\Apps\\Edit.exe".to_vec();
    user(&again, "Bob", 1001);
    assert_eq!(round(&again, &mut memory, 0, true, None, None), first, "another user");
    user(&again, "Alice", 1000);
    assert_eq!(round(&again, &mut memory, 0, true, None, None), (120, 90, 800, 420));
}

/// A second process on the test's drive (the registry is the drive's).
fn started_again(first: &ApiContext) -> ApiContext {
    let ctx = ApiContext { procs: first.procs.clone(), builtin: first.builtin.clone(), ..ApiContext::default() };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
    ctx
}

/// WM_GETMINMAXINFO: a Save As is 625 x 182 at least, an Open 625 x 306,
/// neither larger than the work area (seq-1: sized to 100 x 100 it is
/// 625 x 182); at 125 % a DPI aware program's are scaled. An
/// Explorer-style dialog that can be sized is never smaller than it came
/// up; one that cannot answers nothing.
#[test]
fn a_file_dialog_is_sized_no_smaller_than_windows_lets_it() {
    for (ptr, dpi) in [(4, 96), (8, 96), (8, 120)] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().gui.screen = (1920, 1080);
        if dpi != 96 {
            crate::win32::dpi::set_system_dpi(dpi);
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_aware();
        }
        let mut memory = Memory::new(ptr);
        let work = user::work_area(&ctx.shared.borrow().gui);
        for (save, least) in [(true, (625, 182)), (false, (625, 306))] {
            let least = (crate::win32::dpi::scale(least.0, dpi), crate::win32::dpi::scale(least.1, dpi));
            let dialog = item_dialog(&ctx, &mut memory, 0, save, None);
            let info = user::min_max_info(&ctx, &mut memory, dialog).unwrap();
            assert_eq!((info.min_track, info.max_track), (least, (work.width(), work.height())), "ptr {ptr} dpi {dpi} save {save}");
            user::set_window_pos(&ctx, &mut memory, dialog, 0, 10, 10, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
            assert_eq!(place(&ctx, dialog), (10, 10, least.0, least.1), "ptr {ptr} dpi {dpi} save {save}: sized to 100 x 100");
            user::set_window_pos(&ctx, &mut memory, dialog, 0, 0, 0, 5000, 5000, SWP_NOZORDER | SWP_NOACTIVATE);
            assert_eq!(place(&ctx, dialog), (0, 0, work.width(), work.height()), "no larger than the work area");
            close(&ctx, &mut memory, dialog);
        }
        crate::win32::dpi::set_system_dpi(96);

        for sizing in [OFN_ENABLESIZING, 0] {
            ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | sizing);
            View::new(&mut memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let request = read_request(&ctx, &mut memory, OFN, true, true);
            let dialog = open(&ctx, &mut memory, &request, 0).unwrap().0;
            let (_, _, w, h) = place(&ctx, dialog);
            let info = user::min_max_info(&ctx, &mut memory, dialog).unwrap();
            if sizing != 0 {
                assert_eq!(info.min_track, (w, h), "an Explorer-style dialog's least size is the one it came up with");
                user::set_window_pos(&ctx, &mut memory, dialog, 0, 0, 0, 100, 100, SWP_NOZORDER | SWP_NOACTIVATE);
                assert_eq!(place(&ctx, dialog), (0, 0, w, h));
            } else {
                assert_ne!(info.min_track, (w, h), "a dialog that cannot be sized says nothing");
            }
            // A sizable Explorer-style dialog comes up where the last
            // one closed; one that cannot be sized as itself (#2360,
            // `filedlg_sized`).
            user::set_window_pos(&ctx, &mut memory, dialog, 0, 50, 60, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            finish(&ctx, dialog);
            user::destroy_window(&ctx, &mut memory, dialog);
            let dialog = open(&ctx, &mut memory, &request, 0).unwrap().0;
            assert_eq!(place(&ctx, dialog), if sizing != 0 { (50, 60, w, h) } else { (0, 0, w, h) });
            finish(&ctx, dialog);
            user::destroy_window(&ctx, &mut memory, dialog);
        }
    }
}
