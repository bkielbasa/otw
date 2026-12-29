//! The leftovers of #2349 (#2406) against what Windows printed
//! (`testdata/xmap2406-windows.txt`, the probe
//! `scripts/windows-oracle/xmap2406.c`): a system DLL's file found and
//! opened, never changed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{number, Proc, BUFFER, OUT};
use crate::kernel::memory::GuestMemory;
use crate::win32::system_exports::tests::windows;

const SYSTEM32: &str = "C:\\Windows\\System32";

/// The value after `key` in a line of `key value` pairs.
fn value(line: &str, key: &str) -> u64 {
    let rest = &line[line.find(key).unwrap_or_else(|| panic!("no {key} in {line:?}")) + key.len()..];
    number(rest.trim_start())
}

/// The names a search of `pattern` lists.
fn listed(p: &mut Proc, pattern: &str) -> Vec<String> {
    let text = p.text(pattern);
    let find = p.k32("FindFirstFileA", &[text, u64::from(BUFFER)]);
    let mut names = Vec::new();
    if find as u32 == u32::MAX {
        return names;
    }
    loop {
        let name = p.m.read_bytes(BUFFER + 44, 260).unwrap();
        names.push(String::from_utf8_lossy(&name[..name.iter().position(|&b| b == 0).unwrap()]).into_owned());
        if p.k32("FindNextFileA", &[find, u64::from(BUFFER)]) == 0 {
            break;
        }
    }
    assert_eq!(p.k32("FindClose", &[find]), 1);
    names
}

#[test]
fn a_wildcard_search_of_the_system_folder_lists_the_dlls_before_any_is_named() {
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-wildcard");
    let mut p = Proc::new(true);
    let said = windows("wildcard *.dll");
    let names = listed(&mut p, &format!("{SYSTEM32}\\*.dll"));
    assert_eq!(u64::from(names.len() > 100), value(said, "more than 100 files"), "{} files", names.len());
    assert_eq!(u64::from(names.iter().any(|name| name.eq_ignore_ascii_case("version.dll"))), value(said, "version.dll listed"));
    for dll in ["kernel32.dll", "ntdll.dll", "user32.dll", "advapi32.dll"] {
        assert!(names.iter().any(|name| name.eq_ignore_ascii_case(dll)), "{dll}");
    }
    p.end();
    // A part of the name, in a folder nothing was asked of yet (a 32-bit
    // program's, which is SysWOW64 behind the redirector).
    let mut narrow = Proc::new(false);
    let names = listed(&mut narrow, &format!("{SYSTEM32}\\vers*"));
    assert_eq!(u64::from(names.iter().any(|name| name.eq_ignore_ascii_case("version.dll"))), value(windows("wildcard vers*"), "version.dll listed"));
    assert!(!names.iter().any(|name| name.eq_ignore_ascii_case("kernel32.dll")));
    let head = ::std::fs::read(crate::win32::crt::host_path(b"C:\\WINDOWS\\SysWOW64\\version.dll").unwrap()).unwrap();
    assert_eq!(&head[0x84..0x86], &[0x4C, 0x01], "an x86 file");
    narrow.end();
    // Another folder's search makes no files.
    let mut other = Proc::new(true);
    assert!(listed(&mut other, "C:\\Windows\\*.dll").iter().all(|name| !name.eq_ignore_ascii_case("version.dll")));
    other.end();
}

