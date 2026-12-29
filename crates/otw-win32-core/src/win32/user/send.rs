//! Messaging: window procedures called, messages sent, posted, across threads and broadcast.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;

// ── Messaging ────────────────────────────────────────────────────────────

/// Call a window procedure. Rust-backed procedures are dispatched directly;
/// everything else runs as guest code.
pub fn call_wndproc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if proc_va == 0 {
        return 0;
    }
    if let Some(name) = ctx.procs.get(&proc_va).cloned() {
        let args = [hwnd, msg, wparam, lparam];
        return builtin_proc(ctx, memory, &name, &args);
    }
    crate::win32::unicode::call_proc(ctx, memory, proc_va, hwnd, msg, wparam, lparam).unwrap_or(0)
}

/// WM_PRINT / WM_PRINTCLIENT (`flags`: PRF_*) to a built-in control: it
/// paints itself, then its client area is copied into `target`. Without
/// PRF_CHILDREN its children are left out, as a control answering
/// WM_PRINTCLIENT(PRF_CLIENT) paints only itself (#780): it paints its
/// whole client area, under its children too, that picture is taken and
/// the screen put back, its children's pixels and what was left to paint
/// untouched, and the picture drawn into `target`. A transparent toolbar
/// in a rebar asks this of the rebar while it paints (its DC on the same
/// surface), and got its own old pixels back before.
pub fn print_client(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, hwnd: u32, target: u32, flags: u32) {
    print(ctx, memory, name, hwnd, target, flags, false);
}

/// WM_PAINT with a DC in wParam (`target`) to a built-in control that
/// paints into it (#1925, `paint1925.c`: [`paint_dc`]'s `Into`): the
/// picture WM_PRINTCLIENT(PRF_CLIENT) gives (on Windows the same, pixel
/// for pixel), the window's update region and its pixels on the screen
/// left as they were, validated or not. The Delphi VCL paints a
/// double-buffered control so: BeginPaint on it, WM_PAINT with its memory
/// DC, then that DC copied to the window. A hidden one draws nothing (as
/// Windows' hidden drop-down list).
pub fn paint_into(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, hwnd: u32, target: u32) {
    if !is_visible_chain(&ctx.shared.borrow().gui, hwnd) {
        return;
    }
    print(ctx, memory, name, hwnd, target, 0, true);
}

/// What a built-in control (its procedure `name`, its window `class`)
/// does with WM_PAINT given a DC in wParam, as Windows' do (#1925,
/// `paint1925.c`, run 51588562362: Server 2025 and 2022, x86 and x64,
/// common controls 5 and 6 alike).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintDc {
    /// Paints into the DC and leaves the window alone ([`paint_into`]).
    Into,
    /// The same, by its own procedure (the edit, the status bar, the
    /// trackbar, the list box).
    Own,
    /// Ignores the DC: paints the window as a plain WM_PAINT, which
    /// validates it (SysLink, ComboBoxEx32, RichEdit20W).
    Window,
    /// Draws nothing, anywhere, and leaves the window invalid
    /// (RICHEDIT50W).
    Nothing,
}

pub fn paint_dc(name: &str, class: &str) -> PaintDc {
    match name {
        "OTW_ButtonProc" | "OTW_StaticProc" | "OTW_ComboBoxProc" | "OTW_ScrollBarProc" | "OTW_ListViewProc" | "OTW_TreeViewProc" | "OTW_HeaderProc" | "OTW_TabProc" | "OTW_ToolbarProc"
        | "OTW_RebarProc" | "OTW_ProgressProc" | "OTW_UpDownProc" | "OTW_MonthCalProc" | "OTW_DateTimeProc" => PaintDc::Into,
        "OTW_RichEditProc" if class.eq_ignore_ascii_case("RICHEDIT50W") => PaintDc::Nothing,
        "OTW_SysLinkProc" | "OTW_ComboBoxExProc" | "OTW_RichEditProc" => PaintDc::Window,
        // (The edit, the status bar, the trackbar, the list box (#1957);
        // and what was not measured, as it was.)
        _ => PaintDc::Own,
    }
}

fn print(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, hwnd: u32, target: u32, flags: u32, keep: bool) {
    const PRF_CHILDREN: u32 = 0x10;
    let Some((width, height)) = ctx.shared.borrow().gui.window(hwnd).map(client_size) else { return };
    let call = |memory: &mut dyn GuestMemory, dll: &str, function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &crate::kernel::pe::ImportName::ByName(function.into()), args, 0)
            .map(|o| o.value)
            .unwrap_or(0)
    };
    let copy = |memory: &mut dyn GuestMemory| {
        let dc = call(memory, "USER32.dll", "GetDC", &[hwnd]);
        if dc != 0 {
            call(memory, "GDI32.dll", "BitBlt", &[target, 0, 0, width as u32, height as u32, dc, 0, 0, 0x00CC_0020]);
            call(memory, "USER32.dll", "ReleaseDC", &[hwnd, dc]);
        }
    };
    // (`keep`: WM_PAINT with a DC, the window always put back.)
    let with_children = !keep
        && (flags & PRF_CHILDREN != 0 || {
            let shared = ctx.shared.borrow();
            !children(&shared.gui, hwnd).iter().any(|&c| shared.gui.window(c).is_some_and(|w| w.visible))
        });
    let saved = if with_children { None } else { Painted::save(ctx, hwnd) };
    let Some(saved) = saved else {
        if keep {
            return;
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            invalidate(&mut shared.gui, hwnd, None, true, false);
        }
        builtin_proc(ctx, memory, name, &[hwnd, WM_PAINT, 0, 0]);
        copy(memory);
        return;
    };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.style &= !WS_CLIPCHILDREN;
        window.update = Region::from_rect(Rect::new(0, 0, width, height));
        window.erase = true;
    }
    builtin_proc(ctx, memory, name, &[hwnd, WM_PAINT, 0, 0]);
    let picture = saved.picture(ctx, width, height);
    saved.restore(ctx, hwnd);
    crate::win32::gdi::draw_frame(ctx, memory, target, width, height, &picture);
}

/// What a control's own painting for WM_PRINTCLIENT changes, kept to be
/// put back: its style, what is left to paint, and the pixels of its
/// client area on its top-level window's surface.
struct Painted {
    style: u32,
    update: Region,
    erase: bool,
    top: u32,
    /// The client area's origin on the surface, and the part of it
    /// there.
    origin: (i32, i32),
    area: Rect,
    pixels: Vec<u32>,
}

impl Painted {
    pub(super) fn save(ctx: &ApiContext, hwnd: u32) -> Option<Self> {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let (top, ox, oy, _) = dc_geometry(&shared.gui, hwnd, true)?;
        let window = shared.gui.window(hwnd)?;
        let (w, h) = client_size(window);
        let (style, update, erase) = (window.style, window.update.clone(), window.erase);
        ensure_surface(shared, top);
        let surface = shared.gdi.surfaces.get(&top)?;
        let area = Rect::sized(ox, oy, w, h).intersect(&surface.bounds());
        let area = if area.is_empty() { Rect::new(0, 0, 0, 0) } else { area };
        let mut pixels = Vec::with_capacity((area.width().max(0) * area.height().max(0)) as usize);
        for y in area.top..area.bottom {
            let row = (y * surface.width) as usize;
            pixels.extend_from_slice(&surface.pixels[row + area.left as usize..row + area.right as usize]);
        }
        Some(Self { style, update, erase, top, origin: (ox, oy), area, pixels })
    }

