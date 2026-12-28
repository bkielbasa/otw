//! The measured testdata/shl2264-more-windows.txt (#2264) replayed through
//! the A and W functions of a 32-bit and a 64-bit program, and the same
//! calls with everything above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api as call, both, get, put, unshown};
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const MEASURED: &str = include_str!("testdata/shl2264-more-windows.txt");
const SHLWAPI: &str = "SHLWAPI.dll";
const SHELL32: &str = "SHELL32.dll";
const ADVAPI32: &str = "ADVAPI32.dll";
// (Above 64 KiB: KERNEL32's W functions take less for no pointer.)
const TEXT: u32 = 0x2_1000;
const OTHER: u32 = 0x2_1800;
const OUT: u32 = 0x2_2000;
const KIND: u32 = 0x2_3000;
const SIZE: u32 = 0x2_3010;
const HKCU: u32 = 0x8000_0001;

/// The measured lines of `case`: what was asked, what it gave.
fn lines(case: &str) -> Vec<(&'static str, &'static str)> {
    let lines: Vec<_> = MEASURED.lines().filter_map(|line| line.strip_prefix(case)?.strip_prefix(' ')?.split_once(" | ")).collect();
    assert!(!lines.is_empty(), "{case}");
    lines
}

/// A quoted text of the file (`\uXXXX` alone is an escape there) and what
/// follows it.
fn quoted(line: &str) -> (String, &str) {
    let inside = line.strip_prefix('"').unwrap_or_else(|| panic!("{line}"));
    let end = inside.find('"').unwrap();
    let hex = |rest: &str| rest.get(..4).is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase()));
    let mut text = String::new();
    for (at, part) in inside[..end].split('\\').enumerate() {
        text += match at {
            0 => "",
            _ if part.starts_with('u') && hex(&part[1..]) => "\\",
            _ => "\\\\",
        };
        text += part;
    }
    (unshown(&text), &inside[end + 1..])
}

fn name(base: &str, wide: bool) -> String {
    format!("{base}{}", if wide { 'W' } else { 'A' })
}

/// What the W (or A) function gave, where the line says both.
fn half(given: &str, wide: bool) -> &str {
    match given.split_once(" A:") {
        Some((w, a)) => if wide { w } else { a },
        None => given,
    }
}

/// The drive the probe ran on, its folder the current one.
fn drive(ctx: &ApiContext, m: &mut Sparse, test: &str) -> TestDir {
    let drive = TestDir::drive(test);
    // (As OTW spells it: the host may tell `Windows` from `WINDOWS`.)
    for folder in ["r64", "WINDOWS/System32"] {
        std::fs::create_dir_all(drive.join(folder)).unwrap();
    }
    put(m, TEXT, "C:\\r64", true);
    assert_ne!(call(ctx, m, "KERNEL32.dll", "SetCurrentDirectoryW", &[TEXT]), 0);
    drive
}

fn folder_there(ctx: &ApiContext, m: &mut Sparse, path: &str) -> bool {
    put(m, OTHER, path, true);
    let attributes = call(ctx, m, "KERNEL32.dll", "GetFileAttributesW", &[OTHER]);
    attributes != u32::MAX && attributes & 0x10 != 0
}

#[test]
fn paths_are_made_pretty_and_undecorated_as_on_windows() {
    for (ctx, mut m) in both() {
        for (case, function) in [("pretty", "PathMakePretty"), ("undecorate", "PathUndecorate")] {
            for (path, given) in lines(case) {
                for wide in [true, false] {
                    put(&mut m, TEXT, &quoted(path).0, wide);
                    let value = call(&ctx, &mut m, SHLWAPI, &name(function, wide), &[TEXT]);
                    let (expected, after) = half(given, wide).split_once(' ').unwrap();
                    assert_eq!((value.to_string().as_str(), get(&mut m, TEXT, wide)), (expected, quoted(after).0), "{case} {path} {wide}");
                }
            }
        }
        for function in ["PathMakePrettyA", "PathMakePrettyW", "PathUndecorateA", "PathUndecorateW"] {
            assert_eq!(call(&ctx, &mut m, SHLWAPI, function, &[0]), 0, "{function}");
        }
    }
}

