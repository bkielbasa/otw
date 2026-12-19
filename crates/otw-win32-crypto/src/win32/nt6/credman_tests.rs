#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::dpapi::tests::{alice, bob, Process};
use super::Layout;
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{read_wide, wide as utf16};
use crate::win32::GuestMemory;

const MEASURED: &str = include_str!("../../../../otw-win32-core/src/win32/security/testdata/cred1053-windows.txt");

/// The offsets `cred1053.c` printed for a width.
fn measured_offsets(arch: &str) -> (Vec<u32>, Vec<u32>, u32, u32) {
    let line = |what: &str| MEASURED.lines().find(|l| l.starts_with(&format!("{arch} {what}"))).unwrap().to_string();
    let numbers = |text: String| text.split(' ').filter_map(|w| w.parse::<u32>().ok()).collect::<Vec<u32>>();
    let sizes = numbers(line("sizeof"));
    (numbers(line("offsets")), numbers(line("attribute offsets")), sizes[0], sizes[2])
}

/// #1053: CREDENTIAL's and CREDENTIAL_ATTRIBUTE's layouts are Windows'
/// for each width (measured).
#[test]
fn the_layouts_are_windows() {
    for (arch, wide) in [("x86", false), ("x64", true)] {
        let (offsets, attribute, size, attribute_size) = measured_offsets(arch);
        let layout = Layout { wide };
        let (fields, ours) = layout.credential();
        // Flags, Type, then the rest in order.
        assert_eq!(offsets[..2], [0, 4]);
        assert_eq!(offsets[2..], fields, "{arch}");
        assert_eq!(ours, size);
        let (afields, asize) = layout.attribute();
        assert_eq!(attribute, [&[0][..], &afields[..]].concat());
        assert_eq!(asize, attribute_size);
    }
}

const CRED: u32 = 0x1000;
const ATTRS: u32 = 0x1100;
const STRINGS: u32 = 0x2000;
const OUT: u32 = 0x3000;
const COUNT: u32 = 0x3010;

/// Text at `at` (UTF-16 or the ANSI code page), returned for a pointer.
fn put(p: &mut Process, at: u32, text: &str, wide: bool) -> u32 {
    let bytes = if wide {
        utf16(text)
    } else {
        let mut b = crate::win32::unicode::string_to_cp(text);
        b.push(0);
        b
    };
    let _ = p.memory.write_bytes(at, &bytes);
    at
}

/// A CREDENTIAL in the program's memory: (target, comment, alias, user,
/// secret, persist), attributes (keyword, value).
fn write_credential(p: &mut Process, target: &str, comment: Option<&str>, user: Option<&str>, blob: &[u8], persist: u32, attributes: &[(&str, &[u8])], wide: bool) {
    let layout = Layout::of(&p.memory);
    let (f, size) = layout.credential();
    let _ = p.memory.write_bytes(CRED, &vec![0; size as usize]);
    let _ = p.memory.write_u32(CRED + 4, 1);
    let mut next = STRINGS;
    let mut text = |p: &mut Process, value: &str| {
        let at = put(p, next, value, wide);
        next += 0x400;
        at
    };
    let target = text(p, target);
    p.set_pointer(CRED + f[0], target);
    if let Some(comment) = comment {
        let at = text(p, comment);
        p.set_pointer(CRED + f[1], at);
    }
    if let Some(user) = user {
        let at = text(p, user);
        p.set_pointer(CRED + f[9], at);
    }
    let _ = p.memory.write_u32(CRED + f[3], blob.len() as u32);
    if !blob.is_empty() {
        let _ = p.memory.write_bytes(0x5000, blob);
        p.set_pointer(CRED + f[4], 0x5000);
    }
    let _ = p.memory.write_u32(CRED + f[5], persist);
    let _ = p.memory.write_u32(CRED + f[6], attributes.len() as u32);
    if !attributes.is_empty() {
        p.set_pointer(CRED + f[7], ATTRS);
        let (af, asize) = layout.attribute();
        for (i, (keyword, value)) in attributes.iter().enumerate() {
            let entry = ATTRS + i as u32 * asize;
            let k = text(p, keyword);
            p.set_pointer(entry, k);
            let _ = p.memory.write_u32(entry + af[1], value.len() as u32);
            let _ = p.memory.write_bytes(0x5800 + i as u32 * 0x100, value);
            p.set_pointer(entry + af[2], 0x5800 + i as u32 * 0x100);
        }
    }
}