    /// The client area (`width` x `height`) as painted now: the face
    /// where it is off the surface.
    pub(super) fn picture(&self, ctx: &ApiContext, width: i32, height: i32) -> Vec<u32> {
        let mut picture = vec![sys_color(15); (width.max(0) * height.max(0)) as usize];
        let shared = ctx.shared.borrow();
        let Some(surface) = shared.gdi.surfaces.get(&self.top) else { return picture };
        for y in self.area.top..self.area.bottom.min(surface.height) {
            for x in self.area.left..self.area.right.min(surface.width) {
                let (cx, cy) = (x - self.origin.0, y - self.origin.1);
                if cx < width && cy < height {
                    picture[(cy * width + cx) as usize] = surface.pixels[(y * surface.width + x) as usize] & 0xFF_FFFF;
                }
            }
        }
        picture
    }

    pub(super) fn restore(self, ctx: &ApiContext, hwnd: u32) {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.style = self.style;
            window.update = self.update;
            window.erase = self.erase;
        }
        if let Some(surface) = shared.gdi.surfaces.get_mut(&self.top) {
            if surface.bounds().intersect(&self.area) == self.area {
                let width = self.area.width().max(0) as usize;
                for (n, y) in (self.area.top..self.area.bottom).enumerate() {
                    let row = (y * surface.width + self.area.left) as usize;
                    surface.pixels[row..row + width].copy_from_slice(&self.pixels[n * width..(n + 1) * width]);
                }
            }
        }
        shared.gui.mark_dirty();
    }
}

pub(super) fn builtin_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> u32 {
    let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    // WM_PRINT / WM_PRINTCLIENT to a built-in control: paint it, then copy
    // its client area into the caller's DC (double-buffered painting).
    if matches!(msg, 0x0317 | 0x0318)
        && name.starts_with("OTW_")
        && !matches!(name, "OTW_SubclassProc" | "OTW_MenuProc" | "OTW_StatusProc")
        && (msg == 0x0318 || lparam & 0x4 != 0)
    {
        print_client(ctx, memory, name, hwnd, wparam, lparam);
        return 0;
    }
    // WM_PAINT with a DC in wParam to a built-in control: as Windows'
    // control of its class does (#1925).
    if msg == WM_PAINT && wparam != 0 && name.starts_with("OTW_") {
        let class = ctx.shared.borrow().gui.window(hwnd).map(|w| w.class.clone()).unwrap_or_default();
        match paint_dc(name, &class) {
            PaintDc::Into => {
                paint_into(ctx, memory, name, hwnd, wparam);
                return 0;
            }
            PaintDc::Nothing => return 0,
            PaintDc::Window => return builtin_proc(ctx, memory, name, &[hwnd, WM_PAINT, 0, lparam]),
            PaintDc::Own => {}
        }
    }
    // The leaves' window classes (the common controls').
    if let Some(value) = crate::win32::dlls::registry::window_proc(ctx, &mut *memory, name, hwnd, msg, wparam, lparam) {
        return value;
    }
    match name {
        "DefWindowProcA" => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        // (#1057.)
        "DefMDIChildProcA" => super::mdi::child_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "DefFrameProcA" => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "DefDlgProcA" => {
            crate::win32::controls::def_dlg_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        "OTW_MenuProc" => crate::win32::menu::menu_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ComboBoxExProc" => crate::win32::controls::combo_ex_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ProgressProc" => crate::win32::controls::progress_proc(ctx, memory, hwnd, msg, wparam, lparam),
        // Tooltips: tools are accepted and never shown.
        "OTW_TooltipProc" => match msg {
            0x0404 | 0x0432 => 1,     // TTM_ADDTOOLA/W
            0x0400..=0x04FF => 0,     // the other TTM_* messages
            _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        },
        "OTW_MDIClientProc" => super::mdi::client_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ConsoleProc" => crate::win32::console::host::window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_OleClipboardProc" => crate::win32::clipboard::ole_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_AppProc" => crate::win32::apps::window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        other => {
            crate::win32::controls::control_proc(ctx, memory, other, hwnd, msg, wparam, lparam)
        }
    }
}

pub const WM_DISPLAYCHANGE: u32 = 0x007E;
/// How many values wsprintfA reads after its format.
pub(super) const WSPRINTF_VALUES: usize = 16;

/// The host changed the screen's size to `width` x `height`: the program
/// sees the new size at once (GetSystemMetrics, the work area), and each
/// top-level window is told when its thread next looks for messages.
pub fn screen_changed(gui: &mut GuiState, width: i32, height: i32) {
    // (Its view of it: logical for a DPI-unaware program, #1771.)
    let before = gui.screen;
    if crate::win32::virtualized::set_host_screen(gui, (width, height)) == before {
        return;
    }
    screen_changed_session(gui);
    // (Their threads hear of it when they next look for messages: woken
    // for it, #2319.)
    gui.arrived();
    gui.display_pending = gui.windows.iter().filter(|w| w.parent == 0 && w.style & WS_CHILD == 0).map(|w| w.hwnd).collect();
    gui.mark_dirty();
}

/// Tell this thread's top-level windows the screen changed (as Windows
/// broadcasts it): maximized windows fill the new work area, then every
/// one gets WM_DISPLAYCHANGE (bits a pixel; the width and height).
pub(super) fn display_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().gui.display_pending.is_empty() {
        return;
    }
    let thread = memory.current_thread();
    let (mine, screen) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let mut mine = Vec::new();
        let pending = std::mem::take(&mut gui.display_pending);
        for hwnd in pending {
            if owned_by(gui, hwnd, thread) {
                mine.push(hwnd);
            } else if gui.window(hwnd).is_some() {
                gui.display_pending.push(hwnd);
            }
        }
        (mine, gui.screen)
    };
    let (sw, sh) = screen;
    for hwnd in mine {
        let maximized = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.maximized && !w.minimized).map(|w| w.metrics.frame_width(w.style, 0));
        if let Some(frame) = maximized {
            let work = work_area(&ctx.shared.borrow().gui);
            set_window_pos(ctx, memory, hwnd, 0, work.left - frame, work.top - frame, work.width() + 2 * frame, work.height() + 2 * frame, 0x0004 | 0x0010 | 0x0020);
        }
        send(ctx, memory, hwnd, WM_DISPLAYCHANGE, crate::win32::adapter::BITS, make_long(sw, sh));
    }
}

