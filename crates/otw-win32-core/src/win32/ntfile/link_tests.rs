//! Tests of hard links (#1657): `ntfile1599.c link1657`'s calls made
//! again in a 64-bit and a 32-bit process, their lines printed as the
//! probe prints them and compared with what Windows printed (Server 2025;
//! 2022 and the 32-bit run print the same). The FAT volume's lines are
//! left out: a host's drive is never FAT (FAT's refusal is pinned in
//! otw-fs, `hard_links_are_ntfs_s_and_fat_has_none`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

use super::super::query_tests::{normalized, Me, FOLDER, SCRATCH};

const WINDOWS64: &str = include_str!("../testdata/ntfile1599-link1657-windows.txt");
const WINDOWS32: &str = include_str!("../testdata/ntfile1599-link1657-x86-windows.txt");

/// Where the calls' strings go (beyond the probe's buffers).
const FIRST: u32 = 0x2_0000;
const SECOND: u32 = 0x2_1000;
const RW: u32 = 0xC000_0000;
const GENERIC_READ: u32 = 0x8000_0000;

fn path(name: &str) -> String {
    format!("{FOLDER}\\{name}")
}

/// `text` as a W function's string (or an A function's) at `at`.
fn string(me: &mut Me, at: u32, text: &str, wide: bool) -> u64 {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect() } else { [text.as_bytes(), &[0]].concat() };
    me.m.write_bytes(at, &bytes).unwrap();
    u64::from(at)
}

fn last_error(me: &Me) -> u32 {
    me.ctx.shared.borrow().last_error
}

/// The probe's `lresult`.
fn result(me: &Me, what: &str, done: u64) -> String {
    let mut line = format!("l {what}: {}", done as u32);
    if done as u32 == 0 {
        line += &format!(" gle {}", last_error(me));
    }
    line
}

/// CreateHardLinkW (or A) of `new` to `existing`.
fn create(me: &mut Me, new: &str, existing: &str, wide: bool) -> u64 {
    let (new, existing) = (string(me, FIRST, new, wide), string(me, SECOND, existing, wide));
    me.call(if wide { "CreateHardLinkW" } else { "CreateHardLinkA" }, &[new, existing, 0])
}

/// CreateFileW without the harness's check: the handle or INVALID_HANDLE_VALUE.
fn open(me: &mut Me, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u64 {
    let at = string(me, FIRST, path, true);
    me.call("CreateFileW", &[at, u64::from(access), u64::from(share), 0, u64::from(disposition), u64::from(flags), 0])
}

/// The probe's `links_of`.
fn links_of(me: &mut Me, handle: u64) -> String {
    let out = SCRATCH + 0x200;
    if me.call("GetFileInformationByHandle", &[handle, u64::from(out)]) as u32 != 0 {
        format!(" | links {}", me.m.read_u32(out + 40).unwrap())
    } else {
        format!(" | byhandle gle {}", last_error(me))
    }
}

/// The probe's `content`.
fn content(me: &mut Me, path: &str) -> String {
    let handle = open(me, path, GENERIC_READ, 7, 3, 0);
    if handle as u32 == u32::MAX {
        return format!(" | open gle {}", last_error(me));
    }
    let text = read(me, handle);
    me.call("CloseHandle", &[handle]);
    format!(" | \"{text}\"")
}

/// What ReadFile of up to 31 bytes gives, as text.
fn read(me: &mut Me, handle: u64) -> String {
    me.m.write_bytes(SCRATCH + 0x100, &[0; 32]).unwrap();
    me.call("ReadFile", &[handle, u64::from(SCRATCH + 0x100), 31, u64::from(SCRATCH), 0]);
    let bytes = me.m.read_bytes(SCRATCH + 0x100, 32).unwrap();
    String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(32)]).into_owned()
}

fn exists(me: &mut Me, path: &str) -> u32 {
    let at = string(me, FIRST, path, true);
    u32::from(me.call("GetFileAttributesW", &[at]) as u32 != u32::MAX)
}

/// The probe's `link_info_at`: a FILE_LINK_INFORMATION (or Ex) naming
/// `\??\full`.
fn link_info(full: &str, flags: u32, ex: bool, ptr: u32) -> Vec<u8> {
    let name: Vec<u8> = format!("\\??\\{full}").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let at = 2 * ptr as usize;
    let mut bytes = vec![0u8; at + 4];
    if ex {
        bytes[..4].copy_from_slice(&flags.to_le_bytes());
    } else {
        bytes[0] = flags as u8;
    }
    bytes[at..at + 4].copy_from_slice(&(name.len() as u32).to_le_bytes());
    bytes.extend(name);
    bytes
}

