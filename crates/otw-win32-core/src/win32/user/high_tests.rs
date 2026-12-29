//! A 64-bit program's RECTs and POINTs above 4 GiB are read and written
//! whole (#2019): Qt 6 and Chromium keep them on stacks and in heaps
//! whose low halves are another place's (the 64-bit MSYS2 runtime's heap
//! at 0x8_0000_0000 has a low half of 0). Nothing is written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn rect(m: &mut High, at: u64) -> [i32; 4] {
    let bytes = m.read_bytes_at(at, 16).unwrap();
    [0, 4, 8, 12].map(|i| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()))
}

fn set(m: &mut High, at: u64, r: [i32; 4]) -> u64 {
    let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn rectangle_calls_read_and_write_rects_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let (a, b, c) = (HEAP, HEAP + 0x20, HEAP + 0x40);
    assert_eq!(user32(&ctx, &mut m, "SetRect", &[a, 10, 20, 110, 220]), 1);
    assert_eq!(rect(&mut m, a), [10, 20, 110, 220]);
    assert_eq!(user32(&ctx, &mut m, "CopyRect", &[b, a]), 1);
    assert_eq!(rect(&mut m, b), [10, 20, 110, 220]);
    assert_eq!(user32(&ctx, &mut m, "EqualRect", &[a, b]), 1);
    assert_eq!(user32(&ctx, &mut m, "OffsetRect", &[b, 5, (-5i64) as u64]), 1);
    assert_eq!(rect(&mut m, b), [15, 15, 115, 215]);
    assert_eq!(user32(&ctx, &mut m, "InflateRect", &[b, 1, 2]), 1);
    assert_eq!(rect(&mut m, b), [14, 13, 116, 217]);
    assert_eq!(user32(&ctx, &mut m, "IntersectRect", &[c, a, b]), 1);
    assert_eq!(rect(&mut m, c), [14, 20, 110, 217]);
    assert_eq!(user32(&ctx, &mut m, "UnionRect", &[c, a, b]), 1);
    assert_eq!(rect(&mut m, c), [10, 13, 116, 220]);
    assert_eq!(user32(&ctx, &mut m, "IsRectEmpty", &[a]), 0);
    assert_eq!(user32(&ctx, &mut m, "SetRectEmpty", &[c]), 1);
    assert_eq!(rect(&mut m, c), [0; 4]);
    low_half_untouched(&m);
}