/// Synchronously send a message to a window.
pub fn send(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if hwnd == 0xFFFF {
        let tops: Vec<u32> = {
            let shared = ctx.shared.borrow();
            shared
                .gui
                .windows
                .iter()
                .filter(|w| w.parent == 0 || w.style & WS_CHILD == 0)
                .map(|w| w.hwnd)
                .collect()
        };
        for top in tops {
            send(ctx, memory, top, msg, wparam, lparam);
        }
        return 1;
    }
    deliver(ctx, memory, hwnd, msg, wparam, lparam, true)
}

/// A message to `hwnd`'s procedure: sent (`sent`: SendMessage, with the
/// WH_CALLWNDPROC(RET) hooks, #793) or dispatched from the queue.
pub(super) fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32, sent: bool) -> u32 {
    let (proc_va, hooks, foreign) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        // (Another thread's message being delivered: this send is it.)
        let foreign = gui.foreign_send != 0 && gui.foreign_send == memory.current_thread();
        if foreign {
            gui.foreign_send = 0;
        }
        (gui.wndproc_for(hwnd), sent && gui.hooks.iter().any(|h| matches!(h.kind, WH_CALLWNDPROC | WH_CALLWNDPROCRET)), foreign)
    };
    if std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!("[msg] send {hwnd:#x} {msg:#06x} w={wparam:#x} l={lparam:#x} proc={proc_va:x?}");
    }
    let Some(proc_va) = proc_va else { return 0 };
    if hooks {
        return send_hooked(ctx, memory, foreign, hwnd, msg, wparam, lparam, |memory| call_wndproc(ctx, memory, proc_va, hwnd, msg, wparam, lparam));
    }
    call_wndproc(ctx, memory, proc_va, hwnd, msg, wparam, lparam)
}

pub fn post(ctx: &ApiContext, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
    // What was posted to this process before it (a hot key, another
    // process's message) comes before it (#2438, hotkey2438.c).
    crate::win32::xmsg::take(ctx);
    ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage {
        hwnd,
        message: msg,
        wparam,
        lparam,
    });
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
}

/// The wake-up key of a thread waiting for the answer to a message it sent
/// to another thread (above every user-mode address, so no condition
/// variable of the program's own has it).
pub(super) fn sent_wake_key(thread: u32) -> u32 {
    0xFFFF_0000 | (thread & 0xFFFF)
}

/// SendMessageTimeout's flags.
pub const SMTO_BLOCK: u32 = 0x0001;
pub const SMTO_ABORTIFHUNG: u32 = 0x0002;
pub const SMTO_NOTIMEOUTIFNOTHUNG: u32 = 0x0008;
pub const SMTO_ERRORONEXIT: u32 = 0x0020;

/// InSendMessageEx's flags.
pub const ISMEX_SEND: u32 = 0x1;
pub const ISMEX_NOTIFY: u32 = 0x2;
pub const ISMEX_CALLBACK: u32 = 0x4;
pub const ISMEX_REPLIED: u32 = 0x8;

pub(super) const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
pub(super) const ERROR_TIMEOUT: u32 = 1460;

/// How a message sent to a window of another thread ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossed {
    /// The window's thread carried it out (or answered it with
    /// ReplyMessage): the result, whole.
    Answered(u64),
    /// SendMessageTimeout gave up, with this last error (None: left as it
    /// was).
    GaveUp(Option<u32>),
    /// The thread came off the CPU: the call is made again when it is
    /// back, and finds its message on its way.
    Again,
}

/// SendMessageA/W to a window of another thread: as on Windows, the window
/// procedure runs on the window's own thread, when its message loop next
/// looks for messages, while the sender waits. None when the window is the
/// caller's own (or any thread's): the caller delivers it at once.
pub fn send_across_threads(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    wide: bool,
    args: &[u32],
) -> Option<u32> {
    Some(match cross(ctx, memory, wide, args, None)? {
        // (A 64-bit procedure's result goes back whole.)
        Crossed::Answered(whole) => crate::win32::x64::give_back(ctx, whole),
        Crossed::GaveUp(_) | Crossed::Again => 0,
    })
}

/// SendMessageTimeoutA/W(window, message, wParam, lParam, flags, ms,
/// &result) to a window of another thread (#846), as measured on Windows
/// (scripts/windows-oracle/sendmsg.c, testdata/sendmsg-windows.txt): the
/// window's thread carries it out, never the sender; after `ms` (0: no
/// limit) the sender has 0 and ERROR_TIMEOUT, and the message is taken
/// back if the window's thread had not begun it (begun, it goes on, its
/// result dropped). SMTO_ABORTIFHUNG: 0 at once, the last error as it was,
/// for a thread that is not responding as the message is sent.
/// SMTO_NOTIMEOUTIFNOTHUNG: no limit while the thread responds.
/// SMTO_BLOCK: what other threads send to the sender waits meanwhile.
/// SMTO_ERRORONEXIT: 0 and ERROR_INVALID_WINDOW_HANDLE, not 1 with a
/// result of 0, when the window or its thread goes while the sender waits.
/// `*result` is 0 whenever the call fails. None when the window is the
/// caller's own: the caller delivers it at once.
pub fn send_timeout_across_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> Option<u32> {
    let crossed = cross(ctx, memory, wide, &args[..4], Some((args[4], args[5])))?;
    let (value, result) = match crossed {
        Crossed::Answered(whole) => (1, whole),
        Crossed::GaveUp(error) => {
            if let Some(error) = error {
                ctx.shared.borrow_mut().last_error = error;
            }
            (0, 0)
        }
        Crossed::Again => return Some(0),
    };
    write_send_result(memory, args[6], result);
    Some(value)
}

/// SendMessageTimeout's `*lpdwResult`, a DWORD_PTR: all eight bytes of a
/// 64-bit program's (#839).
pub fn write_send_result(memory: &mut dyn GuestMemory, at: u32, result: u64) {
    write_send_result_at(memory, u64::from(at), result);
}

/// `write_send_result` at a whole address: a 64-bit program's may be
/// above 4 GiB (#2028).
pub fn write_send_result_at(memory: &mut dyn GuestMemory, at: u64, result: u64) {
    use crate::win32::GuestMemoryAt;
    if at == 0 {
        return;
    }
    if memory.ptr_size() == 8 {
        let _ = memory.write_bytes_at(at, &result.to_le_bytes());
    } else {
        let _ = memory.write_u32_at(at, result as u32);
    }
}

/// EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE: the messages whose window
/// procedure gets two DWORDs of the system's (4 bytes apart, wParam and
/// lParam) whatever the sender gave, when SendMessageTimeout sends them or
/// they go to a window of another thread (SendMessage too); SendMessage to
/// a window of the sender's own thread gives the sender's as they are
/// (edit1606.c rounds h1608 and i1678, runs 51331665017 and 51378763830,
/// #1608, #1678).
pub fn gets_two_dwords(message: u32) -> bool {
    matches!(message, 0x00B0 | 0x0140 | 0x00E3)
}

