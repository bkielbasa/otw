#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{wide, Sparse};
use crate::win32::{dispatch_with_memory, ApiContext};

const DATA: u32 = 0x1_0000;
const GUID: [u8; 16] = *b"0123456789abcdef";

/// A `NOTIFYICONDATAW`/`A` as a program fills it (whole: `cbSize` the
/// largest), for pointer size `ptr`.
#[derive(Default)]
struct Data {
    size: Option<usize>,
    hwnd: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: &'static str,
    state: u32,
    state_mask: u32,
    info: &'static str,
    version: u32,
    info_title: &'static str,
    info_flags: u32,
    guid: [u8; 16],
}

impl Data {
    fn bytes(&self, ptr: usize, wide_chars: bool) -> Vec<u8> {
        let ch = if wide_chars { 2 } else { 1 };
        let l = layout(ptr, ch);
        let size = self.size.unwrap_or(l.size);
        let mut b = vec![0u8; l.size];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let text = |b: &mut Vec<u8>, at: usize, t: &str| {
            let raw = if wide_chars { wide(t) } else { t.bytes().chain([0]).collect() };
            b[at..at + raw.len()].copy_from_slice(&raw);
        };
        put(&mut b, 0, size as u32);
        put(&mut b, l.hwnd, self.hwnd);
        put(&mut b, l.id, self.id);
        put(&mut b, l.flags, self.flags);
        put(&mut b, l.callback, self.callback);
        put(&mut b, l.icon, self.icon);
        text(&mut b, l.tip, self.tip);
        put(&mut b, l.state, self.state);
        put(&mut b, l.state + 4, self.state_mask);
        text(&mut b, l.info, self.info);
        put(&mut b, l.version, self.version);
        text(&mut b, l.info_title, self.info_title);
        put(&mut b, l.info_flags, self.info_flags);
        b[l.guid..l.guid + 16].copy_from_slice(&self.guid);
        b
    }
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    dispatch_with_memory(ctx, memory, "SHELL32.dll", &ImportName::ByName(name.into()), args, 0).expect("handled").value
}

/// `Shell_NotifyIconW(message, data)` (`wide`) or `A`.
fn notify(ctx: &ApiContext, memory: &mut Sparse, message: u32, data: &Data, wide_chars: bool) -> u32 {
    let ptr = memory.1 as usize;
    let _ = memory.write_bytes(DATA, &data.bytes(ptr, wide_chars));
    call(ctx, memory, if wide_chars { "Shell_NotifyIconW" } else { "Shell_NotifyIconA" }, &[message, DATA])
}

/// The icons' places are the process's (`PLACES`): the tests that add
/// icons or publish places take turns.
static SERIAL: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());

fn serial() -> ::std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(::std::sync::PoisonError::into_inner)
}

fn program(ptr: u32) -> (ApiContext, Sparse) {
    (ApiContext::default(), Sparse::new(ptr))
}

#[test]
fn the_layouts_are_the_sdks_sizes() {
    // NOTIFYICONDATAA/W, 32- and 64-bit, as the SDK's sizeof gives them.
    assert_eq!(max_size(4, false), 508);
    assert_eq!(max_size(4, true), 956);
    assert_eq!(max_size(8, false), 528);
    assert_eq!(max_size(8, true), 976);
    // NOTIFYICONDATAW_V2_SIZE's version field, and V3's guid.
    let l = layout(4, 2);
    assert_eq!((l.tip, l.state, l.info, l.version, l.info_title, l.info_flags, l.guid), (24, 280, 288, 800, 804, 932, 936));
}

