//! SHGetFileInfo (#1920, #1921): what the shell says of a file or folder
//! (its kind's name, its image in the system image lists, its icon), as
//! file managers ask it for each row they list (WinSCP 6.7.2's panels:
//! SHGFI_SYSICONINDEX | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES, the
//! image then given to the list view through LVN_GETDISPINFO).
//!
//! What Windows answers (`scripts/windows-oracle/shfi1920.c`, run
//! 51640235765, Windows Server 2025, x86 and x64 alike; kept as
//! `testdata/shfi1920-windows.txt`):
//!
//! - With SHGFI_SYSICONINDEX the system image list (the small one with
//!   SHGFI_SMALLICON), else 1; every asked part filled in the one call.
//! - hIcon, dwAttributes and both names cleared when not asked; iIcon
//!   left as it was unless SHGFI_SYSICONINDEX or SHGFI_ICON asks it.
//! - The system image list's first images are the shell's own, at fixed
//!   places (SHGetStockIconInfo's iSysImageIndex): a file of no known
//!   kind 0, of a known kind 1, a program 2, a folder 3 (SHGFI_OPENICON
//!   too), an open folder 4, a fixed drive 8. A registered kind's own
//!   icon is added after them (OTW draws the kinds Windows registers as a
//!   known kind's, 1). The icons files bring (a program's own, a class's
//!   `DefaultIcon`) are added from 50 on as they are met, each source
//!   once, to both lists (round `icons1991`, run 51661825719: `file_image`).
//!   A program asked by attributes alone is the same image when its whole
//!   path names a file that is there (round `icons2016`, run 51679705243:
//!   `own_icon_key`); a bare or relative name, a file that is not there or
//!   has no icons gets 2.
//!   The kinds Windows registers with an icon of their own (`.dll`, `.txt`,
//!   `.bat`, `.ini`, `.chm`, ...: [`OWN_IMAGE_KINDS`]) get an image of the
//!   lists, added when first met, shared by the kinds that share an icon
//!   (round `icons2037`, run 51695739334; #2037).
//! - A file that is not there, asked from the disk, is no answer (0, the
//!   icon and the names cleared, iIcon and dwAttributes left); an empty
//!   path (not none) is the current folder, or the system's drive when
//!   asked by attributes alone (#2057); SHGFI_EXETYPE alone answers the
//!   program's type word ([`exe_type_of`]); SHGFI_ICONLOCATION the icon's
//!   place in its file, or its image's index ([`Location`]) (round
//!   `icons2037`, #2037).
//! - SHGFI_ICON without SHGFI_ATTRIBUTES (or with SHGFI_LINKOVERLAY, or an
//!   empty path by attributes: none) fills dwAttributes with 0x40000145 for
//!   a file, 0x7080014D for a folder.
//! - SHGFI_USEFILEATTRIBUTES takes the kind from the name and the
//!   attributes given (FILE_ATTRIBUTE_DIRECTORY: a folder), whatever is
//!   on disk; without it, from the file.
//! - The kind's name: "File folder" for a folder, "Local Disk" for a
//!   drive, a registered extension's class's name, "ZZQ File" for an
//!   extension nobody registered (upper case), "File" for no extension.
//!   The kinds Windows registers itself are in [`WINDOWS_KINDS`]
//!   (Microsoft's wording, kept as the values measured).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{
        crt,
        icon::{shell_icon, ShellIcon},
        unicode, ApiContext, GuestMemory,
    },
};

pub const SHGFI_SMALLICON: u32 = 0x1;
pub const SHGFI_PIDL: u32 = 0x8;
pub const SHGFI_USEFILEATTRIBUTES: u32 = 0x10;
pub const SHGFI_ICON: u32 = 0x100;
pub const SHGFI_DISPLAYNAME: u32 = 0x200;
pub const SHGFI_TYPENAME: u32 = 0x400;
pub const SHGFI_ATTRIBUTES: u32 = 0x800;
pub const SHGFI_SYSICONINDEX: u32 = 0x4000;
pub const SHGFI_ICONLOCATION: u32 = 0x1000;
pub const SHGFI_EXETYPE: u32 = 0x2000;
const SHGFI_LINKOVERLAY: u32 = 0x8000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// An image of the system image lists: one of the shell's own, or a
/// system icon (LoadIcon's IDI_*) SHGetStockIconInfo hands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemImage {
    Shell(ShellIcon),
    Idi(u32),
}