/// `deliver(wParam, lParam)` with two DWORDs of the system's for the
/// sender's `wparam` and `lparam` ([`gets_two_dwords`]); what the
/// procedure wrote there reaches those of the sender's that are not NULL
/// (the others are left), when `wanted` still says so after it returned
/// (not: the sender stopped waiting). The procedure's result.
pub fn through_two_dwords(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    (wparam, lparam): (u32, u32),
    deliver: impl FnOnce(&mut dyn GuestMemory, u32, u32) -> u32,
    wanted: impl FnOnce() -> bool,
) -> u32 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(8).filter(|&at| at != 0) else {
        return deliver(memory, wparam, lparam);
    };
    let _ = memory.write_bytes(at, &[0; 8]);
    let result = deliver(memory, at, at + 4);
    if wanted() {
        for (to, from) in [(wparam, at), (lparam, at + 4)] {
            if let (true, Some(value)) = (to != 0, memory.read_u32(from)) {
                let _ = memory.write_u32(to, value);
            }
        }
    }
    ctx.shared.borrow_mut().heap.free(at);
    result
}

/// SendNotifyMessageA/W to a window of another thread (#847): the window's
/// thread carries it out when it next looks for messages, and nobody
/// waits for it. Whether it went that way (not: the caller's own window,
/// which gets it at once).
pub fn notify_across_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> bool {
    let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    let me = memory.current_thread();
    let Some(owner) = other_thread_of(ctx, hwnd, me) else { return false };
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    {
        let mut shared = ctx.shared.borrow_mut();
        let since = shared.ticks();
        shared.gui.next_sent += 1;
        let id = shared.gui.next_sent;
        shared.gui.sent.push(crate::win32::SentMessage { id, from: me, to: owner, hwnd, message, wparam, lparam, wide, whole: (whole_w, whole_l, 0), since, notify: true, ..Default::default() });
    }
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
    true
}

/// The thread of `hwnd` when it is another one than `me` that still runs:
/// the thread a message for the window is sent across to.
pub(super) fn other_thread_of(ctx: &ApiContext, hwnd: u32, me: u32) -> Option<u32> {
    let owner = {
        let shared = ctx.shared.borrow();
        if hwnd == 0xFFFF {
            return None;
        }
        shared.gui.window(hwnd).map(|w| w.thread).unwrap_or(0)
    };
    (owner != 0 && owner != me && !crate::win32::sync::thread_ended(ctx, owner)).then_some(owner)
}

/// The sender takes its message `id` away (its time is up, or the
/// window's thread is gone): one not begun is not delivered; one being
/// carried out goes on, told that nobody waits (ISMEX_REPLIED).
fn take_back(ctx: &ApiContext, id: u64) {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    gui.sent.retain(|s| s.id != id);
    for receiving in gui.receiving.iter_mut().filter(|r| r.id == id) {
        receiving.flags |= ISMEX_REPLIED;
    }
}

/// A message to a window of another thread, waited for: SendMessage
/// (`limit` None) or SendMessageTimeout (its flags and milliseconds).
fn cross(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], limit: Option<(u32, u32)>) -> Option<Crossed> {
    let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    let me = memory.current_thread();
    let mine = |s: &crate::win32::SentMessage| s.from == me && s.hwnd == hwnd && s.message == message && s.callback.is_none() && !s.notify;
    let owner = match other_thread_of(ctx, hwnd, me) {
        Some(owner) => owner,
        // The call made again for a message on its way, its window or
        // the window's thread gone meanwhile.
        None => ctx.shared.borrow().gui.sent.iter().find(|s| mine(s)).map(|s| s.to)?,
    };
    let (flags, timeout) = limit.unwrap_or((0, 0));
    // A 64-bit program's parameters, whole: the window's thread hands them
    // to the procedure, long after this call's own arguments are gone.
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    let hung = |ctx: &ApiContext| crate::win32::procs::own_window_hung(ctx, owner);
    loop {
        // SMTO_ERRORONEXIT: the window went with the message not begun
        // (before a thread answers 0 for the window that is no more).
        if flags & SMTO_ERRORONEXIT != 0 && !is_window(ctx, hwnd) {
            let unbegun = ctx.shared.borrow().gui.sent.iter().find(|s| mine(s) && !s.taken && s.result.is_none()).map(|s| s.id);
            if let Some(id) = unbegun {
                take_back(ctx, id);
                return Some(Crossed::GaveUp(Some(ERROR_INVALID_WINDOW_HANDLE)));
            }
        }
        // Messages other threads send to this one's windows meanwhile
        // (not with SMTO_BLOCK).
        if flags & SMTO_BLOCK == 0 {
            deliver_sent(ctx, memory);
        }
        // The call is made again after the thread came off the CPU: its
        // message is already on its way.
        let entry = ctx.shared.borrow().gui.sent.iter().find(|s| mine(s)).copied();
        let Some(entry) = entry else {
            if limit.is_some() && flags & SMTO_ABORTIFHUNG != 0 && hung(ctx) {
                return Some(Crossed::GaveUp(None));
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let since = shared.ticks();
                shared.gui.next_sent += 1;
                let id = shared.gui.next_sent;
                shared.gui.sent.push(crate::win32::SentMessage { id, from: me, to: owner, hwnd, message, wparam, lparam, wide, whole: (whole_w, whole_l, 0), since, ..Default::default() });
            }
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            continue;
        };
        let waited = ctx.shared.borrow().ticks().saturating_sub(entry.since);
        if let Some(result) = entry.result {
            ctx.shared.borrow_mut().gui.sent.retain(|s| s.id != entry.id);
            // (Windows leaves ERROR_TIMEOUT behind when the answer came
            // after the time SMTO_NOTIMEOUTIFNOTHUNG let pass.)
            if timeout != 0 && waited >= u64::from(timeout) && flags & SMTO_NOTIMEOUTIFNOTHUNG != 0 {
                ctx.shared.borrow_mut().last_error = ERROR_TIMEOUT;
            }
            return Some(Crossed::Answered(if entry.whole.2 as u32 == result { entry.whole.2 } else { u64::from(result) }));
        }
        // The window's thread is gone, or the window with its message
        // not begun: nothing is left to wait for.
        let gone = crate::win32::sync::thread_ended(ctx, owner) || (!entry.taken && !is_window(ctx, hwnd));
        if gone {
            take_back(ctx, entry.id);
            return Some(if flags & SMTO_ERRORONEXIT != 0 { Crossed::GaveUp(Some(ERROR_INVALID_WINDOW_HANDLE)) } else { Crossed::Answered(0) });
        }
        // SendMessage waits for good, as Windows does (#858: sendmsg.c's
        // 7 s for a thread that did not look for 7 s); the procedure
        // never runs on the sender's thread.
        if limit.is_some() && timeout != 0 && waited >= u64::from(timeout) && (flags & SMTO_NOTIMEOUTIFNOTHUNG == 0 || hung(ctx)) {
            take_back(ctx, entry.id);
            return Some(Crossed::GaveUp(Some(ERROR_TIMEOUT)));
        }
        // The process is ending (ended from outside while its thread
        // waits here, #858): no wait holds from now on, so the call gives
        // way instead of going round for good with the process's lock.
        if memory.stopping() {
            take_back(ctx, entry.id);
            return Some(Crossed::Answered(0));
        }
        let nap = if limit.is_some() && timeout != 0 { u64::from(timeout).saturating_sub(waited).clamp(1, 20) as u32 } else { 20 };
        if crate::win32::sync::nap(ctx, memory, sent_wake_key(me), nap) == crate::win32::sync::Nap::OffCpu {
            return Some(Crossed::Again);
        }
    }
}