#[test]
fn shell_notify_icon_w_adds_changes_and_removes_an_icon_of_a_32_and_a_64_bit_program() {
    let _places = serial();
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let add = Data { hwnd: 0x1234, id: 7, flags: NIF_MESSAGE | NIF_ICON | NIF_TIP, callback: 0x8001, icon: 0x5000, tip: "Ünïcode tip", ..Data::default() };
        assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1, "{ptr}");
        // Twice: refused.
        assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 0);
        let icon = ctx.shared.borrow().gui.tray[0].clone();
        assert_eq!((icon.hwnd, icon.id, icon.callback, icon.icon, icon.tip.as_str()), (0x1234, 7, 0x8001, 0x5000, "Ünïcode tip"));
        assert!(icon.shell_tip(), "version 0 always has the shell's tip");
        // NIM_MODIFY changes only what its flags name.
        let modify = Data { hwnd: 0x1234, id: 7, flags: NIF_TIP, tip: "Changed", icon: 0x9999, ..Data::default() };
        assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &modify, true), 1);
        let icon = ctx.shared.borrow().gui.tray[0].clone();
        assert_eq!((icon.tip.as_str(), icon.icon), ("Changed", 0x5000));
        // Another id: not there.
        assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &Data { hwnd: 0x1234, id: 8, flags: NIF_TIP, ..Data::default() }, true), 0);
        assert_eq!(notify(&ctx, &mut memory, NIM_DELETE, &Data { hwnd: 0x1234, id: 7, ..Data::default() }, true), 1);
        assert!(ctx.shared.borrow().gui.tray.is_empty());
        assert_eq!(notify(&ctx, &mut memory, NIM_DELETE, &Data { hwnd: 0x1234, id: 7, ..Data::default() }, true), 0);
    }
}

#[test]
fn shell_notify_icon_a_reads_the_first_versions_64_character_tip() {
    let _places = serial();
    let (ctx, mut memory) = program(4);
    // NOTIFYICONDATAA_V1_SIZE (88): the tip ends at 64 characters.
    let long = "x".repeat(100);
    let leaked: &'static str = Box::leak(long.into_boxed_str());
    let data = Data { size: Some(88), hwnd: 0x10, id: 1, flags: NIF_TIP, tip: leaked, ..Data::default() };
    let bytes = data.bytes(4, false);
    let parsed = parse(&bytes[..88], 4, false);
    assert_eq!(parsed.tip.len(), 64);
    assert_eq!(parsed.version, 0, "past cbSize: not read");
    let short = Data { size: Some(88), hwnd: 0x10, id: 1, flags: NIF_TIP | NIF_MESSAGE, callback: 0x401, tip: "Old program", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &short, false), 1);
    assert_eq!(ctx.shared.borrow().gui.tray[0].tip, "Old program");
}

#[test]
fn an_icon_named_by_its_guid_is_found_by_it() {
    let _places = serial();
    let (ctx, mut memory) = program(8);
    let add = Data { hwnd: 0x20, id: 1, flags: NIF_GUID | NIF_TIP, guid: GUID, tip: "By GUID", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1);
    // NIM_MODIFY by the GUID, whatever the id.
    let modify = Data { hwnd: 0x20, id: 99, flags: NIF_GUID | NIF_TIP, guid: GUID, tip: "Still", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &modify, true), 1);
    assert_eq!(ctx.shared.borrow().gui.tray[0].tip, "Still");
    assert_eq!(ctx.shared.borrow().gui.tray[0].guid, Some(GUID));
    assert_eq!(notify(&ctx, &mut memory, NIM_DELETE, &Data { flags: NIF_GUID, guid: GUID, ..Data::default() }, true), 1);
    assert!(ctx.shared.borrow().gui.tray.is_empty());
}