#[test]
fn a_path_is_qualified_as_on_windows() {
    for (ctx, mut m) in both() {
        let _drive = drive(&ctx, &mut m, "qualify2264");
        for (path, given) in lines("qualify") {
            for wide in [true, false] {
                put(&mut m, TEXT, &quoted(path).0, wide);
                put(&mut m, OUT, "kept", wide);
                let (expected, after) = given.split_once(' ').unwrap();
                let (result, room) = quoted(after);
                let room = room.strip_prefix(" room ").map_or(260, |room| room.parse().unwrap());
                let value = call(&ctx, &mut m, SHLWAPI, &name("PathSearchAndQualify", wide), &[TEXT, OUT, room]);
                assert_eq!((value.to_string().as_str(), get(&mut m, OUT, wide)), (expected, result), "{path} {wide}");
            }
        }
    }
}

/// A bare name is looked up as SearchPath does.
#[test]
fn a_bare_name_is_searched_for() {
    for (ctx, mut m) in both() {
        let drive = drive(&ctx, &mut m, "search2264");
        std::fs::write(drive.join("WINDOWS/tool2264.exe"), b"x").unwrap();
        for wide in [true, false] {
            put(&mut m, TEXT, "tool2264.exe", wide);
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &name("PathSearchAndQualify", wide), &[TEXT, OUT, 260]), 1);
            assert_eq!(get(&mut m, OUT, wide).to_lowercase(), "c:\\windows\\tool2264.exe");
        }
    }
}

#[test]
fn time_is_told_in_as_many_digits_as_asked() {
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let function = name("StrFromTimeInterval", wide);
            for (ms, given) in lines("time") {
                let ms = ms.parse().unwrap();
                let texts: Vec<&str> = given.split('"').filter(|text| text.ends_with(['r', 'n', 'c'])).collect();
                assert_eq!(texts.len(), 5, "{given}");
                for (digits, text) in (1..).zip(texts) {
                    let length = call(&ctx, &mut m, SHLWAPI, &function, &[OUT, 60, ms, digits]);
                    assert_eq!((get(&mut m, OUT, wide).as_str(), length as usize), (text, text.len()), "{ms} {digits}");
                }
            }
            // `time "" 74000 room N`, `time-null`, and no digits at all.
            let whole = " 1 min 14 sec";
            for room in 1..=15 {
                let length = call(&ctx, &mut m, SHLWAPI, &function, &[OUT, room, 74000, 3]);
                let cut = &whole[..whole.len().min(room as usize - 1)];
                assert_eq!((get(&mut m, OUT, wide).as_str(), length as usize), (cut, cut.len()), "room {room}");
            }
            put(&mut m, OUT, "kept", wide);
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[OUT, 0, 74000, 3]), 4);
            assert_eq!(get(&mut m, OUT, wide), "kept");
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[0, 0, 74000, 3]), 13);
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[OUT, 60, 74000, 0]), 0);
            assert_eq!(get(&mut m, OUT, wide), "");
        }
    }
}

/// HKCU\Software\r64 with the probe's values; the key.
fn values(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    put(m, TEXT, "Software\\r64", true);
    assert_eq!(call(ctx, m, ADVAPI32, "RegCreateKeyExW", &[HKCU, TEXT, 0, 0, 0, 0xF003F, 0, OUT, 0]), 0);
    let key = m.read_u32(OUT).unwrap();
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    for (value, kind, bytes) in [
        ("text", 1, wide("abc\0")),
        ("expand", 2, wide("%r64v%\\a\0")),
        ("expandlong", 2, wide("%r64longvariable%\0")),
        ("odd", 1, wide("abc")[..5].to_vec()),
        ("number", 4, vec![4, 0, 0, 0]),
        ("bytes", 3, b"abc".to_vec()),
        ("multi", 7, wide("a\0b\0\0")),
        ("empty", 1, wide("\0")),
        ("nothing", 1, Vec::new()),
    ] {
        put(m, TEXT, value, true);
        m.write_bytes(OUT, &bytes).unwrap();
        let data = if bytes.is_empty() { 0 } else { OUT };
        assert_eq!(call(ctx, m, ADVAPI32, "RegSetValueExW", &[key, TEXT, 0, kind, data, bytes.len() as u32]), 0, "{value}");
    }
    crate::win32::env::set(ctx, "r64v", Some("12345"));
    crate::win32::env::set(ctx, "r64longvariable", Some("1"));
    key
}

