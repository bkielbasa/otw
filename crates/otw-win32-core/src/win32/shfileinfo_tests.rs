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
pub(super) fn field<'a>(line: &'a str, key: &str) -> &'a str {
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
    let _drive = crate::win32::crt::TestDir::drive("shfi1920kinds");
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

/// Classes written to the test process's shared drive C: (such as
/// `prepare_drive`'s `inifile` or another test's `.dll`, #3015, #3072) do
/// not change what the Windows-kind tests read: each takes a drive of its
/// own.
#[test]
fn shared_drive_classes_do_not_bleed_into_windows_kind_tests() {
    const CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for key in [".ini", "inifile", ".dll", "otw3072.dll"] {
                crate::win32::registry::delete_key(&format!("{CLASSES}\\{key}"));
            }
        }
    }
    let _cleanup = Cleanup;
    crate::win32::registry::set_string(&format!("{CLASSES}\\.ini"), "", b"inifile");
    crate::win32::registry::set_string(&format!("{CLASSES}\\inifile"), "", b"Configuration Settings");
    crate::win32::registry::set_string(&format!("{CLASSES}\\.dll"), "", b"otw3072.dll");
    crate::win32::registry::set_string(&format!("{CLASSES}\\otw3072.dll"), "", b"Wrong kind");
    crate::win32::registry::set_string(&format!("{CLASSES}\\otw3072.dll"), "NeverShowExt", b"");

    kinds_are_named_and_imaged_as_windows_does();
    winscps_panel_rows();
    one_call_answers_the_list_the_image_and_the_kind();
    super::name_tests::round_1920s_display_names();
}