/// The system image lists' images, by index: the shell's own where
/// Windows has them (0-4, the drives 5-8), then the message boxes' icons
/// SHGetStockIconInfo serves (Inno Setup 6's setup asks SIID_ERROR's,
/// then ImageList_GetIcon of it, #1865).
pub const SYSTEM_IMAGES: [SystemImage; 13] = [
    SystemImage::Shell(ShellIcon::Document),
    SystemImage::Shell(ShellIcon::KnownDocument),
    SystemImage::Idi(32512), // IDI_APPLICATION
    SystemImage::Shell(ShellIcon::Folder),
    SystemImage::Shell(ShellIcon::OpenFolder),
    // 5-7: the removable drives (5.25" and 3.5" floppies, removable),
    // 8 a fixed one.
    SystemImage::Shell(ShellIcon::Drive),
    SystemImage::Shell(ShellIcon::Drive),
    SystemImage::Shell(ShellIcon::Drive),
    SystemImage::Shell(ShellIcon::Drive),
    SystemImage::Idi(32514), // IDI_QUESTION
    SystemImage::Idi(32515), // IDI_WARNING
    SystemImage::Idi(32516), // IDI_INFORMATION
    SystemImage::Idi(32513), // IDI_ERROR
];

/// The system image index of a file of no known kind, of a known kind, a
/// program, a folder and a fixed drive.
pub const DOCUMENT: u32 = 0;
pub const KNOWN_DOCUMENT: u32 = 1;
pub const APPLICATION: u32 = 2;
pub const FOLDER: u32 = 3;
pub const DRIVE: u32 = 8;

/// The first image the files a process asks of bring to the system image
/// lists (as on Windows: its lists hold 50 images before any).
pub const FIRST_ADDED: u32 = 50;

/// The images files brought to the system image lists (#1991), in the
/// order they came, index [`FIRST_ADDED`] on: where each came from (its
/// key) and an icon handle of it; and the sources that gave none.
#[derive(Default)]
struct AddedImages {
    added: Vec<(String, u32)>,
    none: Vec<String>,
}

/// The icons of the images files brought, in order (for a system image
/// list made after them).
pub fn added_icons(ctx: &ApiContext) -> Vec<u32> {
    ctx.shared.borrow_mut().ext.get_mut::<AddedImages>().added.iter().map(|(_, icon)| *icon).collect()
}

/// Where a class's `DefaultIcon` says its files' icon is: in the file
/// itself (`%1`), or a file's icon group (its place, or -its resource
/// id; 0 when not given), the file's name as given, unquoted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconPlace {
    TheFile,
    At(String, i32),
}

/// A `DefaultIcon` value: `%1`, `FILE`, `FILE,INDEX`, `"FILE",INDEX`.
pub fn icon_place(text: &str) -> Option<IconPlace> {
    let text = text.trim();
    let (file, index) = match text.strip_prefix('"') {
        Some(rest) => {
            let (file, after) = rest.split_once('"')?;
            let index = match after.trim().strip_prefix(',') {
                Some(index) => index.trim().parse().ok()?,
                None => 0,
            };
            (file, index)
        }
        None => match text.rsplit_once(',') {
            Some((file, index)) if index.trim().parse::<i32>().is_ok() => (file.trim(), index.trim().parse().unwrap_or(0)),
            _ => (text, 0),
        },
    };
    match file {
        "" => None,
        "%1" => Some(IconPlace::TheFile),
        _ => Some(IconPlace::At(file.to_string(), index)),
    }
}

/// The system image index of the image from `key`: the one it brought
/// before, else a new one at the end of both lists, of the icon `icon`
/// makes (None: the source has none, and is not asked again).
fn image_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: String, icon: impl FnOnce(&ApiContext, &mut dyn GuestMemory) -> Option<u32>, system_list: &dyn Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> Option<u32> {
    {
        let mut shared = ctx.shared.borrow_mut();
        let images = shared.ext.get_mut::<AddedImages>();
        if let Some(at) = images.added.iter().position(|(known, _)| *known == key) {
            return Some(FIRST_ADDED + at as u32);
        }
        if images.none.contains(&key) {
            return None;
        }
    }
    let Some(handle) = icon(ctx, memory) else {
        ctx.shared.borrow_mut().ext.get_mut::<AddedImages>().none.push(key);
        return None;
    };
    // (Both lists made first: a list made holds what came before.)
    system_list(ctx, memory, 0);
    system_list(ctx, memory, 1);
    let at = {
        let mut shared = ctx.shared.borrow_mut();
        let images = shared.ext.get_mut::<AddedImages>();
        images.added.push((key, handle));
        images.added.len() as u32 - 1
    };
    for list in crate::win32::xp_user::system_lists(ctx) {
        call(ctx, memory, "COMCTL32.dll", "ImageList_ReplaceIcon", &[list, u32::MAX, handle]);
    }
    Some(FIRST_ADDED + at)
}

