//! Tests of symbolic links and junctions (#1680): `ntfile1599.c
//! link1680`'s, `link1680u`'s and `link1680p`'s calls made again in a
//! 64-bit and a 32-bit process, each answer pinned as Windows gave it
//! (Server 2025 and 2022, both bitnesses alike; the lines are in
//! `testdata/ntfile1599-link1680*-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

use super::super::query_tests::{Me, FOLDER, SCRATCH};
use super::super::reparse::tests::decoded;
use super::*;

/// Where the calls' strings and buffers go (beyond the probe's).
const FIRST: u32 = 0x2_0000;
const SECOND: u32 = 0x2_1000;
const DATA: u32 = 0x2_2000;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
/// FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS.
const OWN: u32 = 0x0220_0000;
const INVALID: u32 = u32::MAX;

const WINDOWS: &str = include_str!("../testdata/ntfile1599-link1680-windows.txt");

fn path(name: &str) -> String {
    format!("{FOLDER}\\{name}")
}

fn string(me: &mut Me, at: u32, text: &str) -> u64 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    me.m.write_bytes(at, &bytes).unwrap();
    u64::from(at)
}

fn gle(me: &Me) -> u32 {
    me.ctx.shared.borrow().last_error
}

/// CreateSymbolicLinkW: (its value, the last error).
fn sym(me: &mut Me, link: &str, target: &str, flags: u32) -> (u32, u32) {
    me.ctx.shared.borrow_mut().last_error = 0xbeef;
    let (link, target) = (string(me, FIRST, link), string(me, SECOND, target));
    let done = me.call("CreateSymbolicLinkW", &[link, target, u64::from(flags)]) as u32;
    (done, gle(me))
}

fn attributes(me: &mut Me, name: &str) -> u32 {
    let at = string(me, FIRST, name);
    me.call("GetFileAttributesW", &[at]) as u32
}

/// CreateFileW: the handle, or INVALID and the last error.
fn open(me: &mut Me, name: &str, access: u32, flags: u32) -> (u32, u32) {
    let at = string(me, FIRST, name);
    let handle = me.call("CreateFileW", &[at, u64::from(access), 7, 0, 3, u64::from(flags), 0]) as u32;
    (handle, if handle == INVALID { gle(me) } else { 0 })
}

/// What the file `name` holds, read through its name.
fn content(me: &mut Me, name: &str) -> String {
    let (handle, error) = open(me, name, GENERIC_READ, 0);
    if handle == INVALID {
        return format!("gle {error}");
    }
    me.m.write_bytes(DATA, &[0; 32]).unwrap();
    me.call("ReadFile", &[u64::from(handle), u64::from(DATA), 31, u64::from(SCRATCH), 0]);
    me.call("CloseHandle", &[u64::from(handle)]);
    let bytes = me.m.read_bytes(DATA, 32).unwrap();
    String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(32)]).into_owned()
}

/// DeviceIoControl(handle, code, DATA's `input`, into DATA + 0x800 of
/// `size` bytes): (its value, the last error, bytes returned, the bytes).
fn control(me: &mut Me, handle: u32, code: u32, input: &[u8], size: u32) -> (u32, u32, u32, Vec<u8>) {
    me.m.write_bytes(DATA, input).unwrap();
    me.m.write_u32(SCRATCH, 0xdead).unwrap();
    me.ctx.shared.borrow_mut().last_error = 0xbeef;
    let output = DATA + 0x800;
    let args = [handle, code, if input.is_empty() { 0 } else { DATA }, input.len() as u32, output, size, SCRATCH, 0];
    let done = me.call("DeviceIoControl", &args.map(u64::from)) as u32;
    let n = me.m.read_u32(SCRATCH).unwrap();
    let error = if done == 0 { gle(me) } else { 0 };
    let bytes = me.m.read_bytes(output, if n == 0xdead { 0 } else { n as usize }).unwrap();
    (done, error, n, bytes)
}

/// FSCTL_GET_REPARSE_POINT of the handle on `name` itself.
fn reparse_of(me: &mut Me, name: &str) -> String {
    let (handle, _) = open(me, name, GENERIC_READ, OWN);
    let (done, error, n, bytes) = control(me, handle, FSCTL_GET_REPARSE_POINT, &[], 16 * 1024);
    me.call("CloseHandle", &[u64::from(handle)]);
    match done {
        0 => format!("gle {error}"),
        _ => format!("n {n:#x}{}", decoded(&bytes)),
    }
}