/// WinSCP's panels name a folder "File folder" and a .dll "Application
/// extension", not "File" and "File DLL" (#1921): the attributes say
/// which is a folder, whatever the name.
#[test]
fn winscps_panel_rows() {
    let _drive = crate::win32::crt::TestDir::drive("shfi1920rows");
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
    // other tests run on after it. A drive C: of its own: the registry
    // is the drive's, and one a run before used still held what this test
    // set then, #2177.)
    let _drive = crate::win32::crt::TestDir::drive("shfi1920kind");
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
    let _drive = crate::win32::crt::TestDir::drive("shfi1920call");
    for ptr in [4, 8] {
        for wide in [true, false] {
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\Extensions", 0x90, 0x4410);
            assert_eq!((answer, info), (LARGE, (0, FOLDER, 0, String::new(), "File folder".into())), "{ptr} {wide}");
            let (answer, info) = ask(ptr, wide, "C:\\My Documents\\a.dll", 0x80, 0x4411);
            // (A kind Windows registers has an image of its own, the first
            // added: 50.)
            assert_eq!((answer, info), (SMALL, (0, FIRST_ADDED, 0, String::new(), "Application extension".into())));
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

/// SHGFI_ICON: an icon of the kind's image, its index too; no path at all
/// answers the list and writes nothing (Windows: SHGetFileInfo(NULL, 0,
/// .., SHGFI_SYSICONINDEX) is how a program gets the list); an empty one
/// is the current folder (#2037).
#[test]
fn an_icon_of_the_kind_and_the_list_for_no_path() {
    let _drive = crate::win32::crt::TestDir::drive("shfi1920icon");
    let (answer, (icon, image, ..)) = ask(4, true, "C:\\x\\Extensions", 0x10, 0x10 | 0x100 | 0x1);
    assert_eq!((answer, image), (1, FOLDER));
    assert_ne!(icon, 0);
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    memory.write_bytes(INFO, &[0xCC; 700]).unwrap();
    let lists = |_: &ApiContext, _: &mut dyn GuestMemory, which: u32| if which == 1 { SMALL } else { LARGE };
    let answer = get_file_info(&ctx, &mut memory, true, &[0, 0, INFO, 700, 0x4001], lists);
    assert_eq!((answer, memory.read_u64(INFO).unwrap(), memory.read_u32(INFO + 8).unwrap(), memory.read_u32(INFO + 12).unwrap()), (SMALL, 0xCCCC_CCCC_CCCC_CCCC, 0xCCCC_CCCC, 0xCCCC_CCCC));
}

/// What Windows printed for the icons files bring (`shfi1920.c
/// icons1991`, run 51661825719; x86 and x64 the same).
const WINDOWS_ICONS: &str = include_str!("testdata/shfi1991-windows.txt");

/// A program file with one icon group: a 32-pixel image of one colour.
pub(super) fn program_with_icon(is64: bool, rgb: u32) -> Vec<u8> {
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
    // (Windows' probe ran in the runner's temporary folder, whose path has
    // an 8.3 alias: `C:\RUNNER~1`.)
    let dir = drive.join("runneradmin").join("p1991");
    std::fs::create_dir_all(&dir).unwrap();
    let system = drive.join("WINDOWS").join("System32");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("cmd.exe"), program_with_icon(x64, 0x55)).unwrap();
    for (name, rgb) in [("b.exe", 0x11), ("c.exe", 0x22), ("B2.EXE", 0x33), ("d.zz1", 0x44)] {
        std::fs::write(dir.join(name), program_with_icon(x64, rgb)).unwrap();
    }
    std::fs::write(dir.join("noicon.exe"), crate::kernel::resources::testing::image_with(x64, &[])).unwrap();
    for n in 1..=9 {
        std::fs::write(dir.join(format!("x.zz{n}")), b"x").unwrap();
    }
    let ctx = ApiContext::default();
    let classes = format!("{}\\Software\\Classes", ctx.shared.borrow().token.hkcu().join("\\"));
    for (n, icon) in ["%1", "C:\\runneradmin\\p1991\\b.exe,0", "C:\\runneradmin\\p1991\\b.exe", "\"C:\\runneradmin\\p1991\\b.exe\",0", "C:\\runneradmin\\p1991\\b.exe,1", "C:\\runneradmin\\p1991\\missing.exe,0", "C:\\WINDOWS\\System32\\cmd.exe,0", "C:\\runneradmin\\p1991\\noicon.exe,0", "C:\\runneradmin\\p1991\\c.exe,0"].into_iter().enumerate() {
        let class = format!("otw1991.{}", n + 1);
        crate::win32::registry::set_string(&format!("{classes}\\.zz{}", n + 1), "", class.as_bytes());
        crate::win32::registry::set_string(&format!("{classes}\\{class}\\DefaultIcon"), "", icon.as_bytes());
    }
    save_registry(&drive);
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive)
}

/// Save the registry of a test's drive now, as it is saved anyway when
/// tests beside this one use enough drives for it to be let go
/// (`registry::take_registry`), and check that its folder, `WINDOWS`, is the
/// one the test made: with a `Windows` of the test's beside it on a host
/// whose names have case, `C:\Windows` was whichever the host listed first,
/// and cmd.exe was not there now and then (#2248).
fn save_registry(drive: &std::path::Path) {
    crate::win32::registry::flush();
    let names = std::fs::read_dir(drive).unwrap().map(|entry| entry.unwrap().file_name());
    let windows: Vec<_> = names.filter(|name| name.eq_ignore_ascii_case("windows")).collect();
    assert_eq!(windows, ["WINDOWS"]);
}

/// SHGetFileInfoW(path, attributes, .., flags): iIcon, hIcon and the type
/// name.
fn shell_ask(ctx: &ApiContext, memory: &mut Sparse, path: &str, attributes: u32, flags: u32) -> (u32, u64, String) {
    let (image, _, icon, kind) = shell_info(ctx, memory, path, attributes, flags);
    (image, icon, kind)
}

/// [`shell_ask`] with the SHFILEINFO's dwAttributes: iIcon, dwAttributes,
/// hIcon and the type name.
fn shell_info(ctx: &ApiContext, memory: &mut Sparse, path: &str, attributes: u32, flags: u32) -> (u32, u32, u64, String) {
    let (_, image, got, icon, _, kind) = shell_full(ctx, memory, path, attributes, flags);
    (image, got, icon, kind)
}

/// [`shell_info`] with the call's return value and the display name
/// first: return, iIcon, dwAttributes, hIcon, display name, type name
/// (the SHFILEINFO filled with 0xCC first: what is untouched shows).
pub(super) fn shell_full(ctx: &ApiContext, memory: &mut Sparse, path: &str, attributes: u32, flags: u32) -> (u32, u32, u32, u64, String, String) {
    unicode::write_wide(memory, PATH, &unicode::ansi_to_wide(path.as_bytes()), true);
    let ptr = memory.ptr_size();
    let size = ptr + 8 + 340 * 2;
    memory.write_bytes(INFO, &vec![0xCC; size as usize]).unwrap();
    let ret = crate::win32::dispatch_with_memory(ctx, memory, "SHELL32.dll", &crate::kernel::pe::ImportName::ByName("SHGetFileInfoW".into()), &[PATH, attributes, INFO, size, flags], 0).unwrap().value;
    let display = String::from_utf16_lossy(&unicode::read_wstr(memory, INFO + ptr + 8));
    let kind = String::from_utf16_lossy(&unicode::read_wstr(memory, INFO + ptr + 8 + 520));
    (ret, memory.read_u32(INFO + ptr).unwrap(), memory.read_u32(INFO + ptr + 4).unwrap(), memory.read_ptr(INFO).unwrap(), display, kind)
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
            let (image, _, kind) = shell_ask(&ctx, &mut memory, &format!("C:\\runneradmin\\p1991\\{name}"), 0, 0x4401);
            assert_eq!(image.to_string(), field(line, "iIcon"), "x64 {x64}: {line}");
            assert_eq!(kind, field(line, "type"), "x64 {x64}: {line}");
            let count = lines.next().and_then(|l| l.rsplit(": ").next()).unwrap();
            assert_eq!((FIRST_ADDED + added_icons(&ctx).len() as u32).to_string(), count, "x64 {x64}: after {name}");
            replayed += 1;
        }
        assert_eq!(replayed, 16);
        // The large list's index is the small one's; SHGFI_ICON an icon
        // of the image and a part of dwAttributes; by name, the class's
        // place, `%1` none; a program by name with the 8.3 alias in its
        // path an image of its own (the runner's temporary folder's, as
        // the probe ran), and another program's own icon one more.
        let b = "C:\\runneradmin\\p1991\\b.exe";
        for (what, path, attributes, flags) in [
            ("real b.exe large", b, 0, 0x4000),
            ("real b.exe icon", b, 0, 0x101),
            ("attrs b.exe", "C:\\RUNNER~1\\p1991\\b.exe", 0x80, 0x4011),
            ("name y.zz2", "y.zz2", 0x80, 0x4011),
            ("name y.zz1", "y.zz1", 0x80, 0x4011),
            ("real system cmd.exe", "C:\\Windows\\System32\\cmd.exe", 0, 0x4001),
        ] {
            let line = WINDOWS_ICONS.lines().find(|l| l.starts_with(&format!("{what} "))).unwrap();
            let (image, got, icon, _) = shell_info(&ctx, &mut memory, path, attributes, flags);
            assert_eq!(image.to_string(), field(line, "iIcon"), "x64 {x64}: {line}");
            assert_eq!(format!("{got:08x}"), field(line, "dwAttributes"), "x64 {x64}: {line}");
            assert_eq!(icon != 0, field(line, "hIcon") == "icon", "x64 {x64}: {line}");
        }
        let count = WINDOWS_ICONS.lines().find(|l| l.starts_with("  count after all")).and_then(|l| l.rsplit(": ").next()).unwrap();
        assert_eq!((FIRST_ADDED + added_icons(&ctx).len() as u32).to_string(), count, "x64 {x64}");
        // (The icon is the program's: its one colour.)
        let (_, icon, _) = shell_ask(&ctx, &mut memory, "C:\\runneradmin\\p1991\\c.exe", 0, 0x100);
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

/// What Windows printed for the images a program asked by attributes
/// alone gets and for dwAttributes (`shfi1920.c icons2016`, run
/// 51679705243; x86 and x64 the same).
const WINDOWS_2016: &str = include_str!("testdata/shfi2016-windows.txt");

/// A program image of the console subsystem (the probe's cmd.exe copies).
pub(super) fn console(image: Vec<u8>) -> Vec<u8> {
    with_subsystem(image, 3, (0, 0))
}

/// A program image with its subsystem and its subsystem version (the
/// fields of the optional header, `e_lfanew + 24 + 68` and `+ 48`).
pub(super) fn with_subsystem(mut image: Vec<u8>, subsystem: u16, version: (u16, u16)) -> Vec<u8> {
    let optional = u32::from_le_bytes(image[0x3C..0x40].try_into().unwrap()) as usize + 24;
    image[optional + 68..optional + 70].copy_from_slice(&subsystem.to_le_bytes());
    image[optional + 48..optional + 50].copy_from_slice(&version.0.to_le_bytes());
    image[optional + 50..optional + 52].copy_from_slice(&version.1.to_le_bytes());
    image
}

/// The probe's folder as Windows' ran: in a folder with an 8.3 alias
/// (`RUNNER~1`), copies of a program with an icon, one without, a text
/// file, a folder, and the kind `.zz1` whose DefaultIcon is `%1`.
fn probe_2016(x64: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "shfi2016w" } else { "shfi2016n" });
    let dir = drive.join("runneradmin").join("p2016");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let system = drive.join("WINDOWS").join("System32");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("cmd.exe"), console(program_with_icon(x64, 0x55))).unwrap();
    for (n, name) in ["e.exe", "f.exe", "g.exe", "h.exe", "i.exe", "j.exe", "k.exe", "l.exe", "m.exe", "d.zz1"].into_iter().enumerate() {
        std::fs::write(dir.join(name), console(program_with_icon(x64, 0x10 + n as u32))).unwrap();
    }
    std::fs::write(dir.join("noicon.exe"), console(crate::kernel::resources::testing::image_with(x64, &[]))).unwrap();
    std::fs::write(dir.join("x.txt"), b"x").unwrap();
    let ctx = ApiContext::default();
    let classes = format!("{}\\Software\\Classes", ctx.shared.borrow().token.hkcu().join("\\"));
    crate::win32::registry::set_string(&format!("{classes}\\.zz1"), "", b"otw2016.one");
    crate::win32::registry::set_string(&format!("{classes}\\otw2016.one\\DefaultIcon"), "", b"%1");
    save_registry(&drive);
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive)
}