/// Where a file's own icon is kept among the images, if the file brings
/// one (Windows, `shfi1920.c` round `icons2016`, run 51679705243): a file
/// that is there, and for a name asked by attributes alone (`by_name`)
/// spelled with its whole path (`C:\...`; a bare or relative name brings
/// none). One image per file whatever the spelling (case, `/`, `..`, an
/// 8.3 alias when asked from the disk); a name asked by attributes alone
/// with an 8.3 alias in its path (the runner's `RUNNER~1`) is an image of
/// its own, as the text. None: the file brings no icon of its own.
fn own_icon_key(ctx: &ApiContext, path: &[u8], by_name: bool) -> Option<String> {
    let given = path.strip_prefix(b"\\\\?\\").unwrap_or(path);
    if by_name && !(given.len() >= 3 && given[1] == b':' && given[0].is_ascii_alphabetic() && (given[2] == b'\\' || given[2] == b'/')) {
        return None;
    }
    let full = crt::full_path_name_for(ctx, path);
    if !crt::host_path_in(ctx, &full).is_some_and(|p| p.is_file()) {
        return None;
    }
    let text = String::from_utf8_lossy(&full).into_owned();
    let long = crate::win32::fileattr::convert_guest(ctx, &full, crate::win32::fileattr::Form::Long).ok()?;
    if by_name && !long.eq_ignore_ascii_case(&text) {
        return Some(format!("named:{}", text.to_lowercase()));
    }
    Some(format!("own:{}", long.to_lowercase()))
}

/// The image a file (`path`, `text` as text) brings, if it brings one
/// (Windows, `shfi1920.c` rounds `icons1991` and `icons2016`): a program
/// that is there (read from the drive, or named by its whole path) its
/// first icon group, one per file, a program without icons, or not there,
/// the shell's (2); a file whose class's `DefaultIcon` is `%1` its own
/// first icon group, else none of a known kind (0); a `DefaultIcon`
/// naming a file and group that image, one per place however it is
/// spelled (`FILE`, `FILE,0` and `"FILE",0` are one), whether the file
/// has it or not (then the document's image).
fn file_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u8], text: &str, by_name: bool, hkcu: &str, system_list: &dyn Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> Option<u32> {
    let ext = crate::win32::assoc::extension(text)?;
    let program = ext == ".exe";
    let place = if program {
        IconPlace::TheFile
    } else {
        match crate::win32::assoc::default_icon(&ext, hkcu) {
            Some(text) => icon_place(&text)?,
            // No class of the user's brings an icon: the kinds Windows
            // registers each have an image of their own.
            None => return own_kind_image(ctx, memory, &ext, system_list),
        }
    };
    let fallback = if program { APPLICATION } else { DOCUMENT };
    match place {
        IconPlace::TheFile => {
            let Some(key) = own_icon_key(ctx, path, by_name) else { return Some(fallback) };
            let path = path.to_vec();
            Some(image_from(ctx, memory, key, move |ctx, memory| crate::win32::xp_user::file_icon(ctx, memory, &path, 0), system_list).unwrap_or(fallback))
        }
        IconPlace::At(file, index) => {
            let key = format!("icon:{},{index}", file.to_lowercase());
            let made = move |ctx: &ApiContext, memory: &mut dyn GuestMemory| Some(crate::win32::xp_user::file_icon(ctx, memory, file.as_bytes(), index).unwrap_or_else(|| icon_handle(ctx, memory, SystemImage::Shell(ShellIcon::Document))));
            image_from(ctx, memory, key, made, system_list)
        }
    }
}

/// The kinds Windows registers whose icon is an image of the system lists
/// of its own, added when first met (as the images files bring are), and
/// which kinds share it: `.dll`, `.sys`, `.cpl` and `.ocx` one, `.txt` and
/// `.log`, `.bat` and `.cmd`, `.ini` and `.inf` one each (`shfi1920.c`
/// round 1920, `a.dll` 50, `a.txt` 51, `x.bat` 53, `x.ini` 54, `x.chm` 55;
/// round `icons2037`, run 51695739334, which met `x.dll` 51, `x.log` 52,
/// `x.cmd` 53, `x.cpl` and `x.ocx` as `x.dll`, `x.msi` 56, `x.png` 57; round
/// `icons2016`: the .txt as 59, after the images before it). OTW draws
/// them all as the known document's icon.
const OWN_IMAGE_KINDS: &[(&str, &str)] = &[
    (".dll", "dll"),
    (".sys", "dll"),
    (".cpl", "dll"),
    (".ocx", "dll"),
    (".txt", "txt"),
    (".log", "txt"),
    (".bat", "bat"),
    (".cmd", "bat"),
    (".ini", "ini"),
    (".inf", "ini"),
    (".chm", "chm"),
    (".msi", "msi"),
    (".png", "png"),
];