#[test]
fn set_version_hidden_state_show_tip_and_set_focus() {
    let _places = serial();
    let (ctx, mut memory) = program(4);
    let add = Data { hwnd: 0x30, id: 2, flags: NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP, callback: 0x8000, tip: "Tip", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1);
    assert_eq!(notify(&ctx, &mut memory, NIM_SETVERSION, &Data { hwnd: 0x30, id: 2, version: 4, ..Data::default() }, true), 1);
    assert_eq!(notify(&ctx, &mut memory, NIM_SETVERSION, &Data { hwnd: 0x30, id: 2, version: 5, ..Data::default() }, true), 0, "no version 5");
    {
        let icon = ctx.shared.borrow().gui.tray[0].clone();
        assert_eq!(icon.version, 4);
        assert!(icon.show_tip && icon.shell_tip());
    }
    // A tip without NIF_SHOWTIP in version 4: the program draws its own.
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &Data { hwnd: 0x30, id: 2, flags: NIF_TIP, tip: "Own", ..Data::default() }, true), 1);
    assert!(!ctx.shared.borrow().gui.tray[0].shell_tip());
    // NIS_HIDDEN, through its mask only.
    let hide = Data { hwnd: 0x30, id: 2, flags: NIF_STATE, state: NIS_HIDDEN, state_mask: NIS_HIDDEN, ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &hide, true), 1);
    assert!(ctx.shared.borrow().gui.tray[0].hidden);
    let unmasked = Data { hwnd: 0x30, id: 2, flags: NIF_STATE, state: 0, state_mask: 0, ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &unmasked, true), 1);
    assert!(ctx.shared.borrow().gui.tray[0].hidden);
    // NIM_SETFOCUS: for the desktop.
    assert_eq!(notify(&ctx, &mut memory, NIM_SETFOCUS, &Data { hwnd: 0x30, id: 2, ..Data::default() }, true), 1);
    assert_eq!(ctx.shared.borrow_mut().gui.take_tray_requests().focus, Some((0x30, 2)));
    assert_eq!(ctx.shared.borrow_mut().gui.take_tray_requests().focus, None);
}

#[test]
fn a_balloon_is_asked_for_replaced_and_goes_with_its_icon() {
    let _places = serial();
    let (ctx, mut memory) = program(4);
    let add = Data { hwnd: 0x40, id: 3, flags: NIF_MESSAGE | NIF_INFO, callback: 0x8000, info: "Hello", info_title: "Title", info_flags: 1, ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1);
    let again = Data { hwnd: 0x40, id: 3, flags: NIF_INFO, info: "Second", info_title: "T2", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &again, true), 1);
    let requests = ctx.shared.borrow_mut().gui.take_tray_requests();
    assert_eq!(requests.balloons, vec![Balloon { hwnd: 0x40, id: 3, title: "T2".into(), text: "Second".into(), flags: 0 }]);
    // Asked for, then the icon deleted before the desktop saw it.
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &again, true), 1);
    assert_eq!(notify(&ctx, &mut memory, NIM_DELETE, &Data { hwnd: 0x40, id: 3, ..Data::default() }, true), 1);
    assert!(ctx.shared.borrow_mut().gui.take_tray_requests().balloons.is_empty());
}

#[test]
fn version_0_gets_the_mouse_messages_with_the_id_in_wparam() {
    let mut gui = GuiState::default();
    gui.tray.push(TrayIcon { hwnd: 0x50, id: 9, callback: 0x8123, ..TrayIcon::default() });
    let sent = |gui: &mut GuiState, input| {
        gui.queue.clear();
        assert!(gui.tray_input(0x50, 9, input, (100, 200)));
        gui.queue.iter().map(|m| (m.hwnd, m.message, m.wparam, m.lparam)).collect::<Vec<_>>()
    };
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_LBUTTONDOWN)), [(0x50, 0x8123, 9, WM_LBUTTONDOWN)]);
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_LBUTTONUP)), [(0x50, 0x8123, 9, WM_LBUTTONUP)]);
    assert_eq!(sent(&mut gui, TrayInput::Mouse(0x203)), [(0x50, 0x8123, 9, 0x203)]);
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_RBUTTONUP)), [(0x50, 0x8123, 9, WM_RBUTTONUP)]);
    // The keyboard: a click; the menu key: a right click.
    assert_eq!(sent(&mut gui, TrayInput::KeySelect), [(0x50, 0x8123, 9, WM_LBUTTONDOWN), (0x50, 0x8123, 9, WM_LBUTTONUP)]);
    assert_eq!(sent(&mut gui, TrayInput::ContextKey), [(0x50, 0x8123, 9, WM_RBUTTONDOWN), (0x50, 0x8123, 9, WM_RBUTTONUP)]);
    // The shell shows its tip: no NIN_POPUPOPEN.
    assert!(sent(&mut gui, TrayInput::PopupOpen).is_empty());
    // Not one of its icons, or one with no callback.
    assert!(!gui.tray_input(0x50, 10, TrayInput::KeySelect, (0, 0)));
    gui.tray.push(TrayIcon { hwnd: 0x50, id: 10, ..TrayIcon::default() });
    assert!(!gui.tray_input(0x50, 10, TrayInput::KeySelect, (0, 0)));
}

