//! A program's message box moved by its caption (#2295): a window with
//! WS_CAPTION moves on Windows whether or not it is modal, its owner
//! disabled under it. The press goes the way the box's own modal loop
//! takes it: the raw input fetched as WM_NCLBUTTONDOWN, dispatched to the
//! dialog's procedure, DefWindowProc's move loop following the pointer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::win32::RawInput;

/// A program on the desktop: input comes from a host, of which there is
/// no more than what the test queued.
struct OnDesktop {
    memory: Sparse,
    waits: u32,
}

impl GuestMemory for OnDesktop {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        self.waits += 1;
        assert!(self.waits < 200, "waited for input that will not come");
    }
}

fn context() -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx
}

/// The box's modal loop for as long as it has something to take.
fn run_loop(ctx: &ApiContext, memory: &mut OnDesktop, dialog: u32) {
    for _ in 0..64 {
        let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, false) else {
            break;
        };
        dialog_loop_message(ctx, memory, dialog, message);
    }
}

#[test]
fn a_message_box_dragged_by_its_caption_moves_by_the_pointers_delta() {
    // (With an owner, disabled while the box is up as `run_modal` leaves
    // it, and MessageBox(NULL, ...): no owner.)
    for owner in [0x10u32, 0] {
        let ctx = context();
        let mut memory = OnDesktop { memory: Sparse::default(), waits: 0 };
        if owner != 0 {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: owner, visible: true, disabled: true, x: 200, y: 150, width: 500, height: 400, style: 0x00CF_0000, title: "w".into(), ..Default::default() });
        }
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let (dialog, ok) = make_message_box(&ctx, &mut memory, (owner, owner), &units("Cannot find the file."), &units("Box"), 0x10, true, &[(1, b"OK")]).unwrap();
        show_window(&ctx, &mut memory, dialog, 5);
        set_focus(&ctx, &mut memory, ok);
        run_loop(&ctx, &mut memory, dialog);
        let start = user::window_screen_rect(&ctx.shared.borrow().gui, dialog);
        let style = ctx.shared.borrow().gui.window(dialog).unwrap().style;
        assert_eq!(style & user::WS_CAPTION, user::WS_CAPTION, "it has a caption");
        // On the caption's text.
        let press = (start.left + 40, start.top + 12);
        let hit = user::nc_hit_test(ctx.shared.borrow().gui.window(dialog).unwrap(), press.0 - start.left, press.1 - start.top);
        assert_eq!(hit, user::HTCAPTION, "owner {owner:#x}");
        for event in [
            RawInput::Button { x: press.0, y: press.1, button: 0, down: true },
            RawInput::Move { x: press.0 + 30, y: press.1 + 20 },
            RawInput::Move { x: press.0 + 90, y: press.1 - 40 },
            RawInput::Button { x: press.0 + 90, y: press.1 - 40, button: 0, down: false },
        ] {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        run_loop(&ctx, &mut memory, dialog);
        let moved = user::window_screen_rect(&ctx.shared.borrow().gui, dialog);
        assert_eq!((moved.left - start.left, moved.top - start.top), (90, -40), "owner {owner:#x}: by as far as the pointer went");
        assert_eq!((moved.width(), moved.height()), (start.width(), start.height()));
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "still up");
        // Its button went with it, and Enter still ends the box.
        let button = user::window_screen_rect(&ctx.shared.borrow().gui, ok);
        assert!(button.left > moved.left && button.bottom < moved.bottom, "{button:?} in {moved:?}");
        let enter = GuestMessage { hwnd: ok, message: WM_KEYDOWN, wparam: 0x0D, lparam: 0 };
        assert!(is_dialog_message(&ctx, &mut memory, dialog, enter));
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1), "IDOK");
    }
}
