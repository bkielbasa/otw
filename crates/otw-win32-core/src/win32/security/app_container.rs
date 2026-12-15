//! The AppContainers registered on the machine (KERNELBASE's
//! AppContainerRegisterSid, USERENV's CreateAppContainerProfile): each
//! package's SID and its moniker (the name it was made from), which
//! AppContainerLookupMoniker gives back. Every process sees them.
//!
//! What Windows gives a package besides its SID (#396):
//! - its profile folder, `%LOCALAPPDATA%\Packages\<moniker>` (the `AC`
//!   folder in it with `Temp` and the internet folders, and the
//!   `LocalState`… folders), made when the package is registered. Windows
//!   puts an ACE for the package's SID and a low integrity label on it:
//!   here a folder of that name grants its package (the SID is a hash of
//!   the name, so the folder says whose it is) and is labelled low;
//! - its process's `TEMP`, `TMP` and `LOCALAPPDATA`, which point into
//!   that `AC` folder;
//! - its named objects' directory, `\Sessions\<n>\AppContainerNamedObjects\<SID>`,
//!   where a process in it creates the objects it names with no prefix
//!   or with `Local\` (`kobj::object_name_in`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use super::profile::Folders;
use super::sid::{self, Sid};
use super::token::Token;

fn registered() -> MutexGuard<'static, HashMap<Sid, String>> {
    static REGISTERED: OnceLock<Mutex<HashMap<Sid, String>>> = OnceLock::new();
    REGISTERED.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Register `package` under `moniker`: whether it was not registered yet.
pub fn register(package: &Sid, moniker: &str) -> bool {
    registered().insert(package.clone(), moniker.to_string()).is_none()
}

pub fn unregister(package: &Sid) {
    registered().remove(package);
}

/// The moniker `package` was registered under.
pub fn moniker(package: &Sid) -> Option<String> {
    registered().get(package).cloned()
}

/// The folders of a package's profile, below `Packages\<moniker>`.
pub const PROFILE_FOLDERS: &[&str] = &[
    "AC",
    "AC\\Temp",
    "AC\\INetCache",
    "AC\\INetCookies",
    "AC\\INetHistory",
    "AC\\Microsoft",
    "LocalCache",
    "LocalState",
    "RoamingState",
    "Settings",
    "SystemAppData",
    "TempState",
];

/// `%LOCALAPPDATA%\Packages` of the user `token` is.
fn packages(token: &Token) -> String {
    format!("{}\\Packages", Folders::of(token).local)
}

/// A package's profile folder (`…\AppData\Local\Packages\<moniker>`).
pub fn profile_folder(token: &Token, moniker: &str) -> String {
    format!("{}\\{moniker}", packages(token))
}

/// The folder GetAppContainerFolderPath gives, which the process's
/// `LOCALAPPDATA` names: the profile's `AC` folder.
pub fn folder(token: &Token, moniker: &str) -> String {
    format!("{}\\AC", profile_folder(token, moniker))
}

/// Make the package's profile folders on drive C: (CreateAppContainerProfile,
/// AppContainerRegisterSid).
pub fn create_profile(token: &Token, moniker: &str) {
    let root = profile_folder(token, moniker);
    for sub in PROFILE_FOLDERS {
        if let Some(host) = crate::win32::crt::host_path(format!("{root}\\{sub}").as_bytes()) {
            let _ = std::fs::create_dir_all(host);
        }
    }
}

/// Remove the package's profile folder and what is in it
/// (DeleteAppContainerProfile).
pub fn delete_profile(token: &Token, moniker: &str) {
    if moniker.is_empty() || moniker.contains(['\\', '/']) || moniker.starts_with('.') {
        return;
    }
    if let Some(host) = crate::win32::crt::host_path(profile_folder(token, moniker).as_bytes()) {
        let _ = std::fs::remove_dir_all(host);
    }
}

/// The package whose profile folder `parts` (a path on drive C:, upper
/// case components, as `access` splits it) is in: `…\PACKAGES\<moniker>\…`
/// below the user's `%LOCALAPPDATA%`. Its moniker is the folder's name.
pub fn package_of_folder(token: &Token, parts: &[String]) -> Option<Sid> {
    let base: Vec<String> = packages(token)
        .get(2..)?
        .split('\\')
        .filter(|p| !p.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    if parts.len() <= base.len() || parts[..base.len()] != base[..] {
        return None;
    }
    Some(sid::app_container(&parts[base.len()]))
}

/// The variables a process in `token`'s AppContainer has in place of
/// its user's: `LOCALAPPDATA` its `AC` folder, `TEMP` and `TMP` the
/// `Temp` folder in it. None for a token that is no registered
/// AppContainer's.
pub fn environment(token: &Token) -> Option<Vec<(&'static str, String)>> {
    let package = &token.limits.app_container.as_ref()?.package;
    let ac = folder(token, &moniker(package)?);
    let temp = format!("{ac}\\Temp");
    Some(vec![("LOCALAPPDATA", ac), ("TEMP", temp.clone()), ("TMP", temp)])
}

/// Where a package's named objects are, below its session's directory
/// (GetAppContainerNamedObjectPath).
pub fn named_object_path(package: &Sid) -> String {
    format!("AppContainerNamedObjects\\{package}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packages_folder_names_its_package() {
        // #396: the SID is a hash of the folder's name, as Windows'
        // DeriveAppContainerSidFromAppContainerName makes it.
        let alice = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        let parts = |path: &str| path.split('\\').skip(1).map(str::to_ascii_uppercase).collect::<Vec<_>>();
        let calculator = "Microsoft.WindowsCalculator_8wekyb3d8bbwe";
        assert_eq!(
            package_of_folder(&alice, &parts(&format!("C:\\Users\\Alice\\AppData\\Local\\Packages\\{calculator}\\AC\\Temp"))).map(|s| s.to_string()).as_deref(),
            Some("S-1-15-2-466767348-3739614953-2700836392-1801644223-4227750657-1087833535-2488631167")
        );
        assert_eq!(package_of_folder(&alice, &parts("C:\\Users\\Alice\\AppData\\Local\\Packages")), None);
        assert_eq!(package_of_folder(&alice, &parts("C:\\Users\\Alice\\AppData\\Local\\Temp\\Packages\\x")), None);
        assert_eq!(package_of_folder(&alice, &parts("C:\\Users\\Bob\\AppData\\Local\\Packages\\x")), None, "another user's");
        assert_eq!(folder(&alice, "fx.sb.cdm1"), "C:\\Users\\Alice\\AppData\\Local\\Packages\\fx.sb.cdm1\\AC");
        // No environment of its own for a package that is not registered,
        // or for a token in no AppContainer.
        let lowbox = alice.lowbox(super::super::token::AppContainer { package: sid::app_container("otw.unregistered"), capabilities: Vec::new(), lpac: false });
        assert_eq!(environment(&lowbox), None);
        assert_eq!(environment(&alice), None);
        assert_eq!(named_object_path(&sid::app_container("x")), format!("AppContainerNamedObjects\\{}", sid::app_container("x")));
    }

    #[test]
    fn a_registered_package_has_its_moniker() {
        let package = super::super::sid::app_container("otw.test.registered");
        assert!(register(&package, "otw.test.registered"));
        assert!(!register(&package, "otw.test.registered"), "already");
        assert_eq!(moniker(&package).as_deref(), Some("otw.test.registered"));
        unregister(&package);
        assert_eq!(moniker(&package), None);
    }
}
