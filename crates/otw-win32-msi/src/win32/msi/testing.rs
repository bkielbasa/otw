//! For the tests: a drive and registry in memory, and a small package.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::db::{self, Value};
use super::engine::{Link, ServiceControl, System};

/// Files by lower-cased path; registry keys by lower-cased path.
#[derive(Debug, Default, Clone)]
pub struct MemSystem {
    pub files: BTreeMap<String, Vec<u8>>,
    pub dirs: Vec<String>,
    pub keys: BTreeMap<String, BTreeMap<String, (u32, Vec<u8>)>>,
    /// The shortcuts made: where, and what they hold.
    pub links: Vec<(String, Link)>,
    /// The bytes free on every volume, if it says.
    pub free: Option<u64>,
    /// Its clusters' bytes (none: 4 KiB).
    pub cluster: u32,
    /// How often the engine let it do other work (`System::breathe`).
    pub breaths: usize,
    /// Attributes set on files (`System::set_attributes`), by path.
    pub attributes: BTreeMap<String, u32>,
    /// What the service control manager was asked, in order.
    pub services: Vec<(String, ServiceControl)>,
    /// The error every such request fails with, if it does.
    pub service_failure: Option<u32>,
}

fn norm(path: &str) -> String {
    path.trim_end_matches('\\').to_ascii_lowercase()
}

impl MemSystem {
    pub fn file(&self, path: &str) -> Option<&Vec<u8>> {
        self.files.get(&norm(path))
    }

    pub fn value(&self, key: &str, name: &str) -> Option<&(u32, Vec<u8>)> {
        self.keys.get(&norm(key))?.get(&name.to_ascii_lowercase())
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.keys.contains_key(&norm(key))
    }
}

