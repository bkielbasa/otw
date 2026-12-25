//! SHGetFileInfo's SHGFI_EXETYPE, SHGFI_ICONLOCATION, files that are not
//! there and the empty path, as Windows answered them (#2037,
//! `scripts/windows-oracle/shfi1920.c icons2037`, run 51695739334,
//! Windows Server 2025, x64's lines kept as `testdata/shfi2037-windows.txt`;
//! x86 printed the same but for the image lists' handles).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{console, field, program_with_icon, shell_full, with_subsystem};
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS_2037: &str = include_str!("testdata/shfi2037-windows.txt");

/// The probe's folder (a copy of its files, named as it named them) on a
/// drive of the test's, the current folder of a process whose classes
/// register `.zz1` (DefaultIcon `%1`) and `.zz2` (`shell32.dll,3`).
fn probe_2037(x64: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "shfi2037w" } else { "shfi2037n" });
    let dir = drive.join("runneradmin").join("p2037");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
    let with_icon = |rgb| console(program_with_icon(x64, rgb));
    for name in ["console.exe", "console.dat", "console.txt", "d.zz1"] {
        write(name, &with_icon(0x20));
    }
    write("noicon.exe", &console(crate::kernel::resources::testing::image_with(x64, &[])));
    write("gui.exe", &with_subsystem(with_icon(0x30), 2, (10, 0)));
    write("k.dll", &with_icon(0x40));
    // The probe's patched copies of cmd.exe: subsystem, subsystem version.
    for (name, subsystem, version) in [("pe_gui.exe", 2, (5, 6)), ("pe_gui2.exe", 2, (4, 0)), ("pe_cui.exe", 3, (5, 6)), ("pe_native.exe", 1, (5, 6)), ("pe_none.exe", 0, (5, 6)), ("pe_cui10.exe", 3, (10, 0)), ("pe_gui10.exe", 2, (10, 0))] {
        write(name, &with_subsystem(with_icon(0x20), subsystem, version));
    }
    // DOS and 16-bit programs: an MZ header with nothing after it (or
    // with room for one), `.com` of no header at all, NE headers (target
    // OS at 0x36, expected Windows version at 0x3E past the header).
    let mut mz = vec![0u8; 0x100];
    mz[..2].copy_from_slice(b"MZ");
    write("dosonly.exe", &mz[..0x40]);
    mz[0x3C] = 0x40;
    write("dosnohdr.exe", &mz[..0x80]);
    write("dos.com", b"\xB8\x00\x4C\xCD\x21");
    for (name, os, minor, major) in [("ne_win.exe", 2, 0x0A, 3), ("ne_os2.exe", 1, 0, 0), ("ne_win0.exe", 2, 0, 0), ("ne_os2v.exe", 1, 0x0A, 3), ("ne_dos4.exe", 3, 0x0A, 3), ("ne_w386.exe", 4, 0x0A, 3), ("ne_win4.exe", 2, 0, 4)] {
        let mut ne = mz.clone();
        ne[0x40..0x42].copy_from_slice(b"NE");
        (ne[0x40 + 0x36], ne[0x40 + 0x3E], ne[0x40 + 0x3F]) = (os, minor, major);
        write(name, &ne);
    }
    mz[0x40..0x42].copy_from_slice(b"LE");
    write("le.exe", &mz);
    write("x.bat", b"@echo off\r\n");
    for name in ["x.txt", "x.dat", "d.zz2", "x.exe", "x.com", "x.dll", "x.sys", "x.log", "x.cmd", "x.ini", "x.inf", "x.lnk", "x.chm", "x.hlp", "x.zzq", "x", "x.pif", "x.msi", "x.scr", "x.vbs", "x.js", "x.png", "x.ico", "x.cpl", "x.ocx"] {
        write(name, b"x");
    }
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().current_dir = b"C:\\runneradmin\\p2037".to_vec();
    let classes = format!("{}\\Software\\Classes", ctx.shared.borrow().token.hkcu().join("\\"));
    for (ext, class, icon) in [(".zz1", "otw2037.one", "%1"), (".zz2", "otw2037.two", "C:\\Windows\\system32\\shell32.dll,3")] {
        crate::win32::registry::set_string(&format!("{classes}\\{ext}"), "", class.as_bytes());
        crate::win32::registry::set_string(&format!("{classes}\\{class}\\DefaultIcon"), "", icon.as_bytes());
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive)
}