/// InSendMessageEx: how the message this thread is carrying out came from
/// another thread or process (#847), as measured on Windows (sendmsg.c):
/// ISMEX_SEND (SendMessage, SendMessageTimeout), ISMEX_NOTIFY
/// (SendNotifyMessage) or ISMEX_CALLBACK (SendMessageCallback), with
/// ISMEX_REPLIED once the sender has its result (ReplyMessage) or stopped
/// waiting; 0 (ISMEX_NOSEND) otherwise. What the procedure sends to its
/// own thread's windows, and the posted messages it dispatches meanwhile,
/// see the same answer.
pub fn in_send_message_ex(ctx: &ApiContext, thread: u32) -> u32 {
    let receiving = ctx.shared.borrow().gui.receiving.iter().rev().find(|r| r.thread == thread).copied();
    match receiving {
        // Another process's sender that stopped waiting (#857).
        Some(r) if r.remote != 0 && r.flags & (ISMEX_REPLIED | ISMEX_NOTIFY) == 0 && crate::win32::xmsg::sender_gave_up(r.remote) => r.flags | ISMEX_REPLIED,
        Some(r) => r.flags,
        None => 0,
    }
}

/// ReplyMessage(result) (#847): the thread that sent the message this one
/// is carrying out has `result` now, and goes on, while the procedure
/// does too (its own return value is then dropped). TRUE for a message of
/// another thread or process answered so; FALSE for one answered already
/// (or whose sender stopped waiting) and outside any such message. A
/// SendNotifyMessage one has nobody to answer: TRUE each time, as Windows
/// says.
pub fn reply_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u64) -> u32 {
    let me = memory.current_thread();
    let (receiving, sender) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let Some(receiving) = gui.receiving.iter_mut().rev().find(|r| r.thread == me) else { return 0 };
        if receiving.flags & ISMEX_NOTIFY != 0 {
            return 1;
        }
        if receiving.flags & ISMEX_REPLIED != 0 {
            return 0;
        }
        // Another process's sender stopped waiting (#857).
        if receiving.remote != 0 && crate::win32::xmsg::sender_gave_up(receiving.remote) {
            return 0;
        }
        receiving.flags |= ISMEX_REPLIED;
        let receiving = *receiving;
        let slot = gui.sent.iter_mut().find(|s| s.id == receiving.id && receiving.remote == 0);
        let sender = slot.map(|slot| {
            slot.result = Some(result as u32);
            slot.whole.2 = result;
            (slot.from, slot.callback.is_some())
        });
        (receiving, sender)
    };
    if receiving.remote != 0 {
        crate::win32::xmsg::reply_now(ctx, receiving.remote, result);
    }
    if let Some((from, callback)) = sender {
        crate::win32::sync::wake(ctx, sent_wake_key(from), true);
        if callback {
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
        }
    }
    1
}

/// Deliver the messages other threads sent to this thread's windows, and
/// hand each sender its result. Returns whether any was delivered.
pub fn deliver_sent(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    // The low-level hooks other threads' (and processes') input waits
    // for, called as a sent message is (#803).
    let mut delivered = crate::win32::llhook::serve(ctx, memory);
    // The frame sizes another process SET (#1583), before what it sent.
    refit_if_told(ctx, memory);
    // What other processes sent this one's windows.
    crate::win32::xmsg::take(ctx);
    loop {
        if crate::win32::sync::leaving(memory) {
            // (The others wait for windows that go with the thread.)
            return delivered;
        }
        let entry = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let Some(index) = (0..gui.sent.len()).find(|&i| {
                let s = gui.sent[i];
                !s.taken && gui.window(s.hwnd).is_none_or(|w| w.thread == me)
            }) else {
                return delivered;
            };
            let entry = if gui.sent[index].remote != 0 {
                gui.sent.remove(index)
            } else {
                gui.sent[index].taken = true;
                gui.sent[index]
            };
            // What InSendMessageEx tells the procedure, and ReplyMessage
            // answers (#847).
            let flags = if entry.notify {
                ISMEX_NOTIFY
            } else if entry.callback.is_some() {
                ISMEX_CALLBACK
            } else {
                ISMEX_SEND
            };
            gui.receiving.push(crate::win32::Receiving { thread: me, id: if entry.remote != 0 { 0 } else { entry.id }, remote: entry.remote, flags });
            entry
        };
        let done = |ctx: &ApiContext| {
            let receiving = &mut ctx.shared.borrow_mut().gui.receiving;
            if let Some(index) = receiving.iter().rposition(|r| r.thread == me && r.remote == entry.remote && (entry.remote != 0 || r.id == entry.id)) {
                receiving.remove(index);
            }
        };
        if entry.remote != 0 {
            // Its sender gave up on it before it was begun (#846).
            if crate::win32::xmsg::given_up(ctx, entry.remote) {
                done(ctx);
                continue;
            }
            // From another process: its data copied in, its answer sent back.
            let arrived = crate::win32::xmsg::Arrived { hwnd: entry.hwnd, message: entry.message, wparam: entry.wparam, lparam: entry.lparam, wide: entry.wide };
            crate::win32::xmsg::deliver(ctx, memory, entry.remote, arrived, &mut |ctx, memory, wide, message, wparam, lparam| {
                if !is_window(ctx, entry.hwnd) {
                    // (A window that went with the message waiting: its
                    // sender is told that nothing answers, #857.)
                    return if crate::win32::dragdrop::is_drag_message(message) { Some(u64::from(crate::win32::dragdrop::NO_TARGET)) } else { None };
                }
                // A drag over this program's window (another program's
                // DoDragDrop, the shell's files): its drop target runs.
                if crate::win32::dragdrop::is_drag_message(message) {
                    return Some(u64::from(crate::win32::dragdrop::serve(ctx, memory, entry.hwnd, message, wparam, lparam)));
                }
                let name = if wide { "SendMessageW" } else { "SendMessageA" };
                let args = [entry.hwnd, message, wparam, lparam];
                ctx.shared.borrow_mut().gui.foreign_send = me;
                // (A 64-bit sender's wParam and lParam whole; each unless
                // it now points to what was copied in, or the message is
                // one asked first, LB_GETTEXTLEN's. #857, #1537)
                let whole_w = if wparam == entry.wparam { entry.whole.0 } else { u64::from(wparam) };
                let whole_l = if lparam == entry.lparam && message == entry.message { entry.whole.1 } else { u64::from(lparam) };
                let relayed = [u64::from(entry.hwnd), u64::from(message), whole_w, whole_l];
                let result = crate::win32::x64::with_whole(ctx, &relayed, || {
                    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &args, 0).map(|o| o.value).unwrap_or(0)
                });
                ctx.shared.borrow_mut().gui.foreign_send = 0;
                if crate::win32::sync::leaving(memory) {
                    // (The thread ended in there, #2655: nothing answers.)
                    return None;
                }
                Some(if ctx.shared.borrow().x64 { crate::win32::x64::result_whole(ctx, result) } else { u64::from(result) })
            });
            done(ctx);
            delivered = true;
            continue;
        }
        let result = if is_window(ctx, entry.hwnd) {
            let name = if entry.wide { "SendMessageW" } else { "SendMessageA" };
            ctx.shared.borrow_mut().gui.foreign_send = me;
            // (As the sender's call in progress would relay them: a 64-bit
            // program's parameters reach the procedure and the hooks whole.)
            let deliver = |memory: &mut dyn GuestMemory, wparam: u32, lparam: u32| {
                let args = [entry.hwnd, entry.message, wparam, lparam];
                let whole = if (wparam, lparam) == (entry.wparam, entry.lparam) { (entry.whole.0, entry.whole.1) } else { (u64::from(wparam), u64::from(lparam)) };
                let relayed = [u64::from(entry.hwnd), u64::from(entry.message), whole.0, whole.1];
                crate::win32::x64::with_whole(ctx, &relayed, || {
                    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &args, 0).map(|o| o.value).unwrap_or(0)
                })
            };
            // EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE from another
            // thread, by SendMessage or SendMessageTimeout: two DWORDs of
            // the system's, the sender's (when it still waits) filled from
            // them (edit1606.c round i1678, run 51378763830, #1678).
            let result = if gets_two_dwords(entry.message) && !entry.notify && entry.callback.is_none() {
                let waits = || ctx.shared.borrow().gui.sent.iter().any(|s| s.id == entry.id && s.remote == 0 && s.result.is_none());
                through_two_dwords(ctx, memory, (entry.wparam, entry.lparam), &deliver, waits)
            } else {
                deliver(memory, entry.wparam, entry.lparam)
            };
            ctx.shared.borrow_mut().gui.foreign_send = 0;
            if crate::win32::sync::leaving(memory) {
                // The thread ended in there (#2655): its end lets the
                // sender go (`thread_ended`), not an answer of 0 now.
                return true;
            }
            result
        } else {
            0
        };
        // What a 64-bit procedure answered, whole.
        let whole = if ctx.shared.borrow().x64 { crate::win32::x64::result_whole(ctx, result) } else { u64::from(result) };
        done(ctx);
        // Its parent's thread ended (#856): WM_NCDESTROY was all it got.
        if entry.destroys {
            destroy_window_record(ctx, entry.hwnd);
        }
        // The sender has the procedure's result, unless ReplyMessage gave
        // it one already (#847), nobody waits for one (SendNotifyMessage)
        // or the sender took its message back (#846).
        let waiting = {
            let mut shared = ctx.shared.borrow_mut();
            let sent = &mut shared.gui.sent;
            match sent.iter().position(|s| s.id == entry.id && s.remote == 0) {
                Some(index) if sent[index].notify => {
                    sent.remove(index);
                    false
                }
                Some(index) => {
                    if sent[index].result.is_none() {
                        sent[index].result = Some(result);
                        sent[index].whole.2 = whole;
                    }
                    true
                }
                None => false,
            }
        };
        if waiting {
            crate::win32::sync::wake(ctx, sent_wake_key(entry.from), true);
            if entry.callback.is_some() {
                // The sender is called back when it next looks for messages.
                crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            }
        }
        delivered = true;
    }
}

