//! The notification area, the program's side (`Shell_NotifyIcon`, #556).
//!
//! A program adds, changes and removes its icons with `Shell_NotifyIconA`
//! or `Shell_NotifyIconW` (`NIM_ADD`, `NIM_MODIFY`, `NIM_DELETE`), asks for
//! the newer callback messages with `NIM_SETVERSION`, and gives the
//! keyboard back to the notification area with `NIM_SETFOCUS`. Its icons
//! live in its `GuiState` (`gui.tray`); the desktop gathers every
//! program's into the taskbar and hands what the user does to one back
//! here ([`GuiState::tray_input`]), as the callback message the program
//! asked for, in the form its version expects:
//!
//! | what the user did              | version 0–2                   | version 3                      | version 4 |
//! |--------------------------------|-------------------------------|--------------------------------|-----------|
//! | moved over it                  | `WM_MOUSEMOVE`                | `WM_MOUSEMOVE`                 | the same, packed |
//! | left button up                 | `WM_LBUTTONUP`                | `WM_LBUTTONUP`, `NIN_SELECT`   | the same, packed |
//! | right button up                | `WM_RBUTTONUP`                | `WM_RBUTTONUP`, `WM_CONTEXTMENU` | the same, packed |
//! | Enter or Space on it (Win+B)   | `WM_LBUTTONDOWN`, `WM_LBUTTONUP` | `NIN_KEYSELECT`             | the same, packed |
//! | Shift+F10 or the menu key      | `WM_RBUTTONDOWN`, `WM_RBUTTONUP` | `WM_CONTEXTMENU`            | the same, packed |
//! | rests on it (no `NIF_SHOWTIP`) | (the tip shows)               | (the tip shows)                | `NIN_POPUPOPEN`, `NIN_POPUPCLOSE` |
//!
//! Before version 4, `wParam` is the icon's id and `lParam` the message;
//! from version 4, `lParam` is the message (low word) and the id (high
//! word) and `wParam` the point it happened at, in screen coordinates
//! (the pointer, or the icon for the keyboard), which is where
//! `WM_CONTEXTMENU`'s menu goes.
//!
//! The balloon text (`NIF_INFO`) becomes a notice the desktop shows
//! (`NIN_BALLOONSHOW`, then `NIN_BALLOONUSERCLICK` or
//! `NIN_BALLOONTIMEOUT`, or `NIN_BALLOONHIDE` when it goes with its icon).
//! An icon goes when its window is destroyed or its process ends.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use crate::win32::gfx::Rect;
use crate::win32::{ApiContext, GuestMemory, GuestMessage, GuiState};

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETFOCUS: u32 = 3;
pub const NIM_SETVERSION: u32 = 4;

pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;
pub const NIF_STATE: u32 = 0x08;
pub const NIF_INFO: u32 = 0x10;
pub const NIF_GUID: u32 = 0x20;
pub const NIF_REALTIME: u32 = 0x40;
pub const NIF_SHOWTIP: u32 = 0x80;

pub const NIS_HIDDEN: u32 = 0x01;

pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;

pub const NIN_SELECT: u32 = 0x0400;
pub const NIN_KEYSELECT: u32 = 0x0401;
pub const NIN_BALLOONSHOW: u32 = 0x0402;
pub const NIN_BALLOONHIDE: u32 = 0x0403;
pub const NIN_BALLOONTIMEOUT: u32 = 0x0404;
pub const NIN_BALLOONUSERCLICK: u32 = 0x0405;
pub const NIN_POPUPOPEN: u32 = 0x0406;
pub const NIN_POPUPCLOSE: u32 = 0x0407;

/// `NOTIFYICON_VERSION_4`, the highest version there is.
pub const VERSION_4: u32 = 4;

/// The name of the message the shell sends every top-level window when
/// it starts (`RegisterWindowMessage("TaskbarCreated")`): programs add
/// their icons again on it.
pub const TASKBAR_CREATED: &str = "TaskbarCreated";

