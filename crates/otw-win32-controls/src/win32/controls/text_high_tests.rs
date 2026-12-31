//! The built-in LISTBOX, COMBOBOX and EDIT controls and DefWindowProc
//! read and write a 64-bit program's strings and buffers above 4 GiB at
//! their whole addresses (#2076), sent with SendMessageA as they are and
//! with SendMessageW through OTW's ANSI copy. Every pointer is at
//! 0x8_0000_0000 and up, its low half under 0x10000 (once taken for a
//! number); nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const WS_CHILD: u64 = 0x4000_0000;
const LBS_HASSTRINGS: u64 = 0x40;
const LBS_MULTIPLESEL: u64 = 0x8;
const CBS_DROPDOWN: u64 = 0x2;
const ES_MULTILINE: u64 = 0x4;

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ansi(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    at
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn ansi_at(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

fn wide_at(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A built-in control of `class` (a child of the test's frame, 0x20),
/// made by CreateWindowExA with its class name above 4 GiB.
fn control(ctx: &ApiContext, m: &mut High, class: &str, style: u64) -> u64 {
    let name = ansi(m, HEAP + 0xF000, class);
    let hwnd = user32(ctx, m, "CreateWindowExA", &[0, name, 0, WS_CHILD | style, 0, 0, 200, 100, 0x20, 1, 0, 0]);
    assert_ne!(hwnd, 0, "{class}: error {}", ctx.shared.borrow().last_error);
    hwnd
}

fn x64() -> (ApiContext, High) {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// LB_ADDSTRING, LB_INSERTSTRING, LB_FINDSTRING(EXACT), LB_SELECTSTRING,
/// LB_GETTEXT, LB_GETITEMRECT and LB_GETSELITEMS; CB_ADDSTRING,
/// CB_GETLBTEXT and a combo box's WM_SETTEXT / WM_GETTEXT; an edit's
/// WM_SETTEXT, EM_REPLACESEL, WM_GETTEXT, EM_GETLINE and EM_GETSEL; and
/// DefWindowProcA's WM_SETTEXT and WM_GETTEXT, with the A and W calls.
#[test]
fn controls_take_text_and_buffers_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    // The list.
    let list = control(&ctx, &mut m, "ListBox", LBS_HASSTRINGS | LBS_MULTIPLESEL);
    let one = ansi(&mut m, HEAP + 0x100, "one");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0180, 0, one]), 0);
    let two = wide(&mut m, HEAP + 0x200, "two");
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[list, 0x0180, 0, two]), 1);
    let zero = ansi(&mut m, HEAP, "zero");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0181, 0, zero]), 0, "LB_INSERTSTRING at 0 (its low half is 0)");
    let find = ansi(&mut m, HEAP + 0x300, "tw");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x018F, u64::MAX, find]), 2, "LB_FINDSTRING");
    let exact = wide(&mut m, HEAP + 0x380, "one");
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[list, 0x01A2, u64::MAX, exact]), 1, "LB_FINDSTRINGEXACT");
    let buffer = HEAP + 0x400;
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0189, 2, buffer]), 3);
    assert_eq!(ansi_at(&mut m, buffer), "two");
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[list, 0x0189, 0, buffer]), 4);
    assert_eq!(wide_at(&mut m, buffer), "zero");
    let rect = HEAP + 0x500;
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0198, 1, rect]), 1, "LB_GETITEMRECT");
    assert!(m.read_u32_at(rect + 12).unwrap() > 0, "its bottom");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0185, 1, 2]), 0, "LB_SETSEL item 2");
    let items = HEAP + 0x600;
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0191, 4, items]), 1, "LB_GETSELITEMS");
    assert_eq!(m.read_u32_at(items), Some(2));
    // The combo box.
    let combo = control(&ctx, &mut m, "ComboBox", CBS_DROPDOWN);
    let item = ansi(&mut m, HEAP + 0x700, "first");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0143, 0, item]), 0, "CB_ADDSTRING");
    let item = wide(&mut m, HEAP + 0x740, "second");
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[combo, 0x0143, 0, item]), 1);
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[combo, 0x0148, 1, buffer]), 6, "CB_GETLBTEXT");
    assert_eq!(wide_at(&mut m, buffer), "second");
    let typed = ansi(&mut m, HEAP + 0x780, "typed");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x000C, 0, typed]), 1);
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x000D, 16, buffer]), 5);
    assert_eq!(ansi_at(&mut m, buffer), "typed");
    // The edit.
    let edit = control(&ctx, &mut m, "Edit", ES_MULTILINE);
    let text = ansi(&mut m, HEAP + 0x800, "abc");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[edit, 0x000C, 0, text]), 1);
    let more = wide(&mut m, HEAP + 0x840, "de");
    let _ = user32(&ctx, &mut m, "SendMessageA", &[edit, 0x00B1, 3, 3]);
    let _ = user32(&ctx, &mut m, "SendMessageW", &[edit, 0x00C2, 0, more]);
    let tail = ansi(&mut m, HEAP + 0x880, "f");
    let _ = user32(&ctx, &mut m, "SendMessageA", &[edit, 0x00C2, 0, tail]);
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[edit, 0x000D, 16, buffer]), 6);
    assert_eq!(wide_at(&mut m, buffer), "abcdef");
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    m.write_bytes_at(buffer, &8u16.to_le_bytes()).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[edit, 0x00C4, 0, buffer]), 6, "EM_GETLINE");
    assert_eq!(m.read_bytes_at(buffer, 7).unwrap(), b"abcdef\xAA");
    let (start, end) = (HEAP + 0x900, HEAP + 0x908);
    let _ = user32(&ctx, &mut m, "SendMessageA", &[edit, 0x00B1, 1, 4]);
    let _ = user32(&ctx, &mut m, "SendMessageA", &[edit, 0x00B0, start, end]);
    assert_eq!((m.read_u32_at(start), m.read_u32_at(end)), (Some(1), Some(4)), "EM_GETSEL's DWORDs");
    // DefWindowProcA and W on the frame.
    let title = ansi(&mut m, HEAP + 0xA00, "Frame title");
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000C, 0, title]), 1);
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000D, 32, buffer]), 11);
    assert_eq!(ansi_at(&mut m, buffer), "Frame title");
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcW", &[0x20, 0x000D, 32, buffer]), 11);
    assert_eq!(wide_at(&mut m, buffer), "Frame title");
    nothing_low(&m);
}