/// HWND_BROADCAST.
pub(super) const HWND_BROADCAST: u32 = 0xFFFF;

/// SendMessageCallback(hwnd, msg, wParam, lParam, callback, data) (#309):
/// the message is sent without waiting for it, and `callback(hwnd, msg,
/// data, result)` is called with its result. As on Windows, a window of the
/// caller's own thread gets it at once and the callback follows at once; a
/// window of another thread gets it when that thread next looks for
/// messages, and the caller is called back when it next does
/// (GetMessage, PeekMessage). (HWND_BROADCAST: `broadcast`, a call back
/// for each window.)
pub fn send_message_callback(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> u32 {
    let (hwnd, message, wparam, lparam, callback) = (args[0], args[1], args[2], args[3], args[4]);
    // A 64-bit program's data, whole (#283).
    let data = crate::win32::x64::whole_arg(ctx, args, 5);
    let targets: Vec<u32> = if is_window(ctx, hwnd) {
        vec![hwnd]
    } else if let Some(sent) = crate::win32::xmsg::other_process(ctx, hwnd).and_then(|pid| crate::win32::xmsg::send_callback(ctx, memory, pid, wide, [hwnd, message, wparam, lparam])) {
        // Another process's window (#857): its thread carries the message
        // out (ISMEX_CALLBACK there), and the callback gets the result
        // when this thread next looks for messages (`send_callbacks`).
        let mut shared = ctx.shared.borrow_mut();
        let since = shared.ticks();
        shared.gui.next_sent += 1;
        let id = shared.gui.next_sent;
        let from = memory.current_thread();
        shared.gui.sent.push(crate::win32::SentMessage { id, from, to: 0, hwnd, message, wparam, lparam, wide, taken: true, since, remote: sent, callback: Some((callback, data)), ..Default::default() });
        return 1;
    } else {
        ctx.shared.borrow_mut().last_error = 1400; // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    };
    let me = memory.current_thread();
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    for target in targets {
        let owner = ctx.shared.borrow().gui.window(target).map_or(0, |w| w.thread);
        if owner != 0 && owner != me && !crate::win32::sync::thread_ended(ctx, owner) {
            let mut shared = ctx.shared.borrow_mut();
            let since = shared.ticks();
            shared.gui.next_sent += 1;
            let id = shared.gui.next_sent;
            shared.gui.sent.push(crate::win32::SentMessage {
                id,
                notify: false,
                to: owner,
                from: me,
                hwnd: target,
                message,
                wparam,
                lparam,
                wide,
                taken: false,
                result: None,
                whole: (whole_w, whole_l, 0),
                since,
                remote: 0,
                callback: Some((callback, data)),
                destroys: false,
            });
            drop(shared);
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            continue;
        }
        let name = if wide { "SendMessageW" } else { "SendMessageA" };
        let result = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &[target, message, wparam, lparam], 0)
            .map_or(0, |o| o.value);
        let result = crate::win32::x64::result_whole(ctx, result);
        call_send_callback(memory, callback, target, message, data, result);
    }
    1
}

/// HWND_BROADCAST, or (HWND)-1, which Windows takes for it (#871).
pub fn is_broadcast(hwnd: u32) -> bool {
    hwnd == HWND_BROADCAST || hwnd == u32::MAX
}

/// This process's windows a broadcast reaches (#871), the topmost first,
/// as measured on Windows (scripts/windows-oracle/sendmsg.c `broadcast`,
/// testdata/sendmsg-broadcast-windows.txt): every top-level window, shown
/// or not, enabled or not, the popups other windows own too; no child
/// window and no message-only one. A posted broadcast (`posted`) passes
/// over the windows another window owns.
pub fn broadcast_windows(gui: &GuiState, posted: bool) -> Vec<u32> {
    gui.windows.iter().rev().filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.owner != HWND_MESSAGE && !(posted && w.owner != 0)).map(|w| w.hwnd).collect()
}