/// Every line of the round, the probe's call replayed in a process whose
/// current folder is the probe's: the return value (a program's type
/// word), iIcon, dwAttributes, hIcon, the names, each as it was printed,
/// what a call left alone untouched; the images met in the order the probe
/// met them. 32- and 64-bit alike.
#[test]
fn exe_types_icon_locations_missing_files_and_the_empty_path_as_on_windows() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drive) = probe_2037(x64);
        let mut replayed = 0;
        for line in WINDOWS_2037.lines().filter(|l| l.contains(" attrs=")) {
            let label = line.split(" attrs=").next().unwrap();
            // (A nameless file asked by attributes alone is an image of
            // its own on Windows, a new one with no icon of its own: not
            // answered, #2057.)
            if label.starts_with("empty ") && label.ends_with("by name") {
                continue;
            }
            let (attributes, flags) = (u32::from_str_radix(field(line, "attrs"), 16).unwrap(), u32::from_str_radix(field(line, "flags"), 16).unwrap());
            let name = match label.split(' ').collect::<Vec<_>>().as_slice() {
                ["empty", ..] => "",
                ["missing", "dir", ..] => "nodir\\missing.exe",
                ["missing", "folder", ..] => "nodir",
                ["missing", "index" | "icon", "by", ..] | ["missing", ..] | [_, "missing", ..] => "missing.exe",
                [_, "folder", ..] => "sub",
                [_, "txt", ..] => "x.txt",
                // ("console.exe+icon": the file and the flag it was asked with.)
                [_, name, ..] => name.split('+').next().unwrap(),
                _ => panic!("{line}"),
            };
            let (ret, image, got, icon, display, kind) = shell_full(&ctx, &mut memory, name, attributes, flags);
            let at = |what: &str| format!("x64 {x64}: {what}: {line}");
            // (The return value: 0, 1, a program's type word, or a list: not 1.)
            match field(line, "ret") {
                "small-list" | "large-list" => assert_ne!(ret, 1, "{}", at("list")),
                windows => assert_eq!(ret, windows.parse::<u32>().unwrap(), "{}", at("return")),
            }
            match field(line, "iIcon").parse::<i32>().unwrap() {
                -858993460 => assert_eq!(image, 0xCCCC_CCCC, "{}", at("iIcon")),
                windows => assert_eq!(image as i32, windows, "{}", at("iIcon")),
            }
            assert_eq!(format!("{got:08x}"), field(line, "dwAttributes"), "{}", at("dwAttributes"));
            match field(line, "hIcon") {
                "untouched" => assert_eq!(icon, if x64 { 0xCCCC_CCCC_CCCC_CCCC } else { 0xCCCC_CCCC }, "{}", at("hIcon")),
                windows => assert_eq!(icon != 0, windows == "icon", "{}", at("hIcon")),
            }
            if !line.contains(" display=untouched") {
                // (A file's display name hides the extension of the kinds
                // Windows hides it of: not answered, a folder's name is.)
                if flags & 0x200 == 0 || label.starts_with("empty") {
                    assert_eq!(display, field(line, "display"), "{}", at("display"));
                }
                assert_eq!(kind, field(line, "type"), "{}", at("type"));
            }
            replayed += 1;
        }
        assert_eq!(replayed, 106, "x64 {x64}: the lines replayed");
    }
}

/// The type word of what a program's header says, on its own: `.com` MZ
/// whatever is in it, `.bat` and `.cmd` a console PE, a PE of a Windows
/// subsystem 'PE' with its subsystem version, any other subsystem 'PE'
/// alone, a header without a PE or NE MZ, an NE for Windows with a version
/// 'NE' and the version, `.dll`, `.txt` and a file with no `MZ` 0.
#[test]
fn a_program_header_gives_its_type_word() {
    let console = console(crate::kernel::resources::testing::image_with(true, &[]));
    let gui = with_subsystem(console.clone(), 2, (6, 1));
    for (ext, head, want) in [
        (".exe", &console[..], 0x4550),
        (".exe", &gui[..], 0x0601_4550),
        (".exe", &b"MZ"[..], 0x5A4D),
        (".exe", &b"x"[..], 0),
        (".com", &b"x"[..], 0x5A4D),
        (".bat", &b""[..], 0x4550),
        (".cmd", &b"x"[..], 0x4550),
        (".dll", &console[..], 0),
        (".txt", &console[..], 0),
    ] {
        assert_eq!(exe_type_of(ext, head), want, "{ext} {head:02x?}");
    }
}
