//! Where a user's things are: the profile folder `C:\Users\<name>` with
//! Desktop, Documents and AppData, the shared folders (`C:\Users\Public`,
//! `C:\ProgramData` with the all-users Start Menu), the environment
//! variables that name them, and the shell folders (CSIDL) programs ask
//! for. The legacy user keeps Windows 95's folders in `C:\WINDOWS`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::token::Token;

pub const USERS: &str = "C:\\Users";
pub const PUBLIC: &str = "C:\\Users\\Public";
pub const PROGRAM_DATA: &str = "C:\\ProgramData";
/// The all-users Start Menu, where installers put shortcuts for everyone.
pub const COMMON_START_MENU: &str = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu";
pub const COMMON_PROGRAMS: &str = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs";
pub const COMMON_DESKTOP: &str = "C:\\Users\\Public\\Desktop";
pub const COMMON_DOCUMENTS: &str = "C:\\Users\\Public\\Documents";
/// The legacy user's all-users folder (`ALLUSERSPROFILE`), as Windows
/// 2000 and XP keep it beside the profiles.
pub const LEGACY_ALL_USERS: &str = "C:\\WINDOWS\\All Users";
/// The legacy user's machine-wide application data (CSIDL_COMMON_APPDATA,
/// `ProgramData`): `All Users\Application Data`, as on Windows XP, apart
/// from the user's own `Application Data` (#653).
pub const LEGACY_COMMON_APPDATA: &str = "C:\\WINDOWS\\All Users\\Application Data";

/// A user's folders (guest paths).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    pub profile: String,
    pub desktop: String,
    pub documents: String,
    pub downloads: String,
    pub roaming: String,
    pub local: String,
    pub start_menu: String,
    pub programs: String,
    pub startup: String,
    pub favorites: String,
    pub recent: String,
    pub send_to: String,
    pub templates: String,
    pub temp: String,
    pub cookies: String,
    pub history: String,
    pub cache: String,
    pub pictures: String,
    pub music: String,
    pub videos: String,
}

impl Folders {
    /// The folders of a profile at `profile` (`C:\Users\Alice`).
    pub fn of_profile(profile: &str) -> Self {
        let p = profile.trim_end_matches('\\');
        let roaming = format!("{p}\\AppData\\Roaming");
        let local = format!("{p}\\AppData\\Local");
        let windows = format!("{roaming}\\Microsoft\\Windows");
        let start_menu = format!("{windows}\\Start Menu");
        let programs = format!("{start_menu}\\Programs");
        Self {
            profile: p.to_string(),
            desktop: format!("{p}\\Desktop"),
            documents: format!("{p}\\Documents"),
            downloads: format!("{p}\\Downloads"),
            startup: format!("{programs}\\Startup"),
            recent: format!("{windows}\\Recent"),
            send_to: format!("{windows}\\SendTo"),
            templates: format!("{windows}\\Templates"),
            cookies: format!("{windows}\\Cookies"),
            history: format!("{local}\\Microsoft\\Windows\\History"),
            cache: format!("{local}\\Microsoft\\Windows\\INetCache"),
            temp: format!("{local}\\Temp"),
            favorites: format!("{p}\\Favorites"),
            pictures: format!("{p}\\Pictures"),
            music: format!("{p}\\Music"),
            videos: format!("{p}\\Videos"),
            start_menu,
            programs,
            roaming,
            local,
        }
    }

    /// Windows 95's folders, for the legacy user.
    pub fn legacy() -> Self {
        let s = |text: &str| text.to_string();
        Self {
            profile: s("C:\\WINDOWS"),
            desktop: s("C:\\WINDOWS\\Desktop"),
            documents: s("C:\\My Documents"),
            downloads: s("C:\\My Documents\\Downloads"),
            roaming: s("C:\\WINDOWS\\Application Data"),
            local: s("C:\\WINDOWS\\Local Settings\\Application Data"),
            start_menu: s("C:\\WINDOWS\\Start Menu"),
            programs: s("C:\\WINDOWS\\Start Menu\\Programs"),
            startup: s("C:\\WINDOWS\\Start Menu\\Programs\\StartUp"),
            favorites: s("C:\\WINDOWS\\Favorites"),
            recent: s("C:\\WINDOWS\\Recent"),
            send_to: s("C:\\WINDOWS\\SendTo"),
            templates: s("C:\\WINDOWS\\ShellNew"),
            temp: s("C:\\WINDOWS\\TEMP"),
            cookies: s("C:\\WINDOWS\\Cookies"),
            history: s("C:\\WINDOWS\\History"),
            cache: s("C:\\WINDOWS\\Temporary Internet Files"),
            pictures: s("C:\\My Documents"),
            music: s("C:\\My Documents"),
            videos: s("C:\\My Documents"),
        }
    }

