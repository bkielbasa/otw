//! The install engine on small packages, with a drive and registry in
//! memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::engine::*;
use super::{
    db::Database,
    products,
    testing::{self, MemSystem, PRODUCT, UPGRADE},
};

const CACHE: &str = "C:\\WINDOWS\\Installer\\1a2b.msi";

fn install(sys: &mut MemSystem, package: Vec<u8>, extra: &[(&str, &str)]) -> (u32, Session) {
    // Each package cached under a name of its own.
    let cache = CACHE.replace("1a2b", &format!("{:x}", sys.files.len()));
    sys.files.insert(cache.to_ascii_lowercase(), package.clone());
    let mut command: Vec<(String, String)> = vec![("OTW_LocalPackage".into(), cache)];
    command.extend(extra.iter().map(|(a, b)| (a.to_string(), b.to_string())));
    let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &command);
    let result = run(&mut session, sys);
    (result, session)
}

#[test]
fn installs_files_registry_and_the_product() {
    let mut sys = MemSystem::default();
    let (result, session) = install(&mut sys, testing::package(PRODUCT, "14.44.35211", true), &[]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    assert_eq!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").map(|d| d.as_slice()), Some(&b"MZ v1.0"[..]));
    // msidbFileAttributesReadOnly: the file is read-only (#773).
    assert_eq!(sys.attributes.get("c:\\windows\\system\\runtime.dll"), Some(&1));
    // Its component's condition (CHOOSE) is not met.
    assert!(sys.file("C:\\Test App\\chosen.txt").is_none());
    let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Runtimes\\x64";
    assert_eq!(sys.value(key, "Installed"), Some(&(REG_DWORD, 1u32.to_le_bytes().to_vec())));
    assert_eq!(sys.value(key, "Version"), Some(&(REG_SZ, b"v14.44.35211".to_vec())));
    assert_eq!(sys.value("HKEY_LOCAL_MACHINE\\SOFTWARE\\Test", "List"), Some(&(REG_MULTI_SZ, b"a\0b\0\0".to_vec())));
    // Root -1: per-machine, so HKLM.
    assert_eq!(sys.value("HKEY_LOCAL_MACHINE\\Software\\Classes\\Installer\\Dependencies\\Test", ""), Some(&(REG_SZ, PRODUCT.as_bytes().to_vec())));
    assert_eq!(session.prop("GREETING"), "Hello Test Runtime");
    assert!(products::is_installed(&mut sys, PRODUCT));
    assert_eq!(products::info(&mut sys, PRODUCT, "VersionString").as_deref(), Some("14.44.35211"));
    assert_eq!(products::info(&mut sys, PRODUCT, "LocalPackage").as_deref(), Some("C:\\WINDOWS\\Installer\\0.msi"));
    assert_eq!(products::related(&mut sys, UPGRADE), [PRODUCT]);
    let uninstall = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{PRODUCT}");
    assert_eq!(sys.reg_string(&uninstall, "UninstallString"), Some(format!("MsiExec.exe /X{PRODUCT}")));
    assert_eq!(products::component(&mut sys, "{B33258FD-750C-3B42-8BE4-535B48E97DB4}", None).map(|c| c.1), Some("C:\\WINDOWS\\SYSTEM\\runtime.dll".into()));
    assert!(session.messages.iter().any(|m| matches!(m, Message::ActionStart(a, _) if a == "InstallFiles")));
}

#[test]
fn components_follow_their_conditions_and_external_cabinets() {
    let mut sys = MemSystem::default();
    sys.files.insert("c:\\pkg\\cab1.cab".into(), testing::cabinet(&[("runtime.dll", b"MZ v1.0"), ("chosen.txt", b"chosen")]));
    let (result, _) = install(&mut sys, testing::package(PRODUCT, "1.0", false), &[("CHOOSE", "1")]);
    assert_eq!(result, ERROR_SUCCESS);
    assert_eq!(sys.file("C:\\Test App\\chosen.txt").map(|d| d.as_slice()), Some(&b"chosen"[..]));
    // A missing cabinet fails the install.
    let mut sys = MemSystem::default();
    let (result, _) = install(&mut sys, testing::package(PRODUCT, "1.0", false), &[]);
    assert_eq!(result, ERROR_INSTALL_SOURCE_ABSENT);
    assert!(!products::is_installed(&mut sys, PRODUCT));
}

#[test]
fn a_failed_launch_condition_leaves_nothing() {
    let mut sys = MemSystem::default();
    let (result, session) = install(&mut sys, testing::package(PRODUCT, "1.0", true), &[("VersionNT", "500")]);
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    assert!(session.messages.contains(&Message::Error("Test Runtime needs Windows XP.".into())));
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_none());
}

