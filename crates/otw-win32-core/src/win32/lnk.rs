//! Windows shell links (`.LNK`), in the Win95 binary format: a
//! `ShellLinkHeader`, a `LinkInfo` naming the local target path, and ANSI
//! string data (description, working directory, arguments, icon location).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const HEADER_SIZE: u32 = 0x4C;
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46,
];
const HAS_ID_LIST: u32 = 0x01;
const HAS_LINK_INFO: u32 = 0x02;
const HAS_NAME: u32 = 0x04;
const HAS_RELATIVE_PATH: u32 = 0x08;
const HAS_WORKING_DIR: u32 = 0x10;
const HAS_ARGUMENTS: u32 = 0x20;
const HAS_ICON_LOCATION: u32 = 0x40;
const IS_UNICODE: u32 = 0x80;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellLink {
    /// Absolute target, e.g. `C:\WINDOWS\NOTEPAD.EXE`.
    pub target: String,
    pub arguments: String,
    pub working_dir: String,
    pub description: String,
    /// The file the shortcut takes its icon from (`IconLocation`), empty
    /// for its target's; with `icon_index`, which of that file's icons (a
    /// negative index names a resource id).
    pub icon_location: String,
    pub icon_index: i32,
    /// The header's ShowCommand: SW_SHOWMAXIMIZED (3) or
    /// SW_SHOWMINNOACTIVE (7); 0 for SW_SHOWNORMAL, which every other
    /// value means ([`ShellLink::show`]).
    pub show_command: u32,
    /// The properties of its IPropertyStore (#2868).
    pub properties: Vec<props::Property>,
}

pub mod props;

/// SW_SHOWNORMAL.
pub const SW_SHOWNORMAL: u32 = 1;

impl ShellLink {
    /// The show command the link's target starts with: SW_SHOWNORMAL,
    /// SW_SHOWMAXIMIZED or SW_SHOWMINNOACTIVE (the only ones a shortcut
    /// keeps; any other is SW_SHOWNORMAL).
    pub fn show(&self) -> u32 {
        match self.show_command {
            3 | 7 => self.show_command,
            _ => SW_SHOWNORMAL,
        }
    }
}

/// The show command a program started by ShellExecute(Ex) of a shortcut
/// gets, the caller passing `n_show` (#1829): the shortcut's own when the
/// caller passes SW_SHOWNORMAL, the caller's otherwise. As Windows does it
/// (measured: pic1015.cpp `lnk`, notes/pic1015-1820.md: a SW_SHOWMAXIMIZED
/// shortcut started with SW_SHOWNORMAL, SW_SHOWMINNOACTIVE and SW_HIDE).
pub fn shell_execute_show(link: &ShellLink, n_show: u32) -> u32 {
    if n_show == SW_SHOWNORMAL {
        link.show()
    } else {
        n_show
    }
}

fn put_string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u16).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