/// #2365: WM_SETTEXT with no text (lParam 0) and a wParam, unused, that
/// holds something whose low half is 0 too: no text. The text was read
/// from the first argument of the call with the lParam's low half that
/// does not fit 32 bits, the wParam.
#[test]
fn no_text_is_no_text_whatever_the_wparam_holds() {
    let (ctx, mut m) = x64();
    let other = ansi(&mut m, HEAP, "Not the text");
    let before = ansi(&mut m, HEAP + 0x100, "Before");
    let buffer = HEAP + 0x400;
    for (class, style) in [("Edit", 0), ("Edit", ES_MULTILINE), ("ComboBox", CBS_DROPDOWN)] {
        let window = control(&ctx, &mut m, class, style);
        let _ = user32(&ctx, &mut m, "SendMessageA", &[window, 0x000C, 0, before]);
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[window, 0x000D, 16, buffer]), 6, "{class}");
        let _ = user32(&ctx, &mut m, "SendMessageA", &[window, 0x000C, other, 0]);
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[window, 0x000D, 16, buffer]), 0, "{class}: no text");
    }
    let _ = user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000C, 0, before]);
    let _ = user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000C, other, 0]);
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000D, 32, buffer]), 0, "DefWindowProc: no title");
    // WM_GETTEXT(count, buffer): a count with something above it that
    // has the buffer's low half is not where the text goes.
    let _ = user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000C, 0, before]);
    let count = 0x9_0000_0000 | (buffer & 0xFFFF_FFFF);
    m.write_bytes_at(count, &[0xAA; 8]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[0x20, 0x000D, count, buffer]), 6);
    assert_eq!(ansi_at(&mut m, buffer), "Before");
    assert_eq!(m.read_bytes_at(count, 8).unwrap(), [0xAA; 8], "nothing written there");
}
