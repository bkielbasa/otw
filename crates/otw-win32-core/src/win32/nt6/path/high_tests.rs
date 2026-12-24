//! A 64-bit program's paths above 4 GiB reach the PathCch functions whole
//! (#1963): Python and Qt 6 build paths in buffers on their heaps. Cut, a
//! path whose low half is 0 read as NULL (E_INVALIDARG) and what was made
//! went to the low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "api-ms-win-core-path-l1-1-0.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

#[test]
fn pathcch_reads_and_writes_paths_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP + 0x100, &[0xAA; 0x10]);
    let path = put(&mut m, HEAP, "C:\\Python\\Lib");
    // PathCchSkipRoot(path, &rest): a pointer into the path, whole.
    assert_eq!(call(&ctx, &mut m, "PathCchSkipRoot", &[path, HEAP + 0x100]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x100), Some(path + 6));
    let root = put(&mut m, HEAP + 0x180, "C:\\");
    assert_eq!(call(&ctx, &mut m, "PathCchIsRoot", &[root]), 1);
    // PathIsUNCEx(path, &server).
    let unc = put(&mut m, HEAP + 0x200, "\\\\server\\share");
    assert_eq!(call(&ctx, &mut m, "PathIsUNCEx", &[unc, HEAP + 0x108]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x108), Some(unc + 4));
    // PathCchCombine(out, size, first, second), PathCchCanonicalize(out, size, path).
    let more = put(&mut m, HEAP + 0x280, "..\\DLLs");
    assert_eq!(call(&ctx, &mut m, "PathCchCombine", &[HEAP + 0x300, 260, path, more]), 0);
    assert_eq!(text(&mut m, HEAP + 0x300), "C:\\Python\\DLLs");
    let messy = put(&mut m, HEAP + 0x500, "C:\\a\\.\\b\\..\\c");
    assert_eq!(call(&ctx, &mut m, "PathCchCanonicalize", &[HEAP + 0x600, 260, messy]), 0);
    assert_eq!(text(&mut m, HEAP + 0x600), "C:\\a\\c");
    // PathCchAppend(path, size, more) and PathCchRemoveFileSpec(path, size) in place.
    let lib = put(&mut m, HEAP + 0x700, "site-packages");
    assert_eq!(call(&ctx, &mut m, "PathCchAppend", &[path, 260, lib]), 0);
    assert_eq!(text(&mut m, path), "C:\\Python\\Lib\\site-packages");
    assert_eq!(call(&ctx, &mut m, "PathCchRemoveFileSpec", &[path, 260]), 0);
    assert_eq!(text(&mut m, path), "C:\\Python\\Lib");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
