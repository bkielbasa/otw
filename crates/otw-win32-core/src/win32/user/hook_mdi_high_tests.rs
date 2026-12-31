//! A 64-bit program's MDI and hook structures above 4 GiB (#2076): the
//! MDICLIENT reads WM_MDICREATE's MDICREATESTRUCT where it is and hands
//! it on whole as the child's lpCreateParams, WM_MDIGETACTIVE's BOOL is
//! written there; a Unicode WH_CALLWNDPROC(RET) hook gets an ANSI
//! sender's text above 4 GiB converted (it was handed the CWPSTRUCT
//! unconverted), and a Unicode WH_CBT hook a CBT_CREATEWND whose
//! CREATESTRUCT is up there with its names in UTF-16. Every pointer has
//! a low half under 0x10000; nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const CHILD_PROC: u64 = 0x40_1000;
const FRAME_PROC: u64 = 0x40_3000;
const CW_USEDEFAULT: u64 = 0x8000_0000;
const WS_CHILD: u64 = 0x4000_0000;
const WM_SETTEXT: u64 = 0x000C;
const WM_GETTEXT: u64 = 0x000D;
const WM_NCCREATE: u64 = 0x0081;
const WM_MDICREATE: u64 = 0x0220;
const WM_MDIGETACTIVE: u64 = 0x0229;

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

/// The class `name` with procedure `proc`, registered by RegisterClassA
/// from a WNDCLASSA at `at` (64-bit: lpfnWndProc at 8, lpszClassName at
/// 64).
fn register(ctx: &ApiContext, m: &mut High, at: u64, name: &str, proc: u64) {
    let class = ansi(m, at + 0x100, name);
    m.write_bytes_at(at, &[0; 72]).unwrap();
    m.write_u64_at(at + 8, proc).unwrap();
    m.write_u64_at(at + 64, class).unwrap();
    assert!(user32(ctx, m, "RegisterClassA", &[at]) >= 0xC000);
}

/// An MDICREATESTRUCT at `at` (64-bit: szClass 0, szTitle 8, hOwner 16,
/// x 24, y 28, cx 32, cy 36, style 40, lParam 48).
fn mdi_create_struct(m: &mut High, at: u64, class: u64, title: u64, lparam: u64) -> u64 {
    m.write_bytes_at(at, &[0; 56]).unwrap();
    m.write_u64_at(at, class).unwrap();
    m.write_u64_at(at + 8, title).unwrap();
    for offset in [24, 28, 32, 36] {
        m.write_u32_at(at + offset, CW_USEDEFAULT as u32).unwrap();
    }
    m.write_u64_at(at + 48, lparam).unwrap();
    at
}