/// The image of a kind Windows gives one of its own ([`OWN_IMAGE_KINDS`]):
/// made when first asked for. None: not such a kind.
fn own_kind_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, ext: &str, system_list: &dyn Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> Option<u32> {
    let (_, family) = OWN_IMAGE_KINDS.iter().find(|(known, _)| *known == ext)?;
    image_from(ctx, memory, format!("kind:{family}"), |ctx, memory| Some(icon_handle(ctx, memory, SystemImage::Shell(ShellIcon::KnownDocument))), system_list)
}

/// A new icon handle of system image `index`: the shell's, or one a file
/// brought (a copy of it).
fn image_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> u32 {
    if let Some(&image) = SYSTEM_IMAGES.get(index as usize) {
        return icon_handle(ctx, memory, image);
    }
    let mut shared = ctx.shared.borrow_mut();
    let stored = index.checked_sub(FIRST_ADDED).and_then(|at| shared.ext.get_mut::<AddedImages>().added.get(at as usize).map(|(_, icon)| *icon));
    let icon = stored.and_then(|icon| shared.gui.icons.get(&icon).cloned()).unwrap_or_else(|| shell_icon(ShellIcon::Document));
    let handle = shared.alloc_user_handle();
    shared.gui.icons.insert(handle, icon);
    handle
}

/// The system image list index of the icon LoadIcon gives for `idi`.
pub fn system_icon_index(idi: u32) -> u32 {
    SYSTEM_IMAGES.iter().position(|&image| image == SystemImage::Idi(idi)).map_or(u32::MAX, |at| at as u32)
}

/// A new icon handle of system image `image`.
pub fn icon_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, image: SystemImage) -> u32 {
    match image {
        SystemImage::Idi(idi) => call(ctx, memory, "USER32.dll", "LoadIconW", &[0, idi]),
        SystemImage::Shell(kind) => {
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_user_handle();
            shared.gui.icons.insert(handle, shell_icon(kind));
            handle
        }
    }
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

/// The kinds of file Windows registers itself: their extension, name and
/// system image (Windows Server 2025, shfi1920.c; Microsoft's names, kept
/// as measured). A class the registry has for the extension comes first.
pub const WINDOWS_KINDS: &[(&str, &str, u32)] = &[
    (".exe", "Application", APPLICATION),
    (".com", "MS-DOS Application", APPLICATION),
    (".dll", "Application extension", KNOWN_DOCUMENT),
    (".sys", "System file", KNOWN_DOCUMENT),
    (".txt", "Text Document", KNOWN_DOCUMENT),
    (".log", "Text Document", KNOWN_DOCUMENT),
    (".bat", "Windows Batch File", KNOWN_DOCUMENT),
    (".cmd", "Windows Command Script", KNOWN_DOCUMENT),
    (".ini", "Configuration settings", KNOWN_DOCUMENT),
    (".inf", "Setup Information", KNOWN_DOCUMENT),
    (".lnk", "Shortcut", DOCUMENT),
    (".chm", "Compiled HTML Help file", KNOWN_DOCUMENT),
    (".hlp", "Help file", KNOWN_DOCUMENT),
];

/// What the shell says a file is: its kind's name and its image in the
/// system image lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    pub name: String,
    pub image: u32,
}

/// Whether `path` is a drive's root (`C:`, `C:\`).
fn is_drive_root(path: &str) -> bool {
    let bytes = path.trim_end_matches(['\\', '/']).as_bytes();
    bytes.len() == 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()
}

/// The kind of `path`, a folder when `is_dir`, for the user whose key is
/// `hkcu`: see the module's notes.
pub fn kind_of(path: &str, is_dir: bool, hkcu: &str) -> Kind {
    let kind = |name: &str, image| Kind { name: name.to_string(), image };
    if is_drive_root(path) {
        return kind("Local Disk", DRIVE);
    }
    if is_dir {
        return kind("File folder", FOLDER);
    }
    let Some(ext) = crate::win32::assoc::extension(path) else {
        return kind("File", DOCUMENT);
    };
    let windows = WINDOWS_KINDS.iter().find(|(known, ..)| *known == ext);
    if let Some(name) = crate::win32::assoc::type_name(&ext, hkcu) {
        return Kind { name, image: windows.map_or(KNOWN_DOCUMENT, |w| w.2) };
    }
    match windows {
        Some(&(_, name, image)) => kind(name, image),
        None => Kind { name: format!("{} File", ext[1..].to_uppercase()), image: DOCUMENT },
    }
}

