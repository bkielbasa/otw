//! Installing a portable program of an added repository (#1803): a zip
//! unpacked whole, or a single exe, into a folder of its own under the
//! user's `%LOCALAPPDATA%\Programs\AppCenter`, a shortcut in the user's
//! Start menu, and an uninstall entry under the user's
//! `...\CurrentVersion\Uninstall` so that Settings → Apps and the App
//! Center list it and can remove it. No administrator is needed.
//!
//! The uninstall entry has winget's values for a portable program
//! (`WinGetInstallerType` = `portable`, `WinGetPackageIdentifier`,
//! `InstallLocation`), so that an update replaces its files as
//! [`crate::portable`] does for winget's; its `UninstallString` is
//! `app-center.exe remove-portable <key>` ([`remove`]), which removes only
//! what [`install`] made: a folder under the App Center's own, the
//! shortcut in the Start menu, the entry.

use crate::error::{Error, Result};
use crate::upgrade::{InstalledApp, Planned, RegValue, Scope, System};
use crate::zip::{safe_relative, Archive};
use std::path::{Path, PathBuf};

/// The uninstall key's prefix ("AppCenter.Hello").
pub const KEY_PREFIX: &str = "AppCenter.";
/// The value naming the shortcut [`install`] made.
pub const SHORTCUT_VALUE: &str = "AppCenterShortcut";
/// The value naming the repository it came from.
pub const REPO_VALUE: &str = "AppCenterRepository";

/// Where portable programs go and what removes them.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// `%LOCALAPPDATA%\Programs\AppCenter`: a folder per program.
    pub programs: PathBuf,
    /// The user's Start menu's Programs.
    pub start_menu: PathBuf,
    /// The App Center's command-line program (`app-center.exe`), run by
    /// the uninstall entry.
    pub remover: PathBuf,
}

impl Places {
    /// This user's, on Windows (and OTW): from `LOCALAPPDATA` and
    /// `APPDATA`; the remover beside this program.
    pub fn of_user() -> Result<Places> {
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| Error::Unsupported(format!("{k} is not set: there is no user folder to install into")))
        };
        let exe = std::env::current_exe()?;
        let remover = exe
            .parent()
            .map(|d| d.join("app-center.exe"))
            .unwrap_or_else(|| PathBuf::from("app-center.exe"));
        Ok(Places {
            programs: env("LOCALAPPDATA")?.join("Programs").join("AppCenter"),
            start_menu: env("APPDATA")?
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            remover,
        })
    }
}