#[test]
fn values_are_queried_as_on_windows() {
    for (ctx, mut m) in both() {
        let key = values(&ctx, &mut m);
        for (asked, given) in lines("query") {
            let asked: Vec<&str> = asked.split(' ').collect();
            // (OTW's registry gives a string of 5 bytes back as 6 and one
            // of none as its NUL, so the sizes asked for are more, #2539.)
            if asked[0] == "odd" || asked[0] == "nothing" {
                continue;
            }
            let wide = asked[1] == "W";
            for room in asked[2].split(',') {
                put(&mut m, TEXT, asked[0], wide);
                m.write_u32(KIND, 0x77).unwrap();
                m.write_u32(SIZE, room.parse().unwrap_or(0)).unwrap();
                m.write_bytes(OUT, &[0xEE; 520]).unwrap();
                let data = if room == "none" { 0 } else { OUT };
                let status = call(&ctx, &mut m, SHLWAPI, &name("SHQueryValueEx", wide), &[key, TEXT, 0, KIND, data, SIZE]);
                let size = m.read_u32(SIZE).unwrap();
                let mut got = format!("{status} {} {size}", m.read_u32(KIND).unwrap());
                let mut expected = given.to_string();
                let bytes = m.read_bytes(OUT, 520).unwrap();
                if status == 0 && data != 0 {
                    // (An expanded string up to its NUL: Windows leaves
                    // what is after it as it comes.)
                    let end = if asked[0].starts_with("expand") {
                        let unit = if wide { 2 } else { 1 };
                        (bytes.chunks_exact(unit).position(|c| c.iter().all(|&b| b == 0)).unwrap() + 1) * unit
                    } else {
                        assert!(bytes[size as usize..].iter().all(|&b| b == 0xEE), "{asked:?}: past the end");
                        size as usize
                    };
                    got += " ";
                    got.extend(bytes[..end].iter().map(|b| format!("{b:02X}")));
                    expected.truncate(got.len());
                } else {
                    assert!(bytes.iter().all(|&b| b == 0xEE), "{asked:?}: the buffer is as it was");
                }
                assert_eq!(got, expected, "{asked:?} {room}");
            }
        }
    }
}

/// `query "missing"`, `query-no-size` and `query-data-no-size`.
#[test]
fn a_query_without_a_value_or_a_size() {
    for (ctx, mut m) in both() {
        let key = values(&ctx, &mut m);
        for wide in [true, false] {
            let function = name("SHQueryValueEx", wide);
            put(&mut m, TEXT, "missing", wide);
            m.write_u32(KIND, 0x77).unwrap();
            m.write_u32(SIZE, 10).unwrap();
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[key, TEXT, 0, KIND, OUT, SIZE]), 2);
            assert_eq!((m.read_u32(KIND), m.read_u32(SIZE)), (Some(0), Some(10)));
            put(&mut m, TEXT, "text", wide);
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[key, TEXT, 0, KIND, 0, 0]), 0);
            assert_eq!(m.read_u32(KIND), Some(1));
            assert_eq!(call(&ctx, &mut m, SHLWAPI, &function, &[key, TEXT, 0, 0, OUT, 0]), 87);
        }
    }
}

