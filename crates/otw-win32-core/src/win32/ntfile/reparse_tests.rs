//! The reparse data's layouts and checks, against what Windows wrote and
//! answered (`ntfile1599.c link1680`, kept in
//! `testdata/ntfile1599-link1680-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `<T>`, the probe's folder on the runner.
const T: &str = "\\Users\\runneradmin\\AppData\\Local\\Temp\\ntf1599";

/// The probe's `decode_reparse` of `data`, the folder as `<T>`.
pub(crate) fn decoded(data: &[u8]) -> String {
    let u16_at = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
    let tag = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let mut out = format!(" tag {tag:#x} len {} res {}", u16_at(4), u16_at(6));
    if tag == IO_REPARSE_TAG_MOUNT_POINT || tag == IO_REPARSE_TAG_SYMLINK {
        let (so, sl, po, pl) = (u16_at(8), u16_at(10), u16_at(12), u16_at(14));
        let mut at = 16;
        if tag == IO_REPARSE_TAG_SYMLINK {
            out += &format!(" flags {}", u32::from_le_bytes([data[16], data[17], data[18], data[19]]));
            at = 20;
        }
        out += &format!(" sub {so}+{sl} print {po}+{pl}");
        let name = |offset: u16, length: u16| {
            let bytes = data.get(at + usize::from(offset)..at + usize::from(offset) + usize::from(length));
            let units: Vec<u16> = bytes.map(|b| b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()).unwrap_or_default();
            String::from_utf16_lossy(&units).replace(T, "<T>")
        };
        if at + usize::from(so) + usize::from(sl) <= data.len() {
            out += &format!(" s \"{}\"", name(so, sl));
        }
        if at + usize::from(po) + usize::from(pl) <= data.len() {
            out += &format!(" p \"{}\"", name(po, pl));
        }
        if tag == IO_REPARSE_TAG_MOUNT_POINT && at + usize::from(so) + usize::from(sl) + 2 <= data.len() {
            out += &format!(" nul {}", u16_at(at + usize::from(so) + usize::from(sl)));
        }
    }
    out
}

/// Windows' line `key` (the probe's line that starts so), from its
/// `tag` on.
fn windows(key: &str) -> String {
    let line = include_str!("../testdata/ntfile1599-link1680-windows.txt").lines().find(|l| l.starts_with(key)).unwrap_or_else(|| panic!("{key}"));
    line[line.rfind(" tag ").unwrap()..].to_string()
}

#[test]
fn create_symbolic_link_writes_the_data_windows_writes() {
    let folder = format!("C:{T}");
    for (key, target) in [
        ("d file own:", format!("{folder}\\t-file.txt")),
        ("d dir own:", format!("{folder}\\t-dir")),
        ("d relative own:", "t-file.txt".to_string()),
        ("d up own:", "..\\ntf1599\\t-file.txt".to_string()),
        ("d forward own:", "t-dir/in.txt".to_string()),
        ("d root relative own:", format!("{T}\\t-file.txt")),
        ("d nt target own:", format!("\\??\\{folder}\\t-file.txt")),
        ("d long target own:", format!("\\\\?\\{folder}\\t-file.txt")),
        ("d dangling own:", format!("{folder}\\missing.txt")),
    ] {
        let link = Link::symlink_to(&target).unwrap();
        assert_eq!(decoded(&link.to_bytes()), windows(key), "{key}");
        assert_eq!(Link::parse(&link.to_bytes()), Ok(link), "{key}");
    }
    assert_eq!(Link::symlink_to(""), Err(ERROR_INVALID_REPARSE_DATA), "y empty target");
}

#[test]
fn links_to_shares_are_substituted_through_unc() {
    // `ntfile1599.c link1680u`'s "unc target" and "no server target".
    let link = Link::symlink_to("\\\\localhost\\C$\\x\\t-file.txt").unwrap();
    assert_eq!((link.substitute.as_str(), link.print.as_str(), link.relative), ("\\??\\UNC\\localhost\\C$\\x\\t-file.txt", "\\\\localhost\\C$\\x\\t-file.txt", false));
    assert_eq!(link.target(), Target::Absolute("\\\\localhost\\C$\\x\\t-file.txt".into()));
    let none = Link::symlink_to("\\\\nosuch1680.invalid\\share\\t.txt").unwrap();
    assert_eq!(none.substitute, "\\??\\UNC\\nosuch1680.invalid\\share\\t.txt");
}