#[test]
fn version_3_adds_nin_select_keyselect_and_wm_contextmenu() {
    let mut gui = GuiState::default();
    gui.tray.push(TrayIcon { hwnd: 0x50, id: 9, callback: 0x8123, version: 3, ..TrayIcon::default() });
    let sent = |gui: &mut GuiState, input| {
        gui.queue.clear();
        gui.tray_input(0x50, 9, input, (100, 200));
        gui.queue.iter().map(|m| (m.wparam, m.lparam)).collect::<Vec<_>>()
    };
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_LBUTTONUP)), [(9, WM_LBUTTONUP), (9, NIN_SELECT)]);
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_RBUTTONUP)), [(9, WM_RBUTTONUP), (9, WM_CONTEXTMENU)]);
    assert_eq!(sent(&mut gui, TrayInput::KeySelect), [(9, NIN_KEYSELECT)]);
    assert_eq!(sent(&mut gui, TrayInput::ContextKey), [(9, WM_CONTEXTMENU)]);
}

#[test]
fn version_4_packs_the_point_in_wparam_and_the_id_in_lparams_high_word() {
    let mut gui = GuiState::default();
    gui.tray.push(TrayIcon { hwnd: 0x50, id: 9, callback: 0x8123, version: 4, ..TrayIcon::default() });
    let sent = |gui: &mut GuiState, input, at| {
        gui.queue.clear();
        gui.tray_input(0x50, 9, input, at);
        gui.queue.iter().map(|m| (m.wparam, m.lparam)).collect::<Vec<_>>()
    };
    let point = 100 | (740 << 16);
    let id = 9 << 16;
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_RBUTTONUP), (100, 740)), [(point, id | WM_RBUTTONUP), (point, id | WM_CONTEXTMENU)]);
    assert_eq!(sent(&mut gui, TrayInput::Mouse(WM_LBUTTONUP), (100, 740)), [(point, id | WM_LBUTTONUP), (point, id | NIN_SELECT)]);
    assert_eq!(sent(&mut gui, TrayInput::KeySelect, (100, 740)), [(point, id | NIN_KEYSELECT)]);
    // No NIF_SHOWTIP: the program shows its own tip.
    assert_eq!(sent(&mut gui, TrayInput::PopupOpen, (100, 740)), [(point, id | NIN_POPUPOPEN)]);
    assert_eq!(sent(&mut gui, TrayInput::PopupClose, (100, 740)), [(point, id | NIN_POPUPCLOSE)]);
    assert_eq!(sent(&mut gui, TrayInput::BalloonClick, (100, 740)), [(point, id | NIN_BALLOONUSERCLICK)]);
    assert_eq!(sent(&mut gui, TrayInput::BalloonTimeout, (100, 740)), [(point, id | NIN_BALLOONTIMEOUT)]);
    // Negative coordinates (a screen left of the main one) keep their
    // 16 bits, as GET_X_LPARAM reads them.
    assert_eq!(callback_params(4, 1, WM_CONTEXTMENU, (-2, 5)).0, 0xFFFE | (5 << 16));
    // With NIF_SHOWTIP the shell's tip, no popup messages.
    gui.tray[0].show_tip = true;
    assert!(sent(&mut gui, TrayInput::PopupOpen, (1, 1)).is_empty());
}

#[test]
fn a_destroyed_windows_icons_go() {
    let mut gui = GuiState::default();
    gui.tray.push(TrayIcon { hwnd: 0x60, id: 1, ..TrayIcon::default() });
    gui.tray.push(TrayIcon { hwnd: 0x61, id: 1, ..TrayIcon::default() });
    gui.tray_requests.balloons.push(Balloon { hwnd: 0x60, id: 1, ..Balloon::default() });
    gui.tray_requests.focus = Some((0x60, 1));
    gui.forget_tray_window(0x60);
    assert_eq!(gui.tray.iter().map(|t| t.hwnd).collect::<Vec<_>>(), [0x61]);
    assert_eq!(gui.take_tray_requests(), Requests::default());
}

