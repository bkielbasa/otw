//! Windows Error Reporting's calls take a 64-bit program's pointers whole
//! (#2028): WerGetFlags's, WerReportCreate's and WerReportSubmit's outs
//! were written at their low halves (`a[N] as u32`), and a string above
//! 4 GiB (a file's path, an event's name, metadata) was none, its call
//! E_INVALIDARG. Every pointer here is at 0x8_0000_0000 and up (the first
//! at the heap's start, its low half 0); HREPORT is a handle, 8 bytes;
//! nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn flags_files_metadata_and_reports_are_read_and_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    assert_eq!(call(&ctx, &mut m, "WerSetFlags", &[0x20]), Some(S_OK));
    m.write_u64_at(HEAP + 0x100, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "WerGetFlags", &[u32::MAX as u64, HEAP + 0x100]), Some(S_OK));
    assert_eq!(m.read_u64_at(HEAP + 0x100), Some(0xFFFF_FFFF_0000_0020), "a DWORD, 4 bytes");
    let path = wide(&mut m, HEAP, "C:\\Users\\Alice\\log.txt");
    assert_eq!(call(&ctx, &mut m, "WerRegisterFile", &[path, 4, 0]), Some(S_OK));
    assert_eq!(ctx.shared.borrow().nt6.wer.files, [("C:\\Users\\Alice\\log.txt".to_string(), 4, 0)]);
    let (key, value) = (wide(&mut m, HEAP + 0x200, "Channel"), wide(&mut m, HEAP + 0x300, "release"));
    assert_eq!(call(&ctx, &mut m, "WerRegisterCustomMetadata", &[key, value]), Some(S_OK));
    assert_eq!(ctx.shared.borrow().nt6.wer.metadata.get("Channel").map(String::as_str), Some("release"));
    // A report: its handle 8 bytes, then submitted with its result whole.
    let event = wide(&mut m, HEAP + 0x400, "APPCRASH");
    m.write_u64_at(HEAP + 0x500, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "WerReportCreate", &[event, 2, 0, HEAP + 0x500]), Some(S_OK));
    let handle = m.read_u64_at(HEAP + 0x500).unwrap();
    assert!(handle != 0 && handle < 1 << 32, "a handle, written whole: {handle:#x}");
    assert_eq!(call(&ctx, &mut m, "WerReportSubmit", &[handle, 4, 0, HEAP + 0x600]), Some(S_OK));
    assert_eq!(m.read_u32_at(HEAP + 0x600), Some(WER_DISABLED));
    low_half_untouched(&m);
}