/// The probe's round, its lines.
fn round(me: &mut Me) {
    let ptr = me.ptr();
    let (a, b, c, d, e) = (path("l-a.txt"), path("l-b.txt"), path("l-c.txt"), path("l-d.txt"), path("l-e.txt"));
    let (other, dir, x, y) = (path("l-other.txt"), path("l-dir"), path("l-x.txt"), path("l-y.txt"));
    let h = me.file("l-a.txt", RW, 7, 2, 0);
    me.write(h, b"first");
    let line = format!("l before:{}{}{}", links_of(me, h), me.after(h, 5), me.after(h, 54));
    me.print(line);
    let done = create(me, &b, &a, true);
    let line = format!("{}{}{}{}{}", result(me, "create", done), links_of(me, h), me.after(h, 5), me.after(h, 54), content(me, &b));
    me.print(line);
    // Written through one name, read through the other.
    let h2 = me.file("l-b.txt", RW, 7, 3, 0);
    me.write(h2, b"SECOND");
    let mut line = format!("l written through b:{}{}", links_of(me, h2), content(me, &a));
    me.call("SetFilePointer", &[h, 0, 0, 0]);
    line += &format!(" | read through a \"{}\"{}", read(me, h), me.after(h, 5));
    me.print(line);
    me.call("CloseHandle", &[h2]);
    for (what, new, existing) in [
        ("create again", b.clone(), a.clone()),
        ("create other case", path("L-B.TXT"), a.clone()),
        ("create of missing", c.clone(), path("l-missing.txt")),
        ("create in missing folder", path("nofolder\\l-c.txt"), a.clone()),
    ] {
        let done = create(me, &new, &existing, true);
        let mut line = result(me, what, done);
        if what == "create of missing" {
            line += &format!(" | c exists {}", exists(me, &c));
        }
        me.print(line);
    }
    let at = string(me, FIRST, &dir, true);
    me.call("CreateDirectoryW", &[at, 0]);
    let done = create(me, &c, &dir, true);
    let line = format!("{} | c exists {}", result(me, "create of folder", done), exists(me, &c));
    me.print(line);
    let done = create(me, &dir, &a, true);
    let line = result(me, "create onto folder", done);
    me.print(line);
    let done = create(me, &a, &a, true);
    let line = format!("{}{}", result(me, "create onto itself", done), links_of(me, h));
    me.print(line);
    let done = create(me, &path("l-ca.txt"), &a, false);
    let line = format!("{}{}", result(me, "create a", done), links_of(me, h));
    me.print(line);
    // One name deleted: the others stay.
    let at = string(me, FIRST, &b, true);
    let done = me.call("DeleteFileW", &[at]);
    let line = format!("{}{}{} | b exists {}{}", result(me, "delete b", done), links_of(me, h), me.after(h, 5), exists(me, &b), content(me, &a));
    me.print(line);
    // FileLinkInformation (11), FileLinkInformationEx (72).
    let set = |me: &mut Me, what: &str, handle: u64, full: &str, flags: u32, class: u32| {
        let info = link_info(full, flags, class == 72, ptr);
        me.set(what, handle, &info, info.len() as u32, class)
    };
    let line = set(me, "link d", h, &d, 0, 11) + &links_of(me, h) + &content(me, &d);
    me.print(line);
    let line = set(me, "link d again", h, &d, 0, 11);
    me.print(line);
    let line = set(me, "link d replace", h, &d, 1, 11) + &links_of(me, h);
    me.print(line);
    let line = set(me, "link onto own name", h, &a, 0, 11) + &links_of(me, h);
    me.print(line);
    let line = set(me, "link onto own name replace", h, &a, 1, 11) + &links_of(me, h);
    me.print(line);
    let h2 = me.file("l-other.txt", RW, 7, 2, 0);
    me.write(h2, b"other");
    let line = set(me, "link onto other", h, &other, 0, 11);
    me.print(line);
    let line = set(me, "link onto other replace open", h, &other, 1, 11) + &links_of(me, h) + &links_of(me, h2) + &content(me, &other);
    me.print(line);
    me.call("CloseHandle", &[h2]);
    let line = set(me, "link onto other replace", h, &other, 1, 11) + &links_of(me, h) + &content(me, &other);
    me.print(line);
    let line = set(me, "link onto folder replace", h, &dir, 1, 11);
    let at = string(me, FIRST, &dir, true);
    let folder = me.call("GetFileAttributesW", &[at]) as u32 & 0x10 != 0;
    me.print(format!("{line} | folder {}", u32::from(folder)));
    let line = set(me, "link into missing folder", h, &path("nofolder\\l-c.txt"), 0, 11);
    me.print(line);
    let info = link_info(&e, 0, false, ptr);
    let line = me.set("link len short", h, &info, info.len() as u32 - 2, 11) + &format!(" | e exists {}", exists(me, &e));
    me.print(line);
    let line = set(me, "linkex e", h, &e, 0, 72) + &links_of(me, h);
    me.print(line);
    let line = set(me, "linkex e again", h, &e, 0, 72);
    me.print(line);
    let line = set(me, "linkex e replace", h, &e, 1, 72) + &links_of(me, h);
    me.print(line);
    // A folder's handle.
    let hd = open(me, &dir, GENERIC_READ, 7, 3, 0x0200_0000);
    let line = set(me, "link of folder", hd, &path("l-dirlink"), 0, 11) + &format!(" | exists {}", exists(me, &path("l-dirlink")));
    me.print(line);
    me.call("CloseHandle", &[hd]);
    // Handles without the right to write.
    for (what, access, name) in [("link readonly handle", GENERIC_READ, "l-ro.txt"), ("link readattributes handle", 0x80, "l-ra.txt")] {
        let h2 = open(me, &a, access, 7, 3, 0);
        let line = set(me, what, h2, &path(name), 0, 11) + &format!(" | exists {}", exists(me, &path(name)));
        me.print(line);
        me.call("CloseHandle", &[h2]);
    }
    // A file open without sharing, and with read sharing only.
    let h2 = me.file("l-x.txt", RW, 0, 2, 0);
    let done = create(me, &y, &x, true);
    let line = format!("{} | y exists {}", result(me, "create of unshared", done), exists(me, &y));
    me.print(line);
    me.call("CloseHandle", &[h2]);
    let at = string(me, FIRST, &y, true);
    me.call("DeleteFileW", &[at]);
    let h2 = open(me, &x, GENERIC_READ, 1, 3, 0);
    let done = create(me, &y, &x, true);
    let line = format!("{} | y exists {}", result(me, "create of read shared", done), exists(me, &y));
    me.print(line);
    me.call("CloseHandle", &[h2]);
    // Another drive, S:.
    if exists(me, "S:\\") != 0 {
        let done = create(me, "S:\\l-a.txt", &a, true);
        let line = format!("{} | exists {}", result(me, "create onto ntfs volume", done), exists(me, "S:\\l-a.txt"));
        me.print(line);
        let line = set(me, "link onto ntfs volume", h, "S:\\l-a2.txt", 0, 11);
        me.print(line);
    } else {
        me.print("l ntfs volume: absent".into());
    }
    // The first name deleted while the file is open by it.
    let at = string(me, FIRST, &a, true);
    let done = me.call("DeleteFileW", &[at]);
    let line = format!("{}{}{}{} | a exists {}", result(me, "delete a while open", done), links_of(me, h), me.after(h, 5), me.after(h, 54), exists(me, &a));
    me.print(line);
    me.call("CloseHandle", &[h]);
    let ca = path("l-ca.txt");
    let mut line = format!("l after close: a exists {} ca exists {} d exists {}{}", exists(me, &a), exists(me, &ca), exists(me, &d), content(me, &ca));
    let h = open(me, &ca, GENERIC_READ, 7, 3, 0);
    line += &links_of(me, h);
    me.print(line);
    me.call("CloseHandle", &[h]);
}

