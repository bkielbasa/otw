//! SHGetFileInfo's kinds, images and SHFILEINFO as Windows gives them
//! (#1920, #1921).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

/// What Windows printed (`scripts/windows-oracle/shfi1920.c`, run
/// 51640235765, x86; x64 printed the same but for the drive's dynamic
/// image index).
const WINDOWS: &str = include_str!("testdata/shfi1920-windows.txt");

const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1920";

/// A measured line's field `key=` (to the next space, or the quoted text).
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    let rest = &line[at..];
    if let Some(quoted) = rest.strip_prefix('"') {
        &quoted[..quoted.find('"').unwrap()]
    } else {
        rest.split(' ').next().unwrap()
    }
}

/// Every kind Windows named by name and attributes alone
/// (SHGFI_USEFILEATTRIBUTES) has OTW's name; its image is the shell's own
/// at Windows' fixed places (0-8), a registered kind's own icon (a place
/// past them on Windows) the known-kind image 1, a drive's 8. (`.map`
/// is the runner's Visual Studio's, not Windows'.)
#[test]
fn kinds_are_named_and_imaged_as_windows_does() {
    let mut checked = 0;
    for line in WINDOWS.lines() {
        if !(line.starts_with("name ") || line.starts_with("attrs ")) || !line.contains(" flags=4411 ") || line.contains(".map ") {
            continue;
        }
        let path = line.split(" attrs=").next().unwrap().rsplit(' ').next().unwrap();
        let is_dir = u32::from_str_radix(field(line, "attrs"), 16).unwrap() & 0x10 != 0;
        let kind = kind_of(path, is_dir, HKCU);
        assert_eq!(kind.name, field(line, "type"), "{line}");
        let windows: u32 = field(line, "iIcon").parse().unwrap();
        let want = if path.ends_with(':') || path.ends_with(":\\") { DRIVE } else if windows <= 8 { windows } else { KNOWN_DOCUMENT };
        assert_eq!(kind.image, want, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 24, "the lines replayed");
}

/// WinSCP's panels name a folder "File folder" and a .dll "Application
/// extension", not "File" and "File DLL" (#1921): the attributes say
/// which is a folder, whatever the name.
#[test]
fn winscps_panel_rows() {
    for (path, is_dir, name, image) in [
        ("C:\\WinSCP\\Extensions", true, "File folder", FOLDER),
        ("C:\\WinSCP\\x.dll", true, "File folder", FOLDER),
        ("C:\\WinSCP\\Extensions", false, "File", DOCUMENT),
        ("C:\\WinSCP\\WinSCP.exe", false, "Application", APPLICATION),
        ("C:\\WinSCP\\WinSCP.com", false, "MS-DOS Application", APPLICATION),
        ("C:\\WinSCP\\license.txt", false, "Text Document", KNOWN_DOCUMENT),
        ("C:\\WinSCP\\A.DLL.TXT", false, "Text Document", KNOWN_DOCUMENT),
        ("C:\\WinSCP\\notes.zzq", false, "ZZQ File", DOCUMENT),
        ("C:\\WinSCP\\plain", false, "File", DOCUMENT),
        ("C:\\", true, "Local Disk", DRIVE),
        ("D:", false, "Local Disk", DRIVE),
    ] {
        assert_eq!(kind_of(path, is_dir, HKCU), Kind { name: name.into(), image }, "{path}");
    }
}

/// A kind a program registers is named by its class: FriendlyTypeName
/// when it is plain text, else the class's own name; the user's class
/// over the machine's, as an extension's class is found (#1921).
#[test]
fn a_registered_class_names_its_kind() {
    // (A user of its own: the registry is the test thread's, which
    // other tests run on after it.)
    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-19210";
    let classes = format!("{HKCU}\\Software\\Classes");
    crate::win32::registry::set_string(&format!("{classes}\\.zq1920"), "", b"OTW.Test1920");
    crate::win32::registry::set_string(&format!("{classes}\\OTW.Test1920"), "", b"Test document");
    assert_eq!(kind_of("C:\\a.zq1920", false, HKCU), Kind { name: "Test document".into(), image: KNOWN_DOCUMENT });
    crate::win32::registry::set_string(&format!("{classes}\\OTW.Test1920"), "FriendlyTypeName", b"@shell32.dll,-1920");
    assert_eq!(kind_of("C:\\a.zq1920", false, HKCU).name, "Test document", "an indirect name is not read");
    crate::win32::registry::set_string(&format!("{classes}\\OTW.Test1920"), "FriendlyTypeName", b"Friendly document");
    assert_eq!(kind_of("C:\\a.zq1920", false, HKCU).name, "Friendly document");
    // A class registered for one of Windows' own kinds names it too; its
    // image stays.
    crate::win32::registry::set_string(&format!("{classes}\\.exe"), "", b"OTW.Exe1920");
    crate::win32::registry::set_string(&format!("{classes}\\OTW.Exe1920"), "", b"Program");
    assert_eq!(kind_of("C:\\a.exe", false, HKCU), Kind { name: "Program".into(), image: APPLICATION });
}

/// The shell's own images are where Windows has them
/// (SHGetStockIconInfo's iSysImageIndex: SIID_DOCNOASSOC 0, SIID_DOCASSOC
/// 1, SIID_APPLICATION 2, SIID_FOLDER 3, SIID_FOLDEROPEN 4,
/// SIID_DRIVEFIXED 8), the message boxes' icons after them.
#[test]
fn the_system_images_are_in_windows_places() {
    for line in WINDOWS.lines().filter(|l| l.starts_with("stock ")) {
        let index: usize = field(line, "iSysImageIndex").parse().unwrap();
        let siid: u32 = line.split(' ').nth(1).unwrap().parse().unwrap();
        let want = match siid {
            0 => SystemImage::Shell(ShellIcon::Document),
            1 => SystemImage::Shell(ShellIcon::KnownDocument),
            2 => SystemImage::Idi(32512),
            3 => SystemImage::Shell(ShellIcon::Folder),
            4 => SystemImage::Shell(ShellIcon::OpenFolder),
            8 => SystemImage::Shell(ShellIcon::Drive),
            other => panic!("stock {other}"),
        };
        assert_eq!(SYSTEM_IMAGES[index], want, "{line}");
    }
    assert_eq!([32514, 32515, 32516, 32513].map(system_icon_index), [9, 10, 11, 12]);
    assert_eq!(system_icon_index(32517), u32::MAX);
}

const INFO: u32 = 0x2000;
const PATH: u32 = 0x1000;
const LARGE: u32 = 0x5110;
const SMALL: u32 = 0x5220;

/// SHGetFileInfo with a fake pair of system image lists: its answer and
/// the SHFILEINFO (filled with 0xCC first) as hIcon, iIcon,
/// dwAttributes, display name, type name.
fn ask(ptr: u32, wide: bool, path: &str, attributes: u32, flags: u32) -> (u32, (u64, u32, u32, String, String)) {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(ptr);
    if wide {
        unicode::write_wide(&mut memory, PATH, &unicode::ansi_to_wide(path.as_bytes()), true);
    } else {
        memory.write_bytes(PATH, &[path.as_bytes(), b"\0"].concat()).unwrap();
    }
    let size = ptr + 8 + 340 * if wide { 2 } else { 1 };
    memory.write_bytes(INFO, &vec![0xCC; size as usize]).unwrap();
    let lists = |_: &ApiContext, _: &mut dyn GuestMemory, which: u32| if which == 1 { SMALL } else { LARGE };
    let answer = get_file_info(&ctx, &mut memory, wide, &[PATH, attributes, INFO, size, flags], lists);
    let names = INFO + ptr + 8;
    let text = |memory: &mut Sparse, at: u32| {
        if wide {
            String::from_utf16_lossy(&unicode::read_wstr(memory, at))
        } else {
            String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
        }
    };
    let display = text(&mut memory, names);
    let kind = text(&mut memory, names + 260 * if wide { 2 } else { 1 });
    (answer, (memory.read_ptr(INFO).unwrap(), memory.read_u32(INFO + ptr).unwrap(), memory.read_u32(INFO + ptr + 4).unwrap(), display, kind))
}

/// WinSCP 6.7.2's calls, 32-bit and 64-bit, W and A: SHGFI_SYSICONINDEX
/// with SHGFI_TYPENAME answers the list and fills both iIcon and the
/// type name (it returned the list at once, the rest unwritten, #1920);
/// what is not asked is cleared, iIcon left alone (shfi1920.c: hIcon
/// null, dwAttributes 0, the names empty, iIcon untouched).
#[test]
fn one_call_answers_the_list_the_image_and_the_kind() {
    for ptr in [4, 8] {
        for wide in [true, false] {
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\Extensions", 0x90, 0x4410);
            assert_eq!((answer, info), (LARGE, (0, FOLDER, 0, String::new(), "File folder".into())), "{ptr} {wide}");
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\a.dll", 0x80, 0x4411);
            assert_eq!((answer, info), (SMALL, (0, KNOWN_DOCUMENT, 0, String::new(), "Application extension".into())));
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\notes.zzq", 0x80, 0x4010);
            assert_eq!((answer, info), (LARGE, (0, DOCUMENT, 0, String::new(), String::new())));
            // SHGFI_TYPENAME alone: 1, iIcon untouched.
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\WinSCP.exe", 0x80, 0x410);
            assert_eq!((answer, info), (1, (0, 0xCCCC_CCCC, 0, String::new(), "Application".into())));
            // SHGFI_DISPLAYNAME | SHGFI_ATTRIBUTES: the name and Windows'
            // SFGAO_ flags for a folder.
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\Extensions", 0x10, 0x10 | 0x200 | 0x800);
            assert_eq!((answer, info), (1, (0, 0xCCCC_CCCC, 0x7080_017F, "Extensions".into(), String::new())));
        }
    }
}

/// SHGFI_ICON: an icon of the kind's image, its index too; an empty path
/// answers the list and writes nothing (Windows: SHGetFileInfo(L"", 0,
/// .., SHGFI_SYSICONINDEX) is how a program gets the list).
#[test]
fn an_icon_of_the_kind_and_the_list_for_no_path() {
    let (answer, (icon, image, ..)) = ask(4, true, "C:\\x\\Extensions", 0x10, 0x10 | 0x100 | 0x1);
    assert_eq!((answer, image), (1, FOLDER));
    assert_ne!(icon, 0);
    let (answer, (icon, image, attributes, ..)) = ask(8, true, "", 0, 0x4001);
    assert_eq!((answer, icon, image, attributes), (SMALL, 0xCCCC_CCCC_CCCC_CCCC, 0xCCCC_CCCC, 0xCCCC_CCCC));
}

/// What Windows printed for the icons files bring (`shfi1920.c
/// icons1991`, run 51661825719; x86 and x64 the same).
const WINDOWS_ICONS: &str = include_str!("testdata/shfi1991-windows.txt");

/// A program file with one icon group: a 32-pixel image of one colour.
fn program_with_icon(is64: bool, rgb: u32) -> Vec<u8> {
    let mut dib = Vec::new();
    for value in [40u32, 32, 64] {
        dib.extend(value.to_le_bytes());
    }
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    dib.extend([0u8; 24]);
    for _ in 0..32 * 32 {
        dib.extend([rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 0xFF]);
    }
    dib.extend(vec![0u8; 4 * 32]);
    let mut group = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    group.extend((dib.len() as u32).to_le_bytes());
    group.extend(1u16.to_le_bytes());
    crate::kernel::resources::testing::image_with(is64, &[(3, 1, dib), (14, 1, group)])
}

/// The probe's folder on a drive of the test's: copies of a program with
/// an icon (b.exe, c.exe, B2.EXE, d.zz1), one without (noicon.exe), and
/// files of kinds x.zz1 to x.zz9 whose classes' DefaultIcon are `%1`,
/// `b.exe,0`, `b.exe`, `"b.exe",0`, `b.exe,1`, a file not there, another
/// not there (Windows': cmd.exe), `noicon.exe,0` and `c.exe,0`; a
/// process asking of them (its user's classes).
fn icons_probe(x64: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "shfi1991w" } else { "shfi1991n" });
    let dir = drive.join("p1991");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, rgb) in [("b.exe", 0x11), ("c.exe", 0x22), ("B2.EXE", 0x33), ("d.zz1", 0x44)] {
        std::fs::write(dir.join(name), program_with_icon(x64, rgb)).unwrap();
    }
    std::fs::write(dir.join("noicon.exe"), crate::kernel::resources::testing::image_with(x64, &[])).unwrap();
    for n in 1..=9 {
        std::fs::write(dir.join(format!("x.zz{n}")), b"x").unwrap();
    }
    let ctx = ApiContext::default();
    let classes = format!("{}\\Software\\Classes", ctx.shared.borrow().token.hkcu().join("\\"));
    for (n, icon) in ["%1", "C:\\p1991\\b.exe,0", "C:\\p1991\\b.exe", "\"C:\\p1991\\b.exe\",0", "C:\\p1991\\b.exe,1", "C:\\p1991\\missing.exe,0", "C:\\WINDOWS\\System32\\cmd.exe,0", "C:\\p1991\\noicon.exe,0", "C:\\p1991\\c.exe,0"].into_iter().enumerate() {
        let class = format!("otw1991.{}", n + 1);
        crate::win32::registry::set_string(&format!("{classes}\\.zz{}", n + 1), "", class.as_bytes());
        crate::win32::registry::set_string(&format!("{classes}\\{class}\\DefaultIcon"), "", icon.as_bytes());
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive)
}

