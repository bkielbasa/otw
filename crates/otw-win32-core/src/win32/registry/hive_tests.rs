//! Tests of the tree's seeding, saving, sharing between processes and new users' keys.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::testing::{Calls, HKLM, drive, user};

#[test]
fn windows_nt_keys_are_for_nt_programs() {
    let mut registry = Registry {
        file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: false,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    // What an earlier run saved, when every process was told of one.
    let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
    registry.root.create(&environment);
    registry.root.find_mut(&environment).unwrap().set_value("NUMBER_OF_PROCESSORS", REG_SZ, sz(b"99"));
    registry.seed_nt();
    // As many processors as a new process is told of (#435).
    let told = crate::win32::machine_processors().to_string();
    assert_eq!(registry.root.find(&environment).unwrap().value("NUMBER_OF_PROCESSORS").map(|v| v.data.clone()), Some(sz(told.as_bytes())));
    let key = registry.root.find(&split(NT_CURRENT_VERSION)).unwrap();
    assert_eq!(key.value("currentbuildnumber").map(|v| v.data.clone()), Some(sz(b"19045")));
    assert_eq!(key.value("CurrentMajorVersionNumber").map(|v| (v.kind, v.data.clone())), Some((REG_DWORD, 10u32.to_le_bytes().to_vec())));
    assert!(hidden_from_95(&split("HKEY_LOCAL_MACHINE\\software\\Microsoft\\windows nt\\CurrentVersion")));
    assert!(hidden_from_95(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT")));
    assert!(!hidden_from_95(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion")));
}

#[test]
fn font_substitutes_name_the_fonts_standing_in() {
    let mut registry = Registry {
        file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: false,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    registry.seed_nt();
    let path = split(FONT_SUBSTITUTES);
    let value = |registry: &Registry, name: &str| registry.root.find(&path).unwrap().value(name).map(|v| v.data.clone());
    // Windows' own, and OTW's stand-ins.
    assert_eq!(value(&registry, "MS Shell Dlg 2"), Some(sz(b"Tahoma")));
    assert_eq!(value(&registry, "Helv"), Some(sz(b"MS Sans Serif")));
    assert_eq!(value(&registry, "Calibri"), Some(sz(b"Carlito")));
    assert_eq!(value(&registry, "Cambria"), Some(sz(b"Caladea")));
    assert_eq!(value(&registry, "Segoe UI"), Some(sz(b"Selawik")));
    assert_eq!(value(&registry, "Arial"), Some(sz(b"Liberation Sans")));
    assert_eq!(value(&registry, "Consolas"), Some(sz(b"Inconsolata SemiExpanded")));
    assert_eq!(value(&registry, "SimSun"), Some(sz(b"Droid Sans Fallback")));
    assert_eq!(value(&registry, "Tahoma"), None, "Wine's Tahoma is Tahoma");
    // The fonts linked to each face (#107).
    let links = split(SYSTEM_LINK);
    let link = |registry: &Registry, name: &str| registry.root.find(&links).unwrap().value(name).map(|v| (v.kind, v.data.clone()));
    assert_eq!(
        link(&registry, "Segoe UI"),
        Some((REG_MULTI_SZ, b"DEJAVUSANS.TTF,DejaVu Sans\0DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback\0NANUMGOTHIC-REGULAR.TTF,NanumGothic\0NOTOEMOJI-REGULAR.TTF,Noto Emoji\0\0".to_vec()))
    );
    assert!(link(&registry, "SimSun").is_some_and(|(_, d)| d.starts_with(b"LIBERATIONSANS-REGULAR.TTF,Liberation Sans\0")));
    // The files of the fonts, by their Windows names (#2803).
    let fonts = split(FONTS);
    let file = |registry: &Registry, name: &str| registry.root.find(&fonts).unwrap().value(name).map(|v| (v.kind, v.data.clone()));
    assert_eq!(file(&registry, "Segoe UI (TrueType)"), Some((REG_SZ, sz(b"SELAWK.TTF"))));
    // A user's change stays, and so does a font installed as Arial.
    registry.root.find_mut(&path).unwrap().set_value("Calibri", REG_SZ, sz(b"DejaVu Sans"));
    registry.root.find_mut(&fonts).unwrap().set_value("Arial (TrueType)", REG_SZ, sz(b"arial.ttf"));
    registry.seed_nt();
    assert_eq!(value(&registry, "Calibri"), Some(sz(b"DejaVu Sans")));
    assert_eq!(file(&registry, "Arial (TrueType)"), Some((REG_SZ, sz(b"arial.ttf"))));
}

#[test]
fn changes_under_shared_subtrees_are_noticed() {
    assert!(is_shared(&split(&format!("{}\\FirewallRules", SHARED[0]))));
    assert!(is_shared(&split(&SHARED[0].to_ascii_lowercase())));
    // Deleting a key that holds the subtree deletes it.
    assert!(is_shared(&split("HKEY_LOCAL_MACHINE\\SYSTEM")));
    assert!(!is_shared(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft")));
    assert!(!is_shared(&split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Tcpip")));
}

#[test]
fn shared_subtrees_are_replaced_whole() {
    let path = split(&format!("{}\\FirewallRules", SHARED[0]));
    let mut ours = Key::default();
    ours.create(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Mine"));
    ours.create(&path);
    ours.find_mut(&path).unwrap().set_value("Old", REG_SZ, sz(b"x"));
    let mut disk = Key::default();
    disk.create(&path);
    disk.find_mut(&path).unwrap().set_value("New", REG_SZ, sz(b"y"));
    replace_subtree(&mut ours, &path, disk.find(&path));
    let rules = ours.find(&path).unwrap();
    assert!(rules.value("Old").is_none());
    assert_eq!(rules.value("New").unwrap().data, sz(b"y"));
    // The rest of the tree stays.
    assert!(ours.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Mine")).is_some());
    // A subtree missing from the source goes.
    replace_subtree(&mut ours, &path, None);
    assert!(ours.find(&path).is_none());
    assert!(ours.find(&split(SHARED[0])).is_some());
}

#[test]
fn processes_running_side_by_side_share_one_tree() {
    // A program started alongside its parent (a host thread of its
    // own) writes; the parent reads it at once, and its own save does
    // not write the child's change over.
    let root = crate::win32::crt::TestDir::drive("registry-alongside").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    const KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Alongside";
    set_string(KEY, "Parent", b"1");
    let child_root = root.clone();
    std::thread::spawn(move || {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(child_root));
        assert_eq!(query(KEY, "Parent").map(|(_, data)| data), Some(b"1".to_vec()), "the parent's unsaved change");
        set_string(KEY, "Child", b"2");
    })
    .join()
    .unwrap();
    assert_eq!(query(KEY, "Child").map(|(_, data)| data), Some(b"2".to_vec()));
    flush();
    let text = std::fs::read_to_string(root.join("WINDOWS/REGISTRY.REG")).unwrap();
    assert!(text.contains("\"Parent\"=\"1\"") && text.contains("\"Child\"=\"2\""));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_net_framework_on_drive_c_has_its_installers_keys() {
    // Unpacked onto drive C:, the framework is installed: its
    // installer's keys are there (the shim looks the `.config`'s sku up
    // under SKUs; installers check NDP\v4\Full's Release).
    let root = crate::win32::crt::TestDir::drive("registry-netfx").kept();
    let framework = root.join("WINDOWS/Microsoft.NET/Framework64/v4.0.30319");
    std::fs::create_dir_all(&framework).unwrap();
    std::fs::write(framework.join("clr.dll"), b"MZ").unwrap();
    const FULL: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full";
    assert_eq!(query(FULL, "Release").map(|(kind, data)| (kind, data)), Some((REG_DWORD, 528_049u32.to_le_bytes().to_vec())));
    assert_eq!(query(FULL, "Version").map(|(_, data)| data), Some(b"4.8.03761".to_vec()));
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework\\v4.0.30319\\SKUs\\.NETFramework,Version=v4.8"));
    assert_eq!(
        query("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework", "InstallRoot").map(|(_, data)| data),
        Some(b"C:\\WINDOWS\\Microsoft.NET\\Framework64\\".to_vec())
    );
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
    // Without it, none of them.
    let root = crate::win32::crt::TestDir::drive("registry-no-netfx").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    assert!(!key_exists(FULL));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn registries_of_drives_no_longer_used_are_saved_and_let_go() {
    let dir = crate::win32::crt::TestDir::new("registry-kept").kept();
    let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
    let files: Vec<PathBuf> = (0..=KEPT).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
    let empty = |file: PathBuf| Registry {
        file,
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: true,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    for file in &files {
        take_registry(&mut registries, file.clone(), empty);
    }
    assert_eq!(registries.kept.len(), KEPT);
    // The first was saved as it went.
    assert!(files[0].is_file());
    assert!(!files[1].is_file());
    // Using one again makes it the most recently used, without loading.
    let again = take_registry(&mut registries, files[1].clone(), |_| unreachable!());
    assert_eq!(again.file, files[1]);
    assert_eq!(registries.kept.last().map(|r| r.file.clone()), Some(files[1].clone()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #190: a test's drive is removed as the test ends, its registry's
/// tree still unsaved in the process-wide cache. Let go later (another
/// test loading its own), the tree must not make that drive again
/// just to hold `WINDOWS\REGISTRY.REG`.
#[test]
fn a_tree_let_go_after_its_drive_went_away_does_not_make_it_again() {
    let dir = crate::win32::crt::TestDir::new("registry-gone").kept();
    let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
    let gone = dir.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let empty = |file: PathBuf| Registry {
        file,
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: true,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    take_registry(&mut registries, gone.join("WINDOWS/REGISTRY.REG"), empty);
    std::fs::remove_dir_all(&gone).unwrap();
    let others: Vec<PathBuf> = (1..=KEPT).map(|i| dir.join(format!("{i}/WINDOWS/REGISTRY.REG"))).collect();
    for (i, file) in others.iter().enumerate() {
        std::fs::create_dir_all(dir.join(format!("{}", i + 1))).unwrap();
        take_registry(&mut registries, file.clone(), empty);
    }
    assert!(registries.kept.iter().all(|r| !r.file.starts_with(&gone)), "let go");
    assert!(!gone.exists(), "the drive is not made again");
    // A drive that is there gets its WINDOWS folder made and the file.
    take_registry(&mut registries, dir.join("extra/WINDOWS/REGISTRY.REG"), empty);
    assert!(others[0].is_file(), "saved as it went");
}

/// #121: a helper process's host thread (read-only) whose call lets
/// another drive's registry go still writes that registry's unsaved
/// changes: they are other processes' (every process of a drive works
/// on the one tree), and the tree is dropped right after.
#[test]
fn a_registry_let_go_by_a_read_only_thread_is_saved() {
    let dir = crate::win32::crt::TestDir::new("registry-let-go-read-only").kept();
    let files: Vec<PathBuf> = (0..=KEPT).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
    let path = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW\\Unsaved");
    let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
    // A process on the first drive changes a key and has not saved.
    let r = take_registry(&mut registries, files[0].clone(), Registry::load);
    r.root.create(&path);
    r.changed(&path);
    let mut registries = std::thread::spawn(move || {
        // A helper process's thread uses eight other drives: the
        // first's tree is let go.
        set_read_only();
        for file in &files[1..] {
            take_registry(&mut registries, file.clone(), Registry::load);
        }
        registries
    })
    .join()
    .unwrap();
    let first = dir.join("0/REGISTRY.REG");
    assert!(registries.kept.iter().all(|r| r.file != first));
    let disk = parse(&String::from_utf8_lossy(&std::fs::read(&first).expect("saved as it was let go")));
    assert!(disk.find(&path).is_some());
    // Loaded again, the change is there.
    let r = take_registry(&mut registries, first.clone(), Registry::load);
    assert!(r.root.find(&path).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #117: a process's keys on a drive whose registry was let go (more
/// than `KEPT` drives used since) are still its keys when it comes back.
#[test]
fn keys_stay_open_while_their_registry_is_let_go() {
    let dir = crate::win32::crt::TestDir::new("registry-let-go").kept();
    let mut registries = Registries { kept: Vec::new(), let_go: std::collections::BTreeMap::new() };
    let files: Vec<PathBuf> = (0..=KEPT + 1).map(|i| dir.join(format!("{i}/REGISTRY.REG"))).collect();
    let path = split("HKEY_USERS\\.DEFAULT\\Software\\OTW\\Kept");
    let r = take_registry(&mut registries, files[0].clone(), Registry::load);
    r.root.create(&path);
    r.changed(&path);
    let handle = r.open(path.clone());
    r.transactions.active.insert(7, Transaction::default());
    // Nine other drives: the first's tree is saved and let go.
    for file in &files[1..] {
        take_registry(&mut registries, file.clone(), Registry::load);
    }
    assert!(registries.kept.iter().all(|r| r.file != files[0]));
    // Back on the first drive: loaded again, with the key still open.
    let r = take_registry(&mut registries, files[0].clone(), Registry::load);
    assert_eq!(r.path(handle), Some(path.clone()));
    assert!(r.root.find(&path).is_some());
    assert!(r.transactions.active.contains_key(&7));
    // New keys get handles of their own.
    assert_ne!(r.open(path.clone()), handle);
    assert!(!registries.let_go.contains_key(&files[0]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn processes_see_each_others_shared_changes_at_once() {
    let dir = crate::win32::crt::TestDir::new("registry-shared").kept();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("REGISTRY.REG");
    let mut first = Registry::load(file.clone());
    first.save();
    let mut second = Registry::load(file.clone());
    let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
    // The second process has a change of its own it has not saved.
    second.root.create(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second"));
    second.changed(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second"));
    assert!(!second.shared_dirty);
    // The first adds a rule: it is on the drive at once.
    first.root.create(&rules);
    first.root.find_mut(&rules).unwrap().set_value("R1", REG_SZ, sz(b"v2.10|Action=Allow|"));
    first.changed(&rules);
    assert!(first.shared_dirty);
    first.publish_shared();
    assert!(!first.shared_dirty);
    assert_eq!(first.synced, file_generation(&file));
    // The second takes it (keeping its own change), and saving keeps it.
    second.sync_shared();
    assert!(second.root.find(&rules).and_then(|k| k.value("R1")).is_some());
    assert!(second.root.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second")).is_some());
    second.save();
    let disk = parse(&String::from_utf8_lossy(&std::fs::read(&file).unwrap()));
    assert!(disk.find(&rules).and_then(|k| k.value("R1")).is_some());
    assert!(disk.find(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Second")).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #123: a helper process's host thread (read-only) changing a shared
/// subtree publishes it like any other: another drive's publish
/// afterwards does not take it back, and other processes see it.
#[test]
fn a_read_only_threads_shared_change_is_published_and_kept() {
    let dir = crate::win32::crt::TestDir::new("registry-shared-read-only").kept();
    std::fs::create_dir_all(dir.join("C")).unwrap();
    std::fs::create_dir_all(dir.join("D")).unwrap();
    let file = dir.join("C/REGISTRY.REG");
    let mut registry = Registry::load(file.clone());
    registry.save();
    let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
    let firewall = shared_generation();
    let mut registry = std::thread::spawn(move || {
        set_read_only();
        registry.root.create(&rules);
        registry.root.find_mut(&rules).unwrap().set_value("Helper", REG_SZ, sz(b"v2.10|Action=Block|"));
        registry.changed(&rules);
        registry.publish_shared();
        registry
    })
    .join()
    .unwrap();
    let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
    // On the drive, for every process (and their firewall caches).
    let disk = parse(&String::from_utf8_lossy(&std::fs::read(&file).unwrap()));
    assert!(disk.find(&rules).and_then(|k| k.value("Helper")).is_some(), "published");
    assert!(shared_generation() > firewall);
    // Another drive publishes its own shared subtree.
    let mut other = Registry::load(dir.join("D/REGISTRY.REG"));
    other.root.create(&rules);
    other.changed(&rules);
    other.publish_shared();
    registry.sync_shared();
    assert!(registry.root.find(&rules).and_then(|k| k.value("Helper")).is_some(), "kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #123: a shared change not on the drive yet (its publish failed) is
/// not replaced by what is there.
#[test]
fn an_unpublished_shared_change_is_not_synced_over() {
    let dir = crate::win32::crt::TestDir::new("registry-shared-unpublished").kept();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("REGISTRY.REG");
    let mut first = Registry::load(file.clone());
    first.save();
    let mut second = Registry::load(file.clone());
    let rules = split(&format!("{}\\FirewallRules", SHARED[0]));
    // The first's change is still only in memory.
    first.root.create(&rules);
    first.root.find_mut(&rules).unwrap().set_value("Mine", REG_SZ, sz(b"x"));
    first.changed(&rules);
    assert!(first.shared_dirty);
    // The second publishes meanwhile.
    second.root.create(&rules);
    second.root.find_mut(&rules).unwrap().set_value("Theirs", REG_SZ, sz(b"y"));
    second.changed(&rules);
    second.publish_shared();
    first.sync_shared();
    assert!(first.root.find(&rules).and_then(|k| k.value("Mine")).is_some());
    assert!(first.shared_dirty, "still to be published");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_users_get_shell_folders_in_their_profile() {
    let root = drive("shellfolders");
    let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1006";
    let folders = crate::win32::security::profile::Folders::of_profile("C:\\Users\\Bob");
    ensure_user_hive(hkcu);
    ensure_shell_folders(hkcu, &folders);
    let key = |which: &str| format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\{which}");
    assert_eq!(
        query(&key("Shell Folders"), "Cache").unwrap(),
        (REG_SZ, b"C:\\Users\\Bob\\AppData\\Local\\Microsoft\\Windows\\INetCache".to_vec())
    );
    assert_eq!(query(&key("Shell Folders"), "Local AppData").unwrap().1, b"C:\\Users\\Bob\\AppData\\Local");
    assert_eq!(query(&key("Shell Folders"), "Cookies").unwrap().1, b"C:\\Users\\Bob\\AppData\\Roaming\\Microsoft\\Windows\\Cookies");
    assert_eq!(
        query(&key("User Shell Folders"), "History").unwrap(),
        (REG_EXPAND_SZ, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\History".to_vec())
    );
    assert_eq!(query(&key("User Shell Folders"), "AppData").unwrap().1, b"%USERPROFILE%\\AppData\\Roaming");
    // What the user changed stays.
    set(&key("User Shell Folders"), "Personal", REG_EXPAND_SZ, b"D:\\Docs");
    ensure_shell_folders(hkcu, &folders);
    assert_eq!(query(&key("User Shell Folders"), "Personal").unwrap().1, b"D:\\Docs");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ie3s_cache_settings_name_each_users_profile() {
    let root = drive("iecache");
    ensure_internet_cache_settings();
    let cache = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache";
    assert_eq!(
        query(&format!("{cache}\\Paths"), "Directory").unwrap(),
        (REG_EXPAND_SZ, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache".to_vec())
    );
    assert_eq!(query(&format!("{cache}\\Paths"), "Paths").unwrap(), (REG_DWORD, 4u32.to_le_bytes().to_vec()));
    for index in 1..=4 {
        let (kind, path) = query(&format!("{cache}\\Paths\\path{index}"), "CachePath").unwrap();
        assert_eq!(kind, REG_EXPAND_SZ);
        assert_eq!(path, format!("%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache\\Cache{index}").into_bytes());
        // WinInet gives up on a path without its limit.
        assert!(query(&format!("{cache}\\Paths\\path{index}"), "CacheLimit").is_some());
    }
    assert_eq!(query(&format!("{cache}\\Special Paths\\Cookies"), "Directory").unwrap().1, b"%USERPROFILE%\\AppData\\Roaming\\Microsoft\\Windows\\Cookies");
    assert_eq!(query(&format!("{cache}\\Special Paths\\History"), "Directory").unwrap().1, b"%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\History");
    assert!(query(&format!("{cache}\\Special Paths\\History"), "CacheLimit").is_some());
    // Settings already there stay.
    set(&format!("{cache}\\Paths"), "Directory", REG_SZ, b"D:\\Cache");
    ensure_internet_cache_settings();
    assert_eq!(query(&format!("{cache}\\Paths"), "Directory").unwrap().1, b"D:\\Cache");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_standard_user_opens_ie3s_cache_settings_for_writing_as_a_read() {
    let root = drive("iecacheopen");
    ensure_internet_cache_settings();
    let mut bob = Calls::new(user(1001, false));
    // KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_CREATE_SUB_KEY |
    // KEY_ENUMERATE_SUB_KEYS, as WinInet asks.
    let cache = bob.open(HKLM, "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache", 0xF).unwrap();
    let paths = bob.open(cache, "Paths", 0xF).unwrap();
    // Reading through it works; writing does not.
    assert_eq!(bob.get(paths, "Directory").as_deref(), Some("%USERPROFILE%\\AppData\\Local\\Microsoft\\Windows\\INetCache"));
    assert_eq!(bob.set(paths, "Directory", "C:\\Elsewhere"), ACCESS_DENIED);
    assert_eq!(bob.create(cache, "New"), Err(ACCESS_DENIED));
    // Other machine keys stay refused.
    assert_eq!(bob.open(HKLM, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion", 0xF), Err(ACCESS_DENIED));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn new_users_start_from_the_defaults() {
    let root = drive("hive");
    set("HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop", "Wallpaper", REG_SZ, b"(None)");
    ensure_user_hive("HKEY_USERS\\S-1-5-21-1-2-3-1005");
    assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper").unwrap().1, b"(None)");
    // Only once: what the user changed stays.
    set("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper", REG_SZ, b"x.bmp");
    ensure_user_hive("HKEY_USERS\\S-1-5-21-1-2-3-1005");
    assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1005\\Control Panel\\Desktop", "Wallpaper").unwrap().1, b"x.bmp");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// On an ARM64 machine the registry describes its processor as Windows on
/// ARM does (#1345): a CentralProcessor key per processor with the
/// machine's values, the system's identifier, and the session manager's
/// processor variables (ARM64, not AMD64). An x64 machine's as x64
/// Windows from its CPUID (#1346): windows-2025's AMD EPYC.
#[test]
fn the_registry_describes_the_machines_processor() {
    let empty = || Registry {
        file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: false,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
    crate::win32::processor::set_x64_machine(crate::win32::machine_tests::epyc_9v74());
    let mut x64 = empty();
    x64.seed_nt();
    crate::win32::processor::forget_x64_machine();
    let session = x64.root.find(&environment).unwrap();
    let theirs = |name: &str| crate::win32::machine_tests::windows("windows-2025 x64", name);
    assert_eq!(session.value("PROCESSOR_ARCHITECTURE").map(|v| v.data.clone()), Some(sz(b"AMD64")));
    for name in ["PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION"] {
        assert_eq!(session.value(name).map(|v| v.data.clone()), Some(sz(theirs(&format!("env.{name}")).as_bytes())), "{name}");
    }
    for index in 0..crate::win32::machine_processors().clamp(1, 64) {
        let key = x64.root.find(&split(&format!("HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\{index}"))).unwrap();
        for name in ["Identifier", "ProcessorNameString", "VendorIdentifier"] {
            let value = key.value(name).unwrap();
            assert_eq!((value.kind, value.data.clone()), (REG_SZ, sz(theirs(&format!("reg.{name}")).trim_start_matches("REG_SZ:").as_bytes())), "{name}");
        }
    }
    let system = x64.root.find(&split("HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System")).unwrap();
    assert_eq!(system.value("Identifier").map(|v| v.data.clone()), Some(sz(b"AT/AT COMPATIBLE")));

    crate::win32::set_arm_machine(crate::win32::machine_tests::cobalt_200());
    let mut arm = empty();
    arm.seed_nt();
    crate::win32::processor::forget_arm_machine();
    let section = "windows-11-arm x86";
    let theirs = |name: &str| crate::win32::machine_tests::windows(section, name);
    let session = arm.root.find(&environment).unwrap();
    assert_eq!(session.value("PROCESSOR_ARCHITECTURE").map(|v| v.data.clone()), Some(sz(b"ARM64")));
    assert_eq!(session.value("PROCESSOR_LEVEL").map(|v| v.data.clone()), Some(sz(theirs("env.PROCESSOR_LEVEL").as_bytes())));
    for index in 0..crate::win32::machine_processors().clamp(1, 64) {
        let key = arm.root.find(&split(&format!("HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\{index}"))).unwrap();
        let identifier = key.value("Identifier").unwrap();
        assert_eq!((identifier.kind, identifier.data.clone()), (REG_SZ, sz(theirs("reg.Identifier").trim_start_matches("REG_SZ:").as_bytes())));
        let midr = key.value("CP 4000").unwrap();
        assert_eq!((midr.kind, midr.data.clone()), (REG_QWORD, 0x410F_D841u64.to_le_bytes().to_vec()));
        assert_eq!(key.value("~MHz").map(|v| v.kind), Some(REG_DWORD));
    }
    let system = arm.root.find(&split("HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System")).unwrap();
    assert_eq!(system.value("Identifier").map(|v| v.data.clone()), Some(sz(b"ARM processor family")));
}

/// The keyboard layouts' keys (#2164, `reg2162.c`): each layout OTW has,
/// with its DLL and name, and each user's `Keyboard Layout` (GDK warns
/// without `Substitutes`); what a user's `Preload` lists stays.
#[test]
fn keyboard_layout_keys_are_seeded_for_the_machine_and_each_user() {
    let mut registry = Registry {
        file: std::path::PathBuf::from("/nonexistent/REGISTRY.REG"),
        root: Key::default(),
        handles: HashMap::new(),
        next_handle: 0x0C00_0010,
        dirty: false,
        saved: Instant::now(),
        shared_dirty: false,
        synced: 0,
        transactions: Transactions::default(),
    };
    // A user of an earlier run, with a list of their own, and their classes.
    let theirs = split("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Keyboard Layout\\Preload");
    registry.root.create(&theirs);
    registry.root.find_mut(&theirs).unwrap().set_value("1", REG_SZ, sz(b"00000415"));
    registry.root.create(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001_Classes"));
    registry.seed_nt();
    let value = |registry: &Registry, path: &str, name: &str| registry.root.find(&split(path)).and_then(|k| k.value(name)).map(|v| (v.kind, v.data.clone()));
    let us = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\00000409";
    assert_eq!(value(&registry, us, "Layout File"), Some((REG_SZ, sz(b"KBDUS.DLL"))));
    assert_eq!(value(&registry, us, "Layout Text"), Some((REG_SZ, sz(b"US"))));
    assert_eq!(value(&registry, us, "Layout Id"), None);
    let p214 = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\00010415";
    assert_eq!(value(&registry, p214, "Layout File"), Some((REG_SZ, sz(b"KBDPL.DLL"))));
    assert_eq!(value(&registry, p214, "Layout Id"), Some((REG_SZ, sz(b"0007"))));
    let layouts = registry.root.find(&split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts")).unwrap();
    assert_eq!(layouts.subkeys.len(), crate::win32::kbdlayout::LAYOUTS.len());
    for user in ["HKEY_USERS\\.DEFAULT", "HKEY_USERS\\S-1-5-21-1-2-3-1001"] {
        for sub in ["Substitutes", "Toggle", "Preload"] {
            assert!(registry.root.find(&split(&format!("{user}\\Keyboard Layout\\{sub}"))).is_some(), "{user} {sub}");
        }
    }
    let (preload, _) = crate::win32::kbddll::preload(&crate::win32::kbdlayout::loaded());
    let first = &preload[0].1;
    assert_eq!(value(&registry, "HKEY_USERS\\.DEFAULT\\Keyboard Layout\\Preload", "1"), Some((REG_SZ, sz(first.as_bytes()))));
    assert_eq!(value(&registry, "HKEY_USERS\\S-1-5-21-1-2-3-1001\\Keyboard Layout\\Preload", "1"), Some((REG_SZ, sz(b"00000415"))));
    assert!(registry.root.find(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001_Classes\\Keyboard Layout")).is_none());
    // Seeded again (the next run): the same.
    registry.seed_nt();
    assert_eq!(value(&registry, "HKEY_USERS\\S-1-5-21-1-2-3-1001\\Keyboard Layout\\Preload", "1"), Some((REG_SZ, sz(b"00000415"))));
}