#[test]
fn shell_notify_icon_get_rect_says_where_the_taskbar_shows_the_icon() {
    let _places = serial();
    let (ctx, mut memory) = program(8);
    let pid = ctx.shared.borrow().pid;
    publish(
        vec![
            Placed { pid, hwnd: 0x70, id: 4, guid: None, rect: Rect::new(900, 740, 916, 756), on_bar: true },
            Placed { pid, hwnd: 0x70, id: 5, guid: Some(GUID), rect: Rect::new(920, 740, 936, 756), on_bar: true },
        ],
        None,
        0,
        &[],
    );
    // NOTIFYICONIDENTIFIER, 64-bit: cbSize, pad, hWnd, uID, guidItem.
    let ident = 0x2000;
    let _ = memory.write_u32(ident, 40);
    let _ = memory.write_u32(ident + 8, 0x70);
    let _ = memory.write_u32(ident + 16, 4);
    let rect = 0x3000;
    assert_eq!(call(&ctx, &mut memory, "Shell_NotifyIconGetRect", &[ident, rect]), 0);
    let read: Vec<u32> = (0..4).map(|i| memory.read_u32(rect + 4 * i).unwrap()).collect();
    assert_eq!(read, [900, 740, 916, 756]);
    // By its GUID.
    let _ = memory.write_bytes(ident + 20, &GUID);
    assert_eq!(call(&ctx, &mut memory, "Shell_NotifyIconGetRect", &[ident, rect]), 0);
    assert_eq!(memory.read_u32(rect).unwrap(), 920);
    // Not shown: E_FAIL.
    let _ = memory.write_bytes(ident + 20, &[0; 16]);
    let _ = memory.write_u32(ident + 16, 6);
    assert_eq!(call(&ctx, &mut memory, "Shell_NotifyIconGetRect", &[ident, rect]), E_FAIL);
    publish(Vec::new(), None, 0, &[]);
}

/// `Shell_NotifyIconGetRect(hwnd, id)` of a 32-bit program, as a RECT.
fn get_rect_of(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, id: u32) -> Result<[i32; 4], u32> {
    let (ident, rect) = (0x2000, 0x3000);
    let _ = memory.write_bytes(ident, &[0; 28]);
    let _ = memory.write_u32(ident, 28);
    let _ = memory.write_u32(ident + 4, hwnd);
    let _ = memory.write_u32(ident + 8, id);
    match call(ctx, memory, "Shell_NotifyIconGetRect", &[ident, rect]) {
        0 => Ok([0, 1, 2, 3].map(|i| memory.read_u32(rect + 4 * i).unwrap() as i32)),
        e => Err(e),
    }
}

const SLOTS: Slots = Slots { last: Rect { left: 950, top: 740, right: 966, bottom: 756 }, stride: 22, own: 0, show_all: true, kept: Vec::new(), grid_open: false };