#[test]
fn a_system_dll_is_found_by_the_extended_calls_before_it_is_named() {
    for (label, level) in [("FindFirstFileEx standard", 0u64), ("FindFirstFileEx basic", 1)] {
        for wide in [false, true] {
            let _drive = crate::win32::crt::TestDir::drive("xmap2406-findex");
            let mut p = Proc::new(true);
            let said = windows(label);
            let said = if wide { &said[said.find("; W ").unwrap() + 2..] } else { said };
            let path = format!("{SYSTEM32}\\version.dll");
            let text = if wide {
                // (Above 64 KiB: a lower value is no string's address.)
                let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                p.m.write_bytes(0x2_0000, &units).unwrap();
                0x2_0000
            } else {
                p.text(&path)
            };
            let (find, error) = p.call("kernel32.dll", if wide { "FindFirstFileExW" } else { "FindFirstFileExA" }, &[text, level, u64::from(BUFFER), 0, 0, 0]);
            assert_eq!(u64::from(find as u32 != u32::MAX), value(said, if wide { "W" } else { "A" }), "{label} wide {wide}: error {error}");
            assert_eq!(u64::from(p.m.read_u32(BUFFER).unwrap()), value(said, "attributes"), "{label}");
            assert_eq!(u64::from(p.m.read_u32(BUFFER + 32).unwrap() != 0), value(said, "size nonzero"), "{label}");
            // (No short name.)
            let short = if wide { p.m.read_bytes(BUFFER + 44 + 520, 2).unwrap() } else { p.m.read_bytes(BUFFER + 44 + 260, 1).unwrap() };
            assert!(short.iter().all(|&b| u64::from(b) == value(said, "short name first")), "{label}");
            assert_eq!(p.k32("FindClose", &[find]), 1);
            p.end();
        }
    }
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-attrex");
    let mut p = Proc::new(true);
    let said = windows("GetFileAttributesExA");
    // (Above 64 KiB: a lower value is no string's address.)
    let path = 0x2_0000;
    p.m.write_bytes(path, format!("{SYSTEM32}\\advapi32.dll\0").as_bytes()).unwrap();
    assert_eq!(p.k32("GetFileAttributesExA", &[u64::from(path), 0, u64::from(BUFFER)]), number(said));
    assert_eq!(u64::from(p.m.read_u32(BUFFER).unwrap()), value(said, "attributes"));
    assert_eq!(u64::from(p.m.read_u32(BUFFER + 32).unwrap() != 0 && p.m.read_u32(BUFFER + 28).unwrap() == 0), value(said, "size nonzero"));
    // (Its three times are set.)
    for at in [4u32, 12, 20] {
        assert_ne!(p.m.read_u64(BUFFER + at).unwrap(), 0, "{said}");
    }
    p.end();
}

/// CreateFile's access for a label of the probe's.
fn access_of(label: &str) -> u64 {
    label
        .split('|')
        .map(|right| match right {
            "GENERIC_READ" => 0x8000_0000u64,
            "GENERIC_WRITE" => 0x4000_0000,
            "GENERIC_EXECUTE" => 0x2000_0000,
            "GENERIC_ALL" => 0x1000_0000,
            "MAXIMUM_ALLOWED" => 0x0200_0000,
            "access 0" => 0,
            "FILE_READ_ATTRIBUTES" => 0x80,
            "FILE_WRITE_ATTRIBUTES" => 0x100,
            "FILE_WRITE_DATA" => 0x2,
            "FILE_APPEND_DATA" => 0x4,
            "FILE_WRITE_EA" => 0x10,
            "DELETE" => 0x1_0000,
            "READ_CONTROL" => 0x2_0000,
            "WRITE_DAC" => 0x4_0000,
            "WRITE_OWNER" => 0x8_0000,
            "SYNCHRONIZE" => 0x10_0000,
            other => panic!("{other}"),
        })
        .sum()
}

#[test]
fn a_system_dll_otw_provides_is_opened_to_read_and_never_to_change() {
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-open");
    let mut p = Proc::new(true);
    let path = format!("{SYSTEM32}\\version.dll");
    let text = p.text(&path);
    let opens: Vec<(&str, &str)> = include_str!("testdata/xmap2406-windows.txt").lines().filter_map(|line| line.strip_prefix("open ")?.split_once(": ")).collect();
    assert_eq!(opens.len(), 24);
    for (label, said) in opens {
        let (rights, disposition) = match label.rsplit_once(' ') {
            Some((rights, "OPEN_ALWAYS")) => (rights, 4),
            Some((rights, "CREATE_NEW")) => (rights, 1),
            Some((rights, "TRUNCATE_EXISTING")) => (rights, 5),
            Some((rights, "CREATE_ALWAYS")) => (rights, 2),
            _ => (label, 3),
        };
        let (file, error) = p.call("kernel32.dll", "CreateFileA", &[text, access_of(rights), 7, 0, disposition, 0, 0]);
        let opened = file as u32 != u32::MAX;
        assert_eq!(u64::from(opened), number(said), "open {label}: {said} (error {error})");
        if !opened || value(said, "err") != 0 {
            assert_eq!(u64::from(error), value(said, "err"), "open {label}: {said}");
        }
        if opened {
            assert_eq!(p.k32("CloseHandle", &[file]), 1);
        }
    }
    // Deleting, changing its attributes and renaming it are refused.
    let said = windows("DeleteFile");
    assert_eq!(p.call("kernel32.dll", "DeleteFileA", &[text]), (number(said), value(said, "err") as u32), "{said}");
    let attributes = &said[said.find("SetFileAttributes").unwrap()..];
    assert_eq!(p.call("kernel32.dll", "SetFileAttributesA", &[text, 0x20]), (value(attributes, ":"), value(attributes, "err") as u32), "{said}");
    let moved = &said[said.find("MoveFile").unwrap()..];
    p.m.write_bytes(OUT, format!("{SYSTEM32}\\otw-probe-2406.tmp\0").as_bytes()).unwrap();
    assert_eq!(p.call("kernel32.dll", "MoveFileA", &[text, u64::from(OUT)]), (value(moved, ":"), value(moved, "err") as u32), "{said}");
    assert_eq!(u64::from(p.k32("GetFileAttributesA", &[text]) as u32 != u32::MAX), value(said, "still there"));
    let host = crate::win32::crt::host_path(b"C:\\WINDOWS\\SYSTEM32\\version.dll").unwrap();
    assert!(crate::win32::system_files::is_own(&::std::fs::read(&host).unwrap()), "OTW's file still");
    p.end();
}

