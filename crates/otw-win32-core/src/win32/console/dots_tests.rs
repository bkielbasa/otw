//! `dir`'s `..` row (#2417): in a folder under a drive's root it was
//! 00/00/0000, the root's times lost on the way. Windows' rows are replayed
//! (dots2417.c): the folder above's write time, the root's too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cmd::host::Host;
use crate::win32::cmd::Cmd;
use crate::win32::kernel32::{dot_dot_of, time_of_filetime};
use crate::win32::GuestMemory;

use super::cmdhost::Win32Host;

const WINDOWS: &str = include_str!("testdata/dots2417-windows.txt");

/// The line of the measurement starting with `start`.
fn measured(start: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(start)).unwrap()
}

/// Its write time (`w=2002-03-10T12:30:00`) as a FILETIME.
fn written(line: &str) -> u64 {
    let text = &line[line.find(" w=").unwrap() + 3..];
    let field = |from: usize, len: usize| text[from..from + len].parse::<u64>().unwrap();
    let (year, month, day) = (field(0, 4), field(5, 2), field(8, 2));
    // Days since 1601-01-01.
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days = (1601..year).map(|y| if leap(y) { 366 } else { 365 }).sum::<u64>() + months[..month as usize - 1].iter().sum::<u64>() + day - 1;
    (days * 86_400 + field(11, 2) * 3600 + field(14, 2) * 60 + field(17, 2)) * 10_000_000
}

#[test]
fn dir_shows_the_folder_above_s_date_in_its_dot_dot_row_as_windows_does() {
    for (ctx, mut memory) in [crate::win32::nt6::testing::x64(), crate::win32::nt6::testing::x86()] {
        let width = memory.ptr_size();
        let root = crate::win32::crt::TestDir::drive(&format!("cmd-dots-{width}")).kept();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        for folder in ["dots2417/sub/deep", "out"] {
            ::std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        // Deepest first, the root last: the measured write times.
        for (label, folder) in [("deep", "dots2417/sub/deep"), ("sub", "dots2417/sub"), ("top", "dots2417"), ("root", "")] {
            let time = time_of_filetime(written(measured(&format!("own {label} ")))).unwrap();
            ::std::fs::File::open(root.join(folder)).unwrap().set_modified(time).unwrap();
        }
        let mut host = Win32Host::new(&ctx, &mut memory);
        for (label, folder) in [("top", "C:\\dots2417"), ("sub", "C:\\dots2417\\sub")] {
            Cmd::new(&mut host).main(&format!("/c dir /a {folder} > C:\\out\\{label}.txt"));
            let listing = ::std::fs::read_to_string(root.join(format!("out/{label}.txt"))).unwrap();
            let row = measured(&format!("dir {label}|")).split('|').nth(1).unwrap();
            assert!(listing.lines().any(|line| line == row), "{label}: {row:?} not in {listing}");
        }
        // The dates `dot_metadata` takes are FindFirstFile's.
        let (_, up) = host.dot_metadata("C:\\dots2417");
        assert_eq!((up.modified.year, up.modified.month, up.modified.day), (2026, 12, 28));
    }
}

#[test]
fn a_fat_drive_s_root_has_no_times_and_dot_dot_takes_the_folder_s() {
    // (Times stand for the metadata: the host has no folder without one.)
    let of = |above: Option<u64>| dot_dot_of(above, &7u64, |&time| time);
    assert_eq!(of(Some(5)), 5, "the folder above's, as on NTFS");
    assert_eq!(of(Some(0)), 7, "a FAT root");
    assert_eq!(of(None), 7);
}
