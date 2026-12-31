//! `dir`'s `..` row (#2417): in a folder under a drive's root it was
//! 00/00/0000, the root's times lost on the way. Windows' rows are replayed
//! (dots2417.c): the folder above's write time, the root's too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cmd::host::Host;
use crate::win32::cmd::Cmd;
use otw_win32_core::win32::kernel32::{dot_dot_of, time_of_filetime};
use otw_win32_core::win32::GuestMemory;

use super::cmdhost::Win32Host;

const WINDOWS: &str = include_str!("../testdata/dots2417-windows.txt");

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

/// What tests running alongside do: registries of more drives than stay in
/// memory, so the least recently used one is written to its drive (#2557).
fn other_drives_take_the_registry_s_place() {
    let others = || {
        for drive in 0..16 {
            let _drive = otw_win32_core::win32::crt::TestDir::drive(&format!("cmd-dots-other-{drive}"));
            otw_win32_core::win32::registry::query("HKEY_LOCAL_MACHINE\\SOFTWARE", "");
        }
    };
    ::std::thread::spawn(others).join().unwrap();
}

#[test]
fn dir_shows_the_folder_above_s_date_in_its_dot_dot_row_as_windows_does() {
    for (ctx, mut memory) in [otw_win32_core::win32::nt6::testing::x64(), otw_win32_core::win32::nt6::testing::x86()] {
        let width = memory.ptr_size();
        let root = otw_win32_core::win32::crt::TestDir::drive(&format!("cmd-dots-{width}")).kept();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        // (WINDOWS, as every drive with Windows on has: a registry written
        // to a drive without one makes it, and the root's time changes.)
        for folder in ["WINDOWS", "dots2417/sub/deep", "out"] {
            ::std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        // The drive's registry is in memory and not on the drive yet.
        otw_win32_core::win32::registry::query("HKEY_LOCAL_MACHINE\\SOFTWARE", "");
        // Deepest first, the root last: the measured write times.
        for (label, folder) in [("deep", "dots2417/sub/deep"), ("sub", "dots2417/sub"), ("top", "dots2417"), ("root", "")] {
            let time = time_of_filetime(written(measured(&format!("own {label} ")))).unwrap();
            ::std::fs::File::open(root.join(folder)).unwrap().set_modified(time).unwrap();
        }
        other_drives_take_the_registry_s_place();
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