pub(super) fn mdi_context() -> ApiContext {
    let procs = [(0x7F00_0100, "OTW_MDIClientProc"), (0x7F00_0300, "DefWindowProcA")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    crate::win32::user::ensure_builtin_classes(&ctx);
    ctx
}

#[test]
fn mdi_create_and_message_hooks_take_structures_above_4_gib_whole() {
    let ctx = mdi_context();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    register(&ctx, &mut m, HEAP + 0x1000, "OtwHighChild", CHILD_PROC);
    register(&ctx, &mut m, HEAP + 0x1200, "OtwHighFrame", FRAME_PROC);
    m.low.result = 1;
    let frame_class = ansi(&mut m, HEAP + 0x1400, "OtwHighFrame");
    let frame = user32(&ctx, &mut m, "CreateWindowExA", &[0, frame_class, 0, 0, 0, 0, 400, 300, 0, 0, 0, 0]);
    assert_ne!(frame, 0);
    // The MDICLIENT, its CLIENTCREATESTRUCT (hWindowMenu 0, idFirstChild
    // at 8) up there.
    let ccs = HEAP + 0x1500;
    m.write_bytes_at(ccs, &[0; 16]).unwrap();
    m.write_u32_at(ccs + 8, 100).unwrap();
    let mdi_class = ansi(&mut m, HEAP + 0x1600, "MDICLIENT");
    let client = user32(&ctx, &mut m, "CreateWindowExA", &[0, mdi_class, 0, WS_CHILD, 0, 0, 300, 200, frame, 0, 0, ccs]);
    assert_ne!(client, 0, "error {}", ctx.shared.borrow().last_error);
    m.take_calls();

    // WM_MDICREATE: the MDICREATESTRUCT up there, its names too; the
    // child's CREATESTRUCT (64-bit: lpCreateParams at 0, lpszName at 56)
    // points at it whole.
    let class = ansi(&mut m, HEAP + 0x3100, "OtwHighChild");
    let title = ansi(&mut m, HEAP + 0x3200, "Child");
    let mdi = mdi_create_struct(&mut m, HEAP + 0x3000, class, title, HEAP + 0x77);
    // (The CREATESTRUCT is OTW's scratch memory, reused once the call
    // is over: looked at while the procedure has it.)
    m.peeks = vec![(CHILD_PROC, 3, None, 8), (CHILD_PROC, 3, Some(56), 6)];
    let child = user32(&ctx, &mut m, "SendMessageA", &[client, WM_MDICREATE, 0, mdi]);
    assert_ne!(child, 0, "error {}", ctx.shared.borrow().last_error);
    m.peeks.clear();
    let seen: Vec<Vec<u8>> = core::mem::take(&mut m.seen).into_iter().filter(|s| s.1[1] == WM_NCCREATE).map(|s| s.2).collect();
    assert_eq!(seen.len(), 2, "WM_NCCREATE");
    assert_eq!(seen[0], mdi.to_le_bytes(), "lpCreateParams: the MDICREATESTRUCT whole");
    assert_eq!(seen[1], b"Child\0", "lpszName");
    m.take_calls();
    assert_eq!(ctx.shared.borrow().gui.window(child as u32).map(|w| w.title.clone()).as_deref(), Some("Child"));
    // SendMessageW's MDICREATESTRUCT up there, its names in UTF-16: read
    // there for OTW's ANSI copy.
    let wclass = wide(&mut m, HEAP + 0x3400, "OtwHighChild");
    let wtitle = wide(&mut m, HEAP + 0x3500, "Wide child");
    let wmdi = mdi_create_struct(&mut m, HEAP + 0x3300, wclass, wtitle, 0);
    let second = user32(&ctx, &mut m, "SendMessageW", &[client, WM_MDICREATE, 0, wmdi]);
    assert_ne!(second, 0);
    assert_eq!(ctx.shared.borrow().gui.window(second as u32).map(|w| w.title.clone()).as_deref(), Some("Wide child"));
    // WM_MDIGETACTIVE: the active child (its WM_CHILDACTIVATE handed to
    // DefMDIChildProc, as a real procedure would; the recorded one does
    // not); not maximized, in the BOOL up there.
    let _ = user32(&ctx, &mut m, "DefMDIChildProcA", &[second, 0x0022, 0, 0]);
    let maximized = HEAP + 0x3800;
    m.write_u32_at(maximized, 0xAAAA_AAAA).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[client, WM_MDIGETACTIVE, 0, maximized]), second);
    assert_eq!(m.read_u32_at(maximized), Some(0));
    m.take_calls();

    // A Unicode WH_CALLWNDPROC hook: an ANSI sender's text up there in
    // UTF-16, in a copy of the CWPSTRUCT (lParam at 0).
    const CALLWNDPROC: u64 = 0x40_5000;
    const CALLWNDPROCRET: u64 = 0x40_5100;
    let me = u64::from(m.current_thread());
    let hook = user32(&ctx, &mut m, "SetWindowsHookExW", &[4, CALLWNDPROC, 0, me]);
    assert_ne!(hook, 0);
    let text = ansi(&mut m, HEAP + 0x5000, "Hooked");
    m.peeks = vec![(CALLWNDPROC, 2, None, 8), (CALLWNDPROC, 2, Some(0), 14)];
    let _ = user32(&ctx, &mut m, "SendMessageA", &[child, WM_SETTEXT, 0, text]);
    let calls = m.take_calls();
    let seen = peeked(&mut m, 2);
    let copy = u64::from_le_bytes(seen[0].clone().try_into().unwrap());
    assert!(copy < 1 << 32 && copy != text, "{copy:#x}");
    assert_eq!(seen[1], utf16("Hooked"));
    // The window procedure got the text where the program has it.
    assert!(calls.iter().any(|c| c.0 == CHILD_PROC && c.1[1] == WM_SETTEXT && c.1[3] == text), "{calls:x?}");
    assert_eq!(user32(&ctx, &mut m, "UnhookWindowsHookEx", &[hook]), 1);
    // WH_CALLWNDPROCRET: the text the ANSI procedure answered into the
    // buffer up there, in UTF-16 (CWPRETSTRUCT: lParam at 8).
    let hook = user32(&ctx, &mut m, "SetWindowsHookExW", &[12, CALLWNDPROCRET, 0, me]);
    assert_ne!(hook, 0);
    let buffer = HEAP + 0x5100;
    m.answers = vec![(CHILD_PROC, 3, u64::from_le_bytes(*b"Hi\0\0\0\0\0\0"))];
    m.peeks = vec![(CALLWNDPROCRET, 2, Some(8), 6)];
    m.low.result = 2;
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[child, WM_GETTEXT, 16, buffer]), 2);
    m.answers.clear();
    assert_eq!(ansi_at(&mut m, buffer), "Hi");
    m.take_calls();
    assert_eq!(peeked(&mut m, 1)[0], utf16("Hi"), "the hook's copy (lParam at 8) in UTF-16");
    assert_eq!(user32(&ctx, &mut m, "UnhookWindowsHookEx", &[hook]), 1);

    // WH_CBT: CallNextHookEx hands a Unicode hook the program's
    // CBT_CREATEWND (lpcs 0, hwndInsertAfter 8) whose CREATESTRUCT is up
    // there, in a copy with its names in UTF-16.
    const CBT_W: u64 = 0x40_6000;
    const CBT_A: u64 = 0x40_6100;
    assert_ne!(user32(&ctx, &mut m, "SetWindowsHookExW", &[5, CBT_W, 0, me]), 0);
    let first = user32(&ctx, &mut m, "SetWindowsHookExA", &[5, CBT_A, 0, me]);
    assert_ne!(first, 0);
    let (cbt, cs) = (HEAP + 0x6000, HEAP + 0x6100);
    m.write_bytes_at(cbt, &[0; 16]).unwrap();
    m.write_u64_at(cbt, cs).unwrap();
    m.write_bytes_at(cs, &[0; 80]).unwrap();
    let name = ansi(&mut m, HEAP + 0x6200, "CbtName");
    let class = ansi(&mut m, HEAP + 0x6300, "OtwHighChild");
    m.write_u64_at(cs + 56, name).unwrap();
    m.write_u64_at(cs + 64, class).unwrap();
    m.take_calls();
    m.peeks = vec![(CBT_W, 2, Some(0), 80)];
    let _ = user32(&ctx, &mut m, "CallNextHookEx", &[first, 3, child, cbt]);
    let calls = m.take_calls();
    let handed = calls.iter().find(|c| c.0 == CBT_W).map(|c| c.1[2]).expect("the Unicode hook is called");
    assert!(handed < 1 << 32, "a copy: {handed:#x}");
    let wide_cs = peeked(&mut m, 1).remove(0);
    let field = |offset: usize| u64::from_le_bytes(wide_cs[offset..offset + 8].try_into().unwrap());
    let names = (field(56), field(64));
    assert!(names.0 < 1 << 32 && names.0 != name && names.1 != class, "copies: {names:x?}");
    // (The copied names are OTW's: still there unless reused; the
    // copy's CREATESTRUCT must have pointed at UTF-16 names.)
    assert_eq!((wide_at(&mut m, names.0), wide_at(&mut m, names.1)), ("CbtName".into(), "OtwHighChild".into()));
    nothing_low(&m);
}

