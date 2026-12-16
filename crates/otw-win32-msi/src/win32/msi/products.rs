//! Installed products, as Windows Installer keeps them in the registry:
//!
//! - `HKLM\...\Installer\UserData\<SID>\Products\<packed code>\InstallProperties`
//!   (the product's facts; `S-1-5-18` for per-machine installs) and
//!   `...\Components\<packed component>\<packed product>` (key paths);
//! - `Installer\Products\<packed code>` (its name, package code, version,
//!   source list), `Installer\UpgradeCodes\<packed upgrade code>` and
//!   `Installer\Features\<packed code>`, in `HKLM\SOFTWARE\Classes` for
//!   per-machine installs, `HKCU\Software\Microsoft` for per-user ones;
//! - the entry in Add or Remove Programs (`...\Uninstall\{code}`).
//!
//! GUIDs are "packed": their hex digits reordered (each part reversed,
//! the last two bytes-wise), as Windows does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::engine::{packed_version, version, System, REG_DWORD, REG_SZ};

const USER_DATA: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData";
const MACHINE: &str = "S-1-5-18";
const MACHINE_CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Installer";
const USER_CLASSES: &str = "HKEY_CURRENT_USER\\Software\\Microsoft\\Installer";
const UNINSTALL: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

/// A GUID `{12345678-9ABC-DEF0-1234-56789ABCDEF0}` packed
/// (`87654321CBA90FED21436587A9CBED0F`); None if it is not a GUID.
pub fn pack(guid: &str) -> Option<String> {
    let hex: String = guid.trim().trim_start_matches('{').trim_end_matches('}').chars().filter(|&c| c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_ascii_uppercase();
    let mut out: String = hex[0..8].chars().rev().collect();
    out.extend(hex[8..12].chars().rev());
    out.extend(hex[12..16].chars().rev());
    for pair in hex.as_bytes()[16..].chunks(2) {
        out.push(pair[1] as char);
        out.push(pair[0] as char);
    }
    Some(out)
}

/// A packed GUID back in braces.
pub fn unpack(packed: &str) -> Option<String> {
    if packed.len() != 32 {
        return None;
    }
    let p = packed.to_ascii_uppercase();
    let rev = |s: &str| s.chars().rev().collect::<String>();
    let mut tail = String::new();
    for pair in p.as_bytes()[16..].chunks(2) {
        tail.push(pair[1] as char);
        tail.push(pair[0] as char);
    }
    Some(format!("{{{}-{}-{}-{}-{}}}", rev(&p[0..8]), rev(&p[8..12]), rev(&p[12..16]), &tail[0..4], &tail[4..]))
}

/// What is registered about an installed product.
#[derive(Clone, Debug, Default)]
pub struct Product {
    pub code: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub language: String,
    pub upgrade_code: String,
    pub package_code: String,
    /// The cached package (for removal and repair).
    pub local_package: String,
    /// Where it was installed from, and the package's file name.
    pub source: String,
    pub package_name: String,
    pub install_location: String,
    /// YYYYMMDD.
    pub install_date: String,
    pub system_component: bool,
    pub no_remove: bool,
    /// A 64-bit package's: its entry in Add or Remove Programs is in the
    /// 64-bit view, a 32-bit one's in the 32-bit view (`WOW6432Node`).
    pub x64: bool,
    pub size_kb: u32,
    pub help_link: String,
    pub about_link: String,
    /// The 32-bit program files folders it was installed with
    /// (`ProgramFilesFolder`, `CommonFilesFolder`): its removal and repair
    /// find its files there ([`installed_folders`]).
    pub program_files: String,
    pub common_files: String,
    /// Component GUIDs and their key paths.
    pub components: Vec<(String, String)>,
    pub features: Vec<String>,
}

fn string(sys: &mut dyn System, key: &str, name: &str, value: &str) {
    sys.reg_set(key, name, REG_SZ, value.as_bytes());
}

fn dword(sys: &mut dyn System, key: &str, name: &str, value: u32) {
    sys.reg_set(key, name, REG_DWORD, &value.to_le_bytes());
}

/// Register a product as installed (per-machine, or for `user`).
pub fn register(sys: &mut dyn System, product: &Product, per_machine: bool, user: &str) {
    let Some(packed) = pack(&product.code) else { return };
    let sid = if per_machine { MACHINE } else { user };
    let classes = if per_machine { MACHINE_CLASSES } else { USER_CLASSES };
    let packed_version = packed_version(&product.version);
    let [major, minor, _, _] = version(&product.version);
    let language: u32 = product.language.parse().unwrap_or(0);
    let properties = format!("{USER_DATA}\\{sid}\\Products\\{packed}\\InstallProperties");
    let uninstall = format!("{}\\{}", if product.x64 { UNINSTALL.to_string() } else { crate::win32::registry::wow64_key(UNINSTALL) }, product.code);
    for key in [properties.as_str(), uninstall.as_str()] {
        string(sys, key, "DisplayName", &product.name);
        string(sys, key, "DisplayVersion", &product.version);
        string(sys, key, "Publisher", &product.publisher);
        string(sys, key, "InstallDate", &product.install_date);
        string(sys, key, "InstallSource", &product.source);
        string(sys, key, "InstallLocation", &product.install_location);
        string(sys, key, "UninstallString", &format!("MsiExec.exe /X{}", product.code));
        string(sys, key, "ModifyPath", &format!("MsiExec.exe /I{}", product.code));
        string(sys, key, "HelpLink", &product.help_link);
        string(sys, key, "URLInfoAbout", &product.about_link);
        dword(sys, key, "Version", packed_version);
        dword(sys, key, "VersionMajor", major);
        dword(sys, key, "VersionMinor", minor);
        dword(sys, key, "Language", language);
        dword(sys, key, "WindowsInstaller", 1);
        dword(sys, key, "EstimatedSize", product.size_kb);
        if product.system_component {
            dword(sys, key, "SystemComponent", 1);
        }
        if product.no_remove {
            dword(sys, key, "NoRemove", 1);
        }
    }
    string(sys, &properties, "LocalPackage", &product.local_package);
    string(sys, &properties, PROGRAM_FILES_VALUE, &product.program_files);
    string(sys, &properties, COMMON_FILES_VALUE, &product.common_files);
    for (component, path) in &product.components {
        if let Some(packed_component) = pack(component) {
            string(sys, &format!("{USER_DATA}\\{sid}\\Components\\{packed_component}"), &packed, path);
        }
    }
    let product_key = format!("{classes}\\Products\\{packed}");
    string(sys, &product_key, "ProductName", &product.name);
    string(sys, &product_key, "PackageCode", &pack(&product.package_code).unwrap_or_default());
    dword(sys, &product_key, "Language", language);
    dword(sys, &product_key, "Version", packed_version);
    dword(sys, &product_key, "Assignment", u32::from(per_machine));
    dword(sys, &product_key, "AdvertiseFlags", 388);
    dword(sys, &product_key, "InstanceType", 0);
    let sources = format!("{product_key}\\SourceList");
    string(sys, &sources, "PackageName", &product.package_name);
    string(sys, &sources, "LastUsedSource", &format!("n;1;{}", product.source));
    string(sys, &format!("{sources}\\Net"), "1", &product.source);
    let features = format!("{classes}\\Features\\{packed}");
    for feature in &product.features {
        string(sys, &features, feature, "");
    }
    if let Some(upgrade) = pack(&product.upgrade_code) {
        string(sys, &format!("{classes}\\UpgradeCodes\\{upgrade}"), &packed, "");
    }
}

/// Take a product out of the registry.
pub fn unregister(sys: &mut dyn System, code: &str, _per_machine: bool) {
    let Some(packed) = pack(code) else { return };
    for sid in sys.reg_subkeys(USER_DATA) {
        sys.reg_delete_tree(&format!("{USER_DATA}\\{sid}\\Products\\{packed}"));
        let components = format!("{USER_DATA}\\{sid}\\Components");
        for component in sys.reg_subkeys(&components) {
            let key = format!("{components}\\{component}");
            sys.reg_delete_value(&key, &packed);
            if sys.reg_value_names(&key).is_empty() {
                sys.reg_delete_tree(&key);
            }
        }
    }
    for classes in [MACHINE_CLASSES, USER_CLASSES] {
        sys.reg_delete_tree(&format!("{classes}\\Products\\{packed}"));
        sys.reg_delete_tree(&format!("{classes}\\Features\\{packed}"));
        let upgrades = format!("{classes}\\UpgradeCodes");
        for upgrade in sys.reg_subkeys(&upgrades) {
            let key = format!("{upgrades}\\{upgrade}");
            sys.reg_delete_value(&key, &packed);
            if sys.reg_value_names(&key).is_empty() {
                sys.reg_delete_tree(&key);
            }
        }
    }
    for uninstall in [UNINSTALL.to_string(), crate::win32::registry::wow64_key(UNINSTALL)] {
        sys.reg_delete_tree(&format!("{uninstall}\\{code}"));
    }
}

/// The InstallProperties key of an installed product, if it is.
fn properties_key(sys: &mut dyn System, code: &str) -> Option<String> {
    let packed = pack(code)?;
    sys.reg_subkeys(USER_DATA)
        .into_iter()
        .map(|sid| format!("{USER_DATA}\\{sid}\\Products\\{packed}\\InstallProperties"))
        .find(|key| !sys.reg_value_names(key).is_empty())
}

fn classes_key(sys: &mut dyn System, code: &str) -> Option<String> {
    let packed = pack(code)?;
    [MACHINE_CLASSES, USER_CLASSES]
        .into_iter()
        .map(|c| format!("{c}\\Products\\{packed}"))
        .find(|key| !sys.reg_value_names(key).is_empty())
}

pub fn is_installed(sys: &mut dyn System, code: &str) -> bool {
    properties_key(sys, code).is_some()
}

/// Where OTW keeps the folders a product was installed with (its own
/// values of the product's `InstallProperties`).
const PROGRAM_FILES_VALUE: &str = "OtwProgramFilesFolder";
const COMMON_FILES_VALUE: &str = "OtwCommonFilesFolder";

/// The 32-bit program files folders (`ProgramFilesFolder`,
/// `CommonFilesFolder`) an installed product was installed with, for its
/// removal and repair: those it recorded, or for one installed before OTW
/// gave 32-bit packages the (x86) folders (#483) the 64-bit ones
/// (`ProgramFiles64Folder`, `CommonFiles64Folder` of `system`). None for
/// a product that is not installed.
pub fn installed_folders(sys: &mut dyn System, code: &str, system: &dyn Fn(&str) -> String) -> Option<[(&'static str, String); 2]> {
    let properties = properties_key(sys, code)?;
    let recorded = |sys: &mut dyn System, name: &str| sys.reg_string(&properties, name).filter(|v| !v.is_empty());
    let program_files = recorded(sys, PROGRAM_FILES_VALUE).unwrap_or_else(|| system("ProgramFiles64Folder"));
    let common_files = recorded(sys, COMMON_FILES_VALUE).unwrap_or_else(|| system("CommonFiles64Folder"));
    Some([("ProgramFilesFolder", program_files), ("CommonFilesFolder", common_files)])
}

/// Whether it was installed per-machine.
pub fn per_machine(sys: &mut dyn System, code: &str) -> bool {
    properties_key(sys, code).is_some_and(|k| k.contains(MACHINE))
}

/// A product property as MsiGetProductInfo names it.
pub fn info(sys: &mut dyn System, code: &str, property: &str) -> Option<String> {
    let properties = properties_key(sys, code)?;
    let classes = classes_key(sys, code);
    let get = |sys: &mut dyn System, key: &str, name: &str| sys.reg_string(key, name);
    Some(match property {
        "VersionString" | "DisplayVersion" => get(sys, &properties, "DisplayVersion")?,
        "InstalledProductName" | "ProductName" => get(sys, &properties, "DisplayName")?,
        "Publisher" => get(sys, &properties, "Publisher")?,
        "InstallDate" | "InstallSource" | "InstallLocation" | "LocalPackage" | "HelpLink" | "URLInfoAbout" => get(sys, &properties, property)?,
        "Version" | "Language" => get(sys, &properties, property)?.trim_start_matches('#').to_string(),
        "PackageCode" => unpack(&get(sys, classes.as_deref()?, "PackageCode")?).unwrap_or_default(),
        "PackageName" => get(sys, &format!("{}\\SourceList", classes?), "PackageName")?,
        "AssignmentType" => get(sys, classes.as_deref()?, "Assignment")?.trim_start_matches('#').to_string(),
        "ProductState" => "5".into(),
        _ => return None,
    })
}

/// The products registered for an upgrade code.
pub fn related(sys: &mut dyn System, upgrade_code: &str) -> Vec<String> {
    let Some(packed) = pack(upgrade_code) else { return Vec::new() };
    let mut out = Vec::new();
    for classes in [MACHINE_CLASSES, USER_CLASSES] {
        for name in sys.reg_value_names(&format!("{classes}\\UpgradeCodes\\{packed}")) {
            if let Some(code) = unpack(&name) {
                if is_installed(sys, &code) && !out.contains(&code) {
                    out.push(code);
                }
            }
        }
    }
    out
}

/// Every installed product.
pub fn all(sys: &mut dyn System) -> Vec<String> {
    let mut out = Vec::new();
    for sid in sys.reg_subkeys(USER_DATA) {
        for packed in sys.reg_subkeys(&format!("{USER_DATA}\\{sid}\\Products")) {
            if let Some(code) = unpack(&packed) {
                if !out.contains(&code) {
                    out.push(code);
                }
            }
        }
    }
    out
}

/// Where a component is installed: (product, key path).
pub fn component(sys: &mut dyn System, component: &str, product: Option<&str>) -> Option<(String, String)> {
    let packed_component = pack(component)?;
    let wanted = product.and_then(pack);
    for sid in sys.reg_subkeys(USER_DATA) {
        let key = format!("{USER_DATA}\\{sid}\\Components\\{packed_component}");
        for name in sys.reg_value_names(&key) {
            if wanted.as_ref().is_some_and(|w| !w.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let path = sys.reg_string(&key, &name).unwrap_or_default();
            return Some((unpack(&name)?, path));
        }
    }
    None
}

/// Whether a product's feature is installed.
pub fn feature(sys: &mut dyn System, code: &str, feature: &str) -> bool {
    let Some(packed) = pack(code) else { return false };
    [MACHINE_CLASSES, USER_CLASSES]
        .into_iter()
        .any(|c| sys.reg_value_names(&format!("{c}\\Features\\{packed}")).iter().any(|f| f == feature))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn guids_pack_as_windows_does() {
        // The Visual C++ x64 minimum runtime's product code.
        assert_eq!(pack("{43B0D101-A022-48F4-9D04-BA404CEB1D53}").as_deref(), Some("101D0B34220A4F84D940AB04C4BED135"));
        assert_eq!(unpack("101D0B34220A4F84D940AB04C4BED135").as_deref(), Some("{43B0D101-A022-48F4-9D04-BA404CEB1D53}"));
        assert_eq!(pack("not a guid"), None);
    }
}
