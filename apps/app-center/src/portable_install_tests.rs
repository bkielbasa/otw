use super::*;
use crate::manifest::{Installer, NestedFile};
use crate::source::tests::{make_zip, temp_dir};
use crate::upgrade::Launch;
use std::collections::HashMap;

/// A user's registry of uninstall keys.
#[derive(Default)]
struct Machine {
    keys: HashMap<String, Vec<(String, RegValue)>>,
}

impl System for Machine {
    fn installed_apps(&self) -> Vec<InstalledApp> {
        self.keys.keys().map(|k| entry(k)).collect()
    }
    fn run(&mut self, _: &Launch) -> Result<u32> {
        panic!("nothing runs")
    }
    fn uninstall_values(&self, app: &InstalledApp) -> Vec<(String, RegValue)> {
        self.keys.get(&app.key).cloned().unwrap_or_default()
    }
    fn create_uninstall_key(&mut self, key: &str, values: &[(String, RegValue)]) -> Result<()> {
        self.keys.insert(key.into(), values.to_vec());
        Ok(())
    }
    fn delete_uninstall_key(&mut self, key: &str) -> Result<()> {
        self.keys.remove(key).map(|_| ()).ok_or_else(|| Error::NotFound(key.into()))
    }
}

fn places(dir: &Path) -> Places {
    Places {
        programs: dir.join("Local").join("Programs").join("AppCenter"),
        start_menu: dir.join("Roaming").join("Start Menu").join("Programs"),
        remover: PathBuf::from("C:\\Program Files\\App Center\\app-center.exe"),
    }
}

fn planned(kind: &str) -> Planned {
    let mut installer = Installer {
        installer_type: kind.into(),
        url: "http://192.168.1.3:8766/files/t.zip".into(),
        ..Default::default()
    };
    if kind == "zip" {
        installer.nested_installer_type = Some("portable".into());
        installer.nested_files = vec![NestedFile {
            relative_path: "bin/tool.exe".into(),
            alias: Some("tool".into()),
        }];
    } else {
        installer.commands = vec!["tool".into()];
    }
    Planned {
        id: "Test.Tool".into(),
        name: "Test Tool".into(),
        publisher: "Tester".into(),
        repo: Some("http://192.168.1.3:8766".into()),
        version: "1.2".into(),
        installer,
    }
}

fn value(values: &[(String, RegValue)], name: &str) -> String {
    text(values, name).unwrap_or_default()
}