/// The kinds Windows registers itself whose files the shell shows without
/// their extension when the user hides known kinds' extensions (Windows
/// Server 2025, `shfi1920.c names2067` and `kinds2067`, run 51703151435;
/// `.json`, `.7z` and `.pyc`, hidden there too, left out as kinds the
/// runner's own programs register). Its other kinds keep the
/// extension (`.dll`, `.sys`, `.ocx`, `.drv`, `.cpl`, `.ico`, `.js`,
/// `.cur`, `.webp`, `.hta`, `.wsf`, `.eml`, `.rtf`, `.doc`, `.csv`, `.bin`
/// and the kinds nobody registers): OTW's registry holds none of these
/// classes, so the shell goes by this list where it has no word.
const HIDDEN_KINDS: &[&str] = &[
    ".exe", ".com", ".txt", ".bat", ".cmd", ".ini", ".inf", ".log", ".png", ".jpg", ".htm", ".xml", ".zip", ".msi", ".scr", ".chm", ".hlp", ".ttf",
    ".reg", ".vbs", ".bmp", ".gif", ".jpeg", ".jpe", ".jfif", ".tif", ".tiff", ".dib", ".emf", ".wmf", ".ani", ".svg", ".wav", ".mp3", ".mid", ".midi",
    ".wma", ".wmv", ".avi", ".mp4", ".mkv", ".m4a", ".html", ".mht", ".css", ".pdf", ".ps1", ".psm1", ".cab", ".iso", ".vhd", ".msu", ".msp", ".otf",
    ".fon", ".ttc", ".theme", ".msc", ".jse", ".vbe", ".wsh", ".crt", ".cer", ".pfx", ".nfo", ".scf", ".evtx", ".cat", ".rdp", ".sct", ".xbap",
    ".appref-ms", ".application",
];

/// Windows' kinds whose class says NeverShowExt: shown without their
/// extension even when the user shows extensions (the same runs).
const NEVER_SHOWN_KINDS: &[&str] = &[".lnk", ".pif", ".url", ".website", ".diagcab", ".job", ".library-ms", ".search-ms"];

/// Where the user's Folder Options keep "Hide extensions for known file
/// types" (`HideFileExt`, 0: shown).
const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

/// Whether the user `hkcu` shows the extensions of known kinds: their
/// `HideFileExt` is 0. Any other value hides them; so does none (the
/// runner's was 1; Windows with none was not measured).
pub fn user_shows_extensions(hkcu: &str) -> bool {
    crate::win32::registry::query(&format!("{hkcu}\\{ADVANCED}"), "HideFileExt").is_some_and(|(kind, data)| kind == 4 && data.get(..4) == Some(&[0, 0, 0, 0][..]))
}

/// Whether the shell shows files of extension `ext` (`.txt`, any case)
/// with it for the user `hkcu` (#2067): the registry's word
/// ([`assoc::extension_rule`]) where it has one, else Windows' own kinds'
/// ([`HIDDEN_KINDS`], [`NEVER_SHOWN_KINDS`]); a kind of neither keeps it.
/// A known kind's is hidden unless the user shows extensions; a
/// NeverShowExt kind's never shown.
///
/// [`assoc::extension_rule`]: crate::win32::assoc::extension_rule
pub fn shows_extension(ext: &str, hkcu: &str) -> bool {
    use crate::win32::assoc::ExtensionRule;
    let ext = ext.to_ascii_lowercase();
    let windows = if NEVER_SHOWN_KINDS.contains(&ext.as_str()) {
        Some(ExtensionRule::Never)
    } else if HIDDEN_KINDS.contains(&ext.as_str()) {
        Some(ExtensionRule::Known)
    } else {
        None
    };
    let rule = match crate::win32::assoc::extension_rule(&ext, hkcu) {
        // (A class Windows has itself, named but not in OTW's registry.)
        Some(ExtensionRule::MissingClass) => windows.unwrap_or(ExtensionRule::Always),
        Some(rule) => rule,
        None => windows.unwrap_or(ExtensionRule::Always),
    };
    match rule {
        ExtensionRule::Never => false,
        ExtensionRule::Known => user_shows_extensions(hkcu),
        ExtensionRule::Always | ExtensionRule::MissingClass => true,
    }
}