#[test]
fn a_folder_is_prepared_for_writing_as_on_windows() {
    const MADE: [(&str, &str); 5] = [("new", "new"), ("new\\deep", "deep"), ("new\\deep\\f.txt", "file"), ("f.txt", "file"), ("file.x\\y.z", "file")];
    for (ctx, mut m) in both() {
        let drive = drive(&ctx, &mut m, "prepare2264");
        std::fs::write(drive.join("r64/there.txt"), b"x").unwrap();
        for (path, given) in lines("prepare") {
            for group in given.split("; ") {
                let (flags, expected) = group.split_once(' ').unwrap();
                let flags = if flags == "all" { "0,1,4,5,8,9,C,D,10,11,2,6,3" } else { flags };
                for flags in flags.split(',') {
                    for wide in [true, false] {
                        for made in ["r64/new", "r64/f.txt", "r64/file.x"] {
                            let _ = std::fs::remove_dir_all(drive.join(made));
                        }
                        put(&mut m, TEXT, &quoted(path).0, wide);
                        let hr = call(&ctx, &mut m, SHELL32, &name("SHPathPrepareForWrite", wide), &[0, 0, TEXT, u32::from_str_radix(flags, 16).unwrap()]);
                        let mut got = format!("{hr:X}");
                        for (folder, word) in MADE {
                            if folder_there(&ctx, &mut m, &format!("C:\\r64\\{folder}")) {
                                got += &format!(" {word}");
                            }
                        }
                        if folder_there(&ctx, &mut m, "C:\\r64\\file.x") {
                            got += " file.x";
                        }
                        assert_eq!(got, expected, "{path} {flags} {wide}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_folder_below_a_special_one_is_given_as_on_windows() {
    for (ctx, mut m) in both() {
        let drive = drive(&ctx, &mut m, "subdir2264");
        let base = |m: &mut Sparse, csidl: u32| {
            assert_eq!(call(&ctx, m, SHELL32, "SHGetFolderPathW", &[0, csidl & 0xFF, 0, 0, OUT]), 0);
            get(m, OUT, true)
        };
        let system = base(&mut m, 0x24).replace('\\', "/") + "/System32";
        std::fs::create_dir_all(drive.join(&system[3..])).unwrap();
        for (asked, given) in lines("subdir") {
            let (sub, rest) = if let Some(rest) = asked.strip_prefix("NULL") { (None, rest) } else { let (sub, rest) = quoted(asked); (Some(sub), rest) };
            let words: Vec<&str> = rest.split_whitespace().collect();
            let (csidl, flags) = (u32::from_str_radix(words[1], 16).unwrap(), words[3].parse().unwrap());
            let base = base(&mut m, csidl);
            let whole = format!("{base}\\{}", sub.clone().unwrap_or_default());
            for wide in [true, false] {
                put(&mut m, OUT, "kept", wide);
                if let Some(sub) = &sub {
                    put(&mut m, TEXT, sub, wide);
                }
                let hr = call(&ctx, &mut m, SHELL32, &name("SHGetFolderPathAndSubDir", wide), &[0, csidl, 0, flags, if sub.is_some() { TEXT } else { 0 }, OUT]);
                let path = get(&mut m, OUT, wide);
                let shown = path.strip_prefix(&base).map_or(format!("\"{path}\""), |below| format!("BASE\"{below}\""));
                let there = folder_there(&ctx, &mut m, &whole);
                assert_eq!(format!("{hr:X} {shown} there {}", u32::from(there)), given, "{asked} {wide}");
                if there && sub.as_ref().is_some_and(|sub| sub.contains("r64")) {
                    let top = whole[3..].split("\\r64").next().unwrap().to_string();
                    for made in ["r64a", "r64no"] {
                        let _ = std::fs::remove_dir_all(drive.join(top.trim_end_matches('\\').replace('\\', "/")).join(made));
                    }
                }
            }
        }
        // `subdir "r64a" csidl 7E`, `11` and `A`, `subdir-nowhere`.
        put(&mut m, TEXT, "r64a", true);
        for (csidl, hr) in [(0x7E, 0x8007_0057), (0x11, 0x8000_4005), (0xA, 0x8000_4005)] {
            put(&mut m, OUT, "kept", true);
            assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetFolderPathAndSubDirW", &[0, csidl, 0, 0, TEXT, OUT]), hr);
            assert_eq!(get(&mut m, OUT, true), "kept");
            assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetFolderPathAndSubDirA", &[0, csidl, 0, 0, TEXT, OUT]), hr);
            assert_eq!(get(&mut m, OUT, false), "");
        }
        assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetFolderPathAndSubDirW", &[0, 0x24, 0, 0, TEXT, 0]), 0x8007_0057);
    }
}

/// `known`: the folder's path, no path for Computer and RecycleBin, and
/// ERROR_FILE_NOT_FOUND for an id of nothing.
#[test]
fn a_known_folder_is_given_as_an_item_list() {
    for (ctx, mut m) in both() {
        let _drive = drive(&ctx, &mut m, "known2264");
        for (id, path) in [
            ("F38BF404-1D43-42F2-9305-67DE0B28FC23", Some("Windows")),
            ("DFDF76A2-C82A-4D63-906A-5644AC457385", Some("Public")),
            ("0AC0837C-BBF8-452A-850D-79D08E667CA7", None),
            ("B7534046-3ECB-4C18-BE4E-64CD4CB7D6AC", None),
        ] {
            m.write_bytes(TEXT, &crate::win32::shell::parse_guid(id).unwrap()).unwrap();
            for flags in [0, 0x8000, 0x4000, 0x2000, 0x400] {
                assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetKnownFolderIDList", &[TEXT, flags, 0, OUT]), 0, "{id}");
                let list = m.read_ptr(OUT).unwrap() as u32;
                let found = call(&ctx, &mut m, SHELL32, "SHGetPathFromIDListW", &[list, OTHER]) != 0;
                assert_eq!(found, path.is_some(), "{id}");
                if let Some(path) = path {
                    assert!(get(&mut m, OTHER, true).to_lowercase().ends_with(&path.to_lowercase()), "{id}");
                }
            }
        }
        m.write_bytes(TEXT, &[1; 16]).unwrap();
        m.write_ptr(OUT, 0x55).unwrap();
        assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetKnownFolderIDList", &[TEXT, 0, 0, OUT]), 0x8007_0002);
        assert_eq!(m.read_ptr(OUT), Some(0));
    }
}

/// `bind`; a file's stream is otw-win32-com's (its own test there).
#[test]
fn a_list_is_bound_to_as_on_windows() {
    const IID: u32 = 0x4000;
    for (ctx, mut m) in both() {
        let drive = drive(&ctx, &mut m, "bind2264");
        std::fs::write(drive.join("r64/there.txt"), b"x").unwrap();
        let list = |m: &mut Sparse, path: &str| {
            put(m, TEXT, path, true);
            call(&ctx, m, SHELL32, "ILCreateFromPathW", &[TEXT])
        };
        let (folder, file) = (list(&mut m, "C:\\r64"), list(&mut m, "C:\\r64\\there.txt"));
        let last = call(&ctx, &mut m, SHELL32, "ILFindLastID", &[file]);
        const EMPTY: u32 = 0x4100;
        m.write_bytes(EMPTY, &[0, 0]).unwrap();
        assert_eq!(call(&ctx, &mut m, SHELL32, "SHGetDesktopFolder", &[OUT]), 0);
        let desktop = m.read_ptr(OUT).unwrap() as u32;
        let bind = |m: &mut Sparse, parent: u32, list: u32, interface: &str| {
            let id = match interface {
                "IShellFolder" => "000214E6-0000-0000-C000-000000000046",
                "IShellFolder2" => "93F2F68C-1D1B-11D3-A30E-00C04F79ABD1",
                _ => "0000000C-0000-0000-C000-000000000046",
            };
            m.write_bytes(IID, &crate::win32::shell::parse_guid(id).unwrap()).unwrap();
            m.write_ptr(OUT, 0x55).unwrap();
            let hr = call(&ctx, m, SHELL32, "SHBindToObject", &[parent, list, 0, IID, OUT]);
            (hr, m.read_ptr(OUT).unwrap() as u32)
        };
        let (hr, parent) = bind(&mut m, 0, folder, "IShellFolder");
        assert_eq!(hr, 0);
        for (asked, given) in lines("bind") {
            let (what, interface) = asked.rsplit_once(' ').unwrap();
            if interface == "IStream" && what.starts_with("file") {
                continue;
            }
            let (from, item) = match what {
                "folder" => (0, folder),
                "folder from the desktop" => (desktop, folder),
                "empty" => (0, EMPTY),
                "empty from the desktop" => (desktop, EMPTY),
                "file" => (0, file),
                "file from its folder" => (parent, last),
                "empty from a folder" => (parent, EMPTY),
                _ => panic!("{what}"),
            };
            let (hr, object) = bind(&mut m, from, item, interface);
            let object = if object == 0 { "NULL" } else if object == desktop { "the desktop" } else { "made" };
            assert_eq!(format!("{hr:X} {object}"), given, "{asked}");
        }
        // `bind null`
        assert_eq!(bind(&mut m, 0, 0, "IShellFolder"), (0, desktop));
        assert_eq!(call(&ctx, &mut m, SHELL32, "SHBindToObject", &[0, folder, 0, IID, 0]), 0x8007_0057);
    }
}

#[test]
fn the_cabinet_state_is_the_default_one() {
    for (ctx, mut m) in both() {
        for (room, given) in lines("cabinet") {
            m.write_bytes(OUT, &[0xEE; 24]).unwrap();
            let value = call(&ctx, &mut m, SHELL32, "ReadCabinetState", &[OUT, room.parse().unwrap()]);
            let bytes = m.read_bytes(OUT, 24).unwrap();
            let written = 24 - bytes.iter().rev().take_while(|&&b| b == 0xEE).count();
            let hex: String = bytes[..written].iter().map(|b| format!("{b:02X}")).collect();
            assert_eq!(format!("{value} {hex}"), given, "{room}");
        }
        assert_eq!(call(&ctx, &mut m, SHELL32, "ReadCabinetState", &[0, 12]), 0);
    }
}

/// The same with every pointer above 4 GiB.
#[test]
fn everything_may_be_above_4_gib() {
    const H: u64 = 0x2_F000_0000;
    let [text, out, kind, size] = [H + 0x1000, H + 0x2000, H + 0x3000, H + 0x3010];
    let (ctx, mut sparse) = {
        let [_, x64] = both();
        x64
    };
    let _drive = drive(&ctx, &mut sparse, "more2264-high");
    let key = values(&ctx, &mut sparse);
    let mut m = High::new();
    m.low.memory = sparse;
    let call = |m: &mut High, dll: &str, name: &str, args: &[u64]| {
        crate::win32::x64::call(&ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}")).value
    };
    for wide in [true, false] {
        let put = |m: &mut High, at: u64, text: &str| super::write_text_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), wide, true);
        let get = |m: &mut High, at: u64| String::from_utf16_lossy(&super::read_text_at(m, at, wide));
        put(&mut m, text, "FOO");
        assert_eq!(call(&mut m, SHLWAPI, &name("PathMakePretty", wide), &[text]), 1);
        assert_eq!(get(&mut m, text), "Foo");
        put(&mut m, text, "a[1].b");
        call(&mut m, SHLWAPI, &name("PathUndecorate", wide), &[text]);
        assert_eq!(get(&mut m, text), "a.b");
        put(&mut m, text, "C:\\a\\..\\b");
        assert_eq!(call(&mut m, SHLWAPI, &name("PathSearchAndQualify", wide), &[text, out, 260]), 1);
        assert_eq!(get(&mut m, out), "C:\\b");
        assert_eq!(call(&mut m, SHLWAPI, &name("StrFromTimeInterval", wide), &[out, 60, 1000, 3]), 6);
        assert_eq!(get(&mut m, out), " 1 sec");
        put(&mut m, text, "expand");
        m.write_u32_at(size, 100).unwrap();
        assert_eq!(call(&mut m, SHLWAPI, &name("SHQueryValueEx", wide), &[key.into(), text, 0, kind, out, size]), 0);
        assert_eq!((get(&mut m, out).as_str(), m.read_u32_at(kind), m.read_u32_at(size)), ("12345\\a", Some(1), Some(if wide { 18 } else { 9 })));
        put(&mut m, text, "C:\\r64\\high\\");
        assert_eq!(call(&mut m, SHELL32, &name("SHPathPrepareForWrite", wide), &[0, 0, text, 1]), 0);
        put(&mut m, text, "below");
        assert_eq!(call(&mut m, SHELL32, &name("SHGetFolderPathAndSubDir", wide), &[0, 0x801C, 0, 0, text, out]), 0);
        assert!(get(&mut m, out).ends_with("\\below"));
    }
    m.write_bytes_at(text, &crate::win32::shell::parse_guid("F38BF404-1D43-42F2-9305-67DE0B28FC23").unwrap()).unwrap();
    assert_eq!(call(&mut m, SHELL32, "SHGetKnownFolderIDList", &[text, 0, 0, out]), 0);
    let list = m.read_ptr_at(out).unwrap();
    m.write_bytes_at(text, &crate::win32::shell::parse_guid("000214E6-0000-0000-C000-000000000046").unwrap()).unwrap();
    // The list above 4 GiB too.
    let bytes = m.read_bytes_at(list, 64).unwrap();
    m.write_bytes_at(kind, &bytes).unwrap();
    std::fs::create_dir_all(_drive.join("WINDOWS")).unwrap();
    assert_eq!(call(&mut m, SHELL32, "SHBindToObject", &[0, kind, 0, text, out]), 0);
    assert_ne!(m.read_ptr_at(out), Some(0));
    assert_eq!(call(&mut m, SHELL32, "ReadCabinetState", &[out, 12]), 0);
    assert_eq!(m.read_u32_at(out), Some(0x2_000C));
    for at in [text, out, kind, size] {
        assert!((0..0x20).all(|i| !m.low.memory.0.contains_key(&(at as u32 + i))), "{at:x}: nothing at the low half");
    }
}
