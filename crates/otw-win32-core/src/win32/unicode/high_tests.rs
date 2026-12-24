//! A 64-bit program's strings and buffers above 4 GiB with no low mirror
//! reach the W string functions whole (#2028): the 64-bit MSYS2 runtime
//! and Chromium keep them in heaps at 0x8_0000_0000, whose low half is 0.
//! What a call reads and writes is at the whole address, and nothing is
//! written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// lstrcpyW, lstrcpynW, lstrcatW and lstrcmp(i)W, CharUpperW, CharLowerW
/// and CharNextW, MultiByteToWideChar and WideCharToMultiByte: a string
/// whose low half is under 0x10000 is a string, not a character; the
/// results that point into it come back whole.
#[test]
fn the_lstr_char_and_conversion_calls_use_strings_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let kernel = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "KERNEL32.dll", name, args);
    let user = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "USER32.dll", name, args);
    let (a, b) = (put(&mut m, HEAP + 0x100, "Hello"), put(&mut m, HEAP + 0x200, ", world"));
    let to = HEAP + 0x400;
    assert_eq!(kernel(&mut m, "lstrcpyW", &[to, a]), to);
    assert_eq!(kernel(&mut m, "lstrcatW", &[to, b]), to);
    assert_eq!(text(&mut m, to), "Hello, world");
    assert_eq!(kernel(&mut m, "lstrcpynW", &[HEAP + 0x500, to, 4]), HEAP + 0x500);
    assert_eq!(text(&mut m, HEAP + 0x500), "Hel");
    assert_eq!(kernel(&mut m, "lstrcmpW", &[a, HEAP + 0x500]) as u32, 1);
    let hello = put(&mut m, HEAP + 0x600, "HELLO");
    assert_eq!(kernel(&mut m, "lstrcmpiW", &[a, hello]) as u32, 0);
    // CharUpperW(string) in place; its result the string, whole.
    assert_eq!(user(&mut m, "CharUpperW", &[a]), a);
    assert_eq!(text(&mut m, a), "HELLO");
    assert_eq!(user(&mut m, "CharLowerW", &[a]), a);
    assert_eq!(text(&mut m, a), "hello");
    // A character by value stays one.
    assert_eq!(user(&mut m, "CharUpperW", &[u64::from(b'q')]), u64::from(b'Q'));
    assert_eq!(user(&mut m, "CharNextW", &[a]), a + 2);
    assert_eq!(user(&mut m, "CharNextW", &[a + 10]), a + 10, "at its end");
    // MultiByteToWideChar(CP_UTF8, 0, "żółw", -1, buffer, 16) and back.
    let _ = m.write_bytes_at(HEAP + 0x700, "żółw\0".as_bytes());
    assert_eq!(kernel(&mut m, "MultiByteToWideChar", &[65001, 0, HEAP + 0x700, u64::MAX, HEAP + 0x800, 16]), 5);
    assert_eq!(text(&mut m, HEAP + 0x800), "żółw");
    assert_eq!(kernel(&mut m, "WideCharToMultiByte", &[65001, 0, HEAP + 0x800, u64::MAX, HEAP + 0x900, 16, 0, 0]), 8);
    assert_eq!(m.read_bytes_at(HEAP + 0x900, 8).unwrap(), "żółw\0".as_bytes());
    nothing_low(&m);
}

/// The SHLWAPI path calls take their paths whole, and the pointers they
/// give into them come back whole.
#[test]
fn the_path_calls_use_paths_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let shlwapi = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "SHLWAPI.dll", name, args);
    let path = put(&mut m, HEAP + 0x100, "C:\\Program Files\\App\\app.exe");
    assert_eq!(shlwapi(&mut m, "PathFindFileNameW", &[path]), path + 2 * 21);
    assert_eq!(shlwapi(&mut m, "PathFindExtensionW", &[path]), path + 2 * 24);
    assert_eq!(shlwapi(&mut m, "PathIsUNCW", &[path]), 0);
    assert_eq!(shlwapi(&mut m, "PathQuoteSpacesW", &[path]), 1);
    assert_eq!(text(&mut m, path), "\"C:\\Program Files\\App\\app.exe\"");
    assert_eq!(shlwapi(&mut m, "PathUnquoteSpacesW", &[path]), 1);
    assert_eq!(shlwapi(&mut m, "PathRemoveFileSpecW", &[path]), 1);
    assert_eq!(text(&mut m, path), "C:\\Program Files\\App");
    assert_eq!(shlwapi(&mut m, "PathAddBackslashW", &[path]), path + 2 * 21);
    assert_eq!(text(&mut m, path), "C:\\Program Files\\App\\");
    let more = put(&mut m, HEAP + 0x300, "data");
    assert_eq!(shlwapi(&mut m, "PathAppendW", &[path, more]), 1);
    assert_eq!(text(&mut m, path), "C:\\Program Files\\App\\data");
    let first = put(&mut m, HEAP + 0x380, "D:\\x");
    assert_eq!(shlwapi(&mut m, "PathCombineW", &[HEAP + 0x500, first, more]), HEAP + 0x500);
    assert_eq!(text(&mut m, HEAP + 0x500), "D:\\x\\data");
    assert_eq!(shlwapi(&mut m, "PathStripToRootW", &[path]), 1);
    assert_eq!(text(&mut m, path), "C:\\");
    nothing_low(&m);
}

