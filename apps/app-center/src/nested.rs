//! Zip installers with an installer inside (`InstallerType: zip`,
//! `NestedInstallerType` exe, msi, wix, nullsoft, inno or burn): the
//! archive, whose SHA-256 the download checked, is unpacked whole into a
//! folder of its own beside it, and the one file `NestedInstallerFiles`
//! names runs as an installer of its type does
//! ([`crate::upgrade::Launch::for_installer`]). The folder is deleted
//! after the installer ran ([`Unpacked::remove`]).
//!
//! Zips of portable programs are not run but put in place
//! ([`crate::portable`]).

use crate::error::{Error, Result};
use crate::manifest::Installer;
use crate::zip::{safe_relative, Archive};
use std::path::{Path, PathBuf};

/// Whether `installer` is a zip with an installer inside, that runs.
pub fn is_nested_installer(installer: &Installer) -> bool {
    installer.installer_type == "zip" && !installer.is_portable()
}

/// A nested installer unpacked from its zip.
#[derive(Debug, Clone, PartialEq)]
pub struct Unpacked {
    /// The folder the archive was unpacked into.
    pub dir: PathBuf,
    /// The installer to run, in `dir`.
    pub installer: PathBuf,
}

impl Unpacked {
    /// Deletes the unpacked folder (what cannot be deleted stays).
    pub fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The folder a download at `archive` is unpacked into: its name with
/// `.unpacked` after it, beside it (only its owner writes there: the
/// user's download folder, or the elevated helper's own).
pub fn unpack_dir(archive: &Path) -> PathBuf {
    let mut name = archive.file_name().unwrap_or_default().to_os_string();
    name.push(".unpacked");
    archive.with_file_name(name)
}

/// The installer `NestedInstallerFiles` names: exactly one, as winget
/// requires of every nested type but portable.
pub fn nested_path(installer: &Installer) -> Result<&str> {
    match &installer.nested_files[..] {
        [one] => Ok(one.relative_path.as_str()),
        [] => Err(Error::format(format!(
            "the zip installer {} does not name the installer inside it (NestedInstallerFiles)",
            installer.url
        ))),
        _ => Err(Error::format(format!(
            "the zip installer {} names more than one installer inside it",
            installer.url
        ))),
    }
}

/// Unpacks the zip at `archive` into [`unpack_dir`] (anything there
/// before is deleted first) and finds its installer. On an error nothing
/// is left behind.
pub fn unpack(installer: &Installer, archive: &Path) -> Result<Unpacked> {
    let relative = nested_path(installer)?;
    let parts = safe_relative(relative).ok_or_else(|| {
        Error::format(format!(
            "the nested installer {relative:?} is outside its archive"
        ))
    })?;
    let dir = unpack_dir(archive);
    let _ = std::fs::remove_dir_all(&dir);
    let result = (|| {
        let data = std::fs::read(archive)?;
        Archive::open(&data)?.extract_to(&dir)?;
        let path = parts.iter().fold(dir.clone(), |p, part| p.join(part));
        if !path.is_file() {
            return Err(Error::format(format!(
                "{relative} is not in the archive {}",
                installer.url
            )));
        }
        Ok(path)
    })();
    match result {
        Ok(path) => Ok(Unpacked {
            dir,
            installer: path,
        }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::NestedFile;
    use crate::source::tests::temp_dir;

    pub(crate) fn zip_of(kind: &str, file: &str) -> Installer {
        Installer {
            installer_type: "zip".into(),
            nested_installer_type: Some(kind.into()),
            nested_files: vec![NestedFile {
                relative_path: file.into(),
                alias: None,
            }],
            url: "https://dl.test/setup.zip".into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_named_installer_is_unpacked_with_its_neighbours() {
        let dir = temp_dir("nested-unpack");
        let archive = dir.join("setup.zip");
        std::fs::write(
            &archive,
            crate::zip::build(&[("Setup/setup.exe", b"MZ setup"), ("Setup/data.cab", b"cab")]),
        )
        .unwrap();
        let installer = zip_of("inno", "Setup\\setup.exe");
        assert!(is_nested_installer(&installer));
        let u = unpack(&installer, &archive).unwrap();
        assert_eq!(u.dir, dir.join("setup.zip.unpacked"));
        assert_eq!(std::fs::read(&u.installer).unwrap(), b"MZ setup");
        assert!(u.dir.join("Setup").join("data.cab").is_file());
        u.remove();
        assert!(!u.dir.exists());
        assert!(archive.is_file(), "the archive is the caller's to delete");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_or_unnamed_installer_leaves_nothing() {
        let dir = temp_dir("nested-missing");
        let archive = dir.join("setup.zip");
        std::fs::write(&archive, crate::zip::build(&[("other.exe", b"MZ")])).unwrap();
        let err = unpack(&zip_of("exe", "setup.exe"), &archive).unwrap_err();
        assert!(err.to_string().contains("setup.exe"), "{err}");
        assert!(!unpack_dir(&archive).exists());
        let mut none = zip_of("exe", "x");
        none.nested_files.clear();
        assert!(unpack(&none, &archive).is_err());
        assert!(unpack(&zip_of("exe", "../x.exe"), &archive).is_err());
        // A truncated archive.
        let whole = crate::zip::build(&[("setup.exe", &[1u8; 4000])]);
        std::fs::write(&archive, &whole[..whole.len() - 30]).unwrap();
        assert!(unpack(&zip_of("exe", "setup.exe"), &archive).is_err());
        assert!(!unpack_dir(&archive).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn portable_zips_are_not_nested_installers() {
        assert!(!is_nested_installer(&zip_of("portable", "a.exe")));
        let exe = Installer {
            installer_type: "exe".into(),
            ..Default::default()
        };
        assert!(!is_nested_installer(&exe));
    }
}
