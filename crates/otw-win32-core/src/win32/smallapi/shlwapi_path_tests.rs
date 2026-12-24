//! SHLWAPI's path functions against Windows' answers to `api1941.c`
//! (testdata/api1941-windows.txt), both forms, as a 32-bit and a 64-bit
//! program call them; the A forms of the W functions OTW had against
//! those W functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, field, fill, get, lines, put, quoted, shown, unshown};

const SHLWAPI: &str = "SHLWAPI.dll";
const P: u32 = 0x2000;
const Q: u32 = 0x2400;
const OUT: u32 = 0x2800;

/// The first quoted text of a line, read back.
fn text(line: &str) -> String {
    unshown(line.split('"').nth(1).unwrap())
}

/// A position a function gave as `api1941.c` prints it: from the start of
/// the text, -1 for NULL.
fn offset(value: u32, start: u32, wide: bool) -> i64 {
    if value == 0 {
        -1
    } else {
        i64::from(value - start) / if wide { 2 } else { 1 }
    }
}

#[test]
fn roots_components_and_unc_names_are_found_as_windows_finds_them() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in lines("path ") {
            let path = text(line);
            for wide in [true, false] {
                let s = if wide { "W" } else { "A" };
                put(&mut m, P, &path, wide);
                let skip = api(&ctx, &mut m, SHLWAPI, &format!("PathSkipRoot{s}"), &[P]);
                assert_eq!(offset(skip, P, wide).to_string(), field(line, "SkipRoot"), "{s} {line}");
                let next = api(&ctx, &mut m, SHLWAPI, &format!("PathFindNextComponent{s}"), &[P]);
                assert_eq!(offset(next, P, wide).to_string(), field(line, "NextComponent"), "{s} {line}");
                for key in ["IsUNCServer", "IsUNCServerShare", "IsFileSpec"] {
                    assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("Path{key}{s}"), &[P]).to_string(), field(line, key), "{s} {key} {line}");
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2 * 2 * 16);
}

#[test]
fn arguments_and_blanks_are_found_and_removed_as_windows_does() {
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            for line in lines("args ") {
                let path = text(line);
                put(&mut m, P, &path, wide);
                let at = api(&ctx, &mut m, SHLWAPI, &format!("PathGetArgs{s}"), &[P]);
                assert_eq!(offset(at, P, wide).to_string(), field(line, "GetArgs"), "{s} {line}");
                fill(&mut m, P, path.len() + 1, wide);
                put(&mut m, P, &path, wide);
                api(&ctx, &mut m, SHLWAPI, &format!("PathRemoveArgs{s}"), &[P]);
                assert_eq!(shown(&mut m, P, path.len() + 1, wide), quoted(line, "out"), "{s} {line}");
            }
            for line in lines("RemoveBlanks ") {
                let path = text(line);
                fill(&mut m, P, path.len() + 1, wide);
                put(&mut m, P, &path, wide);
                api(&ctx, &mut m, SHLWAPI, &format!("PathRemoveBlanks{s}"), &[P]);
                assert_eq!(shown(&mut m, P, path.len() + 1, wide), quoted(line, "out"), "{s} {line}");
            }
        }
    }
}

#[test]
fn common_prefixes_and_roots_are_compared_as_windows_compares_them() {
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            for line in lines("prefix ") {
                let parts: Vec<&str> = line.split('"').collect();
                let (a, b) = (unshown(parts[1]), unshown(parts[3]));
                put(&mut m, P, &a, wide);
                put(&mut m, Q, &b, wide);
                assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("PathIsPrefix{s}"), &[P, Q]).to_string(), field(line, "IsPrefix"), "{s} {line}");
                assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("PathIsSameRoot{s}"), &[P, Q]).to_string(), field(line, "IsSameRoot"), "{s} {line}");
                fill(&mut m, OUT, 26, wide);
                let length = api(&ctx, &mut m, SHLWAPI, &format!("PathCommonPrefix{s}"), &[P, Q, OUT]);
                assert_eq!(length.to_string(), field(line, "ret"), "{s} {line}");
                assert_eq!(shown(&mut m, OUT, 26, wide), quoted(line, "out"), "{s} {line}");
                assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("PathCommonPrefix{s}"), &[P, Q, 0]), length, "{s} {line}: no buffer");
            }
            for line in lines("PathBuildRootW ") {
                let drive: i32 = line.split(' ').nth(1).unwrap().parse().unwrap();
                fill(&mut m, OUT, 5, wide);
                let ret = api(&ctx, &mut m, SHLWAPI, &format!("PathBuildRoot{s}"), &[OUT, drive as u32]);
                assert_eq!(ret, OUT, "{line}");
                assert_eq!(shown(&mut m, OUT, 5, wide), quoted(line, "out"), "{s} {line}");
            }
        }
    }
}