    pub fn of(token: &Token) -> Self {
        match &token.user.profile {
            Some(profile) => Self::of_profile(profile),
            None => Self::legacy(),
        }
    }

    /// The folders a new profile is made with.
    pub fn to_create(&self) -> Vec<&str> {
        vec![
            &self.desktop,
            &self.documents,
            &self.downloads,
            &self.programs,
            &self.startup,
            &self.favorites,
            &self.recent,
            &self.send_to,
            &self.templates,
            &self.temp,
            &self.pictures,
            &self.music,
            &self.videos,
        ]
    }
}

/// The profile folder of an account whose folder is named `folder`.
pub fn profile_path(folder: &str) -> String {
    format!("{USERS}\\{folder}")
}

/// The shared folders every profile has beside it.
pub const SHARED_FOLDERS: &[&str] = &[COMMON_DESKTOP, COMMON_DOCUMENTS, COMMON_PROGRAMS, "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup"];

/// A shell folder (CSIDL_*, without its flags) for `token`'s user.
pub fn special_folder(token: &Token, csidl: u32) -> Option<String> {
    let csidl = csidl & 0xFF;
    if token.is_legacy() {
        return legacy_special_folder(csidl).map(str::to_string);
    }
    let f = Folders::of(token);
    let s = |text: &str| Some(text.to_string());
    match csidl {
        0x00 | 0x10 => s(&f.desktop),
        0x02 => s(&f.programs),
        0x05 | 0x0C => s(&f.documents),
        0x06 => s(&f.favorites),
        0x07 => s(&f.startup),
        0x08 => s(&f.recent),
        0x09 => s(&f.send_to),
        0x0B => s(&f.start_menu),
        0x0D => s(&f.music),
        0x0E => s(&f.videos),
        0x13 => Some(format!("{}\\Microsoft\\Windows\\Network Shortcuts", f.roaming)),
        0x15 => s(&f.templates),
        0x16 => s(COMMON_START_MENU),
        0x17 => s(COMMON_PROGRAMS),
        0x18 => s("C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup"),
        0x19 => s(COMMON_DESKTOP),
        0x1A => s(&f.roaming),
        0x1C => s(&f.local),
        0x20 => s(&f.cache),
        0x21 => s(&f.cookies),
        0x22 => s(&f.history),
        0x23 => s(PROGRAM_DATA),
        0x27 => s(&f.pictures),
        0x28 => s(&f.profile),
        0x2D => s("C:\\ProgramData\\Microsoft\\Windows\\Templates"),
        0x2E => s(COMMON_DOCUMENTS),
        other => legacy_special_folder(other).map(str::to_string),
    }
}

/// The folders as Windows 95 has them (and the machine's own, which are
/// the same for everyone).
fn legacy_special_folder(csidl: u32) -> Option<&'static str> {
    Some(match csidl & 0xFF {
        0x00 | 0x10 | 0x19 => "C:\\WINDOWS\\Desktop",
        0x02 | 0x17 => "C:\\WINDOWS\\Start Menu\\Programs",
        0x05 | 0x0C | 0x2E | 0x27 | 0x0D | 0x0E => "C:\\My Documents",
        0x07 | 0x18 => "C:\\WINDOWS\\Start Menu\\Programs\\StartUp",
        0x0B | 0x16 => "C:\\WINDOWS\\Start Menu",
        // The user's own (`APPDATA`, `LOCALAPPDATA`) and everyone's
        // (`ProgramData`), as the environment names them (#653).
        0x1A => "C:\\WINDOWS\\Application Data",
        0x1C => "C:\\WINDOWS\\Local Settings\\Application Data",
        0x23 => LEGACY_COMMON_APPDATA,
        0x06 => "C:\\WINDOWS\\Favorites",
        0x08 => "C:\\WINDOWS\\Recent",
        0x09 => "C:\\WINDOWS\\SendTo",
        0x13 => "C:\\WINDOWS\\NetHood",
        0x14 => "C:\\WINDOWS\\Fonts",
        0x15 => "C:\\WINDOWS\\ShellNew",
        0x20 => "C:\\WINDOWS\\Temporary Internet Files",
        0x21 => "C:\\WINDOWS\\Cookies",
        0x22 => "C:\\WINDOWS\\History",
        0x24 => "C:\\WINDOWS",
        0x25 => "C:\\WINDOWS\\SYSTEM",
        // CSIDL_SYSTEMX86: the 32-bit system folder (#37).
        0x29 => "C:\\WINDOWS\\SysWOW64",
        0x26 => "C:\\Program Files",
        0x2A => "C:\\Program Files (x86)",
        0x2B => "C:\\Program Files\\Common Files",
        0x2C => "C:\\Program Files (x86)\\Common Files",
        0x28 => "C:\\WINDOWS",
        _ => return None,
    })
}