#[test]
fn adjust_window_rect_and_points_reach_structures_above_4_gib_whole() {
    // AdjustWindowRectExForDpi took the RECT as a u32 address (#2019).
    let (ctx, mut m) = x64();
    const WS_OVERLAPPEDWINDOW: u64 = 0x00CF_0000;
    let client = [0, 0, 640, 480];
    let at = set(&mut m, HEAP, client);
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectEx", &[at, WS_OVERLAPPEDWINDOW, 0, 0]), 1);
    let own = rect(&mut m, at);
    assert!(own[0] < 0 && own[1] < 0 && own[2] > 640 && own[3] > 480, "{own:?}");
    // At the process's DPI: the same answer; at 144 a wider frame.
    let at = set(&mut m, HEAP + 0x20, client);
    let dpi = u64::from(crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi());
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectExForDpi", &[at, WS_OVERLAPPEDWINDOW, 0, 0, dpi]), 1);
    assert_eq!(rect(&mut m, at), own);
    let at = set(&mut m, HEAP + 0x40, client);
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectExForDpi", &[at, WS_OVERLAPPEDWINDOW, 0, 0, 2 * dpi]), 1);
    let scaled = rect(&mut m, at);
    assert!(scaled[0] < own[0] && scaled[1] < own[1], "{scaled:?} against {own:?}");
    // GetCursorPos, ClientToScreen and MapWindowPoints of the desktop
    // (whose client area is the screen's): POINTs at the whole address.
    let point = HEAP + 0x80;
    m.write_bytes_at(point, &[0xAA; 8]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetCursorPos", &[point]), 1);
    let (x, y) = ctx.shared.borrow().gui.cursor;
    assert_eq!((m.read_u32_at(point), m.read_u32_at(point + 4)), (Some(x as u32), Some(y as u32)));
    m.write_u32_at(point, 7).unwrap();
    m.write_u32_at(point + 4, 9).unwrap();
    let desktop = u64::from(crate::win32::user::DESKTOP_HWND);
    assert_eq!(user32(&ctx, &mut m, "ClientToScreen", &[desktop, point]), 1);
    assert_eq!((m.read_u32_at(point), m.read_u32_at(point + 4)), (Some(7), Some(9)));
    let points = set(&mut m, HEAP + 0xA0, [1, 2, 3, 4]);
    let _ = user32(&ctx, &mut m, "MapWindowPoints", &[desktop, desktop, points, 2]);
    assert_eq!(rect(&mut m, points), [1, 2, 3, 4]);
    low_half_untouched(&m);
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

/// A window made by the A calls with every string above 4 GiB: the
/// class registered from a WNDCLASSA up there, the window's class and
/// title, and the window itself.
fn high_window(ctx: &ApiContext, m: &mut High) -> u64 {
    let class = put(m, HEAP + 0x100, "OtwHighClass");
    // WNDCLASSA (64-bit): style at 0 (CS_GLOBALCLASS: any hInstance makes a
    // window of it, #2716), lpfnWndProc at 8, lpszClassName at 64.
    m.write_bytes_at(HEAP, &[0; 72]).unwrap();
    m.write_u64_at(HEAP, 0x4000).unwrap();
    m.write_u64_at(HEAP + 8, 0x40_1000).unwrap();
    m.write_u64_at(HEAP + 64, class).unwrap();
    assert!(user32(ctx, m, "RegisterClassA", &[HEAP]) >= 0xC000);
    // GetClassInfoA finds it by the name up there, and gives the name's
    // pointer back whole.
    let info = HEAP + 0x180;
    assert_eq!(user32(ctx, m, "GetClassInfoA", &[0, class, info]), 1);
    assert_eq!(m.read_u64_at(info + 64), Some(class));
    // The class's name in a copy of its own up there.
    let named = put(m, HEAP + 0x300, "OtwHighClass");
    let title = put(m, HEAP + 0x340, "High title");
    // (The program's window procedure answers 1: WM_NCCREATE goes on.)
    m.low.result = 1;
    let hwnd = user32(ctx, m, "CreateWindowExA", &[0, named, title, 0, 0, 0, 100, 50, 0, 0, 0, 0]);
    assert_ne!(hwnd, 0, "error {}, windows {}", ctx.shared.borrow().last_error, ctx.shared.borrow().gui.windows.len());
    m.take_calls();
    hwnd
}

/// USER32's window, class, property, placement, cursor, keyboard and
/// layout calls read and write a 64-bit program's strings and structures
/// above 4 GiB whole (#2028).
#[test]
fn window_and_class_calls_take_their_strings_and_structures_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let hwnd = high_window(&ctx, &mut m);
    let out = HEAP + 0x400;
    assert_eq!(user32(&ctx, &mut m, "GetClassNameA", &[hwnd, out, 32]), 12);
    assert_eq!(text(&mut m, out), "OtwHighClass");
    let title = put(&mut m, HEAP + 0x440, "High title");
    let class = put(&mut m, HEAP + 0x460, "OtwHighClass");
    assert_eq!(user32(&ctx, &mut m, "FindWindowA", &[class, title]), hwnd);
    // GetWindowThreadProcessId's process id out.
    let pid_out = HEAP + 0x480;
    m.write_u32_at(pid_out, 0xAAAA_AAAA).unwrap();
    assert_ne!(user32(&ctx, &mut m, "GetWindowThreadProcessId", &[hwnd, pid_out]), 0);
    assert_eq!(m.read_u32_at(pid_out), Some(pid));
    // A property named by a string up there.
    let prop = put(&mut m, HEAP + 0x4C0, "OtwProp");
    assert_eq!(user32(&ctx, &mut m, "SetPropA", &[hwnd, prop, 0x55]), 1);
    let again = put(&mut m, HEAP + 0x4E0, "otwprop");
    assert_eq!(user32(&ctx, &mut m, "GetPropA", &[hwnd, again]), 0x55);
    // WINDOWPLACEMENT: its length and showCmd (SW_SHOWNORMAL).
    let placement = HEAP + 0x500;
    assert_eq!(user32(&ctx, &mut m, "GetWindowPlacement", &[hwnd, placement]), 1);
    assert_eq!((m.read_u32_at(placement), m.read_u32_at(placement + 8)), (Some(44), Some(1)));
    // CURSORINFO (64-bit): flags at 4, hCursor at 8, the point at 16.
    let cursor = HEAP + 0x580;
    m.write_bytes_at(cursor, &[0xAA; 24]).unwrap();
    m.write_u32_at(cursor, 24).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetCursorInfo", &[cursor]), 1);
    let (x, y) = ctx.shared.borrow().gui.cursor;
    assert_eq!((m.read_u32_at(cursor + 16), m.read_u32_at(cursor + 20)), (Some(x as u32), Some(y as u32)));
    assert_ne!(m.read_u32_at(cursor + 4), Some(0xAAAA_AAAA));
    // The 256 keys' states.
    let keys = HEAP + 0x600;
    m.write_bytes_at(keys, &[0xAA; 256]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetKeyboardState", &[keys]), 1);
    assert_eq!(m.read_bytes_at(keys + 0x41, 1), Some(vec![0]));
    let layout = HEAP + 0x700;
    m.write_u32_at(layout, 0xAAAA_AAAA).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetProcessDefaultLayout", &[layout]), 1);
    assert_eq!(m.read_u32_at(layout), Some(0));
    // A registered message's name up there: the same message each time.
    let message = put(&mut m, HEAP + 0x740, "OtwHighMessage");
    let id = user32(&ctx, &mut m, "RegisterWindowMessageA", &[message]);
    assert!(id >= 0xC000, "{id:#x}");
    let same = put(&mut m, HEAP + 0x780, "OtwHighMessage");
    assert_eq!(user32(&ctx, &mut m, "RegisterWindowMessageA", &[same]), id);
    low_half_untouched(&m);
}

/// A message loop's MSG above 4 GiB: PeekMessage writes it whole,
/// TranslateMessage and DispatchMessage read it there; BeginPaint's
/// PAINTSTRUCT and the scroll calls' outs and SCROLLINFO too (#2028).
#[test]
fn message_paint_and_scroll_structures_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let hwnd = high_window(&ctx, &mut m);
    assert_eq!(user32(&ctx, &mut m, "PostMessageA", &[hwnd, 0x0401, 7, 9]), 1);
    let msg = HEAP + 0x800;
    m.write_bytes_at(msg, &[0xAA; 48]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "PeekMessageA", &[msg, hwnd, 0x0401, 0x0401, 1]), 1);
    // MSG (64-bit): hwnd at 0, message at 8, wParam at 16, lParam at 24.
    assert_eq!(m.read_u64_at(msg), Some(hwnd));
    assert_eq!(m.read_u32_at(msg + 8), Some(0x0401));
    assert_eq!((m.read_u64_at(msg + 16), m.read_u64_at(msg + 24)), (Some(7), Some(9)));
    assert_eq!(user32(&ctx, &mut m, "TranslateMessage", &[msg]), 0);
    let _ = user32(&ctx, &mut m, "DispatchMessageA", &[msg]);
    // PAINTSTRUCT (64-bit): hdc at 0.
    let paint = HEAP + 0x880;
    let hdc = user32(&ctx, &mut m, "BeginPaint", &[hwnd, paint]);
    assert_ne!(hdc, 0);
    assert_eq!(m.read_u32_at(paint), Some(hdc as u32));
    assert_eq!(user32(&ctx, &mut m, "EndPaint", &[hwnd, paint]), 1);
    // SCROLLINFO set and read back (SIF_RANGE | SIF_POS), GetScrollRange's outs.
    let set_info = HEAP + 0x900;
    for (offset, value) in [(0, 28u32), (4, 5), (8, 0), (12, 100), (16, 0), (20, 30)] {
        m.write_u32_at(set_info + offset, value).unwrap();
    }
    let _ = user32(&ctx, &mut m, "SetScrollInfo", &[hwnd, 0, set_info, 0]);
    let get_info = HEAP + 0x940;
    m.write_u32_at(get_info, 28).unwrap();
    m.write_u32_at(get_info + 4, 5).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetScrollInfo", &[hwnd, 0, get_info]), 1);
    assert_eq!((m.read_u32_at(get_info + 12), m.read_u32_at(get_info + 20)), (Some(100), Some(30)));
    let (min, max) = (HEAP + 0x980, HEAP + 0x984);
    m.write_bytes_at(min, &[0xAA; 8]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetScrollRange", &[hwnd, 0, min, max]), 1);
    assert_eq!((m.read_u32_at(min), m.read_u32_at(max)), (Some(0), Some(100)));
    low_half_untouched(&m);
}

/// GetUpdateRect writes a RECT whose address has a low half of 0
/// (0x9_0000_0000): NULL is the whole pointer's 0, not its low half's
/// (#2123). It gets what a RECT elsewhere up there gets.
#[test]
fn get_update_rect_writes_a_rect_whose_low_half_is_0() {
    let (ctx, mut m) = x64();
    let hwnd = high_window(&ctx, &mut m);
    let _ = user32(&ctx, &mut m, "InvalidateRect", &[hwnd, 0, 0]);
    let (zero_low, elsewhere) = (HEAP + 0x1_0000_0000, HEAP + 0xA00);
    let unwritten = [0xAAAA_AAAAu32 as i32; 4];
    set(&mut m, zero_low, unwritten);
    set(&mut m, elsewhere, unwritten);
    let updated = user32(&ctx, &mut m, "GetUpdateRect", &[hwnd, elsewhere, 0]);
    assert_eq!(user32(&ctx, &mut m, "GetUpdateRect", &[hwnd, zero_low, 0]), updated);
    assert_ne!(rect(&mut m, elsewhere), unwritten);
    assert_eq!(rect(&mut m, zero_low), rect(&mut m, elsewhere), "written at the whole address");
    low_half_untouched(&m);
}

/// The A string calls on strings above 4 GiB, and the pointers they
/// return, whole (#2028): CharNextA, CharPrevA, CharUpperA,
/// CharLowerBuffA, OemToCharA, CharNextW, CharPrevW, CharUpperW;
/// UnpackDDElParam's UINT_PTR outs.
#[test]
fn string_calls_read_write_and_return_pointers_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let s = put(&mut m, HEAP + 0x100, "ab");
    assert_eq!(user32(&ctx, &mut m, "CharNextA", &[s]), s + 1);
    assert_eq!(user32(&ctx, &mut m, "CharNextA", &[s + 2]), s + 2);
    assert_eq!(user32(&ctx, &mut m, "CharPrevA", &[s, s + 2]), s + 1);
    assert_eq!(user32(&ctx, &mut m, "CharUpperA", &[s]), s);
    assert_eq!(text(&mut m, s), "AB");
    assert_eq!(user32(&ctx, &mut m, "CharLowerBuffA", &[s, 1]), 1);
    assert_eq!(text(&mut m, s), "aB");
    let copy = HEAP + 0x140;
    assert_eq!(user32(&ctx, &mut m, "OemToCharA", &[s, copy]), 1);
    assert_eq!(text(&mut m, copy), "aB");
    // The W forms (unicode/native.rs) give their pointers back whole.
    let w = HEAP + 0x200;
    m.write_bytes_at(w, &[b'q', 0, b'r', 0, 0, 0]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "CharNextW", &[w]), w + 2);
    assert_eq!(user32(&ctx, &mut m, "CharPrevW", &[w, w + 4]), w + 2);
    assert_eq!(user32(&ctx, &mut m, "CharUpperW", &[w]), w);
    assert_eq!(m.read_bytes_at(w, 4), Some(vec![b'Q', 0, b'R', 0]));
    // UnpackDDElParam(WM_DDE_REQUEST, lParam, &lo, &hi): UINT_PTRs (a
    // WM_DDE_ACK's lParam is a block's handle, #2261).
    let (lo, hi) = (HEAP + 0x240, HEAP + 0x248);
    m.write_bytes_at(lo, &[0xAA; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "UnpackDDElParam", &[0x3E6, 0x0002_0001, lo, hi]), 1);
    assert_eq!((m.read_u64_at(lo), m.read_u64_at(hi)), (Some(1), Some(2)));
    low_half_untouched(&m);
}