/// The uninstall key of package `id`.
pub fn key_of(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

/// A name made safe for a file ("Hello: the app" → "Hello_ the app").
fn file_safe(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let safe = safe.trim_matches(|c| c == '.' || c == ' ').to_string();
    if safe.is_empty() {
        "Program".into()
    } else {
        safe
    }
}

/// A Windows shell link (`.lnk`, MS-SHLLINK) to `target`: the header, a
/// LinkInfo with the local path, and the working folder.
pub fn shell_link(target: &str, working_dir: &str, description: &str) -> Vec<u8> {
    const HAS_LINK_INFO: u32 = 0x02;
    const HAS_NAME: u32 = 0x04;
    const HAS_WORKING_DIR: u32 = 0x10;
    let ansi = |s: &str| -> Vec<u8> { s.chars().map(|c| if c.is_ascii() { c as u8 } else { b'_' }).collect() };
    let mut out = Vec::new();
    out.extend_from_slice(&0x4Cu32.to_le_bytes());
    // The shell link class id, 00021401-0000-0000-C000-000000000046.
    out.extend_from_slice(&[0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    out.extend_from_slice(&(HAS_LINK_INFO | HAS_NAME | HAS_WORKING_DIR).to_le_bytes());
    out.extend_from_slice(&0x20u32.to_le_bytes()); // FILE_ATTRIBUTE_ARCHIVE
    out.extend_from_slice(&[0u8; 24]); // times
    out.extend_from_slice(&0u32.to_le_bytes()); // file size
    out.extend_from_slice(&0i32.to_le_bytes()); // icon index
    out.extend_from_slice(&1u32.to_le_bytes()); // SW_SHOWNORMAL
    out.extend_from_slice(&[0u8; 12]); // hot key, reserved
    let target = ansi(target);
    let volume_size = 17u32;
    let base_offset = 0x1C + volume_size;
    let suffix_offset = base_offset + target.len() as u32 + 1;
    out.extend_from_slice(&(suffix_offset + 1).to_le_bytes()); // LinkInfoSize
    out.extend_from_slice(&0x1Cu32.to_le_bytes()); // LinkInfoHeaderSize
    out.extend_from_slice(&1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
    out.extend_from_slice(&0x1Cu32.to_le_bytes()); // VolumeIDOffset
    out.extend_from_slice(&base_offset.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // no network link
    out.extend_from_slice(&suffix_offset.to_le_bytes());
    out.extend_from_slice(&volume_size.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes()); // DRIVE_FIXED
    out.extend_from_slice(&0u32.to_le_bytes()); // serial number
    out.extend_from_slice(&0x10u32.to_le_bytes()); // label offset
    out.push(0); // empty label
    out.extend_from_slice(&target);
    out.push(0);
    out.push(0); // common path suffix
    for s in [description, working_dir] {
        let s = ansi(s);
        out.extend_from_slice(&(s.len() as u16).to_le_bytes());
        out.extend_from_slice(&s);
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // terminal block
    out
}

fn text(values: &[(String, RegValue)], name: &str) -> Option<String> {
    values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).and_then(|(_, v)| match v {
        RegValue::Text(t) => Some(t.trim_end_matches('\0').to_string()),
        RegValue::Dword(_) => None,
    })
}

/// Removes the folder `dir` and what is in it, one entry at a time with
/// the plain calls (FindFirstFile, DeleteFile, RemoveDirectory). Not
/// `std::fs::remove_dir_all`: on OTW its handle-based walk fails with
/// error 50 (ERROR_NOT_SUPPORTED, #1819), seen uninstalling a portable
/// program. A link inside (a junction, a symbolic link) is removed, not
/// followed.
pub(crate) fn remove_tree(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() && !kind.is_symlink() {
            remove_tree(&path)?;
        } else if kind.is_dir() || std::fs::remove_file(&path).is_err() {
            // A link to a folder is removed as a folder on Windows.
            std::fs::remove_dir(&path)?;
        }
    }
    std::fs::remove_dir(dir)
}

/// Whether `path` is inside `dir` (letters compared without case, as
/// Windows does), and not `dir` itself.
fn inside(dir: &Path, path: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let (dir, path) = (norm(dir), norm(path));
    path.len() > dir.len() + 1 && path.starts_with(&dir) && path.as_bytes()[dir.len()] == b'\\' && !path.contains("\\..")
}

/// The user's uninstall entry of `key`, as the system lists it.
fn entry(key: &str) -> InstalledApp {
    InstalledApp {
        key: key.into(),
        name: key.into(),
        publisher: String::new(),
        version: String::new(),
        scope: Scope::User,
        arch: None,
        msi: false,
        uninstall: None,
        icon: None,
        location: None,
        portable: true,
    }
}

/// Puts the portable program `planned` (downloaded and checked at
/// `download`) in place for this user, from repository `repo`.
pub fn install(
    system: &mut dyn System,
    places: &Places,
    planned: &Planned,
    download: &Path,
    repo: &str,
) -> Result<()> {
    let installer = &planned.installer;
    let key = key_of(&planned.id);
    let folder = places.programs.join(file_safe(&planned.id));
    if folder.exists() || system.installed_apps().iter().any(|a| a.key.eq_ignore_ascii_case(&key)) {
        return Err(Error::Unsupported(format!(
            "{} is installed already ({}); uninstall it first",
            planned.name,
            folder.display()
        )));
    }
    let staging = places.programs.join(format!("{}.new", file_safe(&planned.id)));
    let _ = remove_tree(&staging);
    std::fs::create_dir_all(&staging)?;
    let staged = (|| -> Result<PathBuf> {
        if installer.installer_type == "zip" {
            let data = std::fs::read(download)?;
            Archive::open(&data)?.extract_to(&staging)?;
            let nested = installer
                .nested_files
                .first()
                .ok_or_else(|| Error::format(format!("{}: the archive's program is not named", planned.id)))?;
            let parts = safe_relative(&nested.relative_path)
                .ok_or_else(|| Error::format(format!("{:?} is outside its archive", nested.relative_path)))?;
            let rel: PathBuf = parts.iter().collect();
            if !staging.join(&rel).is_file() {
                return Err(Error::format(format!("{} is not in the archive {}", nested.relative_path, installer.url)));
            }
            Ok(rel)
        } else {
            let name = format!(
                "{}.exe",
                file_safe(installer.commands.first().map(String::as_str).unwrap_or(&planned.id))
            );
            std::fs::copy(download, staging.join(&name))?;
            Ok(PathBuf::from(name))
        }
    })();
    let rel = match staged.and_then(|rel| {
        crate::select::check_program(&staging.join(&rel), &crate::select::native_arch())?;
        Ok(rel)
    }) {
        Ok(rel) => rel,
        Err(e) => {
            let _ = remove_tree(&staging);
            return Err(e);
        }
    };
    std::fs::rename(&staging, &folder)?;
    let exe = folder.join(&rel);
    let link = places.start_menu.join(format!("{}.lnk", file_safe(&planned.name)));
    let made = (|| -> Result<()> {
        std::fs::create_dir_all(&places.start_menu)?;
        if link.exists() {
            return Err(Error::Unsupported(format!("there is a shortcut {} already", link.display())));
        }
        let exe_text = exe.display().to_string();
        std::fs::write(&link, shell_link(&exe_text, &folder.display().to_string(), &planned.name))?;
        let remove = format!("\"{}\" remove-portable {key}", places.remover.display());
        let t = |s: &str| RegValue::Text(s.to_string());
        let values = vec![
            ("DisplayName".to_string(), t(&planned.name)),
            ("DisplayVersion".to_string(), t(&planned.version)),
            ("Publisher".to_string(), t(&planned.publisher)),
            ("DisplayIcon".to_string(), t(&format!("{exe_text},0"))),
            ("InstallLocation".to_string(), t(&folder.display().to_string())),
            ("UninstallString".to_string(), t(&remove)),
            ("QuietUninstallString".to_string(), t(&format!("{remove} --quiet"))),
            ("NoModify".to_string(), RegValue::Dword(1)),
            ("NoRepair".to_string(), RegValue::Dword(1)),
            ("WinGetInstallerType".to_string(), t("portable")),
            ("WinGetPackageIdentifier".to_string(), t(&planned.id)),
            (SHORTCUT_VALUE.to_string(), t(&link.display().to_string())),
            (REPO_VALUE.to_string(), t(repo)),
        ];
        system.create_uninstall_key(&key, &values)
    })();
    if let Err(e) = made {
        let _ = std::fs::remove_file(&link);
        let _ = remove_tree(&folder);
        return Err(e);
    }
    Ok(())
}

/// Removes what [`install`] made for the uninstall entry `key`: its
/// folder (only one under [`Places::programs`]), its shortcut (only one in
/// the Start menu) and the entry. Anything else is refused untouched.
pub fn remove(system: &mut dyn System, places: &Places, key: &str) -> Result<()> {
    if !key.starts_with(KEY_PREFIX) || key.contains(['\\', '/']) {
        return Err(Error::Untrusted(format!("{key} is not a program the App Center installed")));
    }
    let values = system.uninstall_values(&entry(key));
    if values.is_empty() {
        return Err(Error::NotFound(format!("{key} is not installed")));
    }
    let folder = text(&values, "InstallLocation").map(PathBuf::from);
    let folder = folder
        .filter(|f| inside(&places.programs, f))
        .ok_or_else(|| Error::Untrusted(format!("{key}'s folder is not one the App Center made; nothing was removed")))?;
    let link = text(&values, SHORTCUT_VALUE).map(PathBuf::from);
    if let Some(link) = link.as_ref().filter(|l| inside(&places.start_menu, l)) {
        let _ = std::fs::remove_file(link);
    }
    if folder.exists() {
        remove_tree(&folder)?;
    }
    system.delete_uninstall_key(key)
}

#[cfg(test)]
#[path = "portable_install_tests.rs"]
mod tests;
