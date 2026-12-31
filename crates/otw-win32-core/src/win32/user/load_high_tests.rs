//! USER32's A window-text, resource-loading and MDI accelerator calls take
//! a 64-bit program's pointers whole (#2028): SetWindowTextA's text and
//! GetWindowTextA's buffer reach the window's procedure as the message's
//! whole lParam, as a SendMessage of the program's would; a cursor's,
//! icon's, image's or bitmap's name above 4 GiB whose low half is under
//! 0x10000 is a name (no system ID), a .bmp or .cur file's path is read
//! there, and TranslateMDISysAccel's MSG is read where it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const PROC: u64 = 0x40_1000;
const FRAME_PROC: u64 = 0x40_3000;
const WS_CHILD: u64 = 0x4000_0000;
const CW_USEDEFAULT: u32 = 0x8000_0000;
/// IDC_ARROW and IDI_APPLICATION, and OCR_NORMAL.
const IDC_ARROW: u64 = 32512;
const IDI_APPLICATION: u64 = 32512;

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
    m.write_bytes_at(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
    at
}

fn register(ctx: &ApiContext, m: &mut High, at: u64, name: &str, proc: u64) -> u64 {
    let class = ansi(m, at + 0x100, name);
    m.write_bytes_at(at, &[0; 72]).unwrap();
    m.write_u64_at(at + 8, proc).unwrap();
    m.write_u64_at(at + 64, class).unwrap();
    assert!(user32(ctx, m, "RegisterClassA", &[at]) >= 0xC000);
    class
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// The program's window procedure's calls since the last look with
/// `message`: their arguments.
fn calls_with(m: &mut High, message: u64) -> Vec<Vec<u64>> {
    m.take_calls().into_iter().filter(|(at, args)| *at == PROC && args.get(1) == Some(&message)).map(|(_, args)| args).collect()
}

#[test]
fn window_texts_reach_the_programs_procedure_whole() {
    let (ctx, mut m) = x64();
    let class = register(&ctx, &mut m, HEAP + 0x1000, "OtwLoadHigh", PROC);
    m.low.result = 1;
    let hwnd = user32(&ctx, &mut m, "CreateWindowExA", &[0, class, 0, 0, 0, 0, 100, 50, 0, 0, 0, 0]);
    assert_ne!(hwnd, 0);
    m.take_calls();
    // SetWindowTextA's text at the heap's start: WM_SETTEXT's lParam is it,
    // whole (its low half 0 was NULL).
    let text = ansi(&mut m, HEAP, "High title");
    user32(&ctx, &mut m, "SetWindowTextA", &[hwnd, text]);
    let sent = calls_with(&mut m, 0x000C);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][3], text, "WM_SETTEXT's lParam");
    // GetWindowTextA (window, buffer, size): WM_GETTEXT's wParam the size,
    // lParam the buffer whole.
    user32(&ctx, &mut m, "GetWindowTextA", &[hwnd, HEAP + 0x1_0000_0000, 32]);
    let sent = calls_with(&mut m, 0x000D);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0][2], sent[0][3]), (32, HEAP + 0x1_0000_0000), "WM_GETTEXT's wParam and lParam");
    low_half_untouched(&m);
}

#[test]
fn a_name_above_4_gib_whose_low_half_is_a_system_id_is_no_system_cursor_or_icon() {
    let (ctx, mut m) = x64();
    let arrow = user32(&ctx, &mut m, "LoadCursorA", &[0, IDC_ARROW]);
    // A name at 0x8_0000_7F00: its low half is IDC_ARROW's.
    let named = ansi(&mut m, HEAP + IDC_ARROW, "OtwCursor");
    assert_ne!(user32(&ctx, &mut m, "LoadCursorA", &[0, named]), arrow);
    // LoadImageA (instance, name, IMAGE_CURSOR, cx, cy, flags).
    assert_eq!(user32(&ctx, &mut m, "LoadImageA", &[0, IDC_ARROW, 2, 0, 0, 0]), arrow);
    assert_ne!(user32(&ctx, &mut m, "LoadImageA", &[0, named, 2, 0, 0, 0]), arrow);
    // LoadIconA of the system's IDI_APPLICATION has its images; of a name
    // whose low half is that ID, none (no module named).
    let application = user32(&ctx, &mut m, "LoadIconA", &[0, IDI_APPLICATION]) as u32;
    assert!(ctx.shared.borrow().gui.icons.contains_key(&application));
    let icon = user32(&ctx, &mut m, "LoadIconA", &[0, named]) as u32;
    assert!(!ctx.shared.borrow().gui.icons.contains_key(&icon), "the system's icon for a name");
    let image = user32(&ctx, &mut m, "LoadImageA", &[0, named, 1, 0, 0, 0]) as u32;
    assert!(!ctx.shared.borrow().gui.icons.contains_key(&image), "LoadImageA's IMAGE_ICON");
    low_half_untouched(&m);
}

/// A 1x1 24-bit BITMAPINFOHEADER and its pixel (a DIB, a bitmap
/// resource's bytes).
fn dib() -> Vec<u8> {
    let mut bytes = vec![0u8; 40];
    bytes[..4].copy_from_slice(&40u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&1i32.to_le_bytes());
    bytes[8..12].copy_from_slice(&1i32.to_le_bytes());
    bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
    bytes[14..16].copy_from_slice(&24u16.to_le_bytes());
    bytes.extend_from_slice(&[0x10, 0x20, 0x30, 0]);
    bytes
}