/// A program is one image per file however its path is spelled, by name
/// or from the drive (case, `/`, `..`, the 8.3 alias when read from the
/// drive), but named by attributes alone with an 8.3 alias in its path it
/// is an image of its own; a program that is not there, has no icons or is
/// named without its whole path is the shell's 2; and SHGFI_ICON fills
/// the part of dwAttributes Windows gave. 32- and 64-bit alike.
#[test]
fn a_program_asked_by_name_is_its_files_image_and_icon_fills_attributes() {
    // The probe's names for the folder: as the temporary folder's 8.3 alias
    // (most asks) and as spelled on the drive.
    let (short, long) = ("C:\\RUNNER~1\\p2016", "C:\\runneradmin\\p2016");
    for x64 in [false, true] {
        let (ctx, mut memory, _drive) = probe_2016(x64);
        let mut replayed = 0;
        let mut lines = WINDOWS_2016.lines().peekable();
        while let Some(line) = lines.next() {
            if !line.contains(" attrs=") {
                continue;
            }
            let label = line.split(" attrs=").next().unwrap();
            let (attributes, flags) = (u32::from_str_radix(field(line, "attrs"), 16).unwrap_or(0), u32::from_str_radix(field(line, "flags"), 16).unwrap_or(0));
            let in_short = |name: &str| format!("{short}\\{name}");
            let in_long = |name: &str| format!("{long}\\{name}");
            let path = match label {
                "attrs e.exe first" | "attrs e.exe again" | "attrs e.exe after real" | "real e.exe" => in_short("e.exe"),
                "real f.exe" | "attrs f.exe after real" => in_short("f.exe"),
                "attrs g.exe zero" | "attrs g.exe archive" => in_short("g.exe"),
                "attrs h.exe no type" | "attrs h.exe large" => in_short("h.exe"),
                "attrs i.exe icon" => in_short("i.exe"),
                "attrs noicon.exe" => in_short("noicon.exe"),
                "attrs missing.exe" => in_short("missing.exe"),
                "attrs missing dir" => "C:\\otw-no-dir-2016\\z.exe".into(),
                "attrs bare e.exe" => "e.exe".into(),
                "attrs bare cmd.exe" => "cmd.exe".into(),
                // (The probe's folder is the current one from here on.)
                "attrs bare j.exe in its folder" => {
                    ctx.shared.borrow_mut().current_dir = long.as_bytes().to_vec();
                    "j.exe".into()
                }
                "attrs relative sub" => ".\\j.exe".into(),
                "attrs system cmd.exe" | "real system cmd.exe" => "C:\\Windows\\System32\\cmd.exe".into(),
                "attrs d.zz1" => in_short("d.zz1"),
                "attrs x.txt" => in_short("x.txt"),
                "attrs folder" => in_short("sub"),
                "spell k.exe attrs short" | "spell k.exe real short" => in_short("k.exe"),
                "spell k.exe attrs long" | "spell k.exe real long" => in_long("k.exe"),
                "spell k.exe attrs upper" => in_long("K.EXE"),
                "spell k.exe attrs dotdot" => format!("{long}\\sub\\..\\k.exe"),
                "spell k.exe attrs slash" => format!("{long}/k.exe"),
                "spell l.exe real upper" => in_long("L.EXE"),
                "spell l.exe real long" | "spell l.exe attrs long" => in_long("l.exe"),
                "spell l.exe real short" => in_short("l.exe"),
                "spell m.exe icon attrs long" | "spell m.exe attrs long" => in_long("m.exe"),
                // The flags' lines (the files of the first part).
                "flags icon txt" | "flags icon txt by name" => in_short("x.txt"),
                "flags icon folder" | "flags icon folder by name" | "flags openicon" | "flags icon+attributes folder" | "flags linkoverlay folder" => in_short("sub"),
                "flags icon missing" => in_short("missing.exe"),
                "flags icon noicon" => in_short("noicon.exe"),
                "flags icon zz1" => in_short("d.zz1"),
                "flags icon unknown ext" => in_short("x.zzq"),
                // (The empty path is the current folder: the probe's.)
                "flags icon empty" => String::new(),
                other if other.starts_with("flags ") => in_short("e.exe"),
                _ => continue,
            };
            let (ret, image, got, icon, display, kind) = shell_full(&ctx, &mut memory, &path, attributes, flags);
            // (The return value: 0, 1, a program's type word, or the list.)
            match field(line, "ret") {
                "small-list" | "large-list" => assert_ne!(ret, 1, "x64 {x64}: {line}"),
                windows => assert_eq!(ret, windows.parse::<u32>().unwrap(), "x64 {x64}: {line}"),
            }
            match field(line, "iIcon").parse::<i32>().unwrap() {
                -858993460 => assert_eq!(image, 0xCCCC_CCCC, "x64 {x64}: {line}"),
                windows => assert_eq!(image as i32, windows, "x64 {x64}: {line}"),
            }
            assert_eq!(format!("{got:08x}"), field(line, "dwAttributes"), "x64 {x64}: {line}");
            match field(line, "hIcon") {
                "untouched" => assert_eq!(icon, if x64 { 0xCCCC_CCCC_CCCC_CCCC } else { 0xCCCC_CCCC }, "x64 {x64}: {line}"),
                windows => assert_eq!(icon != 0, windows == "icon", "x64 {x64}: {line}"),
            }
            if !line.contains(" display=untouched") {
                // (The display name as Windows hides extensions, #2067.)
                assert_eq!(display, field(line, "display"), "x64 {x64}: {line}");
                assert_eq!(kind, field(line, "type"), "x64 {x64}: {line}");
            }
            if let Some(count) = lines.peek().filter(|l| l.starts_with("  count after")).and_then(|l| l.rsplit(": ").next()) {
                let count: u32 = count.parse().unwrap();
                assert_eq!(FIRST_ADDED + added_icons(&ctx).len() as u32, count, "x64 {x64}: after {line}");
            }
            replayed += 1;
        }
        assert_eq!(replayed, 65, "every line replayed");
    }
}