#[test]
fn rolls_back_a_failed_install() {
    // CHOOSE asks for a file the cabinet lacks: the DLL written first goes
    // again, and the file it replaced comes back.
    let mut sys = MemSystem::default();
    sys.files.insert("c:\\windows\\system\\runtime.dll".into(), b"old".to_vec());
    sys.files.insert("c:\\pkg\\cab1.cab".into(), testing::cabinet(&[("runtime.dll", b"MZ v1.0")]));
    let (result, _) = install(&mut sys, testing::package(PRODUCT, "1.0", false), &[("CHOOSE", "1")]);
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    assert_eq!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").map(|d| d.as_slice()), Some(&b"old"[..]));
    assert!(!products::is_installed(&mut sys, PRODUCT));
}

#[test]
fn uninstalls_by_the_cached_package() {
    let mut sys = MemSystem::default();
    let (result, _) = install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]);
    assert_eq!(result, ERROR_SUCCESS);
    assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_none());
    assert!(sys.value("HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Runtimes\\x64", "Installed").is_none());
    assert!(!products::is_installed(&mut sys, PRODUCT));
    assert!(products::related(&mut sys, UPGRADE).is_empty());
}

#[test]
fn a_newer_version_replaces_the_older_one() {
    let mut sys = MemSystem::default();
    let older = "{9B0BAA88-E15F-3A1F-ACC0-B206E9DDF71C}";
    assert_eq!(install(&mut sys, testing::package(older, "1.0", true), &[]).0, ERROR_SUCCESS);
    let (result, session) = install(&mut sys, testing::package(PRODUCT, "2.0", true), &[]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    assert_eq!(session.prop("OLDERFOUND"), older);
    assert!(session.prop("NEWERFOUND").is_empty());
    assert!(!products::is_installed(&mut sys, older));
    assert!(products::is_installed(&mut sys, PRODUCT));
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_some());
}