/// The module at `module` with one resource (`testing::resource_module`).
fn module_with(m: &mut High, module: u64, kind: u32, name: &str, data: &[u8]) {
    crate::win32::nt6::testing::resource_module(m, module, kind, name, data);
}

#[test]
fn bitmaps_load_by_names_and_paths_above_4_gib() {
    let (ctx, mut m) = x64();
    const MODULE: u64 = 0x40_0000;
    module_with(&mut m, MODULE, 2, "LOGO", &dib());
    // A name whose low half (0x20) is under 0x10000: the name.
    let name = ansi(&mut m, HEAP + 0x20, "logo");
    let bitmap = user32(&ctx, &mut m, "LoadBitmapA", &[MODULE, name]);
    assert_ne!(bitmap, 0, "LoadBitmapA");
    let image = user32(&ctx, &mut m, "LoadImageA", &[MODULE, name, 0, 0, 0, 0]);
    assert_ne!(image, 0, "LoadImageA's IMAGE_BITMAP");
    // LR_LOADFROMFILE: a .bmp file's path above 4 GiB.
    let root = crate::win32::crt::TestDir::drive("load2028").kept();
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&(14 + 44u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend(dib());
    std::fs::write(root.join("logo.bmp"), &file).unwrap();
    let path = ansi(&mut m, HEAP + 0x1_0000_0000, "C:\\logo.bmp");
    assert_ne!(user32(&ctx, &mut m, "LoadImageA", &[0, path, 0, 0, 0, 0x10]), 0, "a .bmp file");
    // LoadCursorFromFileA and LoadImageA's IMAGE_CURSOR file: a path above
    // 4 GiB read there (no such file: ERROR_FILE_NOT_FOUND, not the
    // empty path at its low half).
    let missing = ansi(&mut m, HEAP + 0x2_0000_0000, "C:\\none2028.cur");
    assert_eq!(user32(&ctx, &mut m, "LoadCursorFromFileA", &[missing]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 2);
    std::fs::write(root.join("bad.cur"), b"not a cursor").unwrap();
    let bad = ansi(&mut m, HEAP + 0x3_0000_0000, "C:\\bad.cur");
    assert_eq!(user32(&ctx, &mut m, "LoadImageA", &[0, bad, 2, 0, 0, 0x10]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 13, "the file found, no cursor: ERROR_INVALID_DATA");
}

#[test]
fn translate_mdi_sys_accel_reads_its_msg_above_4_gib() {
    let ctx = super::hook_mdi_high_tests::mdi_context();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    register(&ctx, &mut m, HEAP + 0x1000, "OtwSysChild", PROC);
    let frame_class = register(&ctx, &mut m, HEAP + 0x1200, "OtwSysFrame", FRAME_PROC);
    m.low.result = 1;
    let frame = user32(&ctx, &mut m, "CreateWindowExA", &[0, frame_class, 0, 0, 0, 0, 400, 300, 0, 0, 0, 0]);
    let ccs = HEAP + 0x1500;
    m.write_bytes_at(ccs, &[0; 16]).unwrap();
    m.write_u32_at(ccs + 8, 100).unwrap();
    let mdi_class = ansi(&mut m, HEAP + 0x1600, "MDICLIENT");
    let client = user32(&ctx, &mut m, "CreateWindowExA", &[0, mdi_class, 0, WS_CHILD, 0, 0, 300, 200, frame, 0, 0, ccs]);
    assert_ne!(client, 0);
    // A child (MDICREATESTRUCT: szClass 0, szTitle 8, x..cy at 24..36),
    // made active.
    let child_class = ansi(&mut m, HEAP + 0x3100, "OtwSysChild");
    let mdi = HEAP + 0x3000;
    m.write_bytes_at(mdi, &[0; 56]).unwrap();
    m.write_u64_at(mdi, child_class).unwrap();
    for offset in [24, 28, 32, 36] {
        m.write_u32_at(mdi + offset, CW_USEDEFAULT).unwrap();
    }
    let child = user32(&ctx, &mut m, "SendMessageA", &[client, 0x0220, 0, mdi]);
    assert_ne!(child, 0);
    let _ = user32(&ctx, &mut m, "DefMDIChildProcA", &[child, 0x0022, 0, 0]);
    m.take_calls();
    // Ctrl+F4's WM_KEYDOWN in a MSG (x64: message at 8, wParam at 16) at
    // the heap's start: the active child's SC_CLOSE.
    let msg = HEAP;
    m.write_bytes_at(msg, &[0; 48]).unwrap();
    m.write_u64_at(msg, client).unwrap();
    m.write_u32_at(msg + 8, 0x0100).unwrap();
    m.write_u64_at(msg + 16, 0x73).unwrap();
    ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
    assert_eq!(user32(&ctx, &mut m, "TranslateMDISysAccel", &[client, msg]), 1);
    let closes = calls_with(&mut m, 0x0112);
    assert_eq!(closes.len(), 1, "WM_SYSCOMMAND to the child");
    assert_eq!(closes[0][2] & 0xFFF0, 0xF060, "SC_CLOSE");
}