/// SHGetFileInfoW(path, attributes, .., flags): iIcon, hIcon and the type
/// name.
fn shell_ask(ctx: &ApiContext, memory: &mut Sparse, path: &str, attributes: u32, flags: u32) -> (u32, u64, String) {
    unicode::write_wide(memory, PATH, &unicode::ansi_to_wide(path.as_bytes()), true);
    let ptr = memory.ptr_size();
    let size = ptr + 8 + 340 * 2;
    memory.write_bytes(INFO, &vec![0xCC; size as usize]).unwrap();
    crate::win32::dispatch_with_memory(ctx, memory, "SHELL32.dll", &crate::kernel::pe::ImportName::ByName("SHGetFileInfoW".into()), &[PATH, attributes, INFO, size, flags], 0).unwrap();
    let kind = String::from_utf16_lossy(&unicode::read_wstr(memory, INFO + ptr + 8 + 520));
    (memory.read_u32(INFO + ptr).unwrap(), memory.read_ptr(INFO).unwrap(), kind)
}

/// Each file brings its icon to the system image lists as Windows'
/// shell adds them: a program its own (one image per file, the same
/// each time it is asked, one without icons the shell's 2); a kind whose
/// DefaultIcon is `%1` the file's own if it has one (else 0); a
/// DefaultIcon naming a file and group one image for each place however
/// it is spelled, a group or file that is not there too; from 50 on, in
/// the order met. 32- and 64-bit alike.
#[test]
fn files_bring_their_icons_in_windows_order() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drive) = icons_probe(x64);
        let mut replayed = 0;
        let mut lines = WINDOWS_ICONS.lines();
        while let Some(line) = lines.next() {
            let (Some(end), true) = (line.find(" attrs="), line.starts_with("real ") && line.contains(" flags=4401 ")) else { continue };
            let name = &line["real ".len()..end];
            if name.contains(' ') {
                continue;
            }
            let (image, _, kind) = shell_ask(&ctx, &mut memory, &format!("C:\\p1991\\{name}"), 0, 0x4401);
            assert_eq!(image.to_string(), field(line, "iIcon"), "x64 {x64}: {line}");
            assert_eq!(kind, field(line, "type"), "x64 {x64}: {line}");
            let count = lines.next().and_then(|l| l.rsplit(": ").next()).unwrap();
            assert_eq!((FIRST_ADDED + added_icons(&ctx).len() as u32).to_string(), count, "x64 {x64}: after {name}");
            replayed += 1;
        }
        assert_eq!(replayed, 16);
        // The large list's index is the small one's; SHGFI_ICON an icon
        // of the image; by name, the class's place, `%1` none.
        for (what, path, attributes, flags) in [("real b.exe large", "C:\\p1991\\b.exe", 0, 0x4000), ("real b.exe icon", "C:\\p1991\\b.exe", 0, 0x101), ("name y.zz2", "y.zz2", 0x80, 0x4011), ("name y.zz1", "y.zz1", 0x80, 0x4011)] {
            let line = WINDOWS_ICONS.lines().find(|l| l.starts_with(&format!("{what} "))).unwrap();
            let (image, icon, _) = shell_ask(&ctx, &mut memory, path, attributes, flags);
            assert_eq!(image.to_string(), field(line, "iIcon"), "x64 {x64}: {line}");
            assert_eq!(icon != 0, field(line, "hIcon") == "icon", "x64 {x64}: {line}");
        }
        // (The icon is the program's: its one colour.)
        let (_, icon, _) = shell_ask(&ctx, &mut memory, "C:\\p1991\\c.exe", 0, 0x100);
        let pixels = ctx.shared.borrow().gui.icons.get(&(icon as u32)).unwrap().large.pixels.clone();
        assert!(pixels.iter().all(|&p| p.map(|p| p & 0xFF_FFFF) == Some(0x22)), "x64 {x64}");
    }
}

/// DefaultIcon's spellings: `%1`, a file, a file and a group (by place
/// or -resource id), quoted or not; nothing for an empty one.
#[test]
fn default_icon_places() {
    let at = |file: &str, index| Some(IconPlace::At(file.into(), index));
    assert_eq!(icon_place("%1"), Some(IconPlace::TheFile));
    assert_eq!(icon_place("\"%1\""), Some(IconPlace::TheFile));
    assert_eq!(icon_place("C:\\a b\\x.exe"), at("C:\\a b\\x.exe", 0));
    assert_eq!(icon_place("C:\\a\\x.exe,0"), at("C:\\a\\x.exe", 0));
    assert_eq!(icon_place(" C:\\a\\x.dll , -102 "), at("C:\\a\\x.dll", -102));
    assert_eq!(icon_place("\"C:\\a,b\\x.exe\",3"), at("C:\\a,b\\x.exe", 3));
    assert_eq!(icon_place("C:\\a,b\\x.ico"), at("C:\\a,b\\x.ico", 0));
    assert_eq!(icon_place(""), None);
}