/// The x86 Visual C++ runtime's package after the x64 one, as on 64-bit
/// Windows (#37, #465): its 32-bit components' files go to SysWOW64
/// (SystemFolder), their `HKLM\SOFTWARE` keys and the product's entry
/// in Add or Remove Programs to the 32-bit view (`WOW6432Node`), and
/// taking it away leaves the x64 one's alone.
#[test]
fn a_32_bit_package_installs_into_the_32_bit_places() {
    const X86: &str = "{8E7B3C0E-8D2B-4A1C-9F5E-0123456789AB}";
    const WOW64: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node";
    const UNINSTALL: &str = "Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut sys = MemSystem::default();
    assert_eq!(install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]).0, ERROR_SUCCESS);
    let (result, session) = install(&mut sys, testing::package_for(X86, "1.0", true, false), &[]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    assert!(session.prop("Msix64").is_empty());
    assert!(sys.file("C:\\WINDOWS\\SysWOW64\\runtime.dll").is_some());
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_some(), "the x64 one's stays");
    let installed = |sys: &mut MemSystem, key: &str| sys.value(key, "Installed").is_some();
    assert!(installed(&mut sys, &format!("{WOW64}\\Test\\Runtimes\\x64")));
    assert!(installed(&mut sys, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Runtimes\\x64"));
    // HKLM\SOFTWARE\Classes is in both views.
    assert!(sys.value(&format!("{WOW64}\\Classes\\Installer\\Dependencies\\Test"), "").is_none());
    assert!(sys.reg_string(&format!("{WOW64}\\{UNINSTALL}\\{X86}"), "UninstallString").is_some());
    assert!(sys.reg_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{UNINSTALL}\\{X86}"), "UninstallString").is_none());
    assert!(sys.reg_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{UNINSTALL}\\{PRODUCT}"), "UninstallString").is_some());

    assert_eq!(uninstall(&mut sys, X86, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file("C:\\WINDOWS\\SysWOW64\\runtime.dll").is_none());
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_some());
    assert!(!installed(&mut sys, &format!("{WOW64}\\Test\\Runtimes\\x64")));
    assert!(installed(&mut sys, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Runtimes\\x64"));
    assert!(sys.reg_string(&format!("{WOW64}\\{UNINSTALL}\\{X86}"), "UninstallString").is_none());
    assert!(products::is_installed(&mut sys, PRODUCT) && !products::is_installed(&mut sys, X86));
}

/// #483: a 32-bit package's ProgramFilesFolder is the (x86) folder and
/// its COM classes are in the 32-bit view of the classes; the x64 one's
/// stay where they are.
#[test]
fn a_32_bit_package_installs_into_program_files_x86() {
    const X86: &str = "{8E7B3C0E-8D2B-4A1C-9F5E-0123456789AB}";
    const CLASS: &str = "CLSID\\{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}\\InprocServer32";
    let mut sys = MemSystem::default();
    assert_eq!(install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]).0, ERROR_SUCCESS);
    let (result, session) = install(&mut sys, testing::package_for(X86, "1.0", true, false), &[("CHOOSE", "1")]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    assert_eq!(session.prop("APPDIR"), "C:\\Program Files (x86)\\Test App\\");
    assert!(sys.file("C:\\Program Files (x86)\\Test App\\chosen.txt").is_some());
    let server = |sys: &mut MemSystem, root: &str| sys.reg_string(&format!("{root}\\{CLASS}"), "");
    assert_eq!(server(&mut sys, "HKEY_CLASSES_ROOT\\WOW6432Node").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\runtime.dll"));
    assert_eq!(server(&mut sys, "HKEY_CLASSES_ROOT").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\runtime.dll"), "the x64 one's stays");
    // Its removal takes what it installed there.
    assert_eq!(uninstall(&mut sys, X86, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file("C:\\Program Files (x86)\\Test App\\chosen.txt").is_none());
    assert!(server(&mut sys, "HKEY_CLASSES_ROOT\\WOW6432Node").is_none());
    assert!(server(&mut sys, "HKEY_CLASSES_ROOT").is_some());
}

/// #483: a 32-bit product installed before OTW gave 32-bit packages the
/// (x86) folders (no folders recorded) is removed from where it is,
/// `C:\Program Files`; one installed since from the folder it recorded.
#[test]
fn a_32_bit_product_from_before_is_removed_from_program_files() {
    const X86: &str = "{8E7B3C0E-8D2B-4A1C-9F5E-0123456789AB}";
    let mut sys = MemSystem::default();
    let then: Vec<(String, String)> = testing::system()
        .into_iter()
        .map(|(name, value)| match name.as_str() {
            "ProgramFilesFolder" => (name, "C:\\Program Files\\".to_string()),
            _ => (name, value),
        })
        .collect();
    let package = testing::package_for(X86, "1.0", true, false);
    sys.files.insert(CACHE.to_ascii_lowercase(), package.clone());
    let command = [("OTW_LocalPackage".to_string(), CACHE.to_string()), ("CHOOSE".to_string(), "1".to_string())];
    let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &then, &command);
    assert_eq!(run(&mut session, &mut sys), ERROR_SUCCESS, "{:#?}", session.log);
    assert!(sys.file("C:\\Program Files\\Test App\\chosen.txt").is_some());
    // As a product from before the folders were recorded.
    let properties = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData\\S-1-5-18\\Products\\{}\\InstallProperties", products::pack(X86).unwrap());
    assert_eq!(sys.reg_string(&properties, "OtwProgramFilesFolder").as_deref(), Some("C:\\Program Files\\"));
    sys.reg_delete_value(&properties, "OtwProgramFilesFolder");
    sys.reg_delete_value(&properties, "OtwCommonFilesFolder");
    assert_eq!(uninstall(&mut sys, X86, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file("C:\\Program Files\\Test App\\chosen.txt").is_none());
    assert!(!products::is_installed(&mut sys, X86));
}

#[test]
fn versions_compare_and_pack() {
    assert!(version("14.44.35211") > version("14.0.0"));
    assert_eq!(version("v6.1"), [6, 1, 0, 0]);
    assert_eq!(packed_version("14.44.35211"), 14 << 24 | 44 << 16 | 35211);
    assert!(wildcard("*.dll", "VCRUNTIME140.DLL"));
    assert!(wildcard("msvcp140_?.dll", "msvcp140_1.dll"));
    assert!(!wildcard("a?c", "abcd"));
}

/// #482: the cached package is the database without its embedded
/// cabinets, as Windows Installer caches it; it still removes the product.
#[test]
fn the_cached_package_leaves_its_embedded_cabinets_out() {
    let package = testing::package(PRODUCT, "1.0", true);
    let db = Database::open(package.clone()).unwrap();
    assert_eq!(db.embedded_cabinets(), ["cab1.cab"]);
    let cached = db.without_streams(&db.embedded_cabinets()).unwrap();
    let again = Database::open(cached.clone()).unwrap();
    assert!(again.raw_stream("cab1.cab").is_none());
    assert!(db.raw_stream("cab1.cab").is_some());
    assert_eq!(again.records("File").len(), db.records("File").len());
    assert_eq!(again.summary.revision, db.summary.revision);
    // Installed from the whole package, removed through the cached one.
    let mut sys = MemSystem::default();
    let (result, _) = install(&mut sys, package, &[]);
    assert_eq!(result, ERROR_SUCCESS);
    let cache = products::info(&mut sys, PRODUCT, "LocalPackage").unwrap();
    sys.files.insert(cache.to_ascii_lowercase(), cached);
    assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_none());
    assert!(!products::is_installed(&mut sys, PRODUCT));
}

/// Installed again (a repair) through the cached package, the files come
/// from the package it was installed from (#482).
#[test]
fn a_repair_from_the_cached_package_takes_files_from_the_source() {
    let package = testing::package(PRODUCT, "1.0", true);
    let db = Database::open(package.clone()).unwrap();
    let cached = db.without_streams(&db.embedded_cabinets()).unwrap();
    let mut sys = MemSystem::default();
    sys.files.insert("c:\\pkg\\test.msi".into(), package.clone());
    let (result, _) = install(&mut sys, package, &[]);
    assert_eq!(result, ERROR_SUCCESS);
    sys.files.remove("c:\\windows\\system\\runtime.dll");
    let cache = products::info(&mut sys, PRODUCT, "LocalPackage").unwrap();
    let mut session = Session::new(Database::open(cached).unwrap(), &cache, &testing::system(), &[("REINSTALL".into(), "ALL".into())]);
    assert_eq!(run(&mut session, &mut sys), ERROR_SUCCESS, "{:#?}", session.log);
    assert_eq!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").map(|d| d.as_slice()), Some(&b"MZ v1.0"[..]));
}

/// #482: a package whose files do not fit on the drive stops at
/// InstallValidate, before anything is written, with Windows Installer's
/// "Out of disk space" error, and installs when they fit.
#[test]
fn an_install_that_does_not_fit_stops_before_writing_anything() {
    let mut sys = MemSystem { free: Some(2048), ..Default::default() };
    let (result, session) = install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]);
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    assert_eq!(session.prop("OutOfDiskSpace"), "1");
    assert!(
        // Its file and the folder it goes in, a cluster each.
        session.messages.iter().any(|m| matches!(m, Message::Error(text) if text.starts_with("Out of disk space -- Volume: 'C:'; required space: 8 KB; available space: 2 KB"))),
        "{:#?}",
        session.messages
    );
    assert!(sys.file("C:\\WINDOWS\\SYSTEM\\runtime.dll").is_none());
    assert!(!products::is_installed(&mut sys, PRODUCT));
    let mut sys = MemSystem { free: Some(1 << 20), ..Default::default() };
    let (result, _) = install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]);
    assert_eq!(result, ERROR_SUCCESS);
}

/// #482: a file takes whole clusters of its volume. LibreOffice's 1.35 GB
/// of files did not fit in the 1.6 GB free of a drive C: of clusters of
/// 32 KiB: the costing counted 4 KiB a cluster, and the drive filled
/// half way through the install.
#[test]
fn the_space_an_install_needs_is_in_the_volumes_clusters() {
    let space = |cluster: u32, free: u64, dirs: Vec<String>| {
        let mut sys = MemSystem { free: Some(free), cluster, dirs, ..Default::default() };
        let (result, session) = install(&mut sys, testing::package(PRODUCT, "1.0", true), &[]);
        let error = session.messages.iter().find_map(|m| match m {
            Message::Error(text) if text.starts_with("Out of disk space") => Some(text.clone()),
            _ => None,
        });
        (result, error)
    };
    // A file of 7 bytes and a new folder: 64 KiB in clusters of 32 KiB.
    let (result, error) = space(32768, 60_000, Vec::new());
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    assert!(error.unwrap().contains("required space: 64 KB; available space: 58 KB"));
    assert_eq!(space(4096, 60_000, Vec::new()).0, ERROR_SUCCESS);
    // A folder that is there already takes nothing more.
    let system = "c:\\windows\\system".to_string();
    let (result, error) = space(32768, 40_000, vec!["c:".into(), "c:\\windows".into(), system]);
    assert_eq!((result, error), (ERROR_SUCCESS, None));
}

/// A package with storages of its own (LibreOffice's language transforms)
/// is cached with them, without its cabinet (#482).
#[test]
fn the_cached_package_keeps_its_storages() {
    use super::cfb::{self, Cfb, Node};
    let package = testing::package(PRODUCT, "1.0", true);
    let file = Cfb::parse(package).unwrap();
    let mut nodes: Vec<Node> = file.children(0).into_iter().map(|i| Node::Stream(file.entries[i].name.clone(), file.read(i).unwrap())).collect();
    let transform: Vec<u16> = "1031".encode_utf16().collect();
    nodes.push(Node::Storage(transform.clone(), cfb::Meta::default(), vec![Node::Stream("x".encode_utf16().collect(), b"german".to_vec())]));
    let db = Database::open(cfb::build_tree(&nodes, [1; 16])).unwrap();
    let cached = Cfb::parse(db.without_streams(&db.embedded_cabinets()).unwrap()).unwrap();
    let names: Vec<Vec<u16>> = cached.children(0).iter().map(|&i| cached.entries[i].name.clone()).collect();
    assert!(names.contains(&transform));
    let storage = cached.children(0).into_iter().find(|&i| cached.entries[i].name == transform).unwrap();
    assert_eq!(cached.read(cached.children(storage)[0]).unwrap(), b"german");
    assert_eq!(cached.entries[0].clsid, [1; 16]);
    let again = Database::open(cfb::build_tree(&nodes, [1; 16])).unwrap();
    assert!(again.raw_stream("cab1.cab").is_some());
    let cached = Database::open(db.without_streams(&db.embedded_cabinets()).unwrap()).unwrap();
    assert!(cached.raw_stream("cab1.cab").is_none());
    assert_eq!(cached.records("File").len(), 2);
}

/// A package with custom actions in the script (#673), as LibreOffice's:
/// an immediate action sets the property named after each (its
/// `CustomActionData`), then the deferred, rollback and commit DLL
/// actions are scheduled; a later change to that property is not what
/// the script holds.
fn scripted_package() -> Vec<u8> {
    use testing::{i, s};
    testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
        for (name, _, rows) in tables.iter_mut() {
            match *name {
                "CustomAction" => rows.extend([
                    vec![s("SetDeferred"), i(51), s("RegDlls"), s("[APPDIR]a.dll;[APPDIR]b.dll")],
                    vec![s("SetRollback"), i(51), s("UndoDlls"), s("undo [ProductName]")],
                    vec![s("SetCommit"), i(51), s("Finish"), s("commit [ProductVersion]")],
                    // Type 1 | msidbCustomActionTypeInScript (0x400),
                    // with _Rollback (0x100) or _Commit (0x200).
                    vec![s("RegDlls"), i(1 | 0x400), s("helper"), s("RegDLLs")],
                    vec![s("UndoDlls"), i(1 | 0x500), s("helper"), s("UnregDLLs")],
                    vec![s("Finish"), i(1 | 0x600), s("helper"), s("Finish")],
                    vec![s("Later"), i(51), s("RegDlls"), s("changed later")],
                    vec![s("Later2"), i(51), s("Finish"), s("changed later")],
                ]),
                "InstallExecuteSequence" => rows.extend(
                    [("SetDeferred", 4100), ("SetRollback", 4101), ("SetCommit", 4102), ("UndoDlls", 4200), ("RegDlls", 4300), ("Finish", 4400), ("Later", 4500), ("Later2", 4501)]
                        .iter()
                        .map(|(a, n)| vec![s(a), s(""), i(*n)]),
                ),
                _ => {}
            }
        }
    })
}