#[test]
fn a_junction_is_laid_out_as_mklink_and_libuv_write_it() {
    let folder = format!("C:{T}");
    let junction = Link::junction_to(&format!("{folder}\\t-dir"));
    assert_eq!(decoded(&junction.to_bytes()), windows("d junction own:"));
    assert_eq!(Link::parse(&junction.to_bytes()), Ok(junction.clone()));
    assert_eq!(junction.target(), Target::Absolute(format!("{folder}\\t-dir")));
    // A relative one is kept as given ("junction relative").
    let relative = Link { tag: IO_REPARSE_TAG_MOUNT_POINT, substitute: "t-dir".into(), print: "t-dir".into(), relative: false };
    assert_eq!(decoded(&relative.to_bytes()), windows("d junction relative own:"));
    assert_eq!(relative.target(), Target::Relative("t-dir".into()));
}

#[test]
fn what_is_set_is_checked_as_windows_checks_it() {
    let data = Link::junction_to("C:\\x\\t-dir").to_bytes();
    assert_eq!(checked(&data), Ok(IO_REPARSE_TAG_MOUNT_POINT));
    // "junction length short", "junction bad data length", "junction
    // header only": ERROR_INVALID_REPARSE_DATA.
    assert_eq!(checked(&data[..data.len() - 4]), Err(ERROR_INVALID_REPARSE_DATA));
    let mut bad = data.clone();
    bad[4] = 0xFF;
    assert_eq!(checked(&bad), Err(ERROR_INVALID_REPARSE_DATA));
    assert_eq!(checked(&data[..8]), Err(ERROR_INVALID_REPARSE_DATA));
    // A name beyond the data.
    let mut beyond = data.clone();
    beyond[10] = 0xF0;
    assert_eq!(checked(&beyond), Err(ERROR_INVALID_REPARSE_DATA));
}

#[test]
fn what_is_got_fits_the_buffer_as_on_windows() {
    // The junction's data is 0xf0 bytes: 8, 16 and 20 bytes are
    // ERROR_INSUFFICIENT_BUFFER, one short ERROR_MORE_DATA with 0xef
    // written, all of it success.
    let data = vec![7u8; 0xf0];
    for size in [8, 16, 20] {
        assert_eq!(got(&data, size), Err(ERROR_INSUFFICIENT_BUFFER), "small {size}");
    }
    assert_eq!(got(&data, 0xef), Ok((&data[..0xef], true)));
    assert_eq!(got(&data, 0xf0), Ok((&data[..], false)));
    assert_eq!(got(&data, 16 * 1024), Ok((&data[..], false)));
}

#[test]
fn a_deletion_names_the_tag_there() {
    let header = |tag: u32, n: usize| {
        let mut bytes = tag.to_le_bytes().to_vec();
        bytes.resize(n, 0);
        bytes
    };
    let there = Some(IO_REPARSE_TAG_MOUNT_POINT);
    assert_eq!(deleting(&header(IO_REPARSE_TAG_SYMLINK, 8), there), Err(ERROR_REPARSE_TAG_MISMATCH), "delete symlink tag");
    assert_eq!(deleting(&header(IO_REPARSE_TAG_MOUNT_POINT, 4), there), Err(ERROR_INVALID_REPARSE_DATA), "delete short");
    assert_eq!(deleting(&header(IO_REPARSE_TAG_MOUNT_POINT, 8), there), Ok(()), "delete");
    assert_eq!(deleting(&header(IO_REPARSE_TAG_MOUNT_POINT, 24), there), Ok(()), "delete long");
    assert_eq!(deleting(&header(IO_REPARSE_TAG_MOUNT_POINT, 8), None), Err(ERROR_NOT_A_REPARSE_POINT), "delete again");
}

#[test]
fn fsctl_errors_have_their_ntstatus() {
    assert_eq!(status_of(ERROR_NOT_A_REPARSE_POINT), 0xC000_0275);
    assert_eq!(status_of(ERROR_MORE_DATA), 0x8000_0005);
    assert_eq!(status_of(1314), 0xC000_0061);
    assert_eq!(status_of(0), 0);
}