/// PathFileExists says what GetFileAttributes finds, so a DLL OTW
/// provides is there before anything else named it: MPC-HC asks for
/// d3dcompiler_47.dll so before it takes its own video renderer (#2756).
#[test]
fn a_system_dll_is_there_for_path_file_exists_before_it_is_named() {
    for x64 in [true, false] {
        for wide in [true, false] {
            let _drive = crate::win32::crt::TestDir::drive("xmap2406-exists");
            let mut p = Proc::new(x64);
            for (name, there) in [("D3DCompiler_47.dll", 1), ("no_such.dll", 0)] {
                let path = format!("{SYSTEM32}\\{name}");
                let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                p.m.write_bytes(0x2_0000, &units).unwrap();
                p.m.write_bytes(0x2_1000, format!("{path}\0").as_bytes()).unwrap();
                let (function, text) = if wide { ("PathFileExistsW", 0x2_0000) } else { ("PathFileExistsA", 0x2_1000) };
                assert_eq!(p.call("shlwapi.dll", function, &[text]).0, there, "{function} {name}, x64 {x64}");
            }
            p.end();
        }
    }
}

/// The file of the test's own drive (`TestDir::drive`) behind the system
/// folder's `name`, its folder made: where a test puts what a drive had
/// before OTW looked at it.
fn on_the_drive(name: &str) -> ::std::path::PathBuf {
    let host = crate::win32::crt::host_path(format!("C:\\WINDOWS\\SYSTEM32\\{name}").as_bytes()).unwrap();
    ::std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    host
}

#[test]
fn a_dll_the_program_brought_to_the_system_folder_is_its_own_to_change() {
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-own");
    let mut p = Proc::new(true);
    // One OTW provides that Windows has not in its system folder (old
    // installers bring it): written over as an installer does.
    for (name, system) in [("ctl3d32.dll", false), ("version.dll", true)] {
        assert_eq!(crate::win32::system_exports::in_windows(name), system, "{name}");
        let text = p.text(&format!("{SYSTEM32}\\{name}"));
        if system {
            // (The program's own copy is there before OTW made one.)
            ::std::fs::write(on_the_drive(name), b"MZ a DLL of the program's").unwrap();
            assert!(!crate::win32::system_files::protected(format!("C:\\WINDOWS\\SYSTEM32\\{name}").as_bytes()));
        }
        let file = p.k32("CreateFileA", &[text, 0x4000_0000, 0, 0, 2, 0, 0]);
        assert_ne!(file as u32, u32::MAX, "{name}: written");
        assert_eq!(p.k32("CloseHandle", &[file]), 1);
        assert_eq!(p.k32("DeleteFileA", &[text]), 1, "{name}: deleted");
    }
    p.end();
}

#[test]
fn a_file_of_an_earlier_layout_is_written_again_with_its_exports() {
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-layout");
    let mut p = Proc::new(true);
    let host = on_the_drive("version.dll");
    // (#2349's file: the mark, no layout number, no exports.)
    let mut old = vec![0u8; 0x400];
    old[..2].copy_from_slice(b"MZ");
    old[0x40..0x50].copy_from_slice(crate::win32::system_files::MARK);
    ::std::fs::write(&host, &old).unwrap();
    let text = p.text(&format!("{SYSTEM32}\\version.dll"));
    assert_eq!(p.k32("GetFileAttributesA", &[text]), 0x20);
    let now = ::std::fs::read(&host).unwrap();
    let pe = crate::kernel::pe::PeImage::parse(now.clone()).expect("a PE");
    assert!(pe.export_directory.is_some_and(|exports| exports.rva_for_name("VerQueryValueW").is_some()));
    // And is left alone from then on.
    assert_eq!(p.k32("GetFileAttributesA", &[text]), 0x20);
    assert_eq!(::std::fs::read(&host).unwrap(), now);
    p.end();
}