/// What each DLL action the session handed out saw of its session
/// through `MsiGetProperty` and `MsiGetMode` (as `perform` answers both
/// in-process calls and the custom action server's): its name, its
/// CustomActionData, ProductCode, UserSID, ProductName, modes 16, 17, 18,
/// and whether the product was registered by then.
type Seen = (String, String, String, String, String, [u32; 3], bool);

fn run_scripted(sys: &mut MemSystem, fail: &[&str]) -> (u32, Vec<Seen>, Session) {
    use super::api::perform;
    use super::server::Request;
    let package = scripted_package();
    sys.files.insert("c:\\windows\\installer\\s.msi".into(), package.clone());
    let command = [("OTW_LocalPackage".to_string(), "C:\\WINDOWS\\Installer\\s.msi".to_string())];
    let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &command);
    session.begin();
    let mut seen = Vec::new();
    let result = loop {
        let step = match session.step(sys) {
            Step::Custom { action, .. } => {
                let ask = |session: &mut Session, name: &str| perform(session, Request::Property(name.into())).text();
                let modes = [16, 17, 18].map(|m| perform(&mut session, Request::Mode(m)).number());
                seen.push((
                    action.clone(),
                    ask(&mut session, "CustomActionData"),
                    ask(&mut session, "ProductCode"),
                    ask(&mut session, "UserSID"),
                    ask(&mut session, "ProductName"),
                    modes,
                    products::is_installed(sys, PRODUCT),
                ));
                let code = if fail.contains(&action.as_str()) { ERROR_INSTALL_FAILURE } else { ERROR_SUCCESS };
                session.custom_done(sys, &action, code, false)
            }
            step => step,
        };
        if let Step::Done(code) = step {
            break code;
        }
    };
    (result, seen, session)
}