fn text_at(p: &mut Process, at: u32, wide: bool) -> Option<String> {
    (at != 0).then(|| {
        if wide {
            read_wide(&mut p.memory, at)
        } else {
            String::from_utf16_lossy(&crate::win32::unicode::cp_to_wide(1252, &crate::win32::read_cstr(&mut p.memory, at)))
        }
    })
}

/// What a CREDENTIAL in the program's memory holds: (flags, type,
/// target, comment, user, secret, persist, attributes).
#[allow(clippy::type_complexity)]
fn read_credential(p: &mut Process, at: u32, wide: bool) -> (u32, u32, String, Option<String>, Option<String>, Vec<u8>, u32, Vec<(String, Vec<u8>)>, u64) {
    let layout = Layout::of(&p.memory);
    let (f, _) = layout.credential();
    let (af, asize) = layout.attribute();
    let target = p.pointer(at + f[0]);
    let comment = p.pointer(at + f[1]);
    let user = p.pointer(at + f[9]);
    let blob_size = p.memory.read_u32(at + f[3]).unwrap();
    let blob = p.pointer(at + f[4]);
    let count = p.memory.read_u32(at + f[6]).unwrap();
    let list = p.pointer(at + f[7]);
    let attributes = (0..count)
        .map(|i| {
            let entry = list + i * asize;
            let k = p.pointer(entry);
            let size = p.memory.read_u32(entry + af[1]).unwrap();
            let v = p.pointer(entry + af[2]);
            (text_at(p, k, wide).unwrap(), if v == 0 { Vec::new() } else { p.memory.read_bytes(v, size as usize).unwrap() })
        })
        .collect();
    (
        p.memory.read_u32(at).unwrap(),
        p.memory.read_u32(at + 4).unwrap(),
        text_at(p, target, wide).unwrap(),
        text_at(p, comment, wide),
        text_at(p, user, wide),
        if blob == 0 { Vec::new() } else { p.memory.read_bytes(blob, blob_size as usize).unwrap() },
        p.memory.read_u32(at + f[5]).unwrap(),
        attributes,
        p.memory.read_u64(at + f[2]).unwrap(),
    )
}

/// CredWrite and CredRead, W and A, from 32- and 64-bit programs: every
/// field back where Windows puts it, the A strings in the ANSI code page
/// (`ansi\xe9user` read back as `é` by the W function and as 0xE9 by
/// the A one, as measured), CredFree taking the block.
#[test]
fn write_and_read_in_both_widths_and_both_character_sets() {
    let _drive = TestDir::drive("credman-api");
    for wide_process in [false, true] {
        let mut p = Process::new(wide_process, alice(), 0x40);
        write_credential(&mut p, "cred1053/Full", Some("a comment"), Some("cred1053user"), b"s\0e\0", 2, &[("cred1053:first", b"abc"), ("cred1053:second", b"")], true);
        assert_eq!(p.call("advapi32.dll", "CredWriteW", &[CRED.into(), 0]), 1);
        put(&mut p, 0x6000, "CRED1053/FULL", true);
        assert_eq!(p.call("advapi32.dll", "CredReadW", &[0x6000, 1, 0, OUT.into()]), 1);
        let block = p.pointer(OUT);
        let (flags, kind, target, comment, user, blob, persist, attributes, written) = read_credential(&mut p, block, true);
        assert_eq!((flags, kind, target.as_str(), comment.as_deref(), user.as_deref(), blob.as_slice(), persist), (0, 1, "cred1053/Full", Some("a comment"), Some("cred1053user"), &b"s\0e\0"[..], 2));
        assert_eq!(attributes, [("cred1053:first".to_string(), b"abc".to_vec()), ("cred1053:second".to_string(), Vec::new())]);
        assert!(written > 0);
        // The alias is NULL when none was given, as measured.
        let alias = Layout::of(&p.memory).credential().0[8];
        assert_eq!(p.pointer(block + alias), 0);
        assert_eq!(p.call("advapi32.dll", "CredFree", &[block.into()]), 0);
        assert!(!p.ctx.shared.borrow().heap.blocks().iter().any(|&(at, _)| at == block));

        // A in, W and A out.
        write_credential(&mut p, "cred1053/Ansi", Some("ansi comment"), Some("ansi\u{e9}user"), b"abc", 1, &[], false);
        assert_eq!(p.call("advapi32.dll", "CredWriteA", &[CRED.into(), 0]), 1);
        put(&mut p, 0x6000, "cred1053/Ansi", true);
        assert_eq!(p.call("advapi32.dll", "CredReadW", &[0x6000, 1, 0, OUT.into()]), 1);
        let block = p.pointer(OUT);
        assert_eq!(read_credential(&mut p, block, true).4.as_deref(), Some("ansi\u{e9}user"));
        put(&mut p, 0x6000, "CRED1053/ANSI", false);
        assert_eq!(p.call("advapi32.dll", "CredReadA", &[0x6000, 1, 0, OUT.into()]), 1);
        let block = p.pointer(OUT);
        let user_at = p.pointer(block + Layout::of(&p.memory).credential().0[9]);
        assert_eq!(crate::win32::read_cstr(&mut p.memory, user_at), b"ansi\xe9user");
        put(&mut p, 0x6000, "cred1053/ansi", false);
        assert_eq!(p.call("advapi32.dll", "CredDeleteA", &[0x6000, 1, 0]), 1);
        put(&mut p, 0x6000, "cred1053/Full", true);
        assert_eq!(p.call("advapi32.dll", "CredDeleteW", &[0x6000, 1, 0]), 1);
        assert_eq!(p.call("advapi32.dll", "CredDeleteW", &[0x6000, 1, 0]), 0);
        assert_eq!(p.last_error(), 1168);
    }
}