/// The name the shell shows `name` (a file's or folder's name in its
/// folder) by for the user `hkcu`, in all its names that are not for
/// parsing (SHGetFileInfo's SHGFI_DISPLAYNAME; GetDisplayNameOf's
/// SHGDN_NORMAL, SHGDN_INFOLDER, SHGDN_FOREDITING and SHGDN_FORADDRESSBAR;
/// SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVE, ..._PARENTRELATIVEEDITING and
/// ..._PARENTRELATIVEFORUI): without its extension where
/// [`shows_extension`] says so (`e.exe` `e`, `a.b.txt` `a.b`, `U.TXT` `U`,
/// `a.dll` as it is). A folder's name is whole (`dir.txt`), and so is a
/// name that is only an extension (`.txt`). `shfi1920.c names2067`.
pub fn shown_name(name: &str, is_dir: bool, hkcu: &str) -> String {
    match name.rfind('.') {
        Some(dot) if !is_dir && dot > 0 && crate::win32::assoc::extension(name).is_some() && !shows_extension(&name[dot..], hkcu) => name[..dot].to_owned(),
        _ => name.to_owned(),
    }
}

/// SHGetFileInfoW/A(path, attributes, SHFILEINFO*, size, flags): see the
/// module's notes. `system_list` gives system image list `which` (0
/// large, 1 small).
pub fn get_file_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], system_list: impl Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> u32 {
    use crate::win32::GuestMemoryAt;
    let (attributes, flags) = (args[1], args[4]);
    // The path (or ID list) and the SHFILEINFO at their whole addresses:
    // a 64-bit program's may be above 4 GiB (#2375).
    let (given, info) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 2));
    let answer = |memory: &mut dyn GuestMemory| if flags & SHGFI_SYSICONINDEX != 0 { system_list(ctx, memory, flags & SHGFI_SMALLICON) } else { 1 };
    // SHGFI_PIDL: the first argument is an ID list, not a path (read as
    // one, WinSCP's drive C: was named by two CJK characters, the list's
    // bytes, #1879).
    let path = if given == 0 {
        Vec::new()
    } else if flags & SHGFI_PIDL != 0 {
        let listed = if given >= 0x10000 { crate::win32::shellfolder::pidl_path_at(memory, given) } else { None };
        listed.map(String::into_bytes).unwrap_or_default()
    } else if wide {
        crt::wide_path(&unicode::read_wstr_at(memory, given))
    } else {
        crt::read_path_at(ctx, memory, given)
    };
    let by_name = flags & SHGFI_USEFILEATTRIBUTES != 0;
    let empty_path = path.is_empty() && given != 0 && flags & SHGFI_PIDL == 0;
    // An empty path (a path, not none) is the current folder, as on
    // Windows (`icons2037`, run 51695739334: its name, its folder icon);
    // asked by attributes alone it is the system's drive, whatever the
    // attributes, with an image of its own (#2057; `rev2806.c shfi`, run
    // 52565147415, whose current folder was on drive D:).
    let nameless = empty_path && by_name;
    let path = match (nameless, empty_path) {
        (true, _) => SYSTEM_DRIVE.to_vec(),
        (_, true) => ctx.shared.borrow().current_dir.clone(),
        _ => path,
    };
    if info == 0 || path.is_empty() {
        return answer(memory);
    }
    let text = String::from_utf8_lossy(&path).into_owned();
    let host = (!by_name).then(|| crt::host_path_in(ctx, &crt::full_path_name_for(ctx, &path))).flatten();
    // SHGFI_EXETYPE alone answers the program's type word and writes
    // nothing; by name alone it is no ask at all (1, what it would
    // write cleared but iIcon and dwAttributes); with any other flag it is
    // ignored (`icons2037`). The empty path with no flag at all is as
    // with SHGFI_EXETYPE (`rev2806.c shfi`).
    let asked = flags & !SHGFI_USEFILEATTRIBUTES;
    if asked == SHGFI_EXETYPE || nameless && asked == 0 {
        if by_name {
            let _ = memory.write_ptr_at(info, 0);
            write_names(ctx, memory, info, wide, Vec::new(), Vec::new());
            return 1;
        }
        return host.filter(|p| p.is_file()).map_or(0, |p| exe_type(&p, &text));
    }
    let is_dir = if by_name { attributes & FILE_ATTRIBUTE_DIRECTORY != 0 } else { host.as_ref().is_some_and(|p| p.is_dir()) };
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    // A file that is not there (asked from the disk) is no answer: 0, the
    // icon and names cleared, iIcon and dwAttributes left (`icons2016`,
    // `icons2037`: whatever is asked).
    let missing = !by_name && flags & SHGFI_PIDL == 0 && host.as_ref().is_some_and(|p| !p.exists());
    let location = (flags & SHGFI_ICONLOCATION != 0 && flags & (SHGFI_SYSICONINDEX | SHGFI_ICON) == 0).then(|| match nameless {
        true => Location::SystemDrive,
        false => icon_location(ctx, memory, &text, is_dir, &hkcu, host.as_deref(), by_name, &system_list),
    });
    if missing || location == Some(Location::Fails) {
        let _ = memory.write_ptr_at(info, 0);
        write_names(ctx, memory, info, wide, Vec::new(), Vec::new());
        return 0;
    }
    let mut kind = kind_of(&text, is_dir, &hkcu);
    // (A program's own icon, a class's DefaultIcon, #1991; an empty path
    // asked by attributes alone, #2057.)
    if flags & (SHGFI_SYSICONINDEX | SHGFI_ICON) != 0 {
        let added = if nameless {
            image_from(ctx, memory, "system drive".into(), |ctx, memory| Some(icon_handle(ctx, memory, SystemImage::Shell(ShellIcon::Drive))), &system_list)
        } else if !is_dir && !is_drive_root(&text) {
            file_image(ctx, memory, &path, &text, by_name, &hkcu, &system_list)
        } else {
            None
        };
        if let Some(image) = added {
            kind.image = image;
        }
    }
    // SHFILEINFO: hIcon (pointer-sized), iIcon, dwAttributes, then
    // szDisplayName[260] and szTypeName[80].
    let ptr = u64::from(memory.ptr_size());
    let icon = if flags & SHGFI_ICON != 0 { image_icon(ctx, memory, kind.image) } else { 0 };
    let _ = memory.write_ptr_at(info, u64::from(icon));
    if flags & (SHGFI_SYSICONINDEX | SHGFI_ICON) != 0 {
        let _ = memory.write_u32_at(info + ptr, kind.image);
    }
    // SHGFI_ICONLOCATION: where the icon is (iIcon; a folder's file in
    // the display name), when no image is asked for.
    let mut location_file = Vec::new();
    match location {
        Some(Location::Index(index)) => {
            let _ = memory.write_u32_at(info + ptr, index as u32);
        }
        Some(place @ (Location::Folder | Location::SystemDrive)) => {
            let icon = if place == Location::Folder { -3i32 } else { -36 };
            let _ = memory.write_u32_at(info + ptr, icon as u32);
            location_file = crt::path_out(ctx, memory, FOLDER_ICON_FILE.as_bytes());
        }
        _ => {}
    }
    // (SHGFI_ATTRIBUTES: the SFGAO_ flags Windows gave a folder and a
    // file of the probe's.)
    // (SHGFI_ICON alone gave a part of them, a folder's 0x7080014D and a
    // file's 0x40000145, and none with SHGFI_LINKOVERLAY or an empty path
    // by attributes, #2016, #2057.)
    let sfgao = match (flags & SHGFI_ATTRIBUTES != 0, flags & SHGFI_ICON != 0 && flags & SHGFI_LINKOVERLAY == 0 && !nameless, is_dir) {
        (true, ..) if nameless => 0xF080_015D,
        // (A folder with a folder in it has one more flag, SFGAO_HASSUBFOLDER:
        // the probe's folder with `sub` in it 0xF080017F, `sub` 0x7080017F.)
        (true, _, true) if !by_name && host.as_ref().is_some_and(|p| std::fs::read_dir(p).is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.path().is_dir())))) => 0xF080_017F,
        (true, _, true) => 0x7080_017F,
        (true, _, false) => 0x4040_0177,
        (false, true, true) => 0x7080_014D,
        (false, true, false) => 0x4000_0145,
        (false, false, _) => 0,
    };
    let _ = memory.write_u32_at(info + ptr + 4, sfgao);
    let display = if flags & SHGFI_DISPLAYNAME != 0 { crate::win32::shellfolder::display_name(&text, is_dir, &hkcu).into_bytes() } else { location_file };
    let type_name = if flags & SHGFI_TYPENAME != 0 { kind.name.into_bytes() } else { Vec::new() };
    write_names(ctx, memory, info, wide, display, type_name);
    answer(memory)
}