/// Every window a sent broadcast of this process goes to, with its
/// process (0: this one): the other processes' it may reach, the newest
/// first, then its own, the topmost first.
fn broadcast_targets(ctx: &ApiContext) -> std::collections::VecDeque<(u32, u32)> {
    let me = ctx.shared.borrow().pid;
    let mut targets: std::collections::VecDeque<(u32, u32)> = crate::win32::xmsg::broadcast_reach(me).into_iter().collect();
    targets.extend(broadcast_windows(&ctx.shared.borrow().gui, false).into_iter().map(|hwnd| (hwnd, 0)));
    targets
}

/// A program's SendMessage, SendMessageTimeout, SendNotifyMessage or
/// SendMessageCallback to HWND_BROADCAST (#871), as measured on Windows
/// (sendmsg.c `broadcast`): the message goes to every top-level window
/// (`broadcast_windows`), each one's procedure run by the window's own
/// thread, once.
///
/// - SendMessage waits for one window after another, however long each
///   takes (also one whose thread is not responding), and returns 1.
/// - SendMessageTimeout gives each window the time limit and the flags
///   anew (seven windows of a thread that does not look for 300 ms each:
///   2.1 s; with SMTO_ABORTIFHUNG a thread that is not responding costs
///   nothing); a window that did not answer in time does not get the
///   message later. It returns 1 whatever the windows did; `*lpdwResult`
///   is what the last window answered (0 when that one did not).
/// - SendNotifyMessage and SendMessageCallback do not wait: the calling
///   thread's own windows get the message before the call returns (the
///   callback too), the others when their threads next look; the callback
///   is called once for each window that answered.
///
/// All four leave a last error of 0. (PostMessage to HWND_BROADCAST goes
/// through the queues, to the windows no window owns, and leaves the last
/// error alone: the call's own handler and `xmsg::post`.) None: not such
/// a call.
pub fn broadcast(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<crate::win32::ApiOutcome> {
    let (call, count) = match name {
        "SendMessageA" | "SendMessageW" => (0, 4),
        "SendMessageTimeoutA" | "SendMessageTimeoutW" => (1, 7),
        "SendNotifyMessageA" | "SendNotifyMessageW" => (2, 4),
        "SendMessageCallbackA" | "SendMessageCallbackW" => (3, 6),
        _ => return None,
    };
    if args.len() < count || !is_broadcast(args[0]) {
        return None;
    }
    // A setup program that registered a font says so (#2445).
    crate::win32::fonts::installed::program_broadcast(ctx, args[1]);
    let wide = name.ends_with('W');
    let done = match call {
        0 => broadcast_waited(ctx, memory, wide, &args[..4], None).is_some(),
        1 => match broadcast_waited(ctx, memory, wide, &args[..4], Some((args[4], args[5]))) {
            Some(result) => {
                write_send_result(memory, args[6], result);
                true
            }
            None => false,
        },
        2 => {
            broadcast_unwaited(ctx, memory, wide, &args[..4], None);
            true
        }
        _ => {
            broadcast_unwaited(ctx, memory, wide, &args[..4], Some((args[4], args[5])));
            true
        }
    };
    // (Not done: the thread came off the CPU, and makes the call again.)
    if done {
        ctx.shared.borrow_mut().last_error = 0;
    }
    Some(crate::win32::ApiOutcome::new(u32::from(done), count))
}

/// A message to a window of the calling thread, carried out at once: the
/// procedure's result, whole.
pub(super) fn send_to_own(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, one: [u32; 4], whole: (u64, u64)) -> u64 {
    let name = if wide { "SendMessageW" } else { "SendMessageA" };
    let relayed = [u64::from(one[0]), u64::from(one[1]), whole.0, whole.1];
    let result = crate::win32::x64::with_whole(ctx, &relayed, || {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &one, 0).map_or(0, |o| o.value)
    });
    if ctx.shared.borrow().x64 {
        crate::win32::x64::result_whole(ctx, result)
    } else {
        u64::from(result)
    }
}

/// SendMessage (`limit` None) or SendMessageTimeout (its flags and
/// milliseconds) to HWND_BROADCAST: one window after another, each waited
/// for as a message to that window alone is. What the last one answered;
/// None while the thread is off the CPU (the call is made again, and goes
/// on with the window it was waiting for).
fn broadcast_waited(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], limit: Option<(u32, u32)>) -> Option<u64> {
    broadcast_each(ctx, memory, wide, args, limit, true, None).map(|(result, _)| result)
}

/// BroadcastSystemMessage's message sent and waited for (#2438), as
/// Windows answered `tell2438.c`: to the other processes' top-level
/// windows, then (`own`) the caller's, one after another as SendMessage
/// to HWND_BROADCAST goes. A query (`deny`: the answer that refuses)
/// stops at the first window that refuses: that window. None while the
/// thread is off the CPU (the call is made again).
pub fn broadcast_system(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], own: bool, deny: Option<u32>) -> Option<Option<u32>> {
    broadcast_each(ctx, memory, wide, args, None, own, deny).map(|(_, denied)| denied)
}

