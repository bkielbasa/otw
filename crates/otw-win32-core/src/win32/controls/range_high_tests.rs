//! Round 20 of #2028: a 64-bit program's pointers in the built-in
//! controls' messages that were still used cut are taken whole: the
//! scroll bar's SBM_GETRANGE (two LPINTs), the progress bar's
//! PBM_GETRANGE (a PBRANGE), the combo box's CB_GETDROPPEDCONTROLRECT (a
//! RECT) and the rich edit's EM_STREAMIN (an EDITSTREAM, its callback
//! called). Every pointer is at 0x8_0002_0000 and up; at its low half
//! (0x2_0000 and up, a mapped address of the program's) is a decoy that
//! must survive, and nothing is written in the low 64 KiB. Each answer is
//! the one the same call with its pointers below 4 GiB gets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

/// Where the program's pointers are: above 4 GiB, or below it.
const HIGH: u64 = 0x8_0002_0000;
const LOW: u64 = 0x2_0000;
const DECOY: u8 = 0x5A;
const WS_CHILD: u32 = 0x4000_0000;

type Proc = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32;

/// A message as a 64-bit program's SendMessage hands it on: the 32-bit
/// values, the whole ones relayed beside them.
fn send(ctx: &ApiContext, m: &mut High, proc: Proc, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

fn x64() -> (ApiContext, High) {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn window(ctx: &ApiContext, hwnd: u32, class: &str, style: u32) -> u32 {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style: WS_CHILD | style, parent: 0x20, width: 120, height: 60, ..Default::default() });
    hwnd
}

/// The decoys at the low halves of the high pointers (0x2_0000..), the
/// bytes a cut write would change.
fn decoys(m: &mut High) {
    m.write_bytes_at(LOW, &[DECOY; 0x400]).unwrap();
}

fn decoys_survive(m: &mut High) {
    assert_eq!(m.read_bytes_at(LOW, 0x400).unwrap(), vec![DECOY; 0x400], "a decoy at a low half changed");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written in the low 64 KiB: {written:x?}");
}

fn ints(m: &mut High, at: u64, n: usize) -> Vec<i32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
}

/// SBM_GETRANGE, PBM_GETRANGE and CB_GETDROPPEDCONTROLRECT at `base`:
/// what each answered and wrote.
fn ranges(base: u64) -> (Vec<u32>, Vec<i32>, High) {
    let (ctx, mut m) = x64();
    if base == HIGH {
        decoys(&mut m);
    }
    // SBM_SETRANGE 3..77, then SBM_GETRANGE(&min, &max).
    let bar: Proc = super::scroll_bar::scrollbar_proc;
    let scroll = window(&ctx, 0x300, "ScrollBar", 0);
    send(&ctx, &mut m, bar, scroll, 0x00E2, 3, 77);
    m.write_bytes_at(base + 0x100, &[0; 8]).unwrap();
    let got = send(&ctx, &mut m, bar, scroll, 0x00E3, base + 0x100, base + 0x104);
    // PBM_SETRANGE32 -5..250, then PBM_GETRANGE(TRUE, &range).
    let progress: Proc = super::progress::progress_proc;
    let bar_hwnd = window(&ctx, 0x304, "msctls_progress32", 0);
    send(&ctx, &mut m, progress, bar_hwnd, 0x0406, -5i32 as u32 as u64, 250);
    m.write_bytes_at(base + 0x200, &[0; 8]).unwrap();
    let low_bound = send(&ctx, &mut m, progress, bar_hwnd, 0x0407, 1, base + 0x200);
    // CB_GETDROPPEDCONTROLRECT(0, &rect).
    let combo: Proc = super::combo::combo_proc;
    let box_hwnd = window(&ctx, 0x308, "ComboBox", 0x3);
    m.write_bytes_at(base + 0x300, &[0; 16]).unwrap();
    let dropped = send(&ctx, &mut m, combo, box_hwnd, 0x0152, 0, base + 0x300);
    let written = [ints(&mut m, base + 0x100, 2), ints(&mut m, base + 0x200, 2), ints(&mut m, base + 0x300, 4)].concat();
    (vec![got, low_bound, dropped], written, m)
}

#[test]
fn ranges_and_the_dropped_rectangle_above_4_gib_are_written_whole() {
    let (low_answers, low_written, _) = ranges(LOW);
    assert_eq!(&low_written[..4], [3, 77, -5, 250], "the ranges, below 4 GiB");
    let (answers, written, mut m) = ranges(HIGH);
    assert_eq!(answers, low_answers, "the answers above 4 GiB as below");
    assert_eq!(written, low_written, "what is written above 4 GiB as below");
    assert!(written[6] > written[4] && written[7] > written[5], "the dropped rectangle: {written:?}");
    decoys_survive(&mut m);
}

/// EM_STREAMIN(SF_TEXT, &EDITSTREAM) with the structure at `base`: the
/// callback called and its cookie. (x64 EDITSTREAM, packed to 4 bytes:
/// dwCookie 0, dwError 8, pfnCallback 12.)
fn streamed(base: u64) -> (u64, u64, High) {
    let (ctx, mut m) = x64();
    if base == HIGH {
        decoys(&mut m);
    }
    let at = base + 0x40;
    m.write_bytes_at(at, &[0; 20]).unwrap();
    m.write_bytes_at(at, &0x1_2345_6789u64.to_le_bytes()).unwrap();
    m.write_bytes_at(at + 12, &0x7_0040_1000u64.to_le_bytes()).unwrap();
    let rich: Proc = super::rich_edit::rich_edit_proc;
    let control = window(&ctx, 0x30C, "RICHEDIT50W", 0x4);
    send(&ctx, &mut m, rich, control, 0x0449, 1, at);
    let (func, args) = m.low.calls.first().cloned().expect("the callback called");
    (func, args[0], m)
}

#[test]
fn a_rich_edits_edit_stream_above_4_gib_is_read_whole() {
    let low = streamed(LOW);
    assert_eq!((low.0, low.1), (0x7_0040_1000, 0x1_2345_6789), "below 4 GiB");
    let (func, cookie, mut m) = streamed(HIGH);
    assert_eq!((func, cookie), (low.0, low.1), "the callback and cookie above 4 GiB as below");
    decoys_survive(&mut m);
}
