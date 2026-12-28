//! What an Explorer-style hook sees of the dialog's place as it comes up
//! (#2471): at WM_INITDIALOG and CDN_INITDONE the first place and the
//! dialog's own size, the place and size an earlier one left only after
//! (`scripts/windows-oracle/fdplace2464.c`, run 52302020467).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

type Bounds = (i32, i32, i32, i32);

/// What the hook heard: WM_INITDIALOG (0) or a CDN_* code, and the file
/// dialog's place then.
type Heard = std::rc::Rc<std::cell::RefCell<Vec<(u32, Bounds)>>>;

/// A hook that notes the dialog's place at each step and moves it to
/// (300, 200) at the step `move_at`.
fn watch(ctx: &ApiContext, memory: &mut Memory, move_at: Option<u32>) -> Heard {
    let heard = Heard::default();
    let (ctx, seen) = (ctx.clone(), heard.clone());
    memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
        let step = match msg {
            user::WM_INITDIALOG => 0,
            // (NMHDR.code, after hwndFrom and idFrom.)
            0x4E => memory.read_u32(lparam + 2 * memory.ptr).unwrap(),
            _ => return 0,
        };
        let dialog = ctx.shared.borrow().gui.window(hwnd).unwrap().parent;
        seen.borrow_mut().push((step, place(&ctx, dialog)));
        if move_at == Some(step) {
            user::set_window_pos(&ctx, memory, dialog, 0, 300, 200, 0, 0, 0x1 | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        0
    }));
    heard
}

fn hooked(ctx: &ApiContext, memory: &mut Memory, sizing: u32, owner: u32) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY | sizing);
    let view = View::new(memory, &OPENFILENAME, OFN);
    view.set(memory, 1, owner);
    view.set(memory, 18, HOOK);
    let request = read_request(ctx, memory, OFN, false, true);
    open(ctx, memory, &request, owner).unwrap().0
}

fn shut(ctx: &ApiContext, memory: &mut Memory, dialog: u32) {
    finish(ctx, dialog);
    user::destroy_window(ctx, memory, dialog);
}

fn owner(ctx: &ApiContext, memory: &mut Memory, (x, y, width, height): Bounds) -> u32 {
    user::create_window(ctx, memory, CreateParams { class: "#32770".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, width, height, ..CreateParams::default() })
}

/// The first place at WM_INITDIALOG and CDN_INITDONE, the kept one from
/// CDN_FOLDERCHANGE on; a hook that moves the dialog at WM_INITDIALOG
/// keeps its place (nothing kept applying), and a kept place replaces a
/// move made at CDN_INITDONE.
#[test]
fn a_hook_sees_the_first_place_until_the_dialog_is_done() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        let by = owner(&ctx, &mut memory, (120, 70, 500, 400));
        let corner = user::client_screen_origin(&ctx.shared.borrow().gui, by);

        watch(&ctx, &mut memory, None);
        let dialog = hooked(&ctx, &mut memory, OFN_ENABLESIZING, by);
        let (x, y, w, h) = place(&ctx, dialog);
        let first = (x, y, w, h);
        assert_eq!((x, y), corner, "ptr {ptr}: nothing kept yet");
        let kept = (10, 10, w + 100, h + 50);
        user::set_window_pos(&ctx, &mut memory, dialog, 0, kept.0, kept.1, kept.2, kept.3, SWP_NOZORDER | SWP_NOACTIVATE);
        shut(&ctx, &mut memory, dialog);

        let heard = watch(&ctx, &mut memory, None);
        let dialog = hooked(&ctx, &mut memory, OFN_ENABLESIZING, by);
        let steps = [(0, first), (CDN_INITDONE, first), (CDN_FOLDERCHANGE, kept), (CDN_SELCHANGE, kept)];
        assert_eq!(heard.borrow()[..4], steps, "ptr {ptr}");
        assert_eq!(place(&ctx, dialog), kept, "ptr {ptr}");
        shut(&ctx, &mut memory, dialog);

        watch(&ctx, &mut memory, Some(CDN_INITDONE));
        let dialog = hooked(&ctx, &mut memory, OFN_ENABLESIZING, by);
        assert_eq!(place(&ctx, dialog), kept, "ptr {ptr}: the kept place comes after CDN_INITDONE");
        shut(&ctx, &mut memory, dialog);

        // (One that cannot be sized takes no kept place.)
        for step in [0, CDN_INITDONE] {
            watch(&ctx, &mut memory, Some(step));
            let dialog = hooked(&ctx, &mut memory, 0, by);
            assert_eq!(place(&ctx, dialog), (300, 200, w, h), "ptr {ptr}: moved at step {step:#x}");
            shut(&ctx, &mut memory, dialog);
        }
    }
}

/// A dialog that grew after its first place (a template's room) is pulled
/// back into the work area; one that was moved meanwhile stays.
#[test]
fn a_dialog_that_grew_stays_in_the_work_area() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let by = owner(&ctx, &mut memory, (900, 600, 100, 100));
    let dialog = owner(&ctx, &mut memory, (0, 0, 400, 300));
    let first = filedlg_place::settle_first(&ctx, &mut memory, dialog, by);
    let work = user::work_area(&ctx.shared.borrow().gui);
    assert_eq!(first, Some((work.right - 400, work.bottom - 4 - 300)));
    user::set_window_pos(&ctx, &mut memory, dialog, 0, 0, 0, 400, 380, 0x2 | SWP_NOZORDER | SWP_NOACTIVATE);
    filedlg_place::settle_grown(&ctx, &mut memory, dialog, by, first);
    assert_eq!(place(&ctx, dialog), (work.right - 400, work.bottom - 4 - 380, 400, 380));
    user::set_window_pos(&ctx, &mut memory, dialog, 0, 30, 40, 400, 380, SWP_NOZORDER | SWP_NOACTIVATE);
    filedlg_place::settle_grown(&ctx, &mut memory, dialog, by, first);
    assert_eq!(place(&ctx, dialog), (30, 40, 400, 380));
}
