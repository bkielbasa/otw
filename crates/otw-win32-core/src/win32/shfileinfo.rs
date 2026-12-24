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
//! - SHGFI_ICON without SHGFI_ATTRIBUTES (or with SHGFI_LINKOVERLAY: none)
//!   fills dwAttributes with 0x40000145 for a file, 0x7080014D for a folder.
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
    let place = if program { IconPlace::TheFile } else { icon_place(&crate::win32::assoc::default_icon(&ext, hkcu)?)? };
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

/// SHGetFileInfoW/A(path, attributes, SHFILEINFO*, size, flags): see the
/// module's notes. `system_list` gives system image list `which` (0
/// large, 1 small).
pub fn get_file_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], system_list: impl Fn(&ApiContext, &mut dyn GuestMemory, u32) -> u32) -> u32 {
    let (attributes, info, flags) = (args[1], args[2], args[4]);
    let answer = |memory: &mut dyn GuestMemory| if flags & SHGFI_SYSICONINDEX != 0 { system_list(ctx, memory, flags & SHGFI_SMALLICON) } else { 1 };
    // SHGFI_PIDL: the first argument is an ID list, not a path (read as
    // one, WinSCP's drive C: was named by two CJK characters, the list's
    // bytes, #1879).
    let path = if args[0] == 0 {
        Vec::new()
    } else if flags & SHGFI_PIDL != 0 {
        let listed = if args[0] >= 0x10000 { crate::win32::shellfolder::pidl_path(memory, args[0]) } else { None };
        listed.map(String::into_bytes).unwrap_or_default()
    } else if wide {
        crt::wide_path(&unicode::read_wstr(memory, args[0]))
    } else {
        crt::read_path(ctx, memory, args[0])
    };
    if info == 0 || path.is_empty() {
        return answer(memory);
    }
    let text = String::from_utf8_lossy(&path).into_owned();
    let is_dir = if flags & SHGFI_USEFILEATTRIBUTES != 0 { attributes & FILE_ATTRIBUTE_DIRECTORY != 0 } else { crt::host_path_in(ctx, &path).is_some_and(|p| p.is_dir()) };
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let mut kind = kind_of(&text, is_dir, &hkcu);
    // (A program's own icon, a class's DefaultIcon, #1991.)
    if flags & (SHGFI_SYSICONINDEX | SHGFI_ICON) != 0 && !is_dir && !is_drive_root(&text) {
        if let Some(image) = file_image(ctx, memory, &path, &text, flags & SHGFI_USEFILEATTRIBUTES != 0, &hkcu, &system_list) {
            kind.image = image;
        }
    }
    // SHFILEINFO: hIcon (pointer-sized), iIcon, dwAttributes, then
    // szDisplayName[260] and szTypeName[80].
    let ptr = memory.ptr_size();
    let char_size = if wide { 2 } else { 1 };
    let names_at = info + ptr + 8;
    let type_at = names_at + 260 * char_size;
    let icon = if flags & SHGFI_ICON != 0 { image_icon(ctx, memory, kind.image) } else { 0 };
    let _ = memory.write_ptr(info, u64::from(icon));
    if flags & (SHGFI_SYSICONINDEX | SHGFI_ICON) != 0 {
        let _ = memory.write_u32(info + ptr, kind.image);
    }
    // (SHGFI_ATTRIBUTES: the SFGAO_ flags Windows gave a folder and a
    // file of the probe's.)
    // (SHGFI_ICON alone gave a part of them, a folder's 0x7080014D and a
    // file's 0x40000145, and none with SHGFI_LINKOVERLAY, #2016.)
    let sfgao = match (flags & SHGFI_ATTRIBUTES != 0, flags & SHGFI_ICON != 0 && flags & SHGFI_LINKOVERLAY == 0, is_dir) {
        (true, _, true) => 0x7080_017F,
        (true, _, false) => 0x4040_0177,
        (false, true, true) => 0x7080_014D,
        (false, true, false) => 0x4000_0145,
        (false, false, _) => 0,
    };
    let _ = memory.write_u32(info + ptr + 4, sfgao);
    let display = if flags & SHGFI_DISPLAYNAME != 0 { crate::win32::shellfolder::display_name(&text).into_bytes() } else { Vec::new() };
    let type_name = if flags & SHGFI_TYPENAME != 0 { kind.name.into_bytes() } else { Vec::new() };
    for (index, (va, text, room)) in [(names_at, display, 260usize), (type_at, type_name, 80)].into_iter().enumerate() {
        // (The name whole to a W caller, in the code page to an A one.)
        if wide {
            let units = crt::path_wide(&text);
            unicode::write_wide(memory, va, &units[..units.len().min(room - 1)], true);
        } else {
            let text = if index == 0 { crt::path_out(ctx, memory, &text) } else { text };
            let _ = memory.write_bytes(va, &[&text[..text.len().min(room - 1)], b"\0"].concat());
        }
    }
    answer(memory)
}

#[cfg(test)]
#[path = "shfileinfo_tests.rs"]
mod tests;
