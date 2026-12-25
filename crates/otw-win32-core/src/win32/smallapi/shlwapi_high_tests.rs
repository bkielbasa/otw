//! SHLWAPI's string and path functions of a 64-bit program whose strings
//! and buffers are above 4 GiB (#2080): read and written at their whole
//! addresses, at an address whose low half is 0 (which was NULL), the
//! destination or a pointer into the program's path given back whole, the
//! bounded printf's arguments 8-byte slots, and nothing written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn shlwapi(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "SHLWAPI.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn put_a(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn text_a(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

/// The copies, appends, comparisons, spans, trims, duplicates,
/// conversions and bounded printfs.
#[test]
fn string_functions_take_and_give_back_strings_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let (dst, src) = (HEAP + 0x1_0000, put(&mut m, HEAP + 0x2_0000, "abc"));
    assert_eq!(shlwapi(&ctx, &mut m, "StrCpyW", &[dst, src]), dst);
    assert_eq!(text(&mut m, dst), "abc");
    let more = put(&mut m, HEAP + 0x3_0000, " def");
    assert_eq!(shlwapi(&ctx, &mut m, "StrCatW", &[dst, more]), dst);
    assert_eq!(text(&mut m, dst), "abc def");
    let short = HEAP + 0x4_0000;
    assert_eq!(shlwapi(&ctx, &mut m, "StrCpyNW", &[short, src, 3]), short);
    assert_eq!(text(&mut m, short), "ab");
    assert_eq!(shlwapi(&ctx, &mut m, "StrNCatW", &[short, more, 3]), short);
    assert_eq!(text(&mut m, short), "ab d");
    assert_eq!(shlwapi(&ctx, &mut m, "StrCatBuffW", &[short, src, 6]), short);
    assert_eq!(text(&mut m, short), "ab da");
    let same = put(&mut m, HEAP + 0x5_0000, "abc");
    assert_eq!(shlwapi(&ctx, &mut m, "StrCmpCW", &[src, same]), 0);
    let (spanned, set) = (put(&mut m, HEAP + 0x6_0000, "aabc"), put(&mut m, HEAP + 0x7_0000, "a"));
    assert_eq!(shlwapi(&ctx, &mut m, "StrSpnW", &[spanned, set]), 2);
    let (padded, blank) = (put(&mut m, HEAP + 0x8_0000, "  hi  "), put(&mut m, HEAP + 0x9_0000, " "));
    assert_eq!(shlwapi(&ctx, &mut m, "StrTrimW", &[padded, blank]), 1);
    assert_eq!(text(&mut m, padded), "hi");
    // A copy in LocalAlloc's memory (OTW's, below 4 GiB).
    let copy = shlwapi(&ctx, &mut m, "StrDupW", &[src]);
    assert!(copy != 0 && copy < 0x1_0000_0000);
    assert_eq!(text(&mut m, copy), "abc");
    let ansi = HEAP + 0xA_0000;
    assert_eq!(shlwapi(&ctx, &mut m, "SHUnicodeToAnsi", &[src, ansi, 10]), 4);
    assert_eq!(text_a(&mut m, ansi), "abc");
    let back = HEAP + 0xB_0000;
    assert_eq!(shlwapi(&ctx, &mut m, "SHAnsiToUnicode", &[ansi, back, 10]), 4);
    assert_eq!(text(&mut m, back), "abc");
    // wnsprintfW's %s an 8-byte slot holding a string up there.
    let (out, format) = (HEAP + 0xC_0000, put(&mut m, HEAP + 0xD_0000, "%s-%d"));
    let mut args = vec![out, 32, format, src, 7];
    args.resize(19, 0);
    assert_eq!(shlwapi(&ctx, &mut m, "wnsprintfW", &args), 5);
    assert_eq!(text(&mut m, out), "abc-7");
    // wvnsprintfA's va_list up there, of 8-byte slots.
    let (list, format_a, out_a) = (HEAP + 0xE_0000, put_a(&mut m, HEAP + 0xE_1000, "%s/%d"), HEAP + 0xE_2000);
    m.write_u64_at(list, ansi).unwrap();
    m.write_u64_at(list + 8, 42).unwrap();
    assert_eq!(shlwapi(&ctx, &mut m, "wvnsprintfA", &[out_a, 32, format_a, list]), 6);
    assert_eq!(text_a(&mut m, out_a), "abc/42");
    // StrStr: the place found in the string up there, whole.
    let (hay, needle) = (put(&mut m, HEAP + 0xF_0000, "xxABC"), put(&mut m, HEAP + 0xF_1000, "abc"));
    assert_eq!(shlwapi(&ctx, &mut m, "StrStrIW", &[hay, needle]), hay + 4);
    assert_eq!(shlwapi(&ctx, &mut m, "StrStrW", &[hay, needle]), 0);
    let (hay_a, needle_a) = (put_a(&mut m, HEAP + 0xF_2000, "xyzABC"), put_a(&mut m, HEAP + 0xF_3000, "abc"));
    assert_eq!(shlwapi(&ctx, &mut m, "StrStrIA", &[hay_a, needle_a]), hay_a + 3);
    low_half_untouched(&m);
}

