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
                // (The display name as Windows hides extensions, #2067.)
                assert_eq!(display, field(line, "display"), "{}", at("display"));
                assert_eq!(kind, field(line, "type"), "{}", at("type"));
            }
            replayed += 1;
        }
        assert_eq!(replayed, 108, "x64 {x64}: the lines replayed");
    }
}

/// An empty path asked by attributes alone (`SHGFI_USEFILEATTRIBUTES`,
/// #2057) gets an image of its own in the system image lists, distinct
/// from a plain file's (`0`), a folder's (`3`) and `.txt`'s own image,
/// added once on first ask and reused across W and A calls, large and
/// small lists, `SHGFI_ICON` and `SHGFI_SYSICONINDEX`, with `dwAttributes`
/// 0 and a live icon handle when `SHGFI_ICON` asks it; without
/// `SHGFI_USEFILEATTRIBUTES` the empty path stays the current folder, and
/// an empty path above 4 GiB whose low half is 0 is not taken for NULL.
#[test]
fn an_empty_path_asked_by_attributes_has_an_image_of_its_own() {
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::{nt6::testing::High, GuestMemory, GuestMemoryAt};

    const PATH_AT: u32 = 0x1000;
    const INFO_AT: u32 = 0x2000;
    const LARGE_LIST: u32 = 0x5110;
    const SMALL_LIST: u32 = 0x5220;

    let call = |ctx: &ApiContext, memory: &mut Sparse, wide: bool, path: Option<&str>, attributes: u32, flags: u32| {
        let ptr = memory.ptr_size();
        let given = match path {
            Some(text) if wide => {
                unicode::write_wide(memory, PATH_AT, &unicode::ansi_to_wide(text.as_bytes()), true);
                PATH_AT
            }
            Some(text) => {
                memory.write_bytes(PATH_AT, &[text.as_bytes(), b"\0"].concat()).unwrap();
                PATH_AT
            }
            None => 0,
        };
        let size = ptr + 8 + 340 * if wide { 2 } else { 1 };
        memory.write_bytes(INFO_AT, &vec![0xCC; size as usize]).unwrap();
        let lists = |_: &ApiContext, _: &mut dyn GuestMemory, which: u32| if which == 1 { SMALL_LIST } else { LARGE_LIST };
        let ret = get_file_info(ctx, memory, wide, &[given, attributes, INFO_AT, size, flags], lists);
        let names = INFO_AT + ptr + 8;
        let read_name = |memory: &mut Sparse, at: u32| {
            if wide {
                String::from_utf16_lossy(&unicode::read_wstr(memory, at))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
            }
        };
        let display = read_name(memory, names);
        let kind = read_name(memory, names + 260 * if wide { 2 } else { 1 });
        (ret, memory.read_ptr(INFO_AT).unwrap(), memory.read_u32(INFO_AT + ptr).unwrap(), memory.read_u32(INFO_AT + ptr + 4).unwrap(), display, kind)
    };

    for ptr in [4u32, 8] {
        for first_wide in [true, false] {
            let drive = crate::win32::crt::TestDir::drive(&format!("shfi2057-{ptr}-{first_wide}"));
            std::fs::create_dir_all(drive.join("cur2057")).unwrap();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().current_dir = b"C:\\cur2057".to_vec();
            let mut memory = Sparse::new(ptr);

            // Plain no-extension file is 0; `.txt` adds its own image (50).
            let (_, _, plain_img, ..) = call(&ctx, &mut memory, first_wide, Some("plain"), 0x80, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES);
            assert_eq!((plain_img, added_icons(&ctx).len()), (DOCUMENT, 0));
            let (_, _, txt_img, ..) = call(&ctx, &mut memory, first_wide, Some("notes.txt"), 0x80, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES);
            assert_eq!((txt_img, added_icons(&ctx).len()), (FIRST_ADDED, 1));

            // First lookup on "" with SHGFI_ICON | SHGFI_USEFILEATTRIBUTES:
            // returns 1, adds one new slot (51), valid hIcon, dwAttributes 0,
            // both names empty.
            let (ret, icon, empty_img, attrs, display, kind) = call(&ctx, &mut memory, first_wide, Some(""), 0x80, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES);
            assert_eq!((ret, empty_img, attrs, display.as_str(), kind.as_str()), (1, FIRST_ADDED + 1, 0, "", ""), "{ptr} {first_wide}");
            assert_ne!(icon, 0);
            assert!(ctx.shared.borrow().gui.icons.contains_key(&(icon as u32)), "live icon handle");
            assert_ne!(empty_img, plain_img);
            assert_ne!(empty_img, txt_img);
            assert_ne!(empty_img, FOLDER);
            assert_eq!(added_icons(&ctx).len(), 2, "grew by 1 on first lookup");

            // Repeat calls across W and A, large and small lists, and
            // directory attributes reuse the same image without growing.
            for (wide, file_attrs, flags, want_ret, want_icon) in [
                (first_wide, 0x80, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES, LARGE_LIST, false),
                (!first_wide, 0x80, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES, SMALL_LIST, false),
                (!first_wide, 0x80, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES, 1, true),
                (first_wide, 0, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES, LARGE_LIST, false),
                (!first_wide, 0x10, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES, 1, true),
            ] {
                let (ret, icon, img, got_attrs, display, kind) = call(&ctx, &mut memory, wide, Some(""), file_attrs, flags);
                assert_eq!((ret, img, got_attrs, display.as_str(), kind.as_str()), (want_ret, empty_img, 0, "", ""), "{ptr} {wide} {file_attrs:#x} {flags:#x}");
                assert_eq!(icon != 0, want_icon);
                assert_eq!(added_icons(&ctx).len(), 2, "reused without growing");
            }

            // Empty path WITHOUT SHGFI_USEFILEATTRIBUTES stays the current folder
            // for both W and A.
            for wide in [true, false] {
                let (ret, icon, img, got_attrs, display, kind) = call(&ctx, &mut memory, wide, Some(""), 0, SHGFI_ICON | SHGFI_DISPLAYNAME | SHGFI_TYPENAME);
                assert_eq!((ret, img, got_attrs, display.as_str(), kind.as_str()), (1, FOLDER, 0x7080_014D, "cur2057", "File folder"), "{ptr} {wide}");
                assert_ne!(icon, 0);
            }

            // NULL path still writes nothing.
            let untouched_ptr = if ptr == 8 { 0xCCCC_CCCC_CCCC_CCCC } else { 0xCCCC_CCCC };
            let (ret, icon, img, got_attrs, ..) = call(&ctx, &mut memory, first_wide, None, 0x80, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
            assert_eq!((ret, icon, img, got_attrs), (SMALL_LIST, untouched_ptr, 0xCCCC_CCCC, 0xCCCC_CCCC));
        }
    }

    // 64-bit high pointers above 4 GiB (low 32-bit half == 0) for W, A and plain SHGetFileInfo.
    let _drive = crate::win32::crt::TestDir::drive("shfi2057-high");
    const HEAP: u64 = 0x8_0000_0000;
    for (name, is_wide) in [("SHGetFileInfoW", true), ("SHGetFileInfoA", false), ("SHGetFileInfo", false)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let (path, info) = (HEAP, HEAP + 0x1000);
        m.write_bytes_at(path, if is_wide { &[0, 0][..] } else { &[0][..] }).unwrap();
        m.write_bytes_at(info, &[0xAA; 700]).unwrap();
        let args = Args::new(vec![path, 0x80, info, 700, u64::from(SHGFI_ICON | SHGFI_USEFILEATTRIBUTES)], true);
        let ret = SystemCalls::call(&ctx, &mut m, "SHELL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap().value;
        assert_eq!(ret, 1, "{name}");
        assert_ne!(m.read_u64_at(info).unwrap(), 0, "{name}: hIcon");
        assert_eq!(m.read_u32_at(info + 8), Some(FIRST_ADDED), "{name}: iIcon");
        assert_eq!(m.read_u32_at(info + 12), Some(0), "{name}: dwAttributes");
        let written_low: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(written_low.is_empty(), "{name}: low halves untouched: {written_low:x?}");
    }
}

/// What the empty path asked by attributes alone is: the system's drive,
/// whatever the attributes and the current folder, for each flag of
/// `rev2806.c shfi`.
#[test]
fn an_empty_path_asked_by_attributes_is_the_system_drive_as_on_windows() {
    let _drive = crate::win32::crt::TestDir::drive("shfi2806");
    let lines = include_str!("testdata/rev2806-windows.txt").lines().filter(|l| l.starts_with("shfi empty "));
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"D:\\elsewhere".to_vec();
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let mut replayed = 0;
        for line in lines.clone() {
            let flags = u32::from_str_radix(field(line, "flags"), 16).unwrap();
            for attributes in [0x80, 0x10, 0] {
                let at = format!("x64 {x64} attributes {attributes:#x}: {line}");
                let (ret, image, got, icon, display, kind) = shell_full(&ctx, &mut memory, "", attributes, flags);
                assert_eq!(ret == 1, field(line, "ret") == "1", "{at}");
                let image = match image {
                    0xCCCC_CCCC => "left".to_string(),
                    FIRST_ADDED => "own".to_string(),
                    other => (other as i32).to_string(),
                };
                assert_eq!(image, field(line, "iIcon"), "{at}");
                assert_eq!(format!("{got:08x}"), field(line, "dwAttributes"), "{at}");
                assert_eq!(icon != 0, field(line, "hIcon") == "icon", "{at}");
                // (The label of the runner's drive is "Windows"; the
                // process's own here is not looked at.)
                match field(line, "display") {
                    "Windows (C:)" => assert!(display.ends_with(" (C:)"), "{display}: {at}"),
                    windows => assert_eq!(display, windows, "{at}"),
                }
                assert_eq!(kind, field(line, "type"), "{at}");
                replayed += 1;
            }
        }
        assert_eq!(replayed, 36, "x64 {x64}: the asks replayed");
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