/// An icon in the taskbar notification area (`NOTIFYICONDATA`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayIcon {
    pub hwnd: u32,
    pub id: u32,
    /// Message posted to `hwnd` for what the user does to the icon.
    pub callback: u32,
    pub icon: u32,
    pub tip: String,
    /// `NIM_SETVERSION`'s version (0 until asked).
    pub version: u32,
    /// `guidItem`, when the program names the icon by it (`NIF_GUID`).
    pub guid: Option<[u8; 16]>,
    /// `NIS_HIDDEN`: kept, not shown.
    pub hidden: bool,
    /// `NIF_SHOWTIP`: the shell's tip, from version 4 too.
    pub show_tip: bool,
}

impl TrayIcon {
    /// Whether the shell shows the icon's tip itself (before version 4
    /// always; from version 4 only with `NIF_SHOWTIP`, the program
    /// drawing its own on `NIN_POPUPOPEN` otherwise).
    pub fn shell_tip(&self) -> bool {
        self.version < VERSION_4 || self.show_tip
    }
}

/// A balloon (`NIF_INFO`) the program asked for, or took back (empty
/// text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Balloon {
    pub hwnd: u32,
    pub id: u32,
    pub title: String,
    pub text: String,
    /// `dwInfoFlags` (`NIIF_INFO`, `NIIF_WARNING`, `NIIF_ERROR`, ...).
    pub flags: u32,
}

/// What the program asked of the notification area that the desktop
/// carries out (it takes them with [`GuiState::take_tray_requests`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Requests {
    pub balloons: Vec<Balloon>,
    /// `NIM_SETFOCUS`: the keyboard back on this icon (hwnd, id).
    pub focus: Option<(u32, u32)>,
}

/// Something the user did to (or the shell did with) an icon, for its
/// program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayInput {
    /// A mouse message (`WM_MOUSEMOVE`, `WM_LBUTTONDOWN`, ...).
    Mouse(u32),
    /// Enter or Space with the icon focused (Win+B).
    KeySelect,
    /// Shift+F10 or the menu key with the icon focused.
    ContextKey,
    /// The pointer came to rest on it / left it.
    PopupOpen,
    PopupClose,
    /// Its balloon showed / went with its icon / timed out or was
    /// dismissed / was clicked.
    BalloonShow,
    BalloonHide,
    BalloonTimeout,
    BalloonClick,
}

/// The callback messages a program of `version` gets for `input`
/// (`show_tip`: the shell shows its tip, so no `NIN_POPUP*`).
pub fn callback_messages(version: u32, show_tip: bool, input: TrayInput) -> Vec<u32> {
    let modern = version >= 3;
    match input {
        TrayInput::Mouse(WM_LBUTTONUP) if modern => vec![WM_LBUTTONUP, NIN_SELECT],
        TrayInput::Mouse(WM_RBUTTONUP) if modern => vec![WM_RBUTTONUP, WM_CONTEXTMENU],
        TrayInput::Mouse(message) => vec![message],
        TrayInput::KeySelect if modern => vec![NIN_KEYSELECT],
        TrayInput::KeySelect => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        TrayInput::ContextKey if modern => vec![WM_CONTEXTMENU],
        TrayInput::ContextKey => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
        TrayInput::PopupOpen if version >= VERSION_4 && !show_tip => vec![NIN_POPUPOPEN],
        TrayInput::PopupClose if version >= VERSION_4 && !show_tip => vec![NIN_POPUPCLOSE],
        TrayInput::PopupOpen | TrayInput::PopupClose => Vec::new(),
        TrayInput::BalloonShow => vec![NIN_BALLOONSHOW],
        TrayInput::BalloonHide => vec![NIN_BALLOONHIDE],
        TrayInput::BalloonTimeout => vec![NIN_BALLOONTIMEOUT],
        TrayInput::BalloonClick => vec![NIN_BALLOONUSERCLICK],
    }
}

/// `(wParam, lParam)` of callback `message` about icon `id`, for a
/// program of `version`, at screen point `at`.
pub fn callback_params(version: u32, id: u32, message: u32, at: (i32, i32)) -> (u32, u32) {
    if version >= VERSION_4 {
        let point = (at.0 as u32 & 0xFFFF) | ((at.1 as u32 & 0xFFFF) << 16);
        (point, (message & 0xFFFF) | ((id & 0xFFFF) << 16))
    } else {
        (id, message)
    }
}