/// [`broadcast_waited`], for the caller's windows too or not (`own`),
/// stopping at the first window that answers `deny`: what the last window
/// answered, and the window that denied.
#[allow(clippy::too_many_arguments)]
fn broadcast_each(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], limit: Option<(u32, u32)>, own: bool, deny: Option<u32>) -> Option<(u64, Option<u32>)> {
    let (message, wparam, lparam) = (args[1], args[2], args[3]);
    let me = memory.current_thread();
    let whole = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    if !ctx.shared.borrow().gui.broadcasts.iter().any(|b| b.thread == me && b.message == message) {
        let mut targets = broadcast_targets(ctx);
        targets.retain(|&(_, pid)| own || pid != 0);
        ctx.shared.borrow_mut().gui.broadcasts.push(crate::win32::Broadcast { thread: me, message, targets, result: 0 });
    }
    let mut denied = None;
    loop {
        let next = ctx.shared.borrow().gui.broadcasts.iter().find(|b| b.thread == me && b.message == message).and_then(|b| b.targets.front().copied());
        let Some((hwnd, pid)) = next else { break };
        let one = [hwnd, message, wparam, lparam];
        let answer = if pid != 0 {
            let (flags, timeout) = limit.unwrap_or((0, 0));
            broadcast_to_process(ctx, memory, pid, wide, one, flags, timeout)?
        } else {
            match cross(ctx, memory, wide, &one, limit) {
                Some(Crossed::Again) => return None,
                Some(Crossed::Answered(whole)) => whole,
                Some(Crossed::GaveUp(_)) => 0,
                // The calling thread's own window.
                None if is_window(ctx, hwnd) => send_to_own(ctx, memory, wide, one, whole),
                None => 0,
            }
        };
        let mut shared = ctx.shared.borrow_mut();
        if let Some(broadcast) = shared.gui.broadcasts.iter_mut().find(|b| b.thread == me && b.message == message) {
            broadcast.targets.pop_front();
            broadcast.result = answer;
            if deny == Some(answer as u32) {
                broadcast.targets.clear();
                denied = Some(hwnd);
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let broadcasts = &mut shared.gui.broadcasts;
    let index = broadcasts.iter().position(|b| b.thread == me && b.message == message)?;
    Some((broadcasts.remove(index).result, denied))
}

/// A broadcast's message to the window `one[0]` of process `pid`, waited
/// for: its answer (0: none in time, or no such window any more); None
/// while the thread is off the CPU.
fn broadcast_to_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, wide: bool, one: [u32; 4], flags: u32, timeout: u32) -> Option<u64> {
    use crate::win32::xmsg::Sent;
    // (The time that ran out is not the call's last error.)
    let error = ctx.shared.borrow().last_error;
    let answer = {
            match crate::win32::xmsg::send_with(ctx, memory, pid, wide, one, flags, Some(timeout).filter(|&ms| ms != 0), None) {
                Sent::Again => return None,
                Sent::Answered(whole) => whole,
                // (With SMTO_ABORTIFHUNG a thread that is not responding
                // is passed over.)
                Sent::NoWindow | Sent::Gone | Sent::TimedOut | Sent::Hung | Sent::Refused => 0,
            }
    };
    ctx.shared.borrow_mut().last_error = error;
    Some(answer)
}

/// SendNotifyMessage (`callback` None) or SendMessageCallback (its
/// callback and data, as the call gave them) to HWND_BROADCAST: nobody
/// waits for any window.
fn broadcast_unwaited(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], callback: Option<(u32, u32)>) {
    let (message, wparam, lparam) = (args[1], args[2], args[3]);
    let whole = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    let from = memory.current_thread();
    match callback {
        // The other processes' windows, as each process takes it in.
        None => {
            let _ = crate::win32::xmsg::post(ctx, memory, None, crate::win32::xmsg::Kind::Notify, wide, [HWND_BROADCAST, message, wparam, lparam]);
        }
        // Each of them by itself: its answer is the callback's.
        Some((callback, data)) => {
            let data = crate::win32::x64::whole_arg(ctx, &[args[0], message, wparam, lparam, callback, data], 5);
            let me = ctx.shared.borrow().pid;
            for (hwnd, pid) in crate::win32::xmsg::broadcast_reach(me) {
                let Some(sent) = crate::win32::xmsg::send_callback(ctx, memory, pid, wide, [hwnd, message, wparam, lparam]) else { continue };
                let mut shared = ctx.shared.borrow_mut();
                let since = shared.ticks();
                shared.gui.next_sent += 1;
                let id = shared.gui.next_sent;
                shared.gui.sent.push(crate::win32::SentMessage { id, from, to: 0, hwnd, message, wparam, lparam, wide, taken: true, since, remote: sent, callback: Some((callback, data)), ..Default::default() });
            }
        }
    }
    let own = broadcast_windows(&ctx.shared.borrow().gui, false);
    for hwnd in own {
        if !is_window(ctx, hwnd) {
            continue;
        }
        let one = [hwnd, message, wparam, lparam];
        match callback {
            None => {
                if !notify_across_threads(ctx, memory, wide, &one) {
                    send_to_own(ctx, memory, wide, one, whole);
                }
            }
            Some((callback, data)) => {
                send_message_callback(ctx, memory, wide, &[hwnd, message, wparam, lparam, callback, data]);
            }
        }
    }
}

/// A SENDASYNCPROC: `(hwnd, msg, data, result)`.
fn call_send_callback(memory: &mut dyn GuestMemory, callback: u32, hwnd: u32, message: u32, data: u64, result: u64) {
    if callback != 0 {
        let _ = memory.call_guest_wide(callback, &[u64::from(hwnd), u64::from(message), data, result]);
    }
}

/// Call back for the messages this thread sent with SendMessageCallback
/// that other threads have answered. Returns whether any was called.
pub fn send_callbacks(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    let mut called = false;
    // The answers of other processes' windows (#857); one whose window
    // or process went calls nobody back.
    let afar: Vec<(u64, u32)> = ctx.shared.borrow().gui.sent.iter().filter(|s| s.from == me && s.callback.is_some() && s.remote != 0 && s.result.is_none()).map(|s| (s.remote, s.hwnd)).collect();
    for (remote, hwnd) in afar {
        let reply = crate::win32::xmsg::take_answer(remote);
        let lost = reply.as_ref().map_or_else(|| crate::win32::kobj::window_process(hwnd).is_none_or(|pid| !crate::win32::xmsg::answers(pid)), |r| r.gone);
        let mut shared = ctx.shared.borrow_mut();
        let sent = &mut shared.gui.sent;
        if lost {
            sent.retain(|s| !(s.from == me && s.remote == remote));
        } else if let (Some(reply), Some(slot)) = (reply, sent.iter_mut().find(|s| s.from == me && s.remote == remote)) {
            slot.result = Some(reply.result);
            slot.whole.2 = u64::from(reply.high) << 32 | u64::from(reply.result);
        }
    }
    loop {
        let answered = {
            let mut shared = ctx.shared.borrow_mut();
            let sent = &mut shared.gui.sent;
            let index = sent.iter().position(|s| s.from == me && s.callback.is_some() && s.result.is_some());
            index.map(|index| sent.remove(index))
        };
        let Some(entry) = answered else { return called };
        let (callback, data) = entry.callback.unwrap_or_default();
        call_send_callback(memory, callback, entry.hwnd, entry.message, data, entry.whole.2);
        called = true;
    }
}

/// WH_GETMESSAGE: the message GetMessage or PeekMessage is about to return
/// (written at `msg`) goes to the thread's hooks first, with whether it is
/// taken off the queue (PM_REMOVE). Qt's event dispatcher has one: it is
/// where it lets itself be woken for posted events again (#126).
/// A message taken off the queue also gives the thread its extra
/// information (GetMessageExtraInfo), as on Windows.
/// (`msg` whole: a 64-bit program's MSG may be above 4 GiB, #2028.)
pub(super) fn get_message_hooks(ctx: &ApiContext, memory: &mut dyn GuestMemory, msg: u64, remove: bool) {
    if remove {
        crate::win32::nt6::message_taken(ctx, memory.current_thread());
        // (A WM_INPUT's record and a pointer message's frame are the
        // thread's now, #1612.)
        if crate::win32::rawinput::watching(ctx) {
            let message = read_message_at(memory, msg);
            crate::win32::rawinput::taken(ctx, memory.current_thread(), &message);
        }
    }
    if ctx.shared.borrow().gui.hooks.iter().any(|h| h.kind == WH_GETMESSAGE) {
        // (The MSG whole to the hooks too, #2062.)
        let _ = call_hooks(ctx, memory, WH_GETMESSAGE, 0, u32::from(remove), msg);
    }
}
