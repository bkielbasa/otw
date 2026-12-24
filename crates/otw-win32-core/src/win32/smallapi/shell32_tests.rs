//! SHELL32's small functions as a 32-bit and a 64-bit program call them:
//! DoEnvironmentSubst against Windows' answers to `api1941.c`
//! (testdata/api1941-windows.txt), the others against the functions they
//! stand for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, fill, lines, put, quoted, shown};
use crate::win32::GuestMemory;

const SHELL32: &str = "SHELL32.dll";
const BUF: u32 = 0x2000;
const OUT: u32 = 0x1800;
const OUT2: u32 = 0x1810;

#[test]
fn environment_substitution_is_done_in_place_when_it_fits() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        crate::win32::env::set(&ctx, "X1941", Some("abc"));
        for line in lines("DoEnvironmentSubst") {
            let words: Vec<&str> = line.split(' ').collect();
            let wide = words[0].ends_with('W');
            let (text, size) = if words[1] == "unknown" { ("<%NO_SUCH_1941%>", 300) } else { ("<%X1941%>", words[1][4..].parse().unwrap()) };
            let count = quoted(line, "out").replace("\\u0000", "0").len();
            fill(&mut m, BUF, count, wide);
            put(&mut m, BUF, text, wide);
            let ret = api(&ctx, &mut m, SHELL32, words[0], &[BUF, size]);
            let field = |key: &str| super::super::testing::field(line, key).parse::<u32>().unwrap();
            assert_eq!((ret & 0xFFFF, ret >> 16), (field("lo"), field("hi")), "{line}");
            assert_eq!(shown(&mut m, BUF, count, wide), quoted(line, "out"), "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 7);
}

#[test]
fn the_others_are_the_functions_they_stand_for() {
    for (ctx, mut m) in both() {
        // CSIDL_DESKTOP with CSIDL_FLAG_CREATE: the desktop's item list.
        let _ = m.write_ptr(OUT, 0);
        let _ = m.write_ptr(OUT2, 0);
        let ours = api(&ctx, &mut m, SHELL32, "SHGetFolderLocation", &[0, 0x8000, 0, 0, OUT]);
        let theirs = api(&ctx, &mut m, SHELL32, "SHGetSpecialFolderLocation", &[0, 0, OUT2]);
        assert_eq!(ours, theirs);
        assert_eq!(m.read_ptr(OUT).unwrap() != 0, m.read_ptr(OUT2).unwrap() != 0);
        assert_eq!(api(&ctx, &mut m, SHELL32, "SHAddToRecentDocs", &[2, 0]), 0);
        // A drop of no files: the A function's answer.
        assert_eq!(api(&ctx, &mut m, SHELL32, "DragQueryFile", &[0, u32::MAX, 0, 0]), api(&ctx, &mut m, SHELL32, "DragQueryFileA", &[0, u32::MAX, 0, 0]));
        // OTW's drives take long names; no path: the current drive.
        for wide in [true, false] {
            let name = if wide { "IsLFNDriveW" } else { "IsLFNDriveA" };
            put(&mut m, BUF, "C:\\Windows", wide);
            let with_path = api(&ctx, &mut m, SHELL32, name, &[BUF]);
            assert_eq!(with_path, api(&ctx, &mut m, SHELL32, name, &[0]), "{name}");
        }
    }
}