impl System for MemSystem {
    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        self.files.get(&norm(path)).cloned()
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), u32> {
        self.files.insert(norm(path), data.to_vec());
        Ok(())
    }
    fn delete(&mut self, path: &str) -> bool {
        self.attributes.remove(&norm(path));
        self.files.remove(&norm(path)).is_some()
    }
    fn set_attributes(&mut self, path: &str, attributes: u32) {
        self.attributes.insert(norm(path), attributes);
    }
    fn create_dir(&mut self, path: &str) -> Result<(), u32> {
        self.dirs.push(norm(path));
        Ok(())
    }
    fn remove_dir(&mut self, path: &str) -> bool {
        let dir = norm(path);
        if self.files.keys().any(|f| f.starts_with(&format!("{dir}\\"))) {
            return false;
        }
        let before = self.dirs.len();
        self.dirs.retain(|d| *d != dir);
        before != self.dirs.len()
    }
    fn exists(&mut self, path: &str) -> bool {
        let p = norm(path);
        self.files.contains_key(&p) || self.dirs.contains(&p) || p.len() <= 2
    }
    fn list(&mut self, dir: &str, pattern: &str) -> Vec<String> {
        let prefix = format!("{}\\", norm(dir));
        let pattern = pattern.to_ascii_lowercase();
        self.files
            .keys()
            .filter_map(|f| f.strip_prefix(&prefix))
            .filter(|name| !name.contains('\\'))
            .filter(|name| pattern == "*" || pattern == "*.*" || **name == pattern || (pattern.starts_with("*.") && name.ends_with(&pattern[1..])))
            .map(String::from)
            .collect()
    }
    fn list_dirs(&mut self, dir: &str) -> Vec<String> {
        let prefix = format!("{}\\", norm(dir));
        self.dirs.iter().filter_map(|d| d.strip_prefix(&prefix)).filter(|name| !name.is_empty() && !name.contains('\\')).map(String::from).collect()
    }
    fn control_service(&mut self, name: &str, control: &ServiceControl) -> Result<(), u32> {
        self.services.push((name.into(), control.clone()));
        if let Some(code) = self.service_failure {
            return Err(code);
        }
        // A service deleted (and stopped) goes from the manager's key.
        if *control == ServiceControl::Delete {
            self.reg_delete_tree(&format!("{}\\{name}", super::engine::SERVICES));
        }
        Ok(())
    }
    fn reg_get(&mut self, key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
        self.value(key, name).cloned()
    }
    fn reg_set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) {
        self.reg_create(key);
        self.keys.get_mut(&norm(key)).unwrap().insert(name.to_ascii_lowercase(), (kind, data.to_vec()));
    }
    fn reg_create(&mut self, key: &str) {
        // The key and its parents.
        let key = norm(key);
        let mut at = 0;
        while let Some(found) = key[at..].find('\\') {
            self.keys.entry(key[..at + found].to_string()).or_default();
            at += found + 1;
        }
        self.keys.entry(key).or_default();
    }
    fn reg_delete_value(&mut self, key: &str, name: &str) {
        if let Some(values) = self.keys.get_mut(&norm(key)) {
            values.remove(&name.to_ascii_lowercase());
        }
    }
    fn reg_delete_tree(&mut self, key: &str) {
        let key = norm(key);
        self.keys.retain(|k, _| *k != key && !k.starts_with(&format!("{key}\\")));
    }
    fn reg_subkeys(&mut self, key: &str) -> Vec<String> {
        let prefix = format!("{}\\", norm(key));
        self.keys.keys().filter_map(|k| k.strip_prefix(&prefix)).filter(|rest| !rest.contains('\\')).map(|s| s.to_uppercase()).collect()
    }
    fn reg_value_names(&mut self, key: &str) -> Vec<String> {
        self.keys.get(&norm(key)).map(|v| v.keys().map(|n| n.to_uppercase()).collect()).unwrap_or_default()
    }
    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }
    fn set_env(&mut self, _name: &str, _value: Option<&str>) {}
    fn shortcut(&mut self, path: &str, link: &Link) -> Result<(), u32> {
        self.links.push((path.into(), link.clone()));
        self.files.insert(norm(path), b"LNK".to_vec());
        Ok(())
    }
    fn free_space(&mut self, _path: &str) -> Option<(u64, u32)> {
        self.free.map(|free| (free, if self.cluster == 0 { 4096 } else { self.cluster }))
    }
    fn breathe(&mut self) {
        self.breaths += 1;
    }
    fn now(&mut self) -> [u16; 6] {
        [2026, 11, 29, 12, 0, 0]
    }
}

/// A stored (uncompressed) cabinet of `files` in one folder.
pub fn cabinet(files: &[(&str, &[u8])]) -> Vec<u8> {
    let data: Vec<u8> = files.iter().flat_map(|(_, d)| d.iter().copied()).collect();
    let mut entries = Vec::new();
    let mut offset = 0u32;
    for (name, body) in files {
        entries.extend_from_slice(&(body.len() as u32).to_le_bytes());
        entries.extend_from_slice(&offset.to_le_bytes());
        entries.extend_from_slice(&[0, 0, 0x21, 0x50, 0, 0x60, 0x20, 0]);
        entries.extend_from_slice(name.as_bytes());
        entries.push(0);
        offset += body.len() as u32;
    }
    let files_at = 36 + 8;
    let data_at = files_at + entries.len();
    // One data block per 32 KiB.
    let blocks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(0x8000).collect() };
    let total = data_at + blocks.iter().map(|b| 8 + b.len()).sum::<usize>();
    let mut cab = Vec::new();
    cab.extend_from_slice(b"MSCF");
    cab.extend_from_slice(&0u32.to_le_bytes());
    cab.extend_from_slice(&(total as u32).to_le_bytes());
    cab.extend_from_slice(&0u32.to_le_bytes());
    cab.extend_from_slice(&(files_at as u32).to_le_bytes());
    cab.extend_from_slice(&0u32.to_le_bytes());
    cab.extend_from_slice(&[3, 1]);
    cab.extend_from_slice(&1u16.to_le_bytes());
    cab.extend_from_slice(&(files.len() as u16).to_le_bytes());
    cab.extend_from_slice(&[0, 0, 0x34, 0x12, 0, 0]);
    cab.extend_from_slice(&(data_at as u32).to_le_bytes());
    cab.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
    cab.extend_from_slice(&0u16.to_le_bytes());
    cab.extend_from_slice(&entries);
    for block in blocks {
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&(block.len() as u16).to_le_bytes());
        cab.extend_from_slice(&(block.len() as u16).to_le_bytes());
        cab.extend_from_slice(block);
    }
    cab
}