/// szDisplayName and szTypeName of the SHFILEINFO at `info`: the name
/// whole to a W caller, in the code page to an A one (the type's ASCII).
fn write_names(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64, wide: bool, display: Vec<u8>, type_name: Vec<u8>) {
    let names_at = info + u64::from(memory.ptr_size()) + 8;
    let type_at = names_at + 260 * if wide { 2 } else { 1 };
    for (index, (va, text, room)) in [(names_at, display, 260usize), (type_at, type_name, 80)].into_iter().enumerate() {
        if wide {
            let units = crt::path_wide(&text);
            unicode::write_wide_at(memory, va, &units[..units.len().min(room - 1)], true);
        } else {
            let text = if index == 0 { crt::path_out(ctx, memory, &text) } else { text };
            let _ = memory.write_bytes_at(va, &[&text[..text.len().min(room - 1)], b"\0"].concat());
        }
    }
}

/// The file a folder's icon is in (SHGFI_ICONLOCATION of a folder gives
/// it with index -3, `icons2037`).
const FOLDER_ICON_FILE: &str = "C:\\Windows\\system32\\imageres.dll";

/// The drive Windows is on: what an empty path asked by attributes is.
const SYSTEM_DRIVE: &[u8] = b"C:\\";

/// What SHGFI_ICONLOCATION says (`shfi1920.c icons2037`, run
/// 51695739334, x86 and x64 the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Location {
    /// iIcon: the icon's place in its file (a program's own, a class's
    /// `%1`: 0; its `FILE,N`: N), or the image's index in the system lists
    /// of a kind Windows keeps its icon in the shell's; the display name
    /// stays empty.
    Index(i32),
    /// A folder: -3 and imageres.dll in the display name.
    Folder,
    /// The system's drive, as the empty path names it: -36 there.
    SystemDrive,
    /// 1, iIcon left as it was (`.lnk`, `.pif`).
    Untouched,
    /// 0 (a DLL that is a program image).
    Fails,
}