/// The hook procedures get a 64-bit program's MSG above 4 GiB whole
/// (WH_GETMESSAGE from PeekMessage, WH_MSGFILTER from CallMsgFilter and
/// IsDialogMessage; DispatchMessage reads it there, and a wide wParam or
/// lParam in it reaches the window procedure whole), CallNextHookEx hands
/// on its wParam and lParam whole,
/// WH_CALLWNDPROC's CWPSTRUCT (x64: lParam at 0, wParam at 8, message at
/// 16, hwnd at 24) holds a message's whole values, and HCBT_CREATEWND's
/// CBT_CREATEWND, in OTW's scratch memory, points at its CREATESTRUCT
/// zero-extended (#2062).
#[test]
fn hooks_are_given_and_hand_on_structures_above_4_gib_whole() {
    const GETMSG_FIRST: u64 = 0x40_2000;
    const GETMSG_LAST: u64 = 0x40_2100;
    const FILTER: u64 = 0x40_2200;
    const CALLWNDPROC: u64 = 0x40_2300;
    const CBT: u64 = 0x40_2400;
    let (ctx, mut m) = x64();
    let hwnd = high_window(&ctx, &mut m);
    let me = u64::from(m.current_thread());
    let first = user32(&ctx, &mut m, "SetWindowsHookExA", &[3, GETMSG_FIRST, 0, me]);
    let last = user32(&ctx, &mut m, "SetWindowsHookExA", &[3, GETMSG_LAST, 0, me]);
    assert!(first != 0 && last != 0);
    assert_eq!(user32(&ctx, &mut m, "PostMessageA", &[hwnd, 0x0401, 7, 9]), 1);
    let msg = HEAP + 0x800;
    m.write_bytes_at(msg, &[0xAA; 48]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "PeekMessageA", &[msg, hwnd, 0x0401, 0x0401, 1]), 1);
    let calls = m.take_calls();
    assert!(calls.contains(&(GETMSG_LAST, vec![0, 1, msg])), "{calls:x?}");
    // DispatchMessage reads the MSG up there, not at its low half.
    let _ = user32(&ctx, &mut m, "DispatchMessageA", &[msg]);
    assert_eq!(m.take_calls(), vec![(0x40_1000, vec![hwnd, 0x0401, 7, 9])]);
    let other = HEAP + 0x880;
    m.write_bytes_at(other, &[0; 48]).unwrap();
    for (offset, value) in [(0, hwnd), (8, 0x0403), (16, HEAP + 1), (24, HEAP + 2)] {
        m.write_u64_at(other + offset, value).unwrap();
    }
    let _ = user32(&ctx, &mut m, "DispatchMessageA", &[other]);
    assert_eq!(m.take_calls(), vec![(0x40_1000, vec![hwnd, 0x0403, HEAP + 1, HEAP + 2])]);
    // CallNextHookEx outside the hooks: the ones after `last`, with the
    // program's values whole.
    let wide = HEAP + 0x55;
    let _ = user32(&ctx, &mut m, "CallNextHookEx", &[last, 0, wide, msg]);
    assert_eq!(m.take_calls(), vec![(GETMSG_FIRST, vec![0, wide, msg])]);
    // WH_MSGFILTER (-1): CallMsgFilterA's MSG and IsDialogMessageA's.
    assert_ne!(user32(&ctx, &mut m, "SetWindowsHookExA", &[u64::MAX, FILTER, 0, me]), 0);
    assert_eq!(user32(&ctx, &mut m, "CallMsgFilterA", &[msg, 0x4000]), 1);
    assert_eq!(m.take_calls(), vec![(FILTER, vec![0x4000, 0, msg])]);
    assert_eq!(user32(&ctx, &mut m, "IsDialogMessageA", &[hwnd, msg]), 1);
    assert!(m.take_calls().contains(&(FILTER, vec![0, 0, msg])));
    // WH_CALLWNDPROC: the CWPSTRUCT holds SendMessage's values whole.
    assert_ne!(user32(&ctx, &mut m, "SetWindowsHookExA", &[4, CALLWNDPROC, 0, me]), 0);
    let (w, l) = (HEAP + 0x11, HEAP + 0x22);
    let _ = user32(&ctx, &mut m, "SendMessageA", &[hwnd, 0x0402, w, l]);
    let calls = m.take_calls();
    let cwp = calls.iter().find(|c| c.0 == CALLWNDPROC).map(|c| c.1[2]).expect("the hook is called");
    assert!(cwp < 1 << 32, "OTW's own structure: {cwp:#x}");
    assert_eq!((m.read_u64_at(cwp), m.read_u64_at(cwp + 8)), (Some(l), Some(w)));
    assert_eq!((m.read_u32_at(cwp + 16), m.read_u64_at(cwp + 24)), (Some(0x0402), Some(hwnd)));
    // WH_CBT's HCBT_CREATEWND (it answers 1: the window is refused).
    assert_ne!(user32(&ctx, &mut m, "SetWindowsHookExA", &[5, CBT, 0, me]), 0);
    let class = put(&mut m, HEAP + 0xA00, "OtwHighClass");
    assert_eq!(user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, 0, 0, 0, 10, 10, 0, 0, 0, 0]), 0);
    let calls = m.take_calls();
    let cbt = calls.iter().find(|c| c.0 == CBT && c.1[0] == 3).map(|c| c.1[2]).expect("HCBT_CREATEWND");
    let cs = m.read_u64_at(cbt).unwrap();
    assert!(cs != 0 && cs < 1 << 32, "lpcs zero-extended: {cs:#x}");
    low_half_untouched(&m);
}