pub fn s(text: &str) -> Value {
    if text.is_empty() { Value::Null } else { Value::Str(text.into()) }
}

pub fn i(value: i32) -> Value {
    Value::Int(value)
}

pub const PRODUCT: &str = "{43B0D101-A022-48F4-9D04-BA404CEB1D53}";
pub const UPGRADE: &str = "{36F68A90-239C-34DF-B58C-64B30153CE35}";

/// A per-machine package like Visual C++'s runtime: one DLL in
/// System64Folder (from an embedded cabinet, or `cab1.cab` beside it), one
/// in a folder of its own only when CHOOSE is set, registry values, a
/// launch condition, a property set by a custom action.
pub fn package(code: &str, version: &str, embedded: bool) -> Vec<u8> {
    package_for(code, version, embedded, true)
}

/// [`package`], or (`x64` false) its 32-bit (`Intel`) form, as the x86
/// Visual C++ runtime's: its DLL in SystemFolder, its components without
/// `msidbComponentAttributes64bit`.
pub fn package_for(code: &str, version: &str, embedded: bool, x64: bool) -> Vec<u8> {
    package_with(code, version, embedded, x64, |_, _| {})
}

/// A package's tables, as [`db::build`] takes them.
pub type Tables = Vec<(&'static str, Vec<db::Column>, Vec<Vec<Value>>)>;

/// [`package_for`], with what `extra` adds to its tables and streams.
pub fn package_with(code: &str, version: &str, embedded: bool, x64: bool, extra: impl FnOnce(&mut Tables, &mut Vec<(&'static str, Vec<u8>)>)) -> Vec<u8> {
    let (system_folder, bits) = if x64 { ("System64Folder", 256) } else { ("SystemFolder", 0) };
    // Components of their own (as the two Visual C++ runtimes have).
    let (runtime, keys) = if x64 {
        ("{B33258FD-750C-3B42-8BE4-535B48E97DB4}", "{3639FCCA-5969-316D-AC18-E0C6B2B532E9}")
    } else {
        ("{0C3A2D63-8E1A-3F29-9C1B-5C6C0E8A1F42}", "{7A4D1B2E-3C5F-4E6A-8B9C-0D1E2F3A4B5C}")
    };
    let sequence = vec![db::string_column("Action", true, false), db::string_column("Condition", false, true), db::int_column("Sequence", 2, false, true)];
    let actions = [
        ("FindRelatedProducts", "", 25),
        ("AppSearch", "", 50),
        ("LaunchConditions", "", 100),
        ("SetGreeting", "", 200),
        ("CostInitialize", "", 800),
        ("FileCost", "", 900),
        ("CostFinalize", "", 1000),
        ("InstallValidate", "", 1400),
        ("InstallInitialize", "", 1500),
        ("RemoveExistingProducts", "", 1501),
        ("RemoveRegistryValues", "", 2600),
        ("RemoveFiles", "", 3500),
        ("InstallFiles", "", 4000),
        ("WriteRegistryValues", "", 5000),
        ("RegisterProduct", "", 6100),
        ("PublishProduct", "", 6400),
        ("InstallFinalize", "", 6600),
    ];
    let version_property = version.to_string();
    let mut tables: Tables = vec![
        (
            "Property",
            vec![db::string_column("Property", true, false), db::string_column("Value", false, false)],
            vec![
                vec![s("ProductCode"), s(code)],
                vec![s("UpgradeCode"), s(UPGRADE)],
                vec![s("ProductVersion"), s(&version_property)],
                vec![s("ProductName"), s("Test Runtime")],
                vec![s("Manufacturer"), s("OTW")],
                vec![s("ProductLanguage"), s("1033")],
                vec![s("ALLUSERS"), s("1")],
            ],
        ),
        ("InstallExecuteSequence", sequence, actions.iter().map(|(a, c, n)| vec![s(a), s(c), i(*n)]).collect()),
        (
            "CustomAction",
            vec![db::string_column("Action", true, false), db::int_column("Type", 2, false, false), db::string_column("Source", false, true), db::string_column("Target", false, true)],
            vec![vec![s("SetGreeting"), i(51), s("GREETING"), s("Hello [ProductName]")]],
        ),
        (
            "LaunchCondition",
            vec![db::string_column("Condition", true, false), db::string_column("Description", false, false)],
            vec![vec![s("VersionNT >= 501"), s("[ProductName] needs Windows XP.")]],
        ),
        (
            "Directory",
            vec![db::string_column("Directory", true, false), db::string_column("Directory_Parent", false, true), db::string_column("DefaultDir", false, false)],
            if x64 {
                vec![
                    vec![s("TARGETDIR"), s(""), s("SourceDir")],
                    vec![s(system_folder), s("TARGETDIR"), s("System")],
                    vec![s("APPDIR"), s("TARGETDIR"), s("APP|Test App")],
                ]
            } else {
                // The 32-bit one's in its program files folder.
                vec![
                    vec![s("TARGETDIR"), s(""), s("SourceDir")],
                    vec![s(system_folder), s("TARGETDIR"), s("System")],
                    vec![s("ProgramFilesFolder"), s("TARGETDIR"), s("PFiles")],
                    vec![s("APPDIR"), s("ProgramFilesFolder"), s("APP|Test App")],
                ]
            },
        ),
        (
            "Component",
            vec![
                db::string_column("Component", true, false),
                db::string_column("ComponentId", false, true),
                db::string_column("Directory_", false, false),
                db::int_column("Attributes", 2, false, false),
                db::string_column("Condition", false, true),
                db::string_column("KeyPath", false, true),
            ],
            vec![
                vec![s("Runtime"), s(runtime), s(system_folder), i(bits), s(""), s("runtime.dll")],
                vec![s("Chosen"), s("{22824972-0C4A-31B4-AEEF-9FC7596F1305}"), s("APPDIR"), i(0), s("CHOOSE"), s("chosen.txt")],
                vec![s("Keys"), s(keys), s("TARGETDIR"), i(4 | bits), s(""), s("regInstalled")],
            ],
        ),
        (
            "Feature",
            vec![db::string_column("Feature", true, false), db::string_column("Feature_Parent", false, true), db::int_column("Level", 2, false, false)],
            vec![vec![s("Main"), s(""), i(1)], vec![s("Never"), s(""), i(0)]],
        ),
        (
            "FeatureComponents",
            vec![db::string_column("Feature_", true, false), db::string_column("Component_", true, false)],
            vec![vec![s("Main"), s("Runtime")], vec![s("Main"), s("Chosen")], vec![s("Main"), s("Keys")]],
        ),
        (
            "File",
            vec![
                db::string_column("File", true, false),
                db::string_column("Component_", false, false),
                db::string_column("FileName", false, false),
                db::int_column("FileSize", 4, false, false),
                db::string_column("Version", false, true),
                db::int_column("Attributes", 2, false, true),
                db::int_column("Sequence", 2, false, false),
            ],
            vec![
                // (Vital and read-only: msidbFileAttributesReadOnly.)
                vec![s("runtime.dll"), s("Runtime"), s("RUNTIME.DLL|runtime.dll"), i(7), s(""), i(512 | 1), i(1)],
                vec![s("chosen.txt"), s("Chosen"), s("chosen.txt"), i(6), s(""), i(512), i(2)],
            ],
        ),
        (
            "Media",
            vec![db::int_column("DiskId", 2, true, false), db::int_column("LastSequence", 2, false, false), db::string_column("Cabinet", false, true)],
            vec![vec![i(1), i(2), s(if embedded { "#cab1.cab" } else { "cab1.cab" })]],
        ),
        (
            "Registry",
            vec![
                db::string_column("Registry", true, false),
                db::int_column("Root", 2, false, false),
                db::string_column("Key", false, false),
                db::string_column("Name", false, true),
                db::string_column("Value", false, true),
                db::string_column("Component_", false, false),
            ],
            vec![
                vec![s("regInstalled"), i(2), s("SOFTWARE\\Test\\Runtimes\\x64"), s("Installed"), s("#1"), s("Keys")],
                vec![s("regVersion"), i(2), s("SOFTWARE\\Test\\Runtimes\\x64"), s("Version"), s("v[ProductVersion]"), s("Keys")],
                vec![s("regPerMachine"), i(-1), s("Software\\Classes\\Installer\\Dependencies\\Test"), s(""), s("[ProductCode]"), s("Keys")],
                vec![s("regList"), i(2), s("SOFTWARE\\Test"), s("List"), s("a[~]b"), s("Keys")],
                // A COM class (in the 32-bit view of the classes for a
                // 32-bit component, #483).
                vec![s("regServer"), i(0), s("CLSID\\{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}\\InprocServer32"), s(""), s("[#runtime.dll]"), s("Runtime")],
            ],
        ),
        (
            "Upgrade",
            vec![
                db::string_column("UpgradeCode", true, false),
                db::string_column("VersionMin", true, true),
                db::string_column("VersionMax", true, true),
                db::string_column("Language", true, true),
                db::int_column("Attributes", 4, true, false),
                db::string_column("Remove", false, true),
                db::string_column("ActionProperty", false, false),
            ],
            vec![
                vec![s(UPGRADE), s(&version_property), s(""), s(""), i(2), s(""), s("NEWERFOUND")],
                vec![s(UPGRADE), s("1.0"), s(&version_property), s(""), i(256), s(""), s("OLDERFOUND")],
            ],
        ),
    ];
    let cab = cabinet(&[("runtime.dll", b"MZ v1.0"), ("chosen.txt", b"chosen")]);
    let summary = db::Summary { template: if x64 { "x64;1033" } else { "Intel;1033" }.into(), revision: "{11111111-2222-3333-4444-555555555555}".into(), pages: 500, words: 2, ..Default::default() };
    let mut streams: Vec<(&'static str, Vec<u8>)> = if embedded { vec![("cab1.cab", cab)] } else { Vec::new() };
    extra(&mut tables, &mut streams);
    db::build(&tables, &streams, Some(&summary))
}

/// The system properties of a 64-bit OTW with an administrator.
pub fn system() -> Vec<(String, String)> {
    [
        ("VersionNT", "603"),
        ("VersionNT64", "603"),
        ("ROOTDRIVE", "C:\\"),
        ("WindowsFolder", "C:\\WINDOWS\\"),
        ("System64Folder", "C:\\WINDOWS\\SYSTEM\\"),
        ("SystemFolder", "C:\\WINDOWS\\SysWOW64\\"),
        ("ProgramFilesFolder", "C:\\Program Files (x86)\\"),
        ("ProgramFiles64Folder", "C:\\Program Files\\"),
        ("CommonFilesFolder", "C:\\Program Files (x86)\\Common Files\\"),
        ("CommonFiles64Folder", "C:\\Program Files\\Common Files\\"),
        ("Privileged", "1"),
        ("UserSID", "S-1-5-21-1-2-3-1000"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}
