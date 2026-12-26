//! PrivateExtractIcons of a file that is not there, has no name or has
//! no icons, against Windows' answers to `gui2261b.c`'s `icons` part
//! (testdata/gui2261b-windows.txt), as a 32-bit and a 64-bit program
//! call it (#2261: user32's resource test sized an array by the -1 it
//! was given for a count).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::program_with_icons;
use crate::win32::gui2261b_lines::{api, both, error_after, windows, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const U32: &str = "USER32.dll";
const NAME: u32 = 0x2000;
const ICONS: u32 = 0x3000;
const IDS: u32 = 0x4000;
const UNTOUCHED: u32 = 0x5A5A_5A5A;

/// PrivateExtractIconsA(file, index, 16, 16, icons, ids, wanted, 0) as
/// the probe prints it; no arrays for `wanted` None (the count).
fn extract(ctx: &ApiContext, m: &mut Sparse, file: &str, index: u32, wanted: Option<u32>) -> String {
    let _ = m.write_bytes(NAME, &file.bytes().chain([0]).collect::<Vec<u8>>());
    let step = m.1;
    for slot in 0..4 {
        let _ = m.write_bytes(ICONS + slot * step, &[0x5A; 8][..step as usize]);
        let _ = m.write_u32(IDS + slot * 4, UNTOUCHED);
    }
    let (icons, ids, count) = match wanted {
        Some(count) => (ICONS, IDS, count),
        None => (0, 0, 0),
    };
    let (made, error) = error_after(ctx, || api(ctx, m, U32, "PrivateExtractIconsA", &[NAME, index, 16, 16, icons, ids, count, 0]));
    let mut line = format!("ret={} err={error}", made as i32);
    for slot in 0..wanted.unwrap_or(0) {
        let handle = m.read_u32(ICONS + slot * step).unwrap();
        let what = if handle == 0 { "NULL".to_string() } else if handle == UNTOUCHED { "untouched".to_string() } else { "icon 16x16".to_string() };
        line += &format!(" [{slot} {what} id {}]", m.read_u32(IDS + slot * 4).unwrap());
    }
    line
}

#[test]
fn a_file_that_is_not_there_counts_no_icons_and_gives_none() {
    let _root = crate::win32::crt::TestDir::drive("icons-2261b").kept();
    for (ctx, mut m) in both() {
        assert_eq!(extract(&ctx, &mut m, "", 0, Some(1)), windows("icons empty name, 1 wanted"));
        assert_eq!(extract(&ctx, &mut m, "", 0, None), windows("icons empty name, count"));
        assert_eq!(extract(&ctx, &mut m, "C:\\nothing-2261b.exe", 0, Some(1)), windows("icons missing file, 1 wanted"));
        assert_eq!(extract(&ctx, &mut m, "C:\\nothing-2261b.exe", 0, None), windows("icons missing file, count"));
        // A bare name of a program OTW has no file of: not there either.
        assert_eq!(extract(&ctx, &mut m, "notepad.exe", 0, None), windows("icons missing file, count"));
    }
}

#[test]
fn a_file_without_icons_gives_none_and_clears_the_slots() {
    let root = crate::win32::crt::TestDir::drive("icons-2261b-none").kept();
    std::fs::write(root.join("note.txt"), b"some text, no icons\r\n").unwrap();
    for (ctx, mut m) in both() {
        assert_eq!(extract(&ctx, &mut m, "C:\\note.txt", 0, Some(1)), windows("icons text file, 1 wanted"));
        assert_eq!(extract(&ctx, &mut m, "C:\\note.txt", 0, None), windows("icons text file, count"));
        // The program's own file, which has no icons (and here no file).
        ctx.shared.borrow_mut().program_path = b"C:\\own-2261b.exe".to_vec();
        assert_eq!(extract(&ctx, &mut m, "C:\\own-2261b.exe", 0, Some(1)), windows("icons own program (no icons), 1 wanted"));
        assert_eq!(extract(&ctx, &mut m, "C:\\own-2261b.exe", 0, None), windows("icons own program (no icons), count"));
        // A system DLL OTW has no file of, by its bare name: there,
        // without icons (Windows' shell32.dll has hundreds).
        assert_eq!(extract(&ctx, &mut m, "shell32.dll", 0, None), "ret=0 err=1812");
        assert_eq!(extract(&ctx, &mut m, "shell32.dll", 0, Some(1)), "ret=0 err=1812 [0 NULL id 4294967295]");
    }
}

/// More slots than the file has icons, and an index past them: the
/// rest NULL, their ids 0xFFFFFFFF (the probe's one.ico has one group,
/// this program two).
#[test]
fn the_slots_past_a_files_icons_are_cleared() {
    let root = crate::win32::crt::TestDir::drive("icons-2261b-some").kept();
    for (ctx, mut m) in both() {
        std::fs::write(root.join("app.exe"), program_with_icons(m.1 == 8)).unwrap();
        assert_eq!(extract(&ctx, &mut m, "C:\\app.exe", 0, None), "ret=2 err=0");
        let line = extract(&ctx, &mut m, "C:\\app.exe", 0, Some(4));
        assert!(line.starts_with("ret=2 err=0 [0 icon 16x16 id "), "{line}");
        assert!(line.ends_with("[2 NULL id 4294967295] [3 NULL id 4294967295]"), "{line}");
        let wanted = windows("icons one.ico, index 1").replace("ret=0 err=0 ", "");
        assert_eq!(extract(&ctx, &mut m, "C:\\app.exe", 2, Some(1)), format!("ret=0 err=0 {wanted}"));
    }
}