#[test]
fn shell_notify_icon_get_rect_right_after_nim_add_says_where_the_taskbar_will_show_it() {
    let _places = serial();
    // The desktop shows another program's icon, last (beside the clock).
    let (ctx, mut memory) = program(4);
    let pid = ctx.shared.borrow().pid;
    let other = Placed { pid: 0x99, hwnd: 0x90, id: 1, guid: None, rect: SLOTS.last, on_bar: true };
    publish(vec![other.clone()], Some(SLOTS), sequence(), &[]);
    // Added: placed at once, last, without the desktop gathering it (as
    // on Windows, #564); the other moved a slot left, as it will.
    let add = Data { hwnd: 0x70, id: 4, flags: NIF_ICON | NIF_TIP, tip: "Mine", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4), Ok([950, 740, 966, 756]));
    assert_eq!(placed(0x99, 0x90, 1, None), Some(Rect::new(928, 740, 944, 756)));
    // A second of its own goes after it.
    let second = Data { hwnd: 0x70, id: 5, flags: NIF_TIP, tip: "Two", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &second, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4), Ok([928, 740, 944, 756]));
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 5), Ok([950, 740, 966, 756]));
    // Hidden, or deleted: nowhere; the others move back.
    let hide = Data { hwnd: 0x70, id: 5, flags: NIF_STATE, state: NIS_HIDDEN, state_mask: NIS_HIDDEN, ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &hide, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 5), Err(E_FAIL));
    let show = Data { state: 0, ..hide };
    assert_eq!(notify(&ctx, &mut memory, NIM_MODIFY, &show, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 5), Ok([950, 740, 966, 756]));
    assert_eq!(notify(&ctx, &mut memory, NIM_DELETE, &second, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 5), Err(E_FAIL));
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4), Ok([950, 740, 966, 756]));
    // The desktop gathers it: its place, as the taskbar shows it.
    let mine = Placed { pid, hwnd: 0x70, id: 4, guid: None, rect: Rect::new(951, 741, 967, 757), on_bar: true };
    publish(vec![other.clone(), mine], Some(SLOTS), sequence(), &[]);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4), Ok([951, 741, 967, 757]));
    publish(Vec::new(), None, 0, &[]);
}

#[test]
fn an_icon_added_while_the_desktop_gathers_or_while_its_program_is_busy_keeps_its_place() {
    let _places = serial();
    let other = Placed { pid: 0x99, hwnd: 0x90, id: 1, guid: None, rect: SLOTS.last, on_bar: true };
    publish(vec![other.clone()], Some(SLOTS), sequence(), &[]);
    // The desktop starts gathering; the icon is added meanwhile; what it
    // publishes then (without it) keeps it.
    let since = sequence();
    added(0x700, 0x70, 4, None, "");
    publish(vec![other.clone()], Some(SLOTS), since, &[]);
    assert_eq!(placed(0x700, 0x70, 4, None), Some(SLOTS.last));
    // Its program's lock was busy at the next gathering: kept.
    publish(vec![other.clone()], Some(SLOTS), sequence(), &[0x700]);
    assert_eq!(placed(0x700, 0x70, 4, None), Some(SLOTS.last));
    // Gathered from its program and not there (it went with its
    // process): gone.
    publish(vec![other.clone()], Some(SLOTS), sequence(), &[]);
    assert_eq!(placed(0x700, 0x70, 4, None), None);
    assert_eq!(placed(0x99, 0x90, 1, None), Some(SLOTS.last));
    // Before the desktop published its layout there is nothing to go by.
    publish(Vec::new(), None, 0, &[]);
    added(0x700, 0x70, 4, None, "");
    assert_eq!(placed(0x700, 0x70, 4, None), None);
}

/// A 32-bit program started from `path`, and its process id.
fn program_at(path: &str) -> (ApiContext, Sparse, u32) {
    let (ctx, memory) = program(4);
    let pid = ctx.shared.borrow().pid;
    ctx.shared.borrow_mut().program_path = path.as_bytes().to_vec();
    (ctx, memory, pid)
}