/// Windows' "get" of line `key`: from its `n` on.
fn windows_get(key: &str) -> String {
    let line = WINDOWS.lines().find(|l| l.starts_with(key)).unwrap_or_else(|| panic!("{key}"));
    let get = &line[line.find(" | get 1 gle 0 ").unwrap() + " | get 1 gle 0 ".len()..];
    get.to_string()
}

/// A new process's drive with the probe's targets: `t-file.txt`
/// ("TARGET") and `t-dir\in.txt` ("inside").
fn me(name: &str, wide: bool) -> Me {
    let me = Me::new(name, wide);
    let folder = me._drive.join("Users/runneradmin/AppData/Local/Temp/ntf1599");
    ::std::fs::write(folder.join("t-file.txt"), "TARGET").unwrap();
    ::std::fs::create_dir(folder.join("t-dir")).unwrap();
    ::std::fs::write(folder.join("t-dir/in.txt"), "inside").unwrap();
    crate::win32::netfs::use_for_tests(None);
    me
}

#[test]
fn symbolic_links_are_made_followed_and_seen_as_on_windows() {
    for wide in [true, false] {
        let mut me = me("ntf1680s", wide);
        let (tf, td) = (path("t-file.txt"), path("t-dir"));
        assert_eq!(sym(&mut me, &path("s-file"), &tf, 0), (1, 0), "file");
        assert_eq!(sym(&mut me, &path("s-dir"), &td, 1), (1, 0), "dir");
        // The link's own attributes; through it, the target.
        assert_eq!(attributes(&mut me, &path("s-file")), 0x420);
        assert_eq!(attributes(&mut me, &path("s-dir")), 0x410);
        assert_eq!(content(&mut me, &path("s-file")), "TARGET");
        assert_eq!(content(&mut me, &path("s-dir\\in.txt")), "inside");
        // GetFileAttributesExW: the link's, 0 bytes.
        let at = string(&mut me, FIRST, &path("s-file"));
        assert_eq!(me.call("GetFileAttributesExW", &[at, 0, u64::from(DATA)]) as u32, 1);
        assert_eq!((me.m.read_u32(DATA).unwrap(), me.m.read_u32(DATA + 32).unwrap()), (0x420, 0));
        // FindFirstFileW: the tag in dwReserved0, 0 bytes.
        let at = string(&mut me, FIRST, &path("s-file"));
        let find = me.call("FindFirstFileW", &[at, u64::from(DATA)]);
        assert_ne!(find as u32, INVALID);
        let read = |me: &mut Me, at: u32| me.m.read_u32(DATA + at).unwrap();
        assert_eq!((read(&mut me, 0), read(&mut me, 32), read(&mut me, 36)), (0x420, 0, IO_REPARSE_TAG_SYMLINK), "find");
        me.call("FindClose", &[find]);
        // A handle through the link is on the target, one on the link
        // (FILE_FLAG_OPEN_REPARSE_POINT) on it: attributes, size, final
        // path, reparse data.
        let final_path = |me: &mut Me, handle: u32| {
            // (The 64-bit KERNEL32's, in `nt`.)
            let n = me.nt("GetFinalPathNameByHandleW", &[u64::from(handle), u64::from(DATA), 260, 0]) as usize;
            assert_ne!(n, 0, "final path gle {}", gle(me));
            let units: Vec<u16> = me.m.read_bytes(DATA, n * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        };
        let (followed, _) = open(&mut me, &path("s-file"), GENERIC_READ, 0);
        assert_eq!(final_path(&mut me, followed), format!("\\\\?\\{tf}"));
        assert_eq!(control(&mut me, followed, FSCTL_GET_REPARSE_POINT, &[], 1024).1, reparse::ERROR_NOT_A_REPARSE_POINT);
        me.call("CloseHandle", &[u64::from(followed)]);
        let (own, _) = open(&mut me, &path("s-file"), GENERIC_READ, OWN);
        assert_ne!(own, INVALID);
        assert_eq!(final_path(&mut me, own), format!("\\\\?\\{}", path("s-file")));
        assert_eq!(me.call("GetFileInformationByHandle", &[u64::from(own), u64::from(DATA)]) as u32, 1);
        assert_eq!((read(&mut me, 0), read(&mut me, 32), read(&mut me, 36)), (0x420, 0, 0), "by handle");
        me.call("CloseHandle", &[u64::from(own)]);
        // The data CreateSymbolicLink wrote, as Windows wrote it.
        for (key, name, target, flags) in [
            ("d file own:", "s-file", String::new(), 0),
            ("d dir own:", "s-dir", String::new(), 0),
            ("d relative own:", "s-rel", "t-file.txt".to_string(), 0),
            ("d up own:", "s-up", "..\\ntf1599\\t-file.txt".to_string(), 0),
            ("d dangling own:", "s-dangle", path("missing.txt"), 0),
            ("d dir to file own:", "s-dtof", tf.clone(), 1),
        ] {
            if !target.is_empty() {
                assert_eq!(sym(&mut me, &path(name), &target, flags), (1, 0), "{key}");
            }
            let got = reparse_of(&mut me, &path(name)).replace(FOLDER.strip_prefix("C:").unwrap(), "<T>");
            assert_eq!(got, windows_get(key), "{key}");
        }
        assert_eq!(content(&mut me, &path("s-rel")), "TARGET", "relative");
        assert_eq!(content(&mut me, &path("s-up")), "TARGET", "up");
        assert_eq!(open(&mut me, &path("s-dangle"), GENERIC_READ, 0).1, 2, "dangling");
        // Refusals: the name taken, a folder's link or a folder there, no
        // folder, no target, no name.
        assert_eq!(sym(&mut me, &path("s-file"), &tf, 0), (0, 183), "again");
        assert_eq!(sym(&mut me, &path("s-dir"), &tf, 0), (0, 5), "again onto dir");
        assert_eq!(sym(&mut me, &td, &tf, 0), (0, 5), "onto a folder");
        assert_eq!(sym(&mut me, &path("nofolder\\s-x"), &tf, 0), (0, 3), "missing folder");
        assert_eq!(sym(&mut me, &path("s-empty"), "", 0), (0, 4392), "empty target");
        assert_eq!(sym(&mut me, "", &tf, 0), (0, 3), "empty link");
        // Flags 4 and up are ignored ("flag 4", "flags ff": a folder's).
        assert_eq!(sym(&mut me, &path("s-bad4"), &tf, 4), (1, 0));
        assert_eq!(sym(&mut me, &path("s-badff"), &tf, u32::MAX), (1, 0));
        assert_eq!(attributes(&mut me, &path("s-badff")), 0x410);
        // CreateSymbolicLinkA.
        let (link, target) = (format!("{}\0", path("s-a")), format!("{tf}\0"));
        me.m.write_bytes(FIRST, link.as_bytes()).unwrap();
        me.m.write_bytes(SECOND, target.as_bytes()).unwrap();
        assert_eq!(me.call("CreateSymbolicLinkA", &[u64::from(FIRST), u64::from(SECOND), 0]) as u32, 1);
        assert_eq!(attributes(&mut me, &path("s-a")), 0x420);
    }
}

#[test]
fn a_link_is_deleted_by_its_kind_and_its_target_stays() {
    for wide in [true, false] {
        let mut me = me("ntf1680d", wide);
        let (tf, td) = (path("t-file.txt"), path("t-dir"));
        for (name, target, flags) in [("s-file", &tf, 0), ("s-dir", &td, 1), ("s-file2", &tf, 0), ("s-ftod", &td, 0)] {
            assert_eq!(sym(&mut me, &path(name), target, flags), (1, 0));
        }
        let call = |me: &mut Me, function: &str, name: &str| {
            me.ctx.shared.borrow_mut().last_error = 0xbeef;
            let at = string(me, FIRST, &path(name));
            (me.call(function, &[at]) as u32, gle(me))
        };
        assert_eq!(call(&mut me, "DeleteFileW", "s-file").0, 1, "delete file link");
        assert_eq!((attributes(&mut me, &path("s-file")), attributes(&mut me, &tf)), (INVALID, 0x20));
        assert_eq!(call(&mut me, "DeleteFileW", "s-dir"), (0, 5), "delete dir link");
        assert_eq!(call(&mut me, "RemoveDirectoryW", "s-dir").0, 1, "remove dir link");
        assert_eq!((attributes(&mut me, &path("s-dir")), content(&mut me, &path("t-dir\\in.txt"))), (INVALID, "inside".into()));
        assert_eq!(call(&mut me, "RemoveDirectoryW", "s-file2"), (0, 267), "remove file link");
        assert_eq!(call(&mut me, "DeleteFileW", "s-ftod").0, 1, "delete file to dir");
    }
}

#[test]
fn junctions_are_set_got_and_deleted_as_on_windows() {
    for wide in [true, false] {
        let mut me = me("ntf1680j", wide);
        let td = path("t-dir");
        let data = Link::junction_to(&td).to_bytes();
        let n = data.len() as u32;
        let at = string(&mut me, FIRST, &path("j-dir"));
        me.call("CreateDirectoryW", &[at, 0]);
        let (h, _) = open(&mut me, &path("j-dir"), GENERIC_WRITE, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).0, 1, "junction");
        assert_eq!(attributes(&mut me, &path("j-dir")), 0x410);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).0, 1, "junction again");
        for size in [8, 16, 20] {
            assert_eq!(control(&mut me, h, FSCTL_GET_REPARSE_POINT, &[], size), (0, 122, 0xdead, Vec::new()), "small {size}");
        }
        let (done, error, got, _) = control(&mut me, h, FSCTL_GET_REPARSE_POINT, &[], n - 1);
        assert_eq!((done, error, got), (0, 234, n - 1), "one short");
        let (done, _, _, bytes) = control(&mut me, h, FSCTL_GET_REPARSE_POINT, &[], n);
        assert_eq!(done, 1);
        let got = format!("n {n:#x}{}", decoded(&bytes)).replace(FOLDER.strip_prefix("C:").unwrap(), "<T>");
        assert_eq!(got, windows_get("d junction own:"));
        me.call("CloseHandle", &[u64::from(h)]);
        assert_eq!(content(&mut me, &path("j-dir\\in.txt")), "inside", "through the junction");
        // FSCTL_DELETE_REPARSE_POINT: the tag there, 8 bytes or more.
        let header = |tag: u32, length: usize| {
            let mut bytes = tag.to_le_bytes().to_vec();
            bytes.resize(length, 0);
            bytes
        };
        let (h, _) = open(&mut me, &path("j-dir"), GENERIC_WRITE, OWN);
        assert_eq!(control(&mut me, h, FSCTL_DELETE_REPARSE_POINT, &header(IO_REPARSE_TAG_SYMLINK, 8), 0).1, 4394);
        assert_eq!(control(&mut me, h, FSCTL_DELETE_REPARSE_POINT, &header(IO_REPARSE_TAG_MOUNT_POINT, 4), 0).1, 4392);
        assert_eq!(control(&mut me, h, FSCTL_DELETE_REPARSE_POINT, &header(IO_REPARSE_TAG_MOUNT_POINT, 8), 0).0, 1);
        assert_eq!(attributes(&mut me, &path("j-dir")), 0x10, "a plain folder left");
        assert_eq!(control(&mut me, h, FSCTL_DELETE_REPARSE_POINT, &header(IO_REPARSE_TAG_MOUNT_POINT, 8), 0).1, 4390);
        assert_eq!(control(&mut me, h, FSCTL_GET_REPARSE_POINT, &[], 1024).1, 4390, "get plain dir");
        me.call("CloseHandle", &[u64::from(h)]);
        // A folder with files, a file, a handle that may not write, data
        // that is not whole.
        let at = string(&mut me, FIRST, &path("j-full"));
        me.call("CreateDirectoryW", &[at, 0]);
        ::std::fs::write(me._drive.join("Users/runneradmin/AppData/Local/Temp/ntf1599/j-full/x.txt"), "x").unwrap();
        let (h, _) = open(&mut me, &path("j-full"), GENERIC_WRITE, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).1, 145, "on full dir");
        me.call("CloseHandle", &[u64::from(h)]);
        ::std::fs::write(me._drive.join("Users/runneradmin/AppData/Local/Temp/ntf1599/j-file"), "f").unwrap();
        let (h, _) = open(&mut me, &path("j-file"), GENERIC_WRITE, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).1, 267, "on file");
        me.call("CloseHandle", &[u64::from(h)]);
        let at = string(&mut me, FIRST, &path("j-ro"));
        me.call("CreateDirectoryW", &[at, 0]);
        let (h, _) = open(&mut me, &path("j-ro"), GENERIC_READ, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).1, 5, "read handle");
        me.call("CloseHandle", &[u64::from(h)]);
        let (h, _) = open(&mut me, &path("j-ro"), 0x100, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data[..data.len() - 4], 0).1, 4392, "length short");
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data[..8], 0).1, 4392, "header only");
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &data, 0).0, 1, "write attributes handle");
        me.call("CloseHandle", &[u64::from(h)]);
        // A junction is removed as a folder, its target kept.
        let at = string(&mut me, FIRST, &path("j-ro"));
        assert_eq!(me.call("DeleteFileW", &[at]) as u32, 0, "delete junction");
        assert_eq!(gle(&me), 5);
        assert_eq!(me.call("RemoveDirectoryW", &[at]) as u32, 1, "remove junction");
        assert_eq!(content(&mut me, &path("t-dir\\in.txt")), "inside");
    }
}