/// The per-user shell folders as the registry has them (`Shell Folders`
/// and `User Shell Folders` under
/// `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer`):
/// value name and folder. Programs (and WinInet, for its cache, cookies
/// and history) read them there rather than asking the shell.
pub fn shell_folder_values(f: &Folders) -> Vec<(&'static str, String)> {
    let windows = format!("{}\\Microsoft\\Windows", f.roaming);
    vec![
        ("AppData", f.roaming.clone()),
        ("Local AppData", f.local.clone()),
        ("Cache", f.cache.clone()),
        ("Cookies", f.cookies.clone()),
        ("History", f.history.clone()),
        ("Desktop", f.desktop.clone()),
        ("Personal", f.documents.clone()),
        ("{374DE290-123F-4565-9164-39C4925E467B}", f.downloads.clone()),
        ("Favorites", f.favorites.clone()),
        ("My Music", f.music.clone()),
        ("My Pictures", f.pictures.clone()),
        ("My Video", f.videos.clone()),
        ("NetHood", format!("{windows}\\Network Shortcuts")),
        ("PrintHood", format!("{windows}\\Printer Shortcuts")),
        ("Programs", f.programs.clone()),
        ("Recent", f.recent.clone()),
        ("SendTo", f.send_to.clone()),
        ("Start Menu", f.start_menu.clone()),
        ("Startup", f.startup.clone()),
        ("Templates", f.templates.clone()),
    ]
}

/// `path` with the profile folder at its start written `%USERPROFILE%`, as
/// `User Shell Folders` has them.
pub fn with_profile_variable(f: &Folders, path: &str) -> String {
    match path.get(..f.profile.len()) {
        Some(start) if start.eq_ignore_ascii_case(&f.profile) && path[f.profile.len()..].starts_with('\\') => {
            format!("%USERPROFILE%{}", &path[f.profile.len()..])
        }
        _ => path.to_string(),
    }
}