#[test]
fn a_zip_is_unpacked_linked_and_listed_then_removed() {
    let dir = temp_dir("portable-install-zip");
    let p = places(&dir);
    let download = dir.join("t.zip");
    std::fs::write(&download, make_zip("bin/tool.exe", b"MZ tool")).unwrap();
    let mut system = Machine::default();
    install(&mut system, &p, &planned("zip"), &download, "http://192.168.1.3:8766").unwrap();
    let folder = p.programs.join("Test.Tool");
    assert_eq!(std::fs::read(folder.join("bin").join("tool.exe")).unwrap(), b"MZ tool");
    assert!(!p.programs.join("Test.Tool.new").exists());
    let values = system.keys.get("AppCenter.Test.Tool").expect("the uninstall entry");
    assert_eq!(value(values, "DisplayName"), "Test Tool");
    assert_eq!(value(values, "DisplayVersion"), "1.2");
    assert_eq!(value(values, "Publisher"), "Tester");
    assert_eq!(value(values, "WinGetInstallerType"), "portable");
    assert_eq!(value(values, REPO_VALUE), "http://192.168.1.3:8766");
    assert_eq!(PathBuf::from(value(values, "InstallLocation")), folder);
    assert_eq!(
        value(values, "UninstallString"),
        "\"C:\\Program Files\\App Center\\app-center.exe\" remove-portable AppCenter.Test.Tool"
    );
    // The shortcut, in the format the shell reads (a LinkInfo local path).
    let link = p.start_menu.join("Test Tool.lnk");
    let bytes = std::fs::read(&link).unwrap();
    assert_eq!(&bytes[..4], &0x4Cu32.to_le_bytes());
    let exe = folder.join("bin").join("tool.exe").display().to_string();
    assert!(bytes.windows(exe.len()).any(|w| w == exe.as_bytes()), "the link names the exe");
    // Twice: refused, nothing changed.
    assert!(install(&mut system, &p, &planned("zip"), &download, "x").unwrap_err().to_string().contains("installed already"));
    // Removed: the folder, the link, the entry.
    remove(&mut system, &p, "AppCenter.Test.Tool").unwrap();
    assert!(!folder.exists() && !link.exists() && system.keys.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_single_exe_is_put_in_place_under_its_alias() {
    let dir = temp_dir("portable-install-exe");
    let p = places(&dir);
    let download = dir.join("tool-x64.exe");
    std::fs::write(&download, b"MZ exe").unwrap();
    let mut system = Machine::default();
    install(&mut system, &p, &planned("portable"), &download, "r").unwrap();
    assert_eq!(std::fs::read(p.programs.join("Test.Tool").join("tool.exe")).unwrap(), b"MZ exe");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_broken_archive_leaves_nothing() {
    let dir = temp_dir("portable-install-broken");
    let p = places(&dir);
    let download = dir.join("t.zip");
    // The archive has another exe than the index names.
    std::fs::write(&download, make_zip("other.exe", b"MZ")).unwrap();
    let mut system = Machine::default();
    assert!(install(&mut system, &p, &planned("zip"), &download, "r").is_err());
    assert!(!p.programs.join("Test.Tool").exists() && !p.programs.join("Test.Tool.new").exists());
    assert!(system.keys.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_what_the_app_center_made_is_removed() {
    let dir = temp_dir("portable-remove-refused");
    let p = places(&dir);
    let mut system = Machine::default();
    let elsewhere = dir.join("Important");
    std::fs::create_dir_all(&elsewhere).unwrap();
    system.keys.insert(
        "AppCenter.Evil".into(),
        vec![("InstallLocation".into(), RegValue::Text(elsewhere.display().to_string()))],
    );
    assert!(matches!(remove(&mut system, &p, "AppCenter.Evil"), Err(Error::Untrusted(_))));
    assert!(elsewhere.exists() && system.keys.contains_key("AppCenter.Evil"));
    // The programs folder itself, or a way out of it: refused too.
    for bad in [p.programs.clone(), p.programs.join("..").join("x")] {
        system.keys.insert("AppCenter.Evil".into(), vec![("InstallLocation".into(), RegValue::Text(bad.display().to_string()))]);
        assert!(remove(&mut system, &p, "AppCenter.Evil").is_err(), "{bad:?}");
    }
    assert!(remove(&mut system, &p, "Notepad++").is_err());
    assert!(matches!(remove(&mut system, &p, "AppCenter.Gone"), Err(Error::NotFound(_))));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A program's folder goes entry by entry, and what a link inside points
/// to stays.
#[test]
fn a_folder_is_removed_without_following_links() {
    let dir = temp_dir("portable-install-tree");
    let program = dir.join("program");
    std::fs::create_dir_all(program.join("a").join("b")).unwrap();
    std::fs::write(program.join("tool.exe"), b"MZ").unwrap();
    std::fs::write(program.join("a").join("b").join("data.txt"), b"x").unwrap();
    let outside = dir.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), b"mine").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, program.join("a").join("link")).unwrap();
    remove_tree(&program).unwrap();
    assert!(!program.exists());
    assert_eq!(std::fs::read(outside.join("keep.txt")).unwrap(), b"mine");
    assert!(remove_tree(&program).is_err(), "a folder that is not there is an error");
    std::fs::remove_dir_all(dir).unwrap();
}
