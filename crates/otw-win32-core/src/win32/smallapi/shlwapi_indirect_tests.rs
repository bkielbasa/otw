//! SHLoadIndirectString (#2540) against Windows' answers to `shl2540.c`
//! (testdata/shl2540-windows.txt), W only as the function is.

use super::super::testing::{api, both, get, put};

const KEPT: &str = include_str!("testdata/shl2540-windows.txt");
const SOURCE: u32 = 0x1_0000;
const OUT: u32 = 0x2_0000;
const E_INVALIDARG: u32 = 0x8007_0057;

/// The source, its buffer count and whether a reserved pointer is given,
/// of each kept line's id.
fn input(id: u32) -> (Option<&'static str>, u32, bool) {
    match id {
        1 => (Some("plain text"), 2048, false),
        2 => (Some(""), 2048, false),
        3 => (Some("  leading spaces"), 2048, false),
        4 => (Some("a@b"), 2048, false),
        5 => (Some("plain text"), 2048, true),
        6 => (Some("plain text"), 4, false),
        7 => (Some("plain text"), 1, false),
        8 => (Some("plain text"), 0, false),
        10 => (Some("@"), 2048, false),
        11 => (Some("@shell32.dll"), 2048, false),
        12 => (Some("@shell32.dll,"), 2048, false),
        13 => (Some("@shell32.dll,x"), 2048, false),
        14 => (Some("@otw2540-missing.dll,-1"), 2048, false),
        15 => (Some("@{Microsoft.OtwProbe_1.0_x64__0000000000000?ms-resource://x/y}"), 2048, false),
        16 => (Some("@shell32.dll,-99999"), 2048, false),
        17 => (Some("@shell32.dll,0"), 2048, false),
        18 => (Some("@shell32.dll,-0"), 2048, false),
        19 => (None, 2048, false),
        _ => panic!("no input {id}"),
    }
}

/// Each kept line: id, HRESULT, length and text ("-" for none).
fn kept() -> Vec<(u32, u32, usize, &'static str)> {
    KEPT.lines()
        .filter_map(|line| {
            let mut words = line.strip_prefix("ind ")?.splitn(4, ' ');
            let id = words.next()?.parse().ok()?;
            let hr = u32::from_str_radix(words.next()?.trim_start_matches("0x"), 16).ok()?;
            let len = words.next()?.parse().ok()?;
            Some((id, hr, len, words.next().unwrap_or("-")))
        })
        .collect()
}

#[test]
fn indirect_answers_are_windows_answers() {
    let rows = kept();
    assert_eq!(rows.len(), 18);
    for (ctx, mut m) in both() {
        for &(id, hr, len, text) in &rows {
            let (source, cch, reserved) = input(id);
            let source = source.unwrap_or("");
            // A buffer that starts with its NUL, so a text left as it was
            // reads as nothing.
            put(&mut m, OUT, "", true);
            let pointer = if reserved { OUT + 0x1000 } else { 0 };
            let src = if id == 19 { 0 } else {
                put(&mut m, SOURCE, source, true);
                SOURCE
            };
            let given = api(&ctx, &mut m, "SHLWAPI.dll", "SHLoadIndirectString", &[src, OUT, cch, pointer]);
            assert_eq!(given, hr, "{id}");
            let shown = get(&mut m, OUT, true);
            let expect = if text == "-" { String::new() } else { text.to_string() };
            assert_eq!((shown.len(), shown.as_str()), (len, expect.as_str()), "{id}");
        }
    }
}

/// Not Windows's: it faults on a NULL buffer that is counted; OTW answers
/// E_INVALIDARG. A NULL buffer with a count of zero is S_OK.
#[test]
fn a_null_buffer_with_a_count_is_invalid_and_with_none_is_ok() {
    for (ctx, mut m) in both() {
        put(&mut m, SOURCE, "plain text", true);
        assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", "SHLoadIndirectString", &[SOURCE, 0, 2048, 0]), E_INVALIDARG);
        assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", "SHLoadIndirectString", &[SOURCE, 0, 0, 0]), 0);
    }
}