/// The path functions: each pointer into the program's path given back
/// at the path's whole address, the A ones through their W functions on
/// copies of OTW's.
#[test]
fn path_functions_give_back_pointers_into_paths_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let path = put(&mut m, HEAP + 0x1_0000, "C:\\dir");
    assert_eq!(shlwapi(&ctx, &mut m, "PathSkipRootW", &[path]), path + 6);
    let command = put(&mut m, HEAP + 0x2_0000, "prog.exe arg");
    assert_eq!(shlwapi(&ctx, &mut m, "PathGetArgsW", &[command]), command + 18);
    let parts = put(&mut m, HEAP + 0x3_0000, "a\\b");
    assert_eq!(shlwapi(&ctx, &mut m, "PathFindNextComponentW", &[parts]), parts + 4);
    let root = HEAP + 0x4_0000;
    assert_eq!(shlwapi(&ctx, &mut m, "PathBuildRootW", &[root, 3]), root);
    assert_eq!(text(&mut m, root), "D:\\");
    let blanks = put(&mut m, HEAP + 0x5_0000, "  x y  ");
    shlwapi(&ctx, &mut m, "PathRemoveBlanksW", &[blanks]);
    assert_eq!(text(&mut m, blanks), "x y");
    let named = put(&mut m, HEAP + 0x6_0000, "C:\\setup");
    assert_eq!(shlwapi(&ctx, &mut m, "PathAddExtensionW", &[named, 0]), 1);
    assert_eq!(text(&mut m, named), "C:\\setup.exe");
    let (first, second, common) = (put(&mut m, HEAP + 0x7_0000, "C:\\a\\b"), put(&mut m, HEAP + 0x8_0000, "c:\\A\\c"), HEAP + 0x9_0000);
    assert_eq!(shlwapi(&ctx, &mut m, "PathCommonPrefixW", &[first, second, common]), 4);
    assert_eq!(text(&mut m, common), "C:\\a");
    assert_eq!(shlwapi(&ctx, &mut m, "PathIsPrefixW", &[common, first]), 1);
    // The A forms: a pointer into the program's path, its buffer whole.
    let file = put_a(&mut m, HEAP + 0xA_0000, "C:\\dir\\file.txt");
    assert_eq!(shlwapi(&ctx, &mut m, "PathFindFileNameA", &[file]), file + 7);
    assert_eq!(shlwapi(&ctx, &mut m, "PathFindExtensionA", &[file]), file + 11);
    let (out, folder, leaf) = (HEAP + 0xB_0000, put_a(&mut m, HEAP + 0xC_0000, "C:\\a"), put_a(&mut m, HEAP + 0xD_0000, "b"));
    assert_eq!(shlwapi(&ctx, &mut m, "PathCombineA", &[out, folder, leaf]), out);
    assert_eq!(text_a(&mut m, out), "C:\\a\\b");
    low_half_untouched(&m);
}