/// The environment variables that name the user and their folders
/// (`None` for the legacy user, whose environment stays Windows 95's).
pub fn environment(token: &Token) -> Option<Vec<(&'static str, String)>> {
    let profile = token.user.profile.as_deref()?;
    let f = Folders::of_profile(profile);
    Some(vec![
        ("USERNAME", token.user.name.clone()),
        ("USERDOMAIN", super::token::COMPUTER.to_string()),
        ("USERPROFILE", f.profile.clone()),
        ("HOMEDRIVE", "C:".into()),
        ("HOMEPATH", f.profile.trim_start_matches("C:").to_string()),
        ("APPDATA", f.roaming.clone()),
        ("LOCALAPPDATA", f.local.clone()),
        ("ALLUSERSPROFILE", PROGRAM_DATA.into()),
        ("ProgramData", PROGRAM_DATA.into()),
        ("PUBLIC", PUBLIC.into()),
        ("TEMP", f.temp.clone()),
        ("TMP", f.temp),
    ])
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::sid::Sid;

    fn alice() -> Token {
        Token::user("Alice", Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, &profile_path("Alice"), false)
    }

    #[test]
    fn a_profile_has_the_windows_layout() {
        let f = Folders::of(&alice());
        assert_eq!(f.profile, "C:\\Users\\Alice");
        assert_eq!(f.desktop, "C:\\Users\\Alice\\Desktop");
        assert_eq!(f.documents, "C:\\Users\\Alice\\Documents");
        assert_eq!(f.roaming, "C:\\Users\\Alice\\AppData\\Roaming");
        assert_eq!(f.local, "C:\\Users\\Alice\\AppData\\Local");
        assert_eq!(f.programs, "C:\\Users\\Alice\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs");
        assert_eq!(f.temp, "C:\\Users\\Alice\\AppData\\Local\\Temp");
        assert!(f.to_create().contains(&"C:\\Users\\Alice\\Desktop"));
    }

    #[test]
    fn shell_folders_are_the_users_own_and_the_shared_ones() {
        let alice = alice();
        assert_eq!(special_folder(&alice, 0x10).unwrap(), "C:\\Users\\Alice\\Desktop");
        assert_eq!(special_folder(&alice, 0x8005).unwrap(), "C:\\Users\\Alice\\Documents"); // CSIDL_FLAG_CREATE
        assert_eq!(special_folder(&alice, 0x1A).unwrap(), "C:\\Users\\Alice\\AppData\\Roaming");
        assert_eq!(special_folder(&alice, 0x1C).unwrap(), "C:\\Users\\Alice\\AppData\\Local");
        assert_eq!(special_folder(&alice, 0x17).unwrap(), COMMON_PROGRAMS);
        assert_eq!(special_folder(&alice, 0x19).unwrap(), COMMON_DESKTOP);
        assert_eq!(special_folder(&alice, 0x23).unwrap(), PROGRAM_DATA);
        assert_eq!(special_folder(&alice, 0x28).unwrap(), "C:\\Users\\Alice");
        // The machine's folders are everyone's.
        assert_eq!(special_folder(&alice, 0x24).unwrap(), "C:\\WINDOWS");
        assert_eq!(special_folder(&alice, 0x26).unwrap(), "C:\\Program Files");
        assert_eq!(special_folder(&alice, 0x77), None);
    }

    #[test]
    fn the_legacy_user_keeps_windows_95s_folders() {
        let legacy = Token::legacy();
        assert_eq!(special_folder(&legacy, 0x10).unwrap(), "C:\\WINDOWS\\Desktop");
        assert_eq!(special_folder(&legacy, 0x17).unwrap(), "C:\\WINDOWS\\Start Menu\\Programs");
        assert_eq!(special_folder(&legacy, 0x05).unwrap(), "C:\\My Documents");
        // #653: the user's own application data, local and roaming, apart
        // from everyone's, as the environment names them.
        assert_eq!(special_folder(&legacy, 0x1A).unwrap(), "C:\\WINDOWS\\Application Data");
        assert_eq!(special_folder(&legacy, 0x1C).unwrap(), Folders::legacy().local);
        assert_eq!(special_folder(&legacy, 0x23).unwrap(), LEGACY_COMMON_APPDATA);
        assert!(environment(&legacy).is_none());
    }

    #[test]
    fn the_registrys_shell_folders_are_in_the_profile() {
        let f = Folders::of(&alice());
        let values = shell_folder_values(&f);
        let get = |name: &str| values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str());
        assert_eq!(get("Cache"), Some("C:\\Users\\Alice\\AppData\\Local\\Microsoft\\Windows\\INetCache"));
        assert_eq!(get("Cookies"), Some("C:\\Users\\Alice\\AppData\\Roaming\\Microsoft\\Windows\\Cookies"));
        assert_eq!(get("History"), Some("C:\\Users\\Alice\\AppData\\Local\\Microsoft\\Windows\\History"));
        assert_eq!(get("AppData"), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(get("Local AppData"), Some("C:\\Users\\Alice\\AppData\\Local"));
        assert_eq!(get("Personal"), Some("C:\\Users\\Alice\\Documents"));
        assert_eq!(get("Desktop"), Some("C:\\Users\\Alice\\Desktop"));
        // Every one is the user's own, and the same folder the shell names.
        assert!(values.iter().all(|(_, v)| v.starts_with("C:\\Users\\Alice\\")));
        assert_eq!(get("Cache").map(str::to_string), special_folder(&alice(), 0x20));
        assert_eq!(get("Cookies").map(str::to_string), special_folder(&alice(), 0x21));
        assert_eq!(get("History").map(str::to_string), special_folder(&alice(), 0x22));
    }

    #[test]
    fn user_shell_folders_name_the_profile_by_its_variable() {
        let f = Folders::of(&alice());
        assert_eq!(with_profile_variable(&f, &f.cache), "%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache");
        assert_eq!(with_profile_variable(&f, "c:\\users\\alice\\Desktop"), "%USERPROFILE%\\Desktop");
        // Not under the profile (or only a name that starts like it): as is.
        assert_eq!(with_profile_variable(&f, "C:\\Users\\Alice2\\x"), "C:\\Users\\Alice2\\x");
        assert_eq!(with_profile_variable(&f, "D:\\x"), "D:\\x");
    }

    #[test]
    fn the_environment_names_the_user_and_their_folders() {
        let vars = environment(&alice()).unwrap();
        let get = |name: &str| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str());
        assert_eq!(get("USERNAME"), Some("Alice"));
        assert_eq!(get("USERPROFILE"), Some("C:\\Users\\Alice"));
        assert_eq!(get("HOMEDRIVE"), Some("C:"));
        assert_eq!(get("HOMEPATH"), Some("\\Users\\Alice"));
        assert_eq!(get("APPDATA"), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(get("LOCALAPPDATA"), Some("C:\\Users\\Alice\\AppData\\Local"));
        assert_eq!(get("TEMP"), Some("C:\\Users\\Alice\\AppData\\Local\\Temp"));
        assert_eq!(get("PUBLIC"), Some("C:\\Users\\Public"));
    }
}
