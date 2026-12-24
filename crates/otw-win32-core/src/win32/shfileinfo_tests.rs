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