impl GuiState {
    /// Hand `input` on icon (`hwnd`, `id`) to its program as its callback
    /// messages, at screen point `at`. Whether the icon is there (and
    /// has a callback message).
    pub fn tray_input(&mut self, hwnd: u32, id: u32, input: TrayInput, at: (i32, i32)) -> bool {
        let Some(icon) = self.tray.iter().find(|t| t.hwnd == hwnd && t.id == id).cloned() else {
            return false;
        };
        if icon.callback == 0 {
            return false;
        }
        for message in callback_messages(icon.version, icon.shell_tip(), input) {
            let (wparam, lparam) = callback_params(icon.version, icon.id, message, at);
            self.enqueue(GuestMessage { hwnd: icon.hwnd, message: icon.callback, wparam, lparam });
        }
        true
    }

    /// Report a mouse event (`WM_LBUTTONDOWN`, ...) on tray icon `index`
    /// to the program, as its callback message.
    pub fn tray_event(&mut self, index: usize, mouse_message: u32) {
        if let Some(icon) = self.tray.get(index) {
            let (hwnd, id) = (icon.hwnd, icon.id);
            self.tray_input(hwnd, id, TrayInput::Mouse(mouse_message), (0, 0));
        }
    }

    /// What the program asked of the notification area since the last
    /// call.
    pub fn take_tray_requests(&mut self) -> Requests {
        std::mem::take(&mut self.tray_requests)
    }

    /// Window `hwnd` was destroyed: its icons go (their balloons too).
    pub fn forget_tray_window(&mut self, hwnd: u32) {
        let before = self.tray.len();
        self.tray.retain(|t| t.hwnd != hwnd);
        self.tray_requests.balloons.retain(|b| b.hwnd != hwnd);
        if self.tray_requests.focus.is_some_and(|(h, _)| h == hwnd) {
            self.tray_requests.focus = None;
        }
        if self.tray.len() != before {
            self.mark_tray_changed();
        }
    }
}

// ── NOTIFYICONDATA ───────────────────────────────────────────────────────

/// A `NOTIFYICONDATAA`/`W` as read, whichever of its sizes the program
/// passed (`cbSize`: the fields past it are left at their defaults).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifyData {
    pub hwnd: u32,
    pub id: u32,
    pub flags: u32,
    pub callback: u32,
    pub icon: u32,
    pub tip: String,
    pub state: u32,
    pub state_mask: u32,
    pub info: String,
    /// `uTimeout`/`uVersion` (one union).
    pub version: u32,
    pub info_title: String,
    pub info_flags: u32,
    pub guid: Option<[u8; 16]>,
}

/// The offsets of a `NOTIFYICONDATA`'s fields, for pointer size `ptr`
/// and character size `ch`.
struct Layout {
    hwnd: usize,
    id: usize,
    flags: usize,
    callback: usize,
    icon: usize,
    tip: usize,
    state: usize,
    info: usize,
    version: usize,
    info_title: usize,
    info_flags: usize,
    guid: usize,
    /// The whole structure's size (the largest a program passes).
    size: usize,
}

fn layout(ptr: usize, ch: usize) -> Layout {
    let align = |at: usize, to: usize| at.div_ceil(to) * to;
    let hwnd = ptr;
    let id = hwnd + ptr;
    let flags = id + 4;
    let callback = flags + 4;
    let icon = align(callback + 4, ptr);
    let tip = icon + ptr;
    let state = tip + 128 * ch;
    let info = state + 8;
    let version = info + 256 * ch;
    let info_title = version + 4;
    let info_flags = info_title + 64 * ch;
    let guid = info_flags + 4;
    let size = align(guid + 16, ptr) + ptr;
    Layout { hwnd, id, flags, callback, icon, tip, state, info, version, info_title, info_flags, guid, size }
}

