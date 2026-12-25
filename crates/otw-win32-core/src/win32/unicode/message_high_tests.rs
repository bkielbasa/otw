//! A 64-bit program's message text above 4 GiB converted between ANSI
//! and Unicode where it is (#2076): the text a sender gives, the buffer a
//! window answers into and the structures with names are read and
//! written at their whole addresses, the window procedure of the other
//! form gets OTW's copy, and nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0, so a pointer into its
/// first 64 KiB cut to 32 bits looks like a number.
const HEAP: u64 = 0x8_0000_0000;
/// The program's ANSI and Unicode window procedures.
const A_PROC: u64 = 0x40_1000;
const W_PROC: u64 = 0x40_2000;

const WM_SETTEXT: u64 = 0x000C;
const WM_GETTEXT: u64 = 0x000D;
const WM_SETTINGCHANGE: u64 = 0x001A;
const EM_GETLINE: u64 = 0x00C4;
const EM_REPLACESEL: u64 = 0x00C2;
const LB_ADDSTRING: u64 = 0x0180;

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

/// A window of the program's class `name` with procedure `proc`,
/// registered and made by the A calls (`wide`: the W calls), every string
/// and structure above 4 GiB.
fn window(ctx: &ApiContext, m: &mut High, at: u64, name: &str, proc: u64, wide_calls: bool) -> u64 {
    let class = if wide_calls { wide(m, at + 0x100, name) } else { ansi(m, at + 0x100, name) };
    // WNDCLASS (64-bit): lpfnWndProc at 8, lpszClassName at 64.
    m.write_bytes_at(at, &[0; 72]).unwrap();
    m.write_u64_at(at + 8, proc).unwrap();
    m.write_u64_at(at + 64, class).unwrap();
    let (register, create) = if wide_calls { ("RegisterClassW", "CreateWindowExW") } else { ("RegisterClassA", "CreateWindowExA") };
    assert!(user32(ctx, m, register, &[at]) >= 0xC000);
    // (The procedure answers 1: WM_NCCREATE goes on.)
    m.low.result = 1;
    let hwnd = user32(ctx, m, create, &[0, class, 0, 0, 0, 0, 100, 50, 0, 0, 0, 0]);
    assert_ne!(hwnd, 0, "{name}: error {}, calls {:x?}", ctx.shared.borrow().last_error, m.take_calls());
    m.take_calls();
    hwnd
}

/// The lParam `proc` was last called with for `msg`.
fn handed(m: &mut High, proc: u64, msg: u64) -> u64 {
    let calls = m.take_calls();
    let call = calls.iter().rev().find(|c| c.0 == proc && c.1.get(1) == Some(&msg));
    let lparam = call.unwrap_or_else(|| panic!("{proc:#x} not called with {msg:#x}: {calls:x?}")).1[3];
    assert!(lparam >= 0x1_0000 && lparam < 1 << 32, "OTW's copy, below 4 GiB: {lparam:#x}");
    lparam
}