#[test]
fn get_rect_right_after_nim_add_says_the_chevron_for_an_icon_that_goes_behind_it() {
    let _places = serial();
    // One icon on the taskbar, one behind ^ (four system icons between ^
    // and the programs'); the user keeps KEPT.EXE's icon 4 on the taskbar
    // (written with Program Files' known-folder GUID, as Windows 11 may).
    let slots = Slots {
        own: 4,
        show_all: false,
        kept: vec![Kept { exe: normal_path("{6D809377-6AF0-444B-8957-A3773F02200E}\\Kept\\KEPT.EXE"), id: 4, guid: None }],
        ..SLOTS
    };
    let chevron = |count: usize| Rect::new(950 - (count as i32 + 4) * 22, 740, 966 - (count as i32 + 4) * 22, 756);
    assert_eq!(slots.chevron(1), chevron(1));
    let other = Placed { pid: 0x99, hwnd: 0x90, id: 1, guid: None, rect: SLOTS.last, on_bar: true };
    let hidden = Placed { pid: 0x98, hwnd: 0x80, id: 1, guid: None, rect: chevron(1), on_bar: false };
    publish(vec![other.clone(), hidden.clone()], Some(slots.clone()), sequence(), &[]);
    // A new program's icon: behind ^, so ^'s rectangle; nothing moves.
    let (ctx, mut memory, _) = program_at("C:\\Program Files\\New\\NEW.EXE");
    let add = Data { hwnd: 0x70, id: 4, flags: NIF_ICON | NIF_TIP, tip: "New", ..Data::default() };
    assert_eq!(notify(&ctx, &mut memory, NIM_ADD, &add, true), 1);
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4).map(|[l, t, r, b]| Rect::new(l, t, r, b)), Ok(chevron(1)));
    assert_eq!(placed(0x99, 0x90, 1, None), Some(SLOTS.last));
    // Another uID of a kept program is not kept.
    let (kept, mut kept_memory, kept_pid) = program_at("c:/program files/kept/kept.exe");
    let five = Data { hwnd: 0x60, id: 5, flags: NIF_TIP, tip: "Five", ..Data::default() };
    assert_eq!(notify(&kept, &mut kept_memory, NIM_ADD, &five, true), 1);
    assert_eq!(placed(kept_pid, 0x60, 5, None), Some(chevron(1)));
    // The one the user keeps: last on the taskbar, beside the clock; the
    // other a slot left, and ^ (with every icon behind it) too.
    let four = Data { id: 4, tip: "Four", ..five };
    assert_eq!(notify(&kept, &mut kept_memory, NIM_ADD, &four, true), 1);
    assert_eq!(placed(kept_pid, 0x60, 4, None), Some(SLOTS.last));
    assert_eq!(placed(0x99, 0x90, 1, None), Some(slots.rect(0, 2)));
    assert_eq!(get_rect_of(&ctx, &mut memory, 0x70, 4).map(|[l, t, r, b]| Rect::new(l, t, r, b)), Ok(chevron(2)));
    assert_eq!(placed(0x98, 0x80, 1, None), Some(chevron(2)));
    // Every icon shows: on the taskbar.
    publish(vec![other.clone()], Some(Slots { show_all: true, ..slots.clone() }), sequence(), &[]);
    let (all, mut all_memory, all_pid) = program_at("C:\\NEW.EXE");
    assert_eq!(notify(&all, &mut all_memory, NIM_ADD, &add, true), 1);
    assert_eq!(placed(all_pid, 0x70, 4, None), Some(SLOTS.last));
    // While the grid is open, the icons behind ^ stay at their cells; a
    // new one is at ^.
    let cell = Rect::new(100, 600, 140, 640);
    publish(vec![other.clone(), Placed { rect: cell, ..hidden }], Some(Slots { grid_open: true, ..slots.clone() }), sequence(), &[]);
    let (late, mut late_memory, late_pid) = program_at("C:\\LATE.EXE");
    assert_eq!(notify(&late, &mut late_memory, NIM_ADD, &add, true), 1);
    assert_eq!(placed(late_pid, 0x70, 4, None), Some(chevron(1)));
    assert_eq!(placed(0x98, 0x80, 1, None), Some(cell));
    publish(Vec::new(), None, 0, &[]);
}

#[test]
fn a_programs_path_is_compared_as_windows_keeps_it() {
    assert_eq!(normal_path("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\\App\\a.exe"), "C:\\PROGRAM FILES (X86)\\APP\\A.EXE");
    assert_eq!(normal_path(" c:/windows/notepad.exe "), "C:\\WINDOWS\\NOTEPAD.EXE");
    let slots = Slots { kept: vec![Kept { exe: normal_path("C:\\A.EXE"), id: 1, guid: None }, Kept { exe: String::new(), id: 0, guid: Some(GUID) }], show_all: false, ..SLOTS };
    assert!(slots.on_bar("c:\\a.exe", 1, None));
    assert!(!slots.on_bar("c:\\a.exe", 2, None));
    assert!(slots.on_bar("D:\\moved\\b.exe", 9, Some(GUID)), "a GUID wherever it runs from");
    assert!(!slots.on_bar("c:\\a.exe", 1, Some([7; 16])), "another GUID");
    assert!(slots.on_bar("", 3, None), "nothing to tell it apart by: on the taskbar");
}