#[test]
fn a_symbolic_link_takes_the_privilege_or_developer_mode() {
    for wide in [true, false] {
        let mut me = me("ntf1680p", wide);
        let (tf, td) = (path("t-file.txt"), path("t-dir"));
        // Taken away (`link1680p`, developer mode off): every flag,
        // before the name is looked at.
        me.ctx.shared.borrow_mut().token.limits.no_privileges = true;
        for flags in [0, 1, 2, 3, 4] {
            assert_eq!(sym(&mut me, &path("s-np"), &tf, flags), (0, ERROR_PRIVILEGE_NOT_HELD), "flags {flags}");
        }
        assert_eq!(sym(&mut me, &path("nofolder\\s-x"), &tf, 0), (0, ERROR_PRIVILEGE_NOT_HELD), "missing folder");
        assert_eq!(sym(&mut me, &tf, &tf, 0), (0, ERROR_PRIVILEGE_NOT_HELD), "name taken");
        // A junction needs no privilege; a symbolic link's data does.
        let at = string(&mut me, FIRST, &path("j-np"));
        me.call("CreateDirectoryW", &[at, 0]);
        let (h, _) = open(&mut me, &path("j-np"), GENERIC_WRITE, OWN);
        let symlink = Link::symlink_to(&td).unwrap().to_bytes();
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &symlink, 0).1, ERROR_PRIVILEGE_NOT_HELD, "symlink by fsctl");
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &Link::junction_to(&td).to_bytes(), 0).0, 1, "junction");
        me.call("CloseHandle", &[u64::from(h)]);
        // Developer mode: SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE
        // and the FSCTL make one without the privilege; the flag alone
        // does not.
        crate::win32::registry::set(DEVELOPER_MODE_KEY, DEVELOPER_MODE_VALUE, 4, &1u32.to_le_bytes());
        assert_eq!(sym(&mut me, &path("s-np"), &tf, 0), (0, ERROR_PRIVILEGE_NOT_HELD), "developer mode, no flag");
        assert_eq!(sym(&mut me, &path("s-np"), &tf, 2), (1, 0), "developer mode");
        assert_eq!(sym(&mut me, &path("s-npd"), &td, 3), (1, 0), "developer mode dir");
        assert_eq!(content(&mut me, &path("s-npd\\in.txt")), "inside");
        let at = string(&mut me, FIRST, &path("j-np2"));
        me.call("CreateDirectoryW", &[at, 0]);
        let (h, _) = open(&mut me, &path("j-np2"), GENERIC_WRITE, OWN);
        assert_eq!(control(&mut me, h, FSCTL_SET_REPARSE_POINT, &symlink, 0).0, 1, "developer mode fsctl");
        me.call("CloseHandle", &[u64::from(h)]);
        // An elevated administrator holds the privilege, and lists it.
        me.ctx.shared.borrow_mut().token.limits.no_privileges = false;
        let token = me.ctx.shared.borrow().token.clone();
        let luid = crate::win32::security::api::privilege_luid("SeCreateSymbolicLinkPrivilege");
        assert!(crate::win32::security::api::privileges(&token).contains(&(luid, 0)));
    }
}