/// The probe's lines OTW does not print: the FAT volume's (a host's
/// drive is not FAT) and the pointer's.
fn not_printed(line: &str) -> bool {
    line.starts_with("pointer ") || line.contains(" fat") || line.contains("on fat") || line.contains("from fat")
}

#[test]
fn hard_links_are_made_counted_replaced_and_refused_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1657", wide);
        // Drive S:, another volume.
        let other = me._drive.join("drive-s");
        ::std::fs::create_dir_all(&other).unwrap();
        crate::win32::crt::TEST_DRIVES.with(|drives| drives.borrow_mut().push((b'S', other.clone(), None)));
        round(&mut me);
        crate::win32::crt::TEST_DRIVES.with(|drives| drives.borrow_mut().retain(|(letter, ..)| *letter != b'S'));
        let windows = if wide { WINDOWS64 } else { WINDOWS32 };
        let mut wrong = Vec::new();
        for line in &me.lines {
            let key = &line[..line.find(':').map_or(line.len(), |at| at + 1)];
            match windows.lines().find(|w| w.starts_with(key)) {
                Some(expected) if normalized(expected) == normalized(line) => {}
                Some(expected) => wrong.push(format!("windows {expected}\n    otw {line}")),
                None => wrong.push(format!("no Windows line for {line}")),
            }
        }
        let printed = windows.lines().filter(|w| !not_printed(w)).count();
        assert_eq!(me.lines.len(), printed, "{} bits: {:#?}", if wide { 64 } else { 32 }, me.lines);
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}
