//! A 64-bit program's RECT, POINT, SIZE and structure pointers in the
//! built-in controls' and DefWindowProc's messages are taken whole
//! (#2082): the edit's EM_SETRECT / EM_SETRECTNP / EM_GETRECT, the rich
//! edit's EM_POSFROMCHAR / EM_CHARFROMPOS / EM_EXGETSEL, the button's
//! BCM_GETIDEALSIZE, BCM_SETIMAGELIST / BCM_GETIMAGELIST, BCM_SETNOTE /
//! BCM_GETNOTE, BCM_SETSPLITINFO / BCM_GETSPLITINFO, and DefWindowProc's
//! WM_NCCALCSIZE and WM_WINDOWPOSCHANGING sent by the program to its own
//! window. Every pointer is at 0x8_0000_0000 and up, its low half under
//! 0x10000; nothing is written in the low 64 KiB.
//!
//! x64 layouts relied on: BUTTON_IMAGELIST (himl 0, margin 8, uAlign
//! 24), BUTTON_SPLITINFO (mask 0, himlGlyph 8, uSplitStyle 16, size 20),
//! WINDOWPOS (hwnd 0, hwndInsertAfter 8, x 16, y 20, cx 24, cy 28, flags
//! 32).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const WS_CHILD: u32 = 0x4000_0000;

type Proc = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32;

/// A message as a 64-bit program's SendMessage hands it on: the 32-bit
/// values, the whole ones relayed beside them.
fn send(ctx: &ApiContext, m: &mut High, proc: Proc, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn ints(m: &mut High, at: u64, values: &[i32]) -> u64 {
    m.write_bytes_at(at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    at
}

fn read_ints(m: &mut High, at: u64, n: usize) -> Vec<i32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn window(ctx: &ApiContext, hwnd: u32, class: &str, style: u32) -> u32 {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style: WS_CHILD | style, parent: 0x20, width: 120, height: 60, ..Default::default() });
    hwnd
}

fn x64() -> (ApiContext, High) {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

#[test]
fn edit_rectangles_and_rich_edit_points_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let edit: Proc = super::edit_proc;
    let multi = window(&ctx, 0x300, "Edit", 0x4);
    // EM_SETRECTNP then EM_GETRECT, the RECTs at a low half of 0.
    let given = ints(&mut m, HEAP, &[4, 3, 80, 40]);
    assert_eq!(send(&ctx, &mut m, edit, multi, 0x00B4, 0, given), 0, "EM_SETRECTNP");
    let out = HEAP + 0x100;
    assert_eq!(send(&ctx, &mut m, edit, multi, 0x00B2, 0, out), 0, "EM_GETRECT");
    let rect = read_ints(&mut m, out, 4);
    assert!(rect[2] > rect[0] && rect[3] > rect[1] && rect[2] <= 80, "the rectangle set: {rect:?}");
    // A single-line edit's (no rectangle of its own).
    let single = window(&ctx, 0x304, "Edit", 0);
    let out = HEAP + 0x200;
    assert_eq!(send(&ctx, &mut m, edit, single, 0x00B2, 0, out), 0);
    assert!(read_ints(&mut m, out, 4)[2] > 0, "its right");

    // The rich edit: EM_POSFROMCHAR's POINTL in wParam, EM_CHARFROMPOS's
    // in lParam, EM_EXGETSEL's CHARRANGE.
    let rich: Proc = super::rich_edit::rich_edit_proc;
    let control = window(&ctx, 0x308, "RICHEDIT", 0x4);
    let text = HEAP + 0x300;
    m.write_bytes_at(text, b"abc\0").unwrap();
    send(&ctx, &mut m, edit, control, 0x000C, 0, text);
    let point = ints(&mut m, HEAP + 0x400, &[-1, -1]);
    send(&ctx, &mut m, rich, control, 0x00D6, point, 2);
    let at = read_ints(&mut m, point, 2);
    assert!(at[0] >= 0 && at[1] >= 0, "character 2's place: {at:?}");
    let back = send(&ctx, &mut m, rich, control, 0x00D7, 0, point);
    assert_eq!(back, 2, "EM_CHARFROMPOS of it");
    let range = ints(&mut m, HEAP + 0x500, &[7, 7]);
    send(&ctx, &mut m, rich, control, 0x0434, 0, range);
    assert_eq!(read_ints(&mut m, range, 2), [0, 0], "EM_EXGETSEL");
    nothing_low(&m);
}