#[test]
fn taskbar_created_reaches_each_top_level_window_of_a_program_that_registered_it() {
    let (ctx, mut memory) = program(4);
    let _ = memory.write_bytes(0x4000, b"TaskbarCreated\0");
    let message = dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("RegisterWindowMessageA".into()), &[0x4000], 0).unwrap().value;
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    gui.windows.push(crate::win32::GuestWindow { hwnd: 0x80, ..Default::default() });
    gui.windows.push(crate::win32::GuestWindow { hwnd: 0x81, parent: 0x80, style: crate::win32::user::WS_CHILD, ..Default::default() });
    assert!(taskbar_created(gui));
    assert_eq!(gui.queue.iter().map(|m| (m.hwnd, m.message)).collect::<Vec<_>>(), [(0x80, message)]);
    // A program that never asked for it hears nothing.
    let mut other = GuiState::default();
    other.windows.push(crate::win32::GuestWindow { hwnd: 0x90, ..Default::default() });
    assert!(!taskbar_created(&mut other));
}

/// A 64-bit program's NOTIFYICONDATAW, NOTIFYICONIDENTIFIER and RECT
/// above 4 GiB (#2084): the data at an address whose low half is 0 (which
/// was NULL), read at its x64 offsets; the identifier read and the RECT
/// written whole; nothing written in the low 64 KiB.
#[test]
fn shell_notify_icon_and_get_rect_of_a_64_bit_program_above_4_gib_are_whole() {
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::nt6::testing::High;
    use crate::win32::GuestMemoryAt;
    const HEAP: u64 = 0x8_0000_0000;
    let _places = serial();
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = pid;
    let mut m = High::new();
    let shell = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| {
        let outcome = SystemCalls::call(ctx, m, "SHELL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).expect("handled");
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let add = Data { hwnd: 0x1234, id: 7, flags: NIF_MESSAGE | NIF_TIP, callback: 0x8001, tip: "Up high", ..Data::default() };
    m.write_bytes_at(HEAP, &add.bytes(8, true)).unwrap();
    assert_eq!(shell(&ctx, &mut m, "Shell_NotifyIconW", &[u64::from(NIM_ADD), HEAP]), 1);
    let icon = ctx.shared.borrow().gui.tray[0].clone();
    assert_eq!((icon.hwnd, icon.id, icon.callback, icon.tip.as_str()), (0x1234, 7, 0x8001, "Up high"));
    publish(vec![Placed { pid, hwnd: 0x1234, id: 7, guid: None, rect: Rect::new(900, 740, 916, 756), on_bar: true }], None, 0, &[]);
    // NOTIFYICONIDENTIFIER, 64-bit: cbSize, pad, hWnd at 8, uID at 16.
    let (ident, rect) = (HEAP + 0x1_0000, HEAP + 0x2_0000);
    m.write_bytes_at(ident, &[0; 40]).unwrap();
    m.write_u32_at(ident, 40).unwrap();
    m.write_u32_at(ident + 8, 0x1234).unwrap();
    m.write_u32_at(ident + 16, 7).unwrap();
    assert_eq!(shell(&ctx, &mut m, "Shell_NotifyIconGetRect", &[ident, rect]), u64::from(S_OK));
    let read: Vec<u32> = (0..4).map(|i| m.read_u32_at(rect + 4 * i).unwrap()).collect();
    assert_eq!(read, [900, 740, 916, 756]);
    let delete = Data { hwnd: 0x1234, id: 7, ..Data::default() };
    m.write_bytes_at(HEAP, &delete.bytes(8, true)).unwrap();
    assert_eq!(shell(&ctx, &mut m, "Shell_NotifyIconW", &[u64::from(NIM_DELETE), HEAP]), 1);
    assert!(ctx.shared.borrow().gui.tray.is_empty());
    publish(Vec::new(), None, 0, &[]);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