/// Read a `NOTIFYICONDATAA` (`wide` false) or `NOTIFYICONDATAW` from
/// `bytes`, of a process whose pointers are `ptr` bytes.
pub fn parse(bytes: &[u8], ptr: usize, wide: bool) -> NotifyData {
    let ch = if wide { 2 } else { 1 };
    let l = layout(ptr, ch);
    let size = (bytes.get(..4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0) as usize).min(bytes.len());
    let has = |offset: usize, len: usize| offset + len <= size;
    let u32_at = |offset: usize| if has(offset, 4) { u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) } else { 0 };
    let text_at = |offset: usize, chars: usize| -> String {
        let end = (offset + chars * ch).min(size);
        let Some(raw) = bytes.get(offset..end.max(offset)) else { return String::new() };
        if wide {
            let units: Vec<u16> = raw.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            let bytes: Vec<u8> = raw.iter().copied().take_while(|&b| b != 0).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
    };
    // The first versions held a 64-character tip and ended there.
    let tip_chars = if size <= l.tip + 64 * ch { 64 } else { 128 };
    NotifyData {
        hwnd: u32_at(l.hwnd),
        id: u32_at(l.id),
        flags: u32_at(l.flags),
        callback: u32_at(l.callback),
        icon: u32_at(l.icon),
        tip: text_at(l.tip, tip_chars),
        state: u32_at(l.state),
        state_mask: u32_at(l.state + 4),
        info: text_at(l.info, 256),
        version: u32_at(l.version),
        info_title: text_at(l.info_title, 64),
        info_flags: u32_at(l.info_flags),
        guid: has(l.guid, 16).then(|| bytes[l.guid..l.guid + 16].try_into().unwrap()),
    }
}

/// The largest `NOTIFYICONDATA` there is, for a process of pointer size
/// `ptr`.
pub fn max_size(ptr: usize, wide: bool) -> usize {
    layout(ptr, if wide { 2 } else { 1 }).size
}

/// Carry out `Shell_NotifyIcon(message, data)` on `tray`: whether it
/// succeeded. Balloons and `NIM_SETFOCUS` go into `requests`.
pub fn apply(tray: &mut Vec<TrayIcon>, requests: &mut Requests, message: u32, data: &NotifyData) -> bool {
    let by_guid = data.flags & NIF_GUID != 0 && data.guid.is_some_and(|g| g != [0; 16]);
    let index = if by_guid {
        tray.iter().position(|t| t.guid == data.guid)
    } else {
        tray.iter().position(|t| t.hwnd == data.hwnd && t.id == data.id)
    };
    let set = |entry: &mut TrayIcon, requests: &mut Requests, adding: bool| {
        if data.flags & NIF_MESSAGE != 0 {
            entry.callback = data.callback;
        }
        if data.flags & NIF_ICON != 0 {
            entry.icon = data.icon;
        }
        if data.flags & NIF_TIP != 0 {
            entry.tip = data.tip.clone();
        }
        if adding || data.flags & NIF_TIP != 0 || data.flags & NIF_SHOWTIP != 0 {
            entry.show_tip = data.flags & NIF_SHOWTIP != 0;
        }
        if data.flags & NIF_STATE != 0 && data.state_mask & NIS_HIDDEN != 0 {
            entry.hidden = data.state & NIS_HIDDEN != 0;
        }
        if data.flags & NIF_INFO != 0 {
            requests.balloons.retain(|b| (b.hwnd, b.id) != (entry.hwnd, entry.id));
            requests.balloons.push(Balloon {
                hwnd: entry.hwnd,
                id: entry.id,
                title: data.info_title.clone(),
                text: data.info.clone(),
                flags: data.info_flags,
            });
        }
    };
    match (message, index) {
        (NIM_ADD, None) => {
            if data.hwnd == 0 {
                return false;
            }
            let mut entry = TrayIcon { hwnd: data.hwnd, id: data.id, guid: by_guid.then_some(data.guid).flatten(), ..TrayIcon::default() };
            set(&mut entry, requests, true);
            tray.push(entry);
            true
        }
        (NIM_MODIFY, Some(index)) => {
            set(&mut tray[index], requests, false);
            true
        }
        (NIM_DELETE, Some(index)) => {
            let gone = tray.remove(index);
            requests.balloons.retain(|b| (b.hwnd, b.id) != (gone.hwnd, gone.id));
            // (Shown, it goes too: the desktop sees the icon gone.)
            true
        }
        (NIM_SETVERSION, Some(index)) if data.version <= VERSION_4 => {
            tray[index].version = data.version;
            true
        }
        (NIM_SETFOCUS, Some(index)) => {
            requests.focus = Some((tray[index].hwnd, tray[index].id));
            true
        }
        _ => false,
    }
}