#[test]
fn button_structures_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let button: Proc = super::button_proc;
    let push = window(&ctx, 0x400, "Button", 0);
    // BCM_GETIDEALSIZE: a SIZE in and out.
    let size = ints(&mut m, HEAP, &[0, 0]);
    assert_eq!(send(&ctx, &mut m, button, push, 0x1601, 0, size), 1, "BCM_GETIDEALSIZE");
    assert_eq!(read_ints(&mut m, size, 2), [120, 60], "an empty push button's: its size");
    // BCM_SETIMAGELIST and BCM_GETIMAGELIST: the margins and alignment.
    let list = HEAP + 0x100;
    m.write_bytes_at(list, &[0; 32]).unwrap();
    m.write_bytes_at(list, &0x7_0000u64.to_le_bytes()).unwrap();
    ints(&mut m, list + 8, &[1, 2, 3, 4, 2]);
    assert_eq!(send(&ctx, &mut m, button, push, 0x1602, 0, list), 1, "BCM_SETIMAGELIST");
    let back = HEAP + 0x200;
    m.write_bytes_at(back, &[0xAA; 32]).unwrap();
    assert_eq!(send(&ctx, &mut m, button, push, 0x1603, 0, back), 1, "BCM_GETIMAGELIST");
    assert_eq!(m.read_u64_at(back), Some(0x7_0000), "himl, 8 bytes");
    assert_eq!(read_ints(&mut m, back + 8, 5), [1, 2, 3, 4, 2], "margin and uAlign");
    // A command link's note: BCM_SETNOTE, then BCM_GETNOTE with its
    // size's DWORD in wParam above 4 GiB too.
    let link = window(&ctx, 0x404, "Button", 0xE);
    let note = HEAP + 0x300;
    m.write_bytes_at(note, &"Note\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    assert_eq!(send(&ctx, &mut m, button, link, 0x1609, 0, note), 1, "BCM_SETNOTE");
    let (count, buffer) = (HEAP + 0x400, HEAP + 0x500);
    ints(&mut m, count, &[16]);
    assert_eq!(send(&ctx, &mut m, button, link, 0x160A, count, buffer), 1, "BCM_GETNOTE");
    assert_eq!(crate::win32::unicode::read_wstr_at(&mut m, buffer), "Note".encode_utf16().collect::<Vec<u16>>());
    ints(&mut m, count, &[2]);
    assert_eq!(send(&ctx, &mut m, button, link, 0x160A, count, buffer), 0, "too small");
    assert_eq!(read_ints(&mut m, count, 1), [5], "the size needed");
    // BCM_SETSPLITINFO and BCM_GETSPLITINFO: BCSIF_STYLE | BCSIF_SIZE.
    let split = window(&ctx, 0x408, "Button", 0xC);
    let info = HEAP + 0x600;
    m.write_bytes_at(info, &[0; 28]).unwrap();
    ints(&mut m, info, &[0xC]);
    ints(&mut m, info + 16, &[0x4, 20, 18]);
    assert_eq!(send(&ctx, &mut m, button, split, 0x1607, 0, info), 1, "BCM_SETSPLITINFO");
    let got = HEAP + 0x700;
    m.write_bytes_at(got, &[0; 28]).unwrap();
    ints(&mut m, got, &[0xC]);
    assert_eq!(send(&ctx, &mut m, button, split, 0x1608, 0, got), 1, "BCM_GETSPLITINFO");
    assert_eq!(read_ints(&mut m, got + 16, 3), [0x4, 20, 18]);
    nothing_low(&m);
}

#[test]
fn def_window_proc_takes_its_own_windows_structures_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    // WM_NCCALCSIZE (wParam FALSE): the frame's RECT, less its borders.
    let rect = ints(&mut m, HEAP, &[10, 20, 210, 120]);
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x0083, 0, rect]), 0, "WM_NCCALCSIZE");
    let client = read_ints(&mut m, rect, 4);
    assert!(client[0] >= 10 && client[2] <= 210 && client[2] >= client[0], "the client rectangle: {client:?}");
    // WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED with SWP_NOSIZE |
    // SWP_NOMOVE: the WINDOWPOS read where it is.
    let pos = HEAP + 0x100;
    m.write_bytes_at(pos, &[0; 40]).unwrap();
    m.write_bytes_at(pos, &0x20u64.to_le_bytes()).unwrap();
    ints(&mut m, pos + 16, &[5, 6, 300, 200, 0x3]);
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x0046, 0, pos]), 0, "WM_WINDOWPOSCHANGING");
    assert_eq!(read_ints(&mut m, pos + 24, 2), [300, 200], "SWP_NOSIZE: its size left alone");
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x0047, 0, pos]), 0, "WM_WINDOWPOSCHANGED");
    nothing_low(&m);
}