/// The NULL pointers measured: ERROR_INVALID_PARAMETER for a missing
/// credential, target, out pointer, attributes or value for their count
/// or size, secret for its size; CredGetSessionTypes with no array
/// RPC_X_NULL_REF_POINTER. (Windows faults on CredEnumerate's NULL count
/// or list; OTW says ERROR_INVALID_PARAMETER.)
#[test]
fn null_pointers_fail_as_measured() {
    let _drive = TestDir::drive("credman-api-null");
    let measured = |label: &str| MEASURED.lines().find(|l| l.starts_with(label)).unwrap_or_else(|| panic!("{label}")).to_string();
    for wide in [false, true] {
        let mut p = Process::new(wide, alice(), 0x40);
        let write = |p: &mut Process| (p.call("advapi32.dll", "CredWriteW", &[CRED.into(), 0]), p.last_error());
        assert!(measured("write NULL credential:").ends_with("0 err 87"));
        assert_eq!(p.call("advapi32.dll", "CredWriteW", &[0, 0]), 0);
        assert_eq!(p.last_error(), 87);
        let f = Layout::of(&p.memory).credential().0;
        // NULL target.
        write_credential(&mut p, "cred1053/T", None, Some("u"), b"pw", 2, &[], true);
        p.set_pointer(CRED + f[0], 0);
        assert_eq!(write(&mut p), (0, 87));
        // A secret's size with no secret.
        write_credential(&mut p, "cred1053/T", None, Some("u"), b"pw", 2, &[], true);
        p.set_pointer(CRED + f[4], 0);
        assert!(measured("write blob NULL size 2:").ends_with("0 err 87"));
        assert_eq!(write(&mut p), (0, 87));
        // Attributes counted, none there; a keyword or a value missing.
        write_credential(&mut p, "cred1053/T", None, Some("u"), b"pw", 2, &[("cred1053:k", b"v")], true);
        p.set_pointer(CRED + f[7], 0);
        assert_eq!(write(&mut p), (0, 87));
        write_credential(&mut p, "cred1053/T", None, Some("u"), b"pw", 2, &[("cred1053:k", b"v")], true);
        p.set_pointer(ATTRS, 0);
        assert_eq!(write(&mut p), (0, 87));
        write_credential(&mut p, "cred1053/T", None, Some("u"), b"pw", 2, &[("cred1053:k", b"v")], true);
        let value = Layout::of(&p.memory).attribute().0[2];
        p.set_pointer(ATTRS + value, 0);
        assert_eq!(write(&mut p), (0, 87));
        // CredRead with no name or nowhere to put it.
        put(&mut p, 0x6000, "cred1053/T", true);
        assert_eq!(p.call("advapi32.dll", "CredReadW", &[0, 1, 0, OUT.into()]), 0);
        assert_eq!(p.last_error(), 87);
        assert_eq!(p.call("advapi32.dll", "CredReadW", &[0x6000, 1, 0, 0]), 0);
        assert_eq!(p.last_error(), 87);
        assert_eq!(p.call("advapi32.dll", "CredEnumerateW", &[0, 0, 0, OUT.into()]), 0);
        assert_eq!(p.last_error(), 87);
        assert_eq!(p.call("advapi32.dll", "CredDeleteW", &[0, 1, 0]), 0);
        assert_eq!(p.last_error(), 87);
        // CredGetSessionTypes.
        assert_eq!(p.call("advapi32.dll", "CredGetSessionTypes", &[7, 0]), 0);
        assert_eq!(p.last_error(), 1780);
        let _ = p.memory.write_bytes(0x7000, &[0xEE; 32]);
        assert_eq!(p.call("advapi32.dll", "CredGetSessionTypes", &[7, 0x7000]), 1);
        let types: Vec<u32> = (0..8).map(|i| p.memory.read_u32(0x7000 + 4 * i).unwrap()).collect();
        assert_eq!(types, [0, 3, 3, 3, 3, 3, 3, 0xEEEE_EEEE]);
        assert!(measured("CredGetSessionTypes(7)").starts_with("CredGetSessionTypes(7) 1 err 0: 0 3 3 3 3 3 3 -286331154"));
        // CredFree of NULL does nothing.
        assert_eq!(p.call("advapi32.dll", "CredFree", &[0]), 0);
    }
}