/// What the peeks saw since the last look; `count` of them.
fn peeked(m: &mut High, count: usize) -> Vec<Vec<u8>> {
    m.peeks.clear();
    let seen: Vec<Vec<u8>> = core::mem::take(&mut m.seen).into_iter().map(|s| s.2).collect();
    assert_eq!(seen.len(), count, "the procedure is called once");
    seen
}

/// `text` in UTF-16 bytes with its NUL.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

/// A 64-bit program's DefMDIChildProc of WM_NEXTMENU with its MDINEXTMENU
/// above 4 GiB, and its DefWindowProc of WM_NCCREATE with a CREATESTRUCT
/// of its own up there (Round 19 of #2028): the answer written, and the
/// title read, at the whole addresses (they were at the low halves).
#[test]
fn next_menu_and_nccreate_structures_above_4_gib_are_whole() {
    const WM_NEXTMENU: u64 = 0x0213;
    const VK_LEFT: u64 = 0x25;
    let ctx = mdi_context();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    register(&ctx, &mut m, HEAP + 0x1000, "OtwNextChild", CHILD_PROC);
    register(&ctx, &mut m, HEAP + 0x1200, "OtwNextFrame", FRAME_PROC);
    m.low.result = 1;
    let frame_class = ansi(&mut m, HEAP + 0x1400, "OtwNextFrame");
    let frame = user32(&ctx, &mut m, "CreateWindowExA", &[0, frame_class, 0, 0, 0, 0, 400, 300, 0, 0, 0, 0]);
    let ccs = HEAP + 0x1500;
    m.write_bytes_at(ccs, &[0; 16]).unwrap();
    m.write_u32_at(ccs + 8, 100).unwrap();
    let mdi_class = ansi(&mut m, HEAP + 0x1600, "MDICLIENT");
    let client = user32(&ctx, &mut m, "CreateWindowExA", &[0, mdi_class, 0, WS_CHILD, 0, 0, 300, 200, frame, 0, 0, ccs]);
    let class = ansi(&mut m, HEAP + 0x3100, "OtwNextChild");
    let title = ansi(&mut m, HEAP + 0x3200, "Child");
    let mdi = mdi_create_struct(&mut m, HEAP + 0x3000, class, title, 0);
    let child = user32(&ctx, &mut m, "SendMessageA", &[client, WM_MDICREATE, 0, mdi]);
    assert!(frame != 0 && client != 0 && child != 0);
    m.take_calls();
    // MDINEXTMENU (64-bit: hmenuIn 0, hmenuNext 8, hwndNext 16).
    let next = HEAP + 0x5000;
    m.write_bytes_at(next, &[0; 24]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "DefMDIChildProcA", &[child, WM_NEXTMENU, VK_LEFT, next]), 1);
    assert_eq!(m.read_u64_at(next + 16), Some(frame), "hwndNext: the frame");
    // WM_NCCREATE's CREATESTRUCT (64-bit: lpszName at 56) up there.
    let create = HEAP + 0x6000;
    m.write_bytes_at(create, &[0; 80]).unwrap();
    let renamed = ansi(&mut m, HEAP + 0x6100, "Renamed");
    m.write_u64_at(create + 56, renamed).unwrap();
    assert_eq!(user32(&ctx, &mut m, "DefWindowProcA", &[frame, WM_NCCREATE, 0, create]), 1);
    assert_eq!(ctx.shared.borrow().gui.window(frame as u32).map(|w| w.title.clone()).as_deref(), Some("Renamed"));
    nothing_low(&m);
}