/// See [`Location`]: the answer for `text` (a folder when `is_dir`).
fn icon_location(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str, is_dir: bool, hkcu: &str, host: Option<&std::path::Path>, by_name: bool, system_list: &dyn Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> Location {
    if is_drive_root(text) {
        return Location::Index(DRIVE as i32);
    }
    if is_dir {
        return Location::Folder;
    }
    let Some(ext) = crate::win32::assoc::extension(text) else { return Location::Index(0) };
    match ext.as_str() {
        ".exe" => return Location::Index(0),
        ".lnk" | ".pif" => return Location::Untouched,
        // (The shell's own help icon, a place below the images files add.)
        ".hlp" => return Location::Index(23),
        ".com" => return Location::Index(APPLICATION as i32),
        // A DLL that is a program image has no icon place (a file of
        // other contents has its kind's).
        ".dll" if !by_name && host.is_some_and(|p| std::fs::read(p).is_ok_and(|bytes| bytes.starts_with(b"MZ"))) => return Location::Fails,
        _ => {}
    }
    match crate::win32::assoc::default_icon(&ext, hkcu) {
        Some(class) => match icon_place(&class) {
            Some(IconPlace::At(_, index)) => Location::Index(index),
            _ => Location::Index(0),
        },
        None => Location::Index(own_kind_image(ctx, memory, &ext, system_list).unwrap_or(0) as i32),
    }
}

const MZ: u32 = 0x5A4D;
const PE: u32 = 0x4550;
const NE: u32 = 0x454E;

/// SHGFI_EXETYPE of a file named `text` whose first bytes are `head`
/// (`icons2037`: x86 and x64 the same): `.com` always MZ, `.bat` and `.cmd`
/// a console PE, `.exe` by its header (a file with no `MZ`: 0; a PE the
/// 'PE' with the subsystem version in the high word when it is a Windows
/// program (subsystem 2) and 0 for the rest; an NE for Windows (target 2)
/// with its expected version, if it names one, 'NE' and that; any other
/// MZ); the rest of the files 0.
pub fn exe_type_of(ext: &str, head: &[u8]) -> u32 {
    let word = |at: usize| head.get(at..at + 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    match ext {
        ".com" => MZ,
        ".bat" | ".cmd" => PE,
        ".exe" if head.starts_with(b"MZ") => {
            let at = head.get(0x3C..0x40).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
            match head.get(at..at + 2) {
                Some(b"PE") if head.get(at + 2..at + 4) == Some(&[0, 0]) => {
                    let optional = at + 24;
                    match (word(optional + 68), word(optional + 48), word(optional + 50)) {
                        (Some(2), Some(major), Some(minor)) => PE | (major << 8 | minor) << 16,
                        _ => PE,
                    }
                }
                Some(b"NE") => match (head.get(at + 0x36), word(at + 0x3E)) {
                    (Some(2), Some(version)) if version != 0 => NE | version << 16,
                    _ => MZ,
                },
                _ => MZ,
            }
        }
        _ => 0,
    }
}

/// [`exe_type_of`] of the file at `host` named `text`.
fn exe_type(host: &std::path::Path, text: &str) -> u32 {
    let ext = crate::win32::assoc::extension(text).unwrap_or_default();
    // (The header is in the first 64 KiB of any program that has one.)
    let head = std::fs::File::open(host).ok().and_then(|file| {
        use std::io::Read;
        let mut head = Vec::new();
        file.take(0x1_0000).read_to_end(&mut head).ok().map(|_| head)
    });
    exe_type_of(&ext, &head.unwrap_or_default())
}

#[cfg(test)]
#[path = "shfileinfo_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "shfileinfo_2037_tests.rs"]
mod location_tests;
#[cfg(test)]
#[path = "shfileinfo_2067_tests.rs"]
mod name_tests;
