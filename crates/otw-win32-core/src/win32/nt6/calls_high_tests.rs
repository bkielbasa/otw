//! NT 6's small calls of a 64-bit program whose strings, structures and
//! outs are above 4 GiB (Round 18 of #2028): UrlIs read its URL,
//! SetThreadErrorMode wrote the old mode, SetInputScopes read its scopes,
//! D3DKMTQueryStatistics read and wrote its structure and
//! CoIncrementMTAUsage wrote its cookie at the low halves (an out whose
//! low half is 0 was taken for NULL). The same calls below 4 GiB and
//! above it give the same answers, and the run above writes nothing in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn calls(base: u64) -> (Vec<String>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let mut lines = Vec::new();
    // UrlIs(URLIS_FILEURL), wide and narrow.
    let url = base;
    unicode::write_wide_at(&mut m, url, &"file:///C:/a.dll".encode_utf16().collect::<Vec<_>>(), true);
    lines.push(format!("UrlIsW {}", run(&ctx, &mut m, "UrlIsW", &[url, 3])));
    m.write_bytes_at(base + 0x80, b"C:\\a.dll\0").unwrap();
    lines.push(format!("UrlIsA {}", run(&ctx, &mut m, "UrlIsA", &[base + 0x80, 3])));
    // SetThreadErrorMode twice: the second's old mode is the first's.
    let old = base + 0x100;
    m.write_u32_at(old, 0xEEEE).unwrap();
    run(&ctx, &mut m, "SetThreadErrorMode", &[0x10, old]);
    let answer = run(&ctx, &mut m, "SetThreadErrorMode", &[0, old]);
    lines.push(format!("SetThreadErrorMode {answer} old {:?}", m.read_u32_at(old)));
    // SetInputScopes(window, scopes, count, ...).
    let scopes = base + 0x200;
    m.write_u32_at(scopes, 1).unwrap();
    m.write_u32_at(scopes + 4, 5).unwrap();
    lines.push(format!("SetInputScopes {:x}", run(&ctx, &mut m, "SetInputScopes", &[0x1_0010, scopes, 2, 0, 0, 0, 0])));
    // D3DKMT_QUERYSTATISTICS: the adapter's, its result zeroed.
    let query = base + 0x300;
    m.write_u32_at(query, 0).unwrap(); // QUERY_ADAPTER
    m.write_u32_at(query + 4, super::ui10::ADAPTER_LUID).unwrap();
    m.write_bytes_at(query + 24, &[0xEE; 16]).unwrap();
    let status = run(&ctx, &mut m, "D3DKMTQueryStatistics", &[query]);
    lines.push(format!("D3DKMTQueryStatistics {status:x} {:02x?}", m.read_bytes_at(query + 24, 16).unwrap()));
    // CoIncrementMTAUsage(&cookie).
    let cookie = base + 0x400;
    m.write_u64_at(cookie, u64::MAX).unwrap();
    let answer = run(&ctx, &mut m, "CoIncrementMTAUsage", &[cookie]);
    lines.push(format!("CoIncrementMTAUsage {answer:x} cookie set {}", m.read_u64_at(cookie) != Some(u64::MAX)));
    // GetErrorInfo(0, &object): none set, the out NULL.
    let object = base + 0x500;
    m.write_u64_at(object, u64::MAX).unwrap();
    let answer = run(&ctx, &mut m, "GetErrorInfo", &[0, object]);
    lines.push(format!("GetErrorInfo {answer:x} {:?}", m.read_u64_at(object)));
    // AddDllDirectory of a path (at the heap's start: its low half 0).
    unicode::write_wide_at(&mut m, base + 0x600, &"C:\\Plugins".encode_utf16().collect::<Vec<_>>(), true);
    lines.push(format!("AddDllDirectory cookie {}", run(&ctx, &mut m, "AddDllDirectory", &[base + 0x600]) != 0));
    // WTSFreeMemory of a pointer above 4 GiB whose low half is one of
    // OTW's blocks: none of them, so that block stays.
    let block = ctx.shared.borrow_mut().heap.alloc(16).unwrap();
    run(&ctx, &mut m, "WTSFreeMemory", &[(1 << 32) | u64::from(block)]);
    lines.push(format!("WTSFreeMemory left OTW's block {}", ctx.shared.borrow().heap.size_of(block).is_some()));
    (lines, m)
}

#[test]
fn nt6s_small_calls_take_a_64_bit_programs_addresses_whole() {
    let (low, _) = calls(LOW);
    let (high, m) = calls(HEAP);
    assert_eq!(high, low);
    assert_eq!(low[..2], ["UrlIsW 1".to_string(), "UrlIsA 0".to_string()]);
    assert_eq!(low[2], "SetThreadErrorMode 1 old Some(0)");
    assert_eq!(low[3], "SetInputScopes 0");
    assert!(low[4].starts_with("D3DKMTQueryStatistics 0 [00,"), "{low:#?}");
    assert_eq!(low[5], "CoIncrementMTAUsage 0 cookie set true");
    assert_eq!(low[6], "GetErrorInfo 1 Some(0)");
    assert_eq!(low[7..], ["AddDllDirectory cookie true".to_string(), "WTSFreeMemory left OTW's block true".to_string()]);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