/// #2365: a WH_CALLWNDPROCRET hook's lResult is what the procedure
/// answered, not an argument of the call that has its low half (it was
/// looked for among them: an lParam 4 GiB above the answer was the
/// answer).
#[test]
fn a_callwndprocret_hooks_result_is_the_procedures_not_an_argument_with_its_low_half() {
    const RET_HOOK: u64 = 0x40_5100;
    const WM_USER: u64 = 0x400;
    let ctx = mdi_context();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    register(&ctx, &mut m, HEAP + 0x1000, "OtwHighChild", CHILD_PROC);
    m.low.result = 1;
    let class = ansi(&mut m, HEAP + 0x1400, "OtwHighChild");
    let window = user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, 0, 0, 0, 400, 300, 0, 0, 0, 0]);
    assert_ne!(window, 0);
    let me = u64::from(m.current_thread());
    assert_ne!(user32(&ctx, &mut m, "SetWindowsHookExW", &[12, RET_HOOK, 0, me]), 0);
    // CWPRETSTRUCT: lResult 0, lParam 8, wParam 16, message 24.
    m.seen.clear();
    m.peeks = vec![(RET_HOOK, 2, None, 28)];
    m.low.result = 0x42;
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[window, WM_USER, 0, 0x1_0000_0042]), 0x42);
    let told: Vec<(u64, u64)> = m
        .seen
        .iter()
        .filter(|(_, _, bytes)| bytes[24..28] == (WM_USER as u32).to_le_bytes())
        .map(|(_, _, bytes)| (u64::from_le_bytes(bytes[..8].try_into().unwrap()), u64::from_le_bytes(bytes[8..16].try_into().unwrap())))
        .collect();
    assert_eq!(told, [(0x42, 0x1_0000_0042)], "the result, and the lParam whole");
}