/// A deferred action's CustomActionData is the property named after it
/// as it was when the action was scheduled; it sees ProductCode and
/// UserSID but no other property, and MSIRUNMODE_SCHEDULED. A commit
/// action runs when InstallFinalize ends the script (the product
/// registered), MSIRUNMODE_COMMIT; the rollback action does not run.
/// After them, immediate code sees the session's properties again.
#[test]
fn custom_actions_in_the_script_see_their_custom_action_data() {
    let mut sys = MemSystem::default();
    let (result, seen, session) = run_scripted(&mut sys, &[]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    let sid = "S-1-5-21-1-2-3-1000".to_string();
    let own = |a: &str, data: &str, modes, registered| (a.to_string(), data.to_string(), PRODUCT.to_string(), sid.clone(), String::new(), modes, registered);
    assert_eq!(
        seen,
        [own("RegDlls", "C:\\Test App\\a.dll;C:\\Test App\\b.dll", [1, 0, 0], false), own("Finish", "commit 1.0", [0, 0, 1], true)]
    );
    assert!(session.running.is_none());
    assert_eq!(session.action_prop("ProductName"), "Test Runtime");
    assert_eq!(session.action_prop("RegDlls"), "changed later");
    assert!(!session.mode(16));
}

/// When the install fails, its rollback actions scheduled so far run,
/// the last first, with their CustomActionData and MSIRUNMODE_ROLLBACK;
/// commit actions do not, and the install's result is the failure's.
#[test]
fn a_failed_install_runs_its_rollback_actions() {
    let mut sys = MemSystem::default();
    let (result, seen, session) = run_scripted(&mut sys, &["RegDlls"]);
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    let names: Vec<(&str, &str, [u32; 3])> = seen.iter().map(|s| (s.0.as_str(), s.1.as_str(), s.5)).collect();
    assert_eq!(names, [("RegDlls", "C:\\Test App\\a.dll;C:\\Test App\\b.dll", [1, 0, 0]), ("UndoDlls", "undo Test Runtime", [0, 1, 0])]);
    assert!(!products::is_installed(&mut sys, PRODUCT));
    assert!(session.running.is_none());
    // A rollback action that fails changes nothing: the result is the
    // install's failure still.
    let mut sys = MemSystem::default();
    let (result, seen, _) = run_scripted(&mut sys, &["RegDlls", "UndoDlls"]);
    assert_eq!((result, seen.len()), (ERROR_INSTALL_FAILURE, 2));
}

#[test]
fn a_custom_action_type_says_when_it_runs() {
    assert_eq!(Execution::of(1), Execution::Immediate);
    assert_eq!(Execution::of(1 | 0x40 | 0x800), Execution::Immediate);
    assert_eq!(Execution::of(1 | 0x400 | 0x800), Execution::Deferred);
    // LibreOffice's reg_dlls and install_updateservice: 1 + Continue (64) +
    // InScript (1024) + NoImpersonate (2048).
    assert_eq!(Execution::of(3137), Execution::Deferred);
    assert_eq!(Execution::of(1 | 0x500), Execution::Rollback);
    assert_eq!(Execution::of(1 | 0x600), Execution::Commit);
    assert_eq!(Execution::of(0x100 | 0x200), Execution::Immediate);
}

/// A package whose launch condition needs FOUND, which a CompLocator
/// search sets from `component`'s key path: with `file`, that file beside
/// it (a Signature row); without, its folder.
fn searching_package(component: &str, file: Option<&str>, kind: Option<i32>) -> Vec<u8> {
    use super::db;
    use testing::{i, s};
    let (component, file) = (component.to_string(), file.map(str::to_string));
    testing::package_with("{6A1B2C3D-4E5F-4A6B-8C7D-9E0F1A2B3C4D}", "1.0", true, true, move |tables, _| {
        for (name, _, rows) in tables.iter_mut() {
            if *name == "LaunchCondition" {
                rows.push(vec![s("FOUND"), s("No runtime was detected.")]);
            }
        }
        tables.push(("AppSearch", vec![db::string_column("Property", true, false), db::string_column("Signature_", true, false)], vec![vec![s("FOUND"), s("RuntimeDll")]]));
        tables.push((
            "CompLocator",
            vec![db::string_column("Signature_", true, false), db::string_column("ComponentId", false, false), db::int_column("Type", 2, false, true)],
            vec![vec![s("RuntimeDll"), s(&component), kind.map_or(db::Value::Null, i)]],
        ));
        if let Some(file) = file {
            tables.push(("Signature", vec![db::string_column("Signature", true, false), db::string_column("FileName", false, false)], vec![vec![s("RuntimeDll"), s(&file)]]));
        }
    })
}

#[test]
fn app_search_finds_a_file_beside_an_installed_components_key_path() {
    // #1876: Python's Tcl/Tk package looks for python.exe through the
    // component of the executables package (ComponentSearch, FileSearch)
    // and stops with "No Python 3.15 installation was detected" without.
    let runtime = "{B33258FD-750C-3B42-8BE4-535B48E97DB4}";
    let mut sys = MemSystem::default();
    assert_eq!(install(&mut sys, testing::package(PRODUCT, "14.44.35211", true), &[]).0, ERROR_SUCCESS);
    sys.files.insert("c:\\windows\\system\\other.dll".into(), b"MZ".to_vec());
    sys.dirs.push("c:\\windows\\system".into());
    // The file named in Signature (short|long), in the key path's folder.
    let (_, session) = install(&mut sys.clone(), searching_package(runtime, Some("OTHER~1.DLL|other.dll"), None), &[]);
    assert_eq!(session.prop("FOUND"), "C:\\WINDOWS\\SYSTEM\\other.dll", "{:#?}", session.log);
    // A file that is not there, or a component nobody installed: nothing
    // found, and the launch condition stops the install.
    let (result, session) = install(&mut sys.clone(), searching_package(runtime, Some("missing.dll"), None), &[]);
    assert_eq!((result, session.prop("FOUND")), (ERROR_INSTALL_FAILURE, String::new()));
    let (result, _) = install(&mut sys.clone(), searching_package("{00000000-1111-2222-3333-444444444444}", Some("other.dll"), None), &[]);
    assert_eq!(result, ERROR_INSTALL_FAILURE);
    // No Signature row and Type 1: the key path's folder.
    let (_, session) = install(&mut sys.clone(), searching_package(runtime, None, Some(1)), &[]);
    assert_eq!(session.prop("FOUND"), "C:\\WINDOWS\\SYSTEM\\");
}

/// #38: a shortcut's icon (the Icon table's, which PublishProduct copies
/// to the product's folder under the Windows Installer folder), icon
/// index and show command; the icon goes with the product.
#[test]
fn shortcuts_get_their_icon_and_show_command() {
    use super::db;
    use testing::{i, s};
    let package = testing::package_with(PRODUCT, "1.0", true, true, |tables, streams| {
        for (name, _, rows) in tables.iter_mut() {
            if *name == "InstallExecuteSequence" {
                rows.extend([vec![s("RemoveShortcuts"), s(""), i(3200)], vec![s("CreateShortcuts"), s(""), i(4500)]]);
            }
        }
        let text = |name: &'static str| db::string_column(name, false, true);
        let int = |name: &'static str| db::int_column(name, 2, false, true);
        tables.push((
            "Shortcut",
            vec![
                db::string_column("Shortcut", true, false),
                db::string_column("Directory_", false, false),
                db::string_column("Name", false, false),
                db::string_column("Component_", false, false),
                db::string_column("Target", false, false),
                text("Arguments"),
                text("Description"),
                int("Hotkey"),
                text("Icon_"),
                int("IconIndex"),
                int("ShowCmd"),
                text("WkDir"),
            ],
            vec![
                // Advertised (a feature): the component's key file.
                vec![s("Adv"), s("APPDIR"), s("RUN|Run it"), s("Runtime"), s("Main"), s("-x"), s("Runs it"), db::Value::Null, s("app.dll"), i(2), i(3), s("APPDIR")],
                vec![s("Plain"), s("APPDIR"), s("plain"), s("Runtime"), s("[#runtime.dll]"), s(""), s(""), db::Value::Null, s(""), db::Value::Null, db::Value::Null, s("")],
            ],
        ));
        tables.push(("Icon", vec![db::string_column("Name", true, false), db::binary_column("Data")], vec![vec![s("app.dll"), db::Value::Stream(String::new())]]));
        streams.push(("Icon.app.dll", b"MZ icon".to_vec()));
    });
    let mut sys = MemSystem::default();
    let (result, session) = install(&mut sys, package, &[]);
    assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
    let icon = format!("C:\\WINDOWS\\Installer\\{PRODUCT}\\app.dll");
    let runtime = "C:\\WINDOWS\\SYSTEM\\runtime.dll".to_string();
    let advertised = Link { target: runtime.clone(), arguments: "-x".into(), description: "Runs it".into(), directory: "C:\\Test App\\".into(), icon: icon.clone(), icon_index: 2, show: 3 };
    let plain = Link { target: runtime, ..Link::default() };
    assert_eq!(sys.links, [("C:\\Test App\\Run it.lnk".to_string(), advertised), ("C:\\Test App\\plain.lnk".to_string(), plain)]);
    assert_eq!(sys.file(&icon).map(|d| d.as_slice()), Some(&b"MZ icon"[..]));
    assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
    assert!(sys.file(&icon).is_none() && sys.file("C:\\Test App\\Run it.lnk").is_none());
}