/// SendMessageW to an ANSI window and SendMessageA to a Unicode one with
/// WM_SETTEXT, WM_SETTINGCHANGE, EM_REPLACESEL and LB_ADDSTRING text above
/// 4 GiB whose low half is under 0x10000 (it was taken for a number and
/// handed on as one); WM_GETTEXT and EM_GETLINE answered into a buffer up
/// there (it was written at the low half); CallWindowProcW,
/// SendMessageTimeoutW, SendNotifyMessageW and DispatchMessageA's posted
/// message the same.
#[test]
fn message_text_above_4_gib_is_converted_where_it_is() {
    let (ctx, mut m) = x64();
    let a = window(&ctx, &mut m, HEAP + 0x1_0000, "OtwHighA", A_PROC, false);
    let w = window(&ctx, &mut m, HEAP + 0x2_0000, "OtwHighW", W_PROC, true);
    // W text to the ANSI procedure.
    for (msg, text) in [(WM_SETTEXT, "Hello"), (WM_SETTINGCHANGE, "intl"), (EM_REPLACESEL, "more"), (LB_ADDSTRING, "Item")] {
        let at = wide(&mut m, HEAP + 0x1000, text);
        let _ = user32(&ctx, &mut m, "SendMessageW", &[a, msg, 0, at]);
        let copy = handed(&mut m, A_PROC, msg);
        assert_eq!(ansi_at(&mut m, copy), text, "{msg:#x}");
    }
    // ANSI text to the Unicode procedure.
    for (msg, text) in [(WM_SETTEXT, "Hello"), (WM_SETTINGCHANGE, "intl"), (LB_ADDSTRING, "Item")] {
        let at = ansi(&mut m, HEAP + 0x1100, text);
        let _ = user32(&ctx, &mut m, "SendMessageA", &[w, msg, 0, at]);
        let copy = handed(&mut m, W_PROC, msg);
        assert_eq!(wide_at(&mut m, copy), text, "{msg:#x}");
    }
    // WM_GETTEXT: the ANSI procedure writes "Hi" into OTW's copy; the W
    // sender's buffer up there gets it in UTF-16, and the other way round.
    m.answers = vec![(A_PROC, 3, u64::from_le_bytes(*b"Hi\0\0\0\0\0\0"))];
    m.low.result = 2;
    let buffer = HEAP + 0x1200;
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[a, WM_GETTEXT, 8, buffer]), 2);
    assert_eq!(wide_at(&mut m, buffer), "Hi");
    m.answers = vec![(W_PROC, 3, u64::from_le_bytes([b'H', 0, b'o', 0, 0, 0, 0, 0]))];
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[w, WM_GETTEXT, 8, buffer]), 2);
    assert_eq!(ansi_at(&mut m, buffer), "Ho");
    // EM_GETLINE: the room in the buffer's first WORD, read up there; the
    // line written there without a NUL.
    m.answers = vec![(A_PROC, 3, u64::from_le_bytes(*b"Ok\0\0\0\0\0\0"))];
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    m.write_bytes_at(buffer, &8u16.to_le_bytes()).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageW", &[a, EM_GETLINE, 0, buffer]), 2);
    assert_eq!(m.read_bytes_at(buffer, 6).unwrap(), [b'O', 0, b'k', 0, 0xAA, 0xAA]);
    m.answers.clear();
    m.take_calls();
    // CallWindowProcW with the ANSI procedure.
    let at = wide(&mut m, HEAP + 0x1300, "Called");
    let _ = user32(&ctx, &mut m, "CallWindowProcW", &[A_PROC, a, WM_SETTEXT, 0, at]);
    let copy = handed(&mut m, A_PROC, WM_SETTEXT);
    assert_eq!(ansi_at(&mut m, copy), "Called");
    // SendMessageTimeoutW (its result written whole up there) and
    // SendNotifyMessageW hand SendMessageW their values whole.
    let result = HEAP + 0x1400;
    m.low.result = 0x77;
    assert_eq!(user32(&ctx, &mut m, "SendMessageTimeoutW", &[a, WM_SETTEXT, 0, at, 0, 100, result]), 1);
    let copy = handed(&mut m, A_PROC, WM_SETTEXT);
    assert_eq!(ansi_at(&mut m, copy), "Called");
    assert_eq!(m.read_u64_at(result), Some(0x77));
    assert_eq!(user32(&ctx, &mut m, "SendNotifyMessageW", &[a, WM_SETTEXT, 0, at]), 1);
    let copy = handed(&mut m, A_PROC, WM_SETTEXT);
    assert_eq!(ansi_at(&mut m, copy), "Called");
    // A MSG the program made, dispatched: its lParam whole to the W
    // procedure, converted from up there.
    let text = ansi(&mut m, HEAP + 0x1500, "Posted");
    let msg = HEAP + 0x1600;
    m.write_bytes_at(msg, &[0; 48]).unwrap();
    for (offset, value) in [(0, w), (8, WM_SETTEXT), (24, text)] {
        m.write_u64_at(msg + offset, value).unwrap();
    }
    let _ = user32(&ctx, &mut m, "DispatchMessageA", &[msg]);
    let copy = handed(&mut m, W_PROC, WM_SETTEXT);
    assert_eq!(wide_at(&mut m, copy), "Posted");
    // DefWindowProcW sets the ANSI window's title from up there.
    let at = wide(&mut m, HEAP + 0x1700, "Default");
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcW", &[a, WM_SETTEXT, 0, at]), 1);
    assert_eq!(ctx.shared.borrow().gui.window(a as u32).map(|w| w.title.clone()).as_deref(), Some("Default"));
    nothing_low(&m);
}

/// SendMessageA of a message OTW does not convert (a control's, as
/// WinForms sends LVM_GETCOLUMNORDERARRAY with an int array in its GC
/// heap, #2047): the procedure of either form gets the lParam whole, one
/// at 0x8_0000_0000 too (its low half 0 is no NULL), as it gets a low one.
#[test]
fn send_message_a_hands_an_unconverted_lparam_on_whole() {
    const LVM_GETCOLUMNORDERARRAY: u64 = 0x103B;
    let (ctx, mut m) = x64();
    let a = window(&ctx, &mut m, HEAP + 0x1_0000, "OtwHighA2", A_PROC, false);
    let w = window(&ctx, &mut m, HEAP + 0x2_0000, "OtwHighW2", W_PROC, true);
    for (hwnd, proc) in [(a, A_PROC), (w, W_PROC)] {
        for lparam in [0x2_0000, HEAP, HEAP + 0x1234] {
            m.low.result = 1;
            assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[hwnd, LVM_GETCOLUMNORDERARRAY, 3, lparam]), 1);
            let calls = m.take_calls();
            let call = calls.iter().rev().find(|c| c.0 == proc && c.1.get(1) == Some(&LVM_GETCOLUMNORDERARRAY));
            let args = &call.unwrap_or_else(|| panic!("{proc:#x} not called: {calls:x?}")).1;
            assert_eq!((args[2], args[3]), (3, lparam), "{proc:#x}");
        }
    }
    nothing_low(&m);
}