#[test]
fn links_on_a_share_not_reached_are_bad_netpath() {
    for wide in [true, false] {
        let mut me = me("ntf1680u", wide);
        let tf = path("t-file.txt");
        let none = "\\\\nosuch1680.invalid\\share";
        // A link on it: ERROR_BAD_NETPATH; a link to it is made.
        assert_eq!(sym(&mut me, &format!("{none}\\s.txt"), &tf, 0), (0, 53), "link on no server");
        assert_eq!(sym(&mut me, &path("s-none"), &format!("{none}\\t.txt"), 0), (1, 0), "link to no server");
        let got = reparse_of(&mut me, &path("s-none"));
        assert!(got.contains("s \"\\??\\UNC\\nosuch1680.invalid\\share\\t.txt\" p \"\\\\nosuch1680.invalid\\share\\t.txt\""), "{got}");
        // A hard link either way: ERROR_BAD_NETPATH.
        for (new, existing) in [(format!("{none}\\h.txt"), tf.clone()), (path("h.txt"), format!("{none}\\t.txt"))] {
            let (new, existing) = (string(&mut me, FIRST, &new), string(&mut me, SECOND, &existing));
            assert_eq!(me.call("CreateHardLinkW", &[new, existing, 0]) as u32, 0);
            assert_eq!(gle(&me), 53);
        }
    }
}