pub fn write(link: &ShellLink) -> Vec<u8> {
    let mut flags = HAS_LINK_INFO;
    if !link.description.is_empty() {
        flags |= HAS_NAME;
    }
    if !link.working_dir.is_empty() {
        flags |= HAS_WORKING_DIR;
    }
    if !link.arguments.is_empty() {
        flags |= HAS_ARGUMENTS;
    }
    if !link.icon_location.is_empty() {
        flags |= HAS_ICON_LOCATION;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&LINK_CLSID);
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0x20u32.to_le_bytes()); // FILE_ATTRIBUTE_ARCHIVE
    out.extend_from_slice(&[0u8; 24]); // creation, access, write times
    out.extend_from_slice(&0u32.to_le_bytes()); // file size
    out.extend_from_slice(&link.icon_index.to_le_bytes());
    out.extend_from_slice(&link.show().to_le_bytes()); // ShowCommand
    out.extend_from_slice(&[0u8; 12]); // hot key, reserved

    // LinkInfo with a VolumeID and LocalBasePath.
    let volume: Vec<u8> = {
        let mut v = Vec::new();
        v.extend_from_slice(&17u32.to_le_bytes()); // size
        v.extend_from_slice(&3u32.to_le_bytes()); // DRIVE_FIXED
        v.extend_from_slice(&0u32.to_le_bytes()); // serial number
        v.extend_from_slice(&0x10u32.to_le_bytes()); // label offset
        v.push(0); // empty label
        v
    };
    let base_offset = 0x1C + volume.len() as u32;
    let suffix_offset = base_offset + link.target.len() as u32 + 1;
    let size = suffix_offset + 1;
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&0x1Cu32.to_le_bytes()); // header size
    out.extend_from_slice(&1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
    out.extend_from_slice(&0x1Cu32.to_le_bytes()); // VolumeID offset
    out.extend_from_slice(&base_offset.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // no network link
    out.extend_from_slice(&suffix_offset.to_le_bytes());
    out.extend_from_slice(&volume);
    out.extend_from_slice(link.target.as_bytes());
    out.push(0);
    out.push(0); // common path suffix

    if flags & HAS_NAME != 0 {
        put_string(&mut out, &link.description);
    }
    if flags & HAS_WORKING_DIR != 0 {
        put_string(&mut out, &link.working_dir);
    }
    if flags & HAS_ARGUMENTS != 0 {
        put_string(&mut out, &link.arguments);
    }
    if flags & HAS_ICON_LOCATION != 0 {
        put_string(&mut out, &link.icon_location);
    }
    out.extend_from_slice(&props::write_block(&link.properties));
    out.extend_from_slice(&0u32.to_le_bytes()); // terminal extra block
    out
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn cstr_at(bytes: &[u8], offset: usize) -> Option<String> {
    let rest = bytes.get(offset..)?;
    let end = rest.iter().position(|b| *b == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// Parse a shell link. `relative_base` is the folder holding the link, for
/// links that only carry a relative path.
pub fn read(bytes: &[u8]) -> Option<ShellLink> {
    if u32_at(bytes, 0)? != HEADER_SIZE || bytes.get(4..20)? != LINK_CLSID {
        return None;
    }
    let flags = u32_at(bytes, 20)?;
    let mut offset = HEADER_SIZE as usize;
    if flags & HAS_ID_LIST != 0 {
        offset += 2 + u16_at(bytes, offset)? as usize;
    }
    let mut link = ShellLink::default();
    if flags & HAS_LINK_INFO != 0 {
        let info = offset;
        let size = u32_at(bytes, info)? as usize;
        let info_flags = u32_at(bytes, info + 8)?;
        if info_flags & 1 != 0 {
            let base = cstr_at(bytes, info + u32_at(bytes, info + 16)? as usize)?;
            let suffix =
                cstr_at(bytes, info + u32_at(bytes, info + 24)? as usize).unwrap_or_default();
            link.target = if suffix.is_empty() || base.ends_with('\\') {
                base + &suffix
            } else {
                format!("{base}\\{suffix}")
            };
        }
        offset = info + size;
    }
    let unicode = flags & IS_UNICODE != 0;
    let mut next = |present: bool| -> Option<Option<String>> {
        if !present {
            return Some(None);
        }
        let count = u16_at(bytes, offset)? as usize;
        offset += 2;
        let text = if unicode {
            let units: Vec<u16> = bytes
                .get(offset..offset + count * 2)?
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            offset += count * 2;
            String::from_utf16_lossy(&units)
        } else {
            let text = String::from_utf8_lossy(bytes.get(offset..offset + count)?).into_owned();
            offset += count;
            text
        };
        Some(Some(text))
    };
    let description = next(flags & HAS_NAME != 0)?;
    let relative = next(flags & HAS_RELATIVE_PATH != 0)?;
    let working_dir = next(flags & HAS_WORKING_DIR != 0)?;
    let arguments = next(flags & HAS_ARGUMENTS != 0)?;
    let icon = next(flags & HAS_ICON_LOCATION != 0)?;
    link.properties = props::read_extra(bytes.get(offset..).unwrap_or_default());
    link.description = description.unwrap_or_default();
    link.working_dir = working_dir.unwrap_or_default();
    link.arguments = arguments.unwrap_or_default();
    link.icon_location = icon.unwrap_or_default();
    link.icon_index = u32_at(bytes, 0x38)? as i32;
    link.show_command = match u32_at(bytes, 0x3C)? {
        show @ (3 | 7) => show,
        _ => 0,
    };
    if link.target.is_empty() {
        link.target = relative?;
    }
    Some(link)
}

/// What ShellExecuteEx opens for shortcut `link`, kept in folder `folder`
/// (a guest path), when the caller gave `parameters` and `directory`
/// (#1820): the link's target (one relative to the link's folder, there),
/// its arguments with the caller's after them (a space between), and its
/// working directory, else the caller's. As Windows does it (measured:
/// scripts/windows-oracle/pic1015.cpp's `lnk` round, notes/lnk1820.md):
/// lpParameters are added, lpDirectory counts only for a link without a
/// working directory.
pub fn shell_execute_parts(link: &ShellLink, folder: &str, parameters: &str, directory: &str) -> (String, String, String) {
    let target = if link.target.contains(':') || link.target.starts_with('\\') {
        link.target.clone()
    } else {
        format!("{}\\{}", folder.trim_end_matches('\\'), link.target)
    };
    let arguments = match (link.arguments.is_empty(), parameters.is_empty()) {
        (_, true) => link.arguments.clone(),
        (true, false) => parameters.to_string(),
        (false, false) => format!("{} {parameters}", link.arguments),
    };
    let directory = if link.working_dir.is_empty() { directory.to_string() } else { link.working_dir.clone() };
    (target, arguments, directory)
}

/// What ShellExecute(Ex) starts: the file, parameters and directory
/// (UTF-8 guest paths), the show command the program gets, and the
/// shortcut's whole path when it was one (STARTUPINFO's lpTitle with
/// STARTF_TITLEISLINKNAME, #1845).
pub type Started = (Vec<u8>, Vec<u8>, Vec<u8>, u32, Option<String>);

/// ShellExecute(Ex)'s file, parameters, directory (UTF-8 guest paths) and
/// show command `n_show` for a program's process: a shortcut there is
/// opened as its target (`shell_execute_parts`, `shell_execute_show`);
/// anything else, or a link that cannot be read, stays as it was given.
pub fn for_shell_execute(ctx: &crate::win32::ApiContext, file: Vec<u8>, parameters: Vec<u8>, directory: Vec<u8>, n_show: u32) -> Started {
    if !is_link_path(&file) {
        return (file, parameters, directory, n_show, None);
    }
    let path = String::from_utf8_lossy(&file).trim().trim_matches('"').to_string();
    let link = crate::win32::crt::host_path_in(ctx, path.as_bytes()).and_then(|host| std::fs::read(host).ok()).and_then(|bytes| read(&bytes));
    let Some(link) = link else {
        return (file, parameters, directory, n_show, None);
    };
    let absolute = String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, path.as_bytes())).into_owned();
    let folder = absolute.rsplit_once('\\').map_or("", |(folder, _)| folder);
    let (target, arguments, directory) = shell_execute_parts(&link, folder, &String::from_utf8_lossy(&parameters), &String::from_utf8_lossy(&directory));
    (target.into_bytes(), arguments.into_bytes(), directory.into_bytes(), shell_execute_show(&link, n_show), Some(absolute))
}

/// Whether `file` (a path as a program gave it) names a shortcut.
pub fn is_link_path(file: &[u8]) -> bool {
    let text = String::from_utf8_lossy(file);
    text.trim().trim_matches('"').to_ascii_lowercase().ends_with(".lnk")
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn links_round_trip() {
        let link = ShellLink {
            target: "C:\\WINDOWS\\NOTEPAD.EXE".into(),
            arguments: "C:\\README.TXT".into(),
            working_dir: "C:\\WINDOWS".into(),
            description: "Notepad".into(),
            ..Default::default()
        };
        let bytes = write(&link);
        assert_eq!(&bytes[..4], &[0x4C, 0, 0, 0]);
        assert_eq!(read(&bytes), Some(link));
    }

    #[test]
    fn a_links_icon_location_is_kept() {
        let link = ShellLink {
            target: "C:\\Firefox\\firefox.exe".into(),
            icon_location: "C:\\Firefox\\firefox.exe".into(),
            icon_index: 2,
            ..Default::default()
        };
        let bytes = write(&link);
        assert_eq!(u32::from_le_bytes(bytes[0x38..0x3C].try_into().unwrap()), 2);
        assert_eq!(read(&bytes), Some(link));
        // Without one, the flag stays clear: the target's icon.
        let plain = write(&ShellLink { target: "C:\\A.EXE".into(), ..Default::default() });
        assert_eq!(u32::from_le_bytes(plain[20..24].try_into().unwrap()) & HAS_ICON_LOCATION, 0);
        assert_eq!(read(&plain).unwrap().icon_location, "");
    }

    #[test]
    fn relative_unicode_links_are_read() {
        let mut bytes = write(&ShellLink {
            target: String::new(),
            ..Default::default()
        });
        // Rewrite as a link with only a Unicode relative path.
        bytes.truncate(HEADER_SIZE as usize);
        bytes[20..24].copy_from_slice(&(HAS_RELATIVE_PATH | IS_UNICODE).to_le_bytes());
        let text: Vec<u16> = "..\\APP.EXE".encode_utf16().collect();
        bytes.extend_from_slice(&(text.len() as u16).to_le_bytes());
        for unit in text {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(read(&bytes).unwrap().target, "..\\APP.EXE");
        assert_eq!(read(b"not a link"), None);
    }

    /// #1820, as Windows starts a shortcut (pic1015.cpp `lnk`, Server 2022
    /// and 2025 the same): the link's arguments, then the caller's
    /// lpParameters; the link's working directory over lpDirectory, which
    /// counts only for a link without one; a relative target from the
    /// link's folder.
    #[test]
    fn shell_execute_of_a_link_starts_its_target_as_windows_does() {
        let full = ShellLink { target: "C:\\P\\probe.exe".into(), arguments: "echo \"a b\" c".into(), working_dir: "C:\\T\\work".into(), ..Default::default() };
        let parts = |link: &ShellLink, params: &str, dir: &str| shell_execute_parts(link, "C:\\T", params, dir);
        assert_eq!(parts(&full, "", ""), ("C:\\P\\probe.exe".into(), "echo \"a b\" c".into(), "C:\\T\\work".into()));
        assert_eq!(parts(&full, "extra x", "").1, "echo \"a b\" c extra x");
        assert_eq!(parts(&full, "", "C:\\Temp").2, "C:\\T\\work", "the link's directory wins");
        // cmd's `start "" full.lnk extra x` hands " extra x" on.
        assert_eq!(parts(&full, " extra x", "").1, "echo \"a b\" c  extra x");
        let bare = ShellLink { target: "C:\\P\\probe.exe".into(), arguments: "echo".into(), ..Default::default() };
        assert_eq!(parts(&bare, "", "C:\\Temp").2, "C:\\Temp", "no directory of its own: the caller's");
        assert_eq!(parts(&bare, "", "").2, "", "nor given: the caller's current one");
        assert_eq!(parts(&bare, "extra x", "").1, "echo extra x");
        let relative = ShellLink { target: "App\\run.exe".into(), ..Default::default() };
        assert_eq!(parts(&relative, "", "").0, "C:\\T\\App\\run.exe");
        assert!(is_link_path(b"\"C:\\Start\\OTW Fonts.LNK\"") && !is_link_path(b"C:\\a.exe"));
    }

    /// cmd's `start "" "...\OTW Fonts.lnk"` (#1820): ShellExecuteEx gets the
    /// shortcut, quoted or by a name relative to the current folder, and
    /// opens its target with its arguments in its folder; a file that is
    /// no shortcut, or one that is not there, goes on as given (and fails
    /// as before).
    #[test]
    fn shell_execute_reads_the_shortcut_from_the_drive() {
        let root = crate::win32::crt::TestDir::drive("lnk1820").kept();
        let menu = root.join("Users/Me/Start Menu/Programs");
        std::fs::create_dir_all(&menu).unwrap();
        let link = ShellLink { target: "C:\\Apps\\fonts.exe".into(), arguments: "--gui".into(), working_dir: "C:\\Apps".into(), ..Default::default() };
        std::fs::write(menu.join("OTW Fonts.lnk"), write(&link)).unwrap();
        std::fs::write(menu.join("broken.lnk"), b"not a link").unwrap();
        let ctx = crate::win32::ApiContext::default();
        let opened = |file: &str, params: &str| {
            let (f, p, d, _, _) = for_shell_execute(&ctx, file.as_bytes().to_vec(), params.as_bytes().to_vec(), Vec::new(), SW_SHOWNORMAL);
            (String::from_utf8(f).unwrap(), String::from_utf8(p).unwrap(), String::from_utf8(d).unwrap())
        };
        let started = ("C:\\Apps\\fonts.exe".to_string(), "--gui".to_string(), "C:\\Apps".to_string());
        assert_eq!(opened("\"C:\\Users\\Me\\Start Menu\\Programs\\OTW Fonts.lnk\"", ""), started);
        assert_eq!(opened("C:\\Users\\Me\\Start Menu\\Programs\\OTW Fonts.lnk", "x").1, "--gui x");
        ctx.shared.borrow_mut().current_dir = b"C:\\Users\\Me\\Start Menu\\Programs".to_vec();
        assert_eq!(opened("OTW Fonts.lnk", ""), started);
        assert_eq!(opened("broken.lnk", "").0, "broken.lnk");
        assert_eq!(opened("gone.lnk", "").0, "gone.lnk");
        assert_eq!(opened("C:\\Apps\\fonts.exe", "y"), ("C:\\Apps\\fonts.exe".into(), "y".into(), String::new()));
        // #1829: the shortcut's show command, unless the caller gave one
        // other than SW_SHOWNORMAL; a program's file: the caller's.
        let maximized = ShellLink { show_command: 3, ..link };
        std::fs::write(menu.join("big.lnk"), write(&maximized)).unwrap();
        let show = |file: &str, n_show: u32| for_shell_execute(&ctx, file.as_bytes().to_vec(), Vec::new(), Vec::new(), n_show).3;
        assert_eq!(show("big.lnk", SW_SHOWNORMAL), 3);
        assert_eq!(show("big.lnk", 7), 7);
        assert_eq!(show("big.lnk", 0), 0);
        assert_eq!(show("OTW Fonts.lnk", SW_SHOWNORMAL), SW_SHOWNORMAL);
        assert_eq!(show("C:\\Apps\\fonts.exe", 6), 6);
        // #1845: the shortcut's whole path, for the program's STARTUPINFO
        // (STARTF_TITLEISLINKNAME); none for a program's file.
        let link_of = |file: &str| for_shell_execute(&ctx, file.as_bytes().to_vec(), Vec::new(), Vec::new(), SW_SHOWNORMAL).4;
        assert_eq!(link_of("big.lnk").as_deref(), Some("C:\\Users\\Me\\Start Menu\\Programs\\big.lnk"));
        assert_eq!(link_of("C:\\Apps\\fonts.exe"), None);
        assert_eq!(link_of("broken.lnk"), None);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #1829: a shortcut keeps its ShowCommand (SW_SHOWMAXIMIZED,
    /// SW_SHOWMINNOACTIVE); any other value in the header is
    /// SW_SHOWNORMAL, and a link made without one says SW_SHOWNORMAL. The
    /// program started gets the shortcut's when ShellExecute is given
    /// SW_SHOWNORMAL, the caller's otherwise (measured: pic1015.cpp `lnk`,
    /// SW_SHOWMAXIMIZED shortcut, nShow 1, 7 and 0).
    #[test]
    fn a_shortcuts_show_command_is_kept_and_given_to_its_target() {
        let plain = ShellLink { target: "C:\\A.EXE".into(), ..Default::default() };
        let bytes = write(&plain);
        assert_eq!(u32_at(&bytes, 0x3C), Some(SW_SHOWNORMAL));
        assert_eq!(read(&bytes).unwrap().show(), SW_SHOWNORMAL);
        for show in [3, 7] {
            let link = ShellLink { show_command: show, ..plain.clone() };
            let bytes = write(&link);
            assert_eq!(u32_at(&bytes, 0x3C), Some(show));
            assert_eq!(read(&bytes), Some(link));
        }
        let mut odd = write(&plain);
        odd[0x3C..0x40].copy_from_slice(&5u32.to_le_bytes());
        assert_eq!(read(&odd).unwrap().show(), SW_SHOWNORMAL, "SW_SHOW in the header: normal");
        let maximized = ShellLink { show_command: 3, ..plain };
        assert_eq!([1, 7, 0].map(|n_show| shell_execute_show(&maximized, n_show)), [3, 7, 0]);
    }
}
