//! OTW's own progress window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── A progress window ────────────────────────────────────────────────────

/// A modeless window that shows how a long piece of work done inside one
/// call goes: a line of text, a detail line under it, a progress bar and a
/// Cancel button (Windows Installer's progress dialog: #482, where
/// LibreOffice's install took minutes after the user agreed to it with
/// nothing on the screen, and looked hung).
#[derive(Debug)]
pub struct ProgressWindow {
    pub dialog: u32,
    pub detail: u32,
    pub bar: u32,
}

/// The detail line's and the bar's control ids.
const PROGRESS_DETAIL: u32 = 0x101;
const PROGRESS_BAR: u32 = 0x102;

impl ProgressWindow {
    /// Put the window up, centred; None without a screen (headless).
    pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, caption: &str, text: &str) -> Option<Self> {
        if !user::interactive(ctx, memory) {
            return None;
        }
        let style = user::WS_POPUP | user::WS_CAPTION | user::WS_DLGFRAME | WS_VISIBLE;
        let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
        let (client_w, client_h) = (400, 130);
        let (w, h) = (client_w + l + r, client_h + t + b);
        let (sw, sh) = ctx.shared.borrow().gui.screen;
        let dialog = user::create_window(
            ctx,
            memory,
            CreateParams {
                ex_style: user::WS_EX_DLGMODALFRAME,
                class: "#32770".into(),
                // (Its text whole: a product's name in Polish, #714.)
                title: wide_title(&caption.encode_utf16().collect::<Vec<_>>()).0,
                title_wide: wide_title(&caption.encode_utf16().collect::<Vec<_>>()).1,
                style,
                x: ((sw - w) / 2).max(0),
                y: ((sh - h) / 2).max(0),
                width: w,
                height: h,
                ..CreateParams::default()
            },
        );
        if dialog == 0 {
            return None;
        }
        // Its buttons end it as a message box's do (Cancel: IDCANCEL).
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
            window.props.push(("otw_msgbox".into(), 1));
        }
        let child = |memory: &mut dyn GuestMemory, class: &str, title: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32| {
            let (title, title_wide) = wide_title(&title.encode_utf16().collect::<Vec<_>>());
            user::create_window(
                ctx,
                memory,
                CreateParams { class: class.into(), title, title_wide, style: WS_CHILD | WS_VISIBLE | style, x, y, width, height, parent: dialog, menu: id, ..CreateParams::default() },
            )
        };
        child(memory, "Static", text, 0, (16, 14, client_w - 32, 16), 0xFFFF);
        let detail = child(memory, "Static", "", 0x80, (16, 36, client_w - 32, 16), PROGRESS_DETAIL);
        let bar = child(memory, "msctls_progress32", "", 0, (16, 60, client_w - 32, 18), PROGRESS_BAR);
        child(memory, "Button", "Cancel", WS_TABSTOP, (client_w - 16 - 75, client_h - 23 - 12, 75, 23), 2);
        progress_proc(ctx, memory, bar, 0x0406, 0, 1000); // PBM_SETRANGE32: per mille
        use_shell_font(ctx, dialog);
        show_window(ctx, memory, dialog, 5);
        let window = ProgressWindow { dialog, detail, bar };
        window.pump(ctx, memory);
        Some(window)
    }

    /// Show `detail` and `permille` done; the window's messages are
    /// handled (it is drawn, it can be moved). Whether the user cancelled.
    pub fn update(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, detail: &str, permille: u32) -> bool {
        let changed = ctx.shared.borrow_mut().gui.window_mut(self.detail).map(|w| {
            let changed = w.title != detail;
            w.title = detail.to_string();
            changed
        });
        if changed == Some(true) {
            redraw(ctx, self.detail);
        }
        progress_proc(ctx, memory, self.bar, 0x0402, permille.min(1000), 0); // PBM_SETPOS
        redraw(ctx, self.bar);
        self.pump(ctx, memory);
        self.cancelled(ctx)
    }

    /// Whether Cancel was pressed (or the window closed).
    pub fn cancelled(&self, ctx: &ApiContext) -> bool {
        ctx.shared.borrow().gui.window(self.dialog).is_none_or(|w| w.dlg_result.is_some())
    }

    /// The messages waiting, handled; none waited for.
    fn pump(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        for _ in 0..64 {
            let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, false) else { break };
            if message.message == user::WM_QUIT {
                user::post(ctx, 0, user::WM_QUIT, message.wparam, 0);
                break;
            }
            dialog_loop_message(ctx, memory, self.dialog, message);
        }
    }

    /// Take the window down.
    pub fn close(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        if is_window(ctx, self.dialog) {
            user::destroy_window(ctx, memory, self.dialog);
        }
    }
}