/// `Shell_NotifyIconA`/`W(message, data)`.
pub fn shell_notify_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: u32, data: u32, wide: bool) -> u32 {
    if data == 0 {
        return 0;
    }
    let ptr = memory.ptr_size() as usize;
    let size = memory.read_u32(data).unwrap_or(0) as usize;
    let bytes = memory.read_bytes(data, size.clamp(4, max_size(ptr, wide))).unwrap_or_default();
    let parsed = parse(&bytes, ptr, wide);
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    let ok = apply(&mut gui.tray, &mut gui.tray_requests, message, &parsed);
    if std::env::var_os("OTW_TRACE_TRAY").is_some() {
        eprintln!("[tray] Shell_NotifyIcon{} {message} hwnd {:#x} id {} flags {:#x}: {ok}", if wide { "W" } else { "A" }, parsed.hwnd, parsed.id, parsed.flags);
    }
    gui.mark_tray_changed();
    u32::from(ok)
}

// ── Where the icons are ──────────────────────────────────────────────────

/// An icon of a program's, where the taskbar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub pid: u32,
    pub hwnd: u32,
    pub id: u32,
    pub guid: Option<[u8; 16]>,
    pub rect: Rect,
}

/// Where the taskbar shows the programs' icons (the desktop keeps it up
/// to date), for `Shell_NotifyIconGetRect`.
static PLACED: Mutex<Vec<Placed>> = Mutex::new(Vec::new());

/// The taskbar shows the programs' icons at these places.
pub fn publish(placed: Vec<Placed>) {
    *PLACED.lock().unwrap_or_else(|e| e.into_inner()) = placed;
}

/// Where icon (`hwnd`, `id`) of process `pid`, or the one named `guid`,
/// is shown.
pub fn placed(pid: u32, hwnd: u32, id: u32, guid: Option<[u8; 16]>) -> Option<Rect> {
    let placed = PLACED.lock().unwrap_or_else(|e| e.into_inner());
    let guid = guid.filter(|g| *g != [0; 16]);
    placed
        .iter()
        .find(|p| match guid {
            Some(guid) => p.pid == pid && p.guid == Some(guid),
            None => p.pid == pid && p.hwnd == hwnd && p.id == id,
        })
        .map(|p| p.rect)
}

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;

/// `Shell_NotifyIconGetRect(NOTIFYICONIDENTIFIER*, RECT*)`: where the icon
/// is on the screen.
pub fn get_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, identifier: u32, rect: u32) -> u32 {
    if identifier == 0 || rect == 0 {
        return E_INVALIDARG;
    }
    // { cbSize, (pad,) hWnd, uID, guidItem }
    let ptr = memory.ptr_size();
    let hwnd = memory.read_u32(identifier + ptr).unwrap_or(0);
    let id = memory.read_u32(identifier + 2 * ptr).unwrap_or(0);
    let guid: Option<[u8; 16]> = memory.read_bytes(identifier + 2 * ptr + 4, 16).and_then(|b| b.try_into().ok());
    let pid = ctx.shared.borrow().pid;
    let Some(placed) = placed(pid, hwnd, id, guid) else {
        return E_FAIL;
    };
    for (i, value) in [placed.left, placed.top, placed.right, placed.bottom].into_iter().enumerate() {
        let _ = memory.write_u32(rect + 4 * i as u32, value as u32);
    }
    S_OK
}

/// `TaskbarCreated` to every top-level window of a program that
/// registered it: the shell (re)started, so its icons are to be added
/// again. Whether it was sent.
pub fn taskbar_created(gui: &mut GuiState) -> bool {
    // (Atoms keep their first spelling; names match without case.)
    let Some(index) = gui.atoms.iter().position(|a| a.eq_ignore_ascii_case(TASKBAR_CREATED)) else {
        return false;
    };
    let message = 0xC000 + index as u32;
    let tops: Vec<u32> = gui.windows.iter().filter(|w| w.style & crate::win32::user::WS_CHILD == 0 && w.parent == 0).map(|w| w.hwnd).collect();
    for hwnd in &tops {
        gui.enqueue(GuestMessage { hwnd: *hwnd, message, wparam: 0, lparam: 0 });
    }
    !tops.is_empty()
}

#[cfg(test)]
mod tests;