#[test]
fn a_link_on_shares_has_the_status_windows_gives() {
    let ctx = crate::win32::ApiContext::default();
    crate::win32::netfs::use_for_tests(None);
    // A server not there, whichever side: STATUS_BAD_NETWORK_PATH.
    assert_eq!(super::super::link::link(&ctx, b"C:\\a.txt", b"\\\\nosuch\\s\\b.txt", false), Err(0xC000_00BE));
    assert_eq!(super::super::link::link(&ctx, b"\\\\nosuch\\s\\a.txt", b"C:\\b.txt", false), Err(0xC000_00BE));
}

#[test]
fn host_links_say_their_kind_and_target() {
    use host::{decode, text};
    let file = Target::Relative("..\\ntf1599\\t-file.txt".into());
    assert_eq!(text(Kind::File, &file, None), "./../ntf1599/t-file.txt");
    assert_eq!(decode("./../ntf1599/t-file.txt"), Some((Kind::File, Err(file))));
    let absolute = Target::Absolute("C:\\x\\t-dir".into());
    let host = ::std::path::Path::new("/drive/x/t-dir");
    assert_eq!(text(Kind::Directory, &absolute, Some(host)), "/./drive/x/t-dir/");
    assert_eq!(decode("/./drive/x/t-dir/"), Some((Kind::Directory, Ok(host.to_path_buf()))));
    assert_eq!(text(Kind::Junction, &absolute, Some(host)), "/./drive/x/t-dir/.");
    assert_eq!(decode("/./drive/x/t-dir/."), Some((Kind::Junction, Ok(host.to_path_buf()))));
    let share = Target::Absolute("\\\\srv\\s\\t.txt".into());
    assert_eq!(text(Kind::File, &share, None), "./\\\\srv\\s\\t.txt");
    assert_eq!(decode("./\\\\srv\\s\\t.txt"), Some((Kind::File, Err(share))));
    // The links OTW shows host files through are none of these.
    for shown in ["/home/user/file.txt", "../file.txt", "file.txt", "./", ""] {
        assert_eq!(decode(shown), None, "{shown:?}");
    }
}

/// GetFinalPathNameByHandleW through a link (#1959): a 32-bit and a
/// 64-bit process get the same final path, the one `nt` gives.
#[test]
fn final_path_is_one_implementation_in_both_bitnesses() {
    let mut got = Vec::new();
    for wide in [true, false] {
        let mut me = me("ntf1959f", wide);
        let tf = path("t-file.txt");
        assert_eq!(sym(&mut me, &path("s-file"), &tf, 0), (1, 0));
        let (followed, _) = open(&mut me, &path("s-file"), GENERIC_READ, 0);
        assert_ne!(followed, INVALID);
        let n = me.call("GetFinalPathNameByHandleW", &[u64::from(followed), u64::from(DATA), 260, 0]) as usize;
        assert_ne!(n, 0, "final path gle {}", gle(&me));
        let units: Vec<u16> = me.m.read_bytes(DATA, n * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        got.push(String::from_utf16_lossy(&units));
        me.call("CloseHandle", &[u64::from(followed)]);
    }
    assert_eq!(got[0], got[1], "32-bit and 64-bit");
    assert_eq!(got[0], format!("\\\\?\\{}", path("t-file.txt")));
}