/// CredEnumerate's block: the pointers, each to a CREDENTIAL; a domain
/// password's secret left out; a second process of the user sees the
/// session's entries; another user none (ERROR_NOT_FOUND).
#[test]
fn enumerate_lists_for_the_user_in_any_of_their_processes() {
    let _drive = TestDir::drive("credman-api-enumerate");
    for wide in [false, true] {
        let mut p = Process::new(wide, alice(), 0x40);
        write_credential(&mut p, "cred1053/Session", None, Some("u"), b"session", 1, &[], true);
        assert_eq!(p.call("advapi32.dll", "CredWriteW", &[CRED.into(), 0]), 1);
        write_credential(&mut p, "cred1053/Machine", None, Some("u"), b"machine", 2, &[], true);
        assert_eq!(p.call("advapi32.dll", "CredWriteW", &[CRED.into(), 0]), 1);
        write_credential(&mut p, "cred1053host", Some("SspiPfc"), Some("D\\u"), b"p\0w\0", 2, &[], true);
        let _ = p.memory.write_u32(CRED + 4, 2);
        assert_eq!(p.call("advapi32.dll", "CredWriteW", &[CRED.into(), 0]), 1);

        let mut child = Process::new(!wide, alice(), 0x48);
        let filter = put(&mut child, 0x6000, "cred1053*", true);
        assert_eq!(child.call("advapi32.dll", "CredEnumerateW", &[filter.into(), 0, COUNT.into(), OUT.into()]), 1);
        let count = child.memory.read_u32(COUNT).unwrap();
        assert_eq!(count, 3);
        let list = child.pointer(OUT);
        let step = child.memory.1;
        let found: Vec<(String, Vec<u8>, u32)> = (0..count)
            .map(|i| {
                let at = child.pointer(list + i * step);
                let c = read_credential(&mut child, at, true);
                (c.2, c.5, c.6)
            })
            .collect();
        assert_eq!(
            found,
            [
                ("cred1053/Session".to_string(), b"session".to_vec(), 1),
                ("cred1053/Machine".to_string(), b"machine".to_vec(), 2),
                ("cred1053host".to_string(), Vec::new(), 2),
            ]
        );
        assert_eq!(child.call("advapi32.dll", "CredFree", &[list.into()]), 0);

        let mut other = Process::new(wide, bob(), 0x4C);
        let filter = put(&mut other, 0x6000, "cred1053*", false);
        assert_eq!(other.call("advapi32.dll", "CredEnumerateA", &[filter.into(), 0, COUNT.into(), OUT.into()]), 0);
        assert_eq!(other.last_error(), 1168);

        for target in ["cred1053/Session", "cred1053/Machine"] {
            put(&mut p, 0x6000, target, true);
            assert_eq!(p.call("advapi32.dll", "CredDeleteW", &[0x6000, 1, 0]), 1);
        }
        put(&mut p, 0x6000, "cred1053host", true);
        assert_eq!(p.call("advapi32.dll", "CredDeleteW", &[0x6000, 2, 0]), 1);
    }
}