/// The string and structure outs: GetLogicalDriveStringsW,
/// GetMonitorInfoW's device name, SystemParametersInfoW's
/// NONCLIENTMETRICSW and LOGFONTW, CreateFontIndirectW and GetObjectW's
/// LOGFONTW, SHGetSpecialFolderLocation's item list and
/// SHGetPathFromIDListW's path, CoCreateGuid's GUID.
#[test]
fn the_string_and_structure_outs_reach_buffers_above_4_gib() {
    let (ctx, mut m) = x64();
    let length = call(&ctx, &mut m, "KERNEL32.dll", "GetLogicalDriveStringsW", &[64, HEAP + 0x100]);
    assert!(length >= 4, "{length}");
    assert_eq!(text(&mut m, HEAP + 0x100), "C:\\");
    // GetMonitorInfoW(monitor, &MONITORINFOEXW).
    let _ = m.write_u32_at(HEAP + 0x200, 104);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "GetMonitorInfoW", &[0x0001_0001, HEAP + 0x200]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x200 + 36), Some(1), "MONITORINFOF_PRIMARY");
    assert_eq!(text(&mut m, HEAP + 0x200 + 40), "\\\\.\\DISPLAY1");
    // SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, size, &metrics, 0).
    let _ = m.write_u32_at(HEAP + 0x400, 504);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "SystemParametersInfoW", &[0x29, 504, HEAP + 0x400, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x400), Some(504));
    assert!(!text(&mut m, HEAP + 0x400 + 24 + 28).is_empty(), "lfCaptionFont's face");
    // SPI_GETICONTITLELOGFONT: a LOGFONTW.
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "SystemParametersInfoW", &[0x1F, 92, HEAP + 0x700, 0]), 1);
    let face = text(&mut m, HEAP + 0x700 + 28);
    assert!(!face.is_empty());
    // CreateFontIndirectW(&LOGFONTW) and GetObjectW(font, 92, &LOGFONTW).
    let mut logfont = vec![0u8; 92];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x800, &logfont);
    put(&mut m, HEAP + 0x800 + 28, "Arial");
    let font = call(&ctx, &mut m, "GDI32.dll", "CreateFontIndirectW", &[HEAP + 0x800]);
    assert_ne!(font, 0);
    assert_eq!(call(&ctx, &mut m, "GDI32.dll", "GetObjectW", &[font, 92, HEAP + 0x900]), 92);
    assert_eq!(text(&mut m, HEAP + 0x900 + 28), "Arial");
    // SHGetSpecialFolderLocation(NULL, CSIDL_DESKTOP, &list), then
    // SHGetPathFromIDListW(list, path).
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHGetSpecialFolderLocation", &[0, 0, HEAP + 0xA00]), 0);
    let list = m.read_u64_at(HEAP + 0xA00).unwrap();
    assert_ne!(list, 0);
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHGetPathFromIDListW", &[list, HEAP + 0xB00]), 1);
    assert!(text(&mut m, HEAP + 0xB00).starts_with("C:\\"), "{}", text(&mut m, HEAP + 0xB00));
    // CoCreateGuid(&guid): sixteen bytes at the whole address.
    assert_eq!(call(&ctx, &mut m, "ole32.dll", "CoCreateGuid", &[HEAP + 0xC00]), 0);
    assert!(m.read_bytes_at(HEAP + 0xC00, 16).unwrap().iter().any(|&b| b != 0));
    nothing_low(&m);
}