/// CreateWindowExA's CREATESTRUCT (x64: lpCreateParams at 0, hInstance
/// 8, hMenu 16, hwndParent 24, cy 32, cx 36, y 40, x 44, style 48,
/// lpszName 56, lpszClass 64, dwExStyle 72; 80 bytes) has a 64-bit
/// program's names, lpParam, hInstance and child id whole in WM_NCCREATE
/// and WM_CREATE; a NULL lpParam stays NULL beside a class name whose low
/// half is 0 (it was taken for the name's pointer); DefWindowProcA's
/// WM_NCCREATE takes the title from above 4 GiB (#2063).
#[test]
fn create_struct_has_a_64_bit_programs_names_and_values_whole() {
    const WS_CHILD: u64 = 0x4000_0000;
    let (ctx, mut m) = x64();
    let parent = high_window(&ctx, &mut m);
    let class = put(&mut m, 0x9_0000_0000, "OtwHighClass");
    let title = put(&mut m, HEAP + 0xB00, "Child up there");
    let (instance, id) = (0x1_4000_0000u64, 0x7_0000_0007u64);
    let hwnd = user32(&ctx, &mut m, "CreateWindowExA", &[0x200, class, title, WS_CHILD, 1, 2, 30, 40, parent, id, instance, 0]);
    assert_ne!(hwnd, 0);
    let calls = m.take_calls();
    let created: Vec<u64> = calls.iter().filter(|c| c.1.len() == 4 && c.1[0] == hwnd && matches!(c.1[1], 0x81 | 0x01)).map(|c| c.1[3]).collect();
    assert_eq!(created.len(), 2, "WM_NCCREATE and WM_CREATE: {calls:x?}");
    let cs = created[0];
    assert!(cs < 1 << 32, "OTW's own structure");
    let field = |m: &mut High, offset: u64| m.read_u64_at(cs + offset).unwrap();
    assert_eq!(field(&mut m, 0), 0, "lpCreateParams NULL");
    assert_eq!((field(&mut m, 8), field(&mut m, 16), field(&mut m, 24)), (instance, id, parent));
    assert_eq!((m.read_u32_at(cs + 32), m.read_u32_at(cs + 36), m.read_u32_at(cs + 40), m.read_u32_at(cs + 44)), (Some(40), Some(30), Some(2), Some(1)));
    assert_eq!(m.read_u32_at(cs + 48), Some(WS_CHILD as u32));
    assert_eq!((field(&mut m, 56), field(&mut m, 64)), (title, class));
    assert_eq!(m.read_u32_at(cs + 72), Some(0x200));
    // A program's own lpParam up there, whole.
    let param = HEAP + 0xC00;
    let other = user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, WS_CHILD, 0, 0, 5, 5, parent, 8, 0, param]);
    assert_ne!(other, 0);
    let calls = m.take_calls();
    let cs = calls.iter().find(|c| c.1.len() == 4 && c.1[0] == other && c.1[1] == 0x81).map(|c| c.1[3]).unwrap();
    assert_eq!((m.read_u64_at(cs), m.read_u64_at(cs + 56)), (Some(param), Some(0)));
    // DefWindowProcA's WM_NCCREATE: the window's title from lpszName.
    let renamed = put(&mut m, HEAP + 0xD00, "Renamed");
    m.write_u64_at(cs + 56, renamed).unwrap();
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[other, 0x81, 0, cs]), 1);
    // (GetWindowText would ask the program's procedure: the record.)
    let title = ctx.shared.borrow().gui.window(other as u32).map(|w| w.title.clone());
    assert_eq!(title.as_deref(), Some("Renamed"));
    low_half_untouched(&m);
}