#[test]
fn extensions_are_renamed_and_added_as_windows_does() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            for line in lines("PathRenameExtensionW ").into_iter().chain(lines("PathAddExtensionW ")) {
                let name = line.split(' ').next().unwrap().replace('W', s);
                let parts: Vec<&str> = line.split('"').collect();
                let count = quoted(line, "out").replace("\\u0000", "0").replace("\\\\", "\\").len();
                fill(&mut m, P, count, wide);
                let ext = if parts.len() > 5 {
                    put(&mut m, P, &unshown(parts[1]), wide);
                    put(&mut m, Q, &unshown(parts[3]), wide);
                    Q
                } else {
                    put(&mut m, P, "C:\\a\\b", wide);
                    0
                };
                assert_eq!(api(&ctx, &mut m, SHLWAPI, &name, &[P, ext]).to_string(), field(line, "ret"), "{s} {line}");
                assert_eq!(shown(&mut m, P, count, wide), quoted(line, "out"), "{s} {line}");
                checked += 1;
            }
            // A folder that is not there.
            put(&mut m, P, "C:\\no\\such\\dir", wide);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("PathIsDirectory{s}"), &[P]), 0);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("PathIsDirectoryEmpty{s}"), &[P]), 0);
        }
    }
    assert_eq!(checked, 2 * 2 * 11);
}

#[test]
fn the_a_forms_are_their_w_functions() {
    for (ctx, mut m) in both() {
        // Changed in place, or written to a buffer.
        for (name, path, more, expected) in [
            ("PathAppend", "C:\\dir", Some("file.txt"), "C:\\dir\\file.txt"),
            ("PathAddBackslash", "C:\\dir", None, "C:\\dir\\"),
            ("PathRemoveBackslash", "C:\\dir\\", None, "C:\\dir"),
            ("PathRemoveFileSpec", "C:\\dir\\f.txt", None, "C:\\dir"),
            ("PathRemoveExtension", "C:\\dir\\f.txt", None, "C:\\dir\\f"),
            ("PathStripPath", "C:\\dir\\f.txt", None, "f.txt"),
            ("PathStripToRoot", "C:\\dir\\f.txt", None, "C:\\"),
            ("PathQuoteSpaces", "C:\\a b", None, "\"C:\\a b\""),
            ("PathUnquoteSpaces", "\"C:\\a b\"", None, "C:\\a b"),
        ] {
            for wide in [true, false] {
                let s = if wide { "W" } else { "A" };
                put(&mut m, P, path, wide);
                if let Some(more) = more {
                    put(&mut m, Q, more, wide);
                }
                let args: Vec<u32> = if more.is_some() { vec![P, Q] } else { vec![P] };
                let value = api(&ctx, &mut m, SHLWAPI, &format!("{name}{s}"), &args);
                assert_eq!(get(&mut m, P, wide), expected, "{name}{s}");
                if name == "PathAddBackslash" {
                    // The position of the text's end.
                    let end = get(&mut m, P, wide).len() as u32 * if wide { 2 } else { 1 };
                    assert_eq!(value, P + end, "{name}{s}");
                }
            }
        }
        // Positions in the program's own text.
        put(&mut m, P, "C:\\dir.x\\file.tar.gz", false);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "PathFindExtensionA", &[P]), P + 17);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "PathFindFileNameA", &[P]), P + 9);
        // Into a buffer: PathCombineA gives it.
        put(&mut m, P, "C:\\one", false);
        put(&mut m, Q, "two", false);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "PathCombineA", &[OUT, P, Q]), OUT);
        assert_eq!(get(&mut m, OUT, false), "C:\\one\\two");
        put(&mut m, P, "C:\\a\\..\\b", false);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "PathCanonicalizeA", &[OUT, P]), 1);
        assert_eq!(get(&mut m, OUT, false), "C:\\b");
        // The queries answer as their W functions.
        for (name, path) in [("PathIsRelative", "a\\b"), ("PathIsUNC", "\\\\s\\h"), ("PathIsURL", "http://x/"), ("PathGetDriveNumber", "D:\\x"), ("PathIsNetworkPath", "\\\\s\\h")] {
            put(&mut m, P, path, true);
            let w = api(&ctx, &mut m, SHLWAPI, &format!("{name}W"), &[P]);
            put(&mut m, P, path, false);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("{name}A"), &[P]), w, "{name}");
        }
        put(&mut m, P, "file.txt", false);
        put(&mut m, Q, "*.txt", false);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "PathMatchSpecA", &[P, Q]), 1);
    }
}
