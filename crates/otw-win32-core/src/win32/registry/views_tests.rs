//! Tests of the 32- and 64-bit views, the virtual store and `HKEY_CLASSES_ROOT`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::testing::{Calls, Calls64, DATA, Flat, Flat64, HKCU, HKLM, NAME, OUT, VALUE, drive, user};

/// 64-bit Windows shows a 32-bit process the 32-bit view of the .NET
/// Framework's keys (`WOW6432Node`): its shim reads `InstallRoot`
/// there and loads the 32-bit runtime from `Framework` (#444).
#[test]
fn a_32_bit_process_sees_the_32_bit_frameworks_keys() {
    let root = drive("wow64-netfx");
    for framework in ["Framework64", "Framework"] {
        let folder = root.join(format!("WINDOWS/Microsoft.NET/{framework}/v4.0.30319"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("clr.dll"), b"MZ").unwrap();
    }
    const NETFX: &str = "SOFTWARE\\Microsoft\\.NETFramework";
    const X64_ROOT: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework64\\";
    const X86_ROOT: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework\\";
    let mut x86 = Calls::new(user(1002, false));
    let key = x86.open(HKLM, NETFX, 1).unwrap();
    assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X86_ROOT));
    // KEY_WOW64_64KEY: the 64-bit view.
    let key = x86.open(HKLM, NETFX, 1 | KEY_WOW64_64KEY).unwrap();
    assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X64_ROOT));
    // Opened a part at a time, the same.
    let microsoft = x86.open(HKLM, "SOFTWARE\\Microsoft", 1).unwrap();
    let key = x86.open(microsoft, ".NETFramework", 1).unwrap();
    assert_eq!(x86.get(key, "InstallRoot").as_deref(), Some(X86_ROOT));
    let full = x86.open(HKLM, "SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full", 1).unwrap();
    assert_eq!(x86.get(full, "InstallPath").as_deref(), Some("C:\\WINDOWS\\Microsoft.NET\\Framework\\v4.0.30319\\"));
    assert!(x86.open(HKLM, "SOFTWARE\\Microsoft\\.NETFramework\\v4.0.30319\\SKUs\\.NETFramework,Version=v4.8", 1).is_ok());
    // Nothing of the 64-bit view shows through in the 32-bit one.
    set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\.NETFramework", "Only64", REG_SZ, b"yes");
    let key = x86.open(HKLM, NETFX, 1).unwrap();
    assert_eq!(x86.get(key, "Only64"), None);
    let user = split("HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\.NETFramework");
    assert_eq!(wow64_view(&user), user);

    // A 64-bit process: the 64-bit view, unless it asks for the other.
    let token = x86.token.clone();
    let mut memory = Flat64(Flat(vec![0; 0x1000]));
    let mut open64 = |access: u32| {
        let _ = memory.write_bytes(NAME, &[NETFX.as_bytes(), &[0]].concat());
        assert_eq!(call(&mut memory, &token, "RegOpenKeyEx", false, &[HKLM, NAME, 0, access, OUT]), SUCCESS);
        let key = memory.read_u32(OUT).unwrap();
        let _ = memory.write_bytes(VALUE, b"InstallRoot\0");
        let _ = memory.write_u32(0x20, 0x80);
        assert_eq!(call(&mut memory, &token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]), SUCCESS);
        String::from_utf8_lossy(&read_cstr(&mut memory, 0x400)).into_owned()
    };
    assert_eq!(open64(1), X64_ROOT);
    assert_eq!(open64(1 | KEY_WOW64_32KEY), X86_ROOT);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// Programs of both widths read the files of OTW's own fonts in the Fonts
/// key (#2803), which both views share.
#[test]
fn both_views_have_the_files_of_the_own_fonts() {
    let root = drive("own-fonts");
    const FONTS_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";
    let mut x86 = Calls::new(user(1003, false));
    let mut x64 = Calls64::new(user(1003, false));
    let key = x86.open(HKLM, FONTS_KEY, 1).unwrap();
    assert_eq!(x86.get(key, "Segoe UI (TrueType)").as_deref(), Some("SELAWK.TTF"));
    let key = x64.open(HKLM, FONTS_KEY, 1).unwrap();
    assert_eq!(x64.get(key, "Segoe UI (TrueType)").as_deref(), Some("SELAWK.TTF"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// 64-bit Windows' registry redirector (#465): a 32-bit process's
/// `HKLM\SOFTWARE\X` is `HKLM\SOFTWARE\WOW6432Node\X`, so a 32-bit and
/// a 64-bit install of one product keep their keys apart;
/// KEY_WOW64_64KEY / KEY_WOW64_32KEY pick a view.
#[test]
fn a_32_bit_process_writes_the_32_bit_view() {
    let root = drive("wow64-split");
    let token = user(1000, true);
    let mut x86 = Calls::new(token.clone());
    let mut x64 = Calls64::new(token.clone());
    const APP: &str = "SOFTWARE\\Vendor\\Product";
    let key = x86.create(HKLM, APP).unwrap();
    assert_eq!(x86.set(key, "Path", "C:\\Program Files (x86)\\Product"), SUCCESS);
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor\\Product"));
    // The 64-bit one's install of the same product.
    assert_eq!(x64.open(HKLM, APP, 1), Err(NOT_FOUND));
    let key = x64.create(HKLM, APP, 0).unwrap();
    assert_eq!(x64.set(key, "Path", "C:\\Program Files\\Product"), SUCCESS);
    // Each sees its own.
    let key = x86.open(HKLM, APP, 1).unwrap();
    assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
    let key = x64.open(HKLM, APP, 1).unwrap();
    assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files\\Product"));
    // The other's on asking: the 32-bit view from the 64-bit process,
    // and the 64-bit view from the 32-bit one.
    let key = x64.open(HKLM, APP, 1 | KEY_WOW64_32KEY).unwrap();
    assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
    let key = x86.open(HKLM, APP, 1 | KEY_WOW64_64KEY).unwrap();
    assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files\\Product"));
    // Opened a part at a time, and through a key opened in a view.
    let software = x86.open(HKLM, "SOFTWARE", 1).unwrap();
    let key = x86.open(software, "Vendor\\Product", 1).unwrap();
    assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
    let wow = x64.open(HKLM, "SOFTWARE\\WOW6432Node\\Vendor", 1).unwrap();
    let key = x64.open(wow, "Product", 1).unwrap();
    assert_eq!(x64.get(key, "Path").as_deref(), Some("C:\\Program Files (x86)\\Product"));
    // A subkey's value set through the parent's handle (RegSetValue)
    // lands in the view too.
    x86.put(NAME, "Vendor\\Other");
    x86.put(DATA, "x86");
    assert_eq!(call(&mut x86.memory, &x86.token, "RegSetValue", false, &[software, NAME, REG_SZ, DATA, 4]), SUCCESS);
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Other"));
    // RegDeleteKeyEx takes the view it is told.
    x86.put(NAME, APP);
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKeyEx", false, &[HKLM, NAME, KEY_WOW64_64KEY, 0]), SUCCESS);
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor\\Product"));
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor\\Product"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// #547: WiX Burn's engine (a 32-bit program) sets a RunOnce value
/// while its bundle installs (the Visual C++ redistributable's
/// `/burn.runonce`) and deletes it when done. RunOnce is not one of
/// the keys the views share: the value is the 32-bit view's, where
/// the logon looks for it too (`shell::startup`'s MachineRunOnce32),
/// and deleting it through the same key leaves nothing in either.
#[test]
fn a_32_bit_installers_runonce_value_is_the_32_bit_views_and_goes_when_it_deletes_it() {
    let _root = drive("wow64-runonce");
    const RUN_ONCE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
    const BUNDLE: &str = "{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}";
    let view32 = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{}", &RUN_ONCE[9..]);
    let view64 = format!("HKEY_LOCAL_MACHINE\\{RUN_ONCE}");
    let mut x86 = Calls::new(user(1000, true));
    let key = x86.create(HKLM, RUN_ONCE).unwrap();
    assert_eq!(x86.set(key, BUNDLE, "\"C:\\ProgramData\\Package Cache\\VC_redist.x64.exe\" /burn.runonce"), SUCCESS);
    assert_eq!(values(&view32).iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), [BUNDLE]);
    assert!(values(&view64).is_empty());
    assert!(wow64_key(&view64).eq_ignore_ascii_case(&view32));
    x86.put(VALUE, BUNDLE);
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteValue", false, &[key, VALUE]), SUCCESS);
    assert!(values(&view32).is_empty());
    assert!(values(&view64).is_empty());
}

/// The keys 64-bit Windows shares between the views stay where they
/// are for a 32-bit process: the machine's classes (file types, type
/// libraries; not the COM classes, #483), App Paths, the font
/// substitutes.
#[test]
fn shared_keys_have_one_view() {
    for path in [
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.txt",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib\\{1}",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}",
        "HKEY_CLASSES_ROOT\\AppID\\{1}",
        "HKEY_CLASSES_ROOT\\CLSIDS",
        "HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\.txt",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\app.exe",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System",
        "HKEY_LOCAL_MACHINE\\SOFTWARE",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor",
        "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services",
        "HKEY_CURRENT_USER\\Software\\Vendor",
    ] {
        assert_eq!(wow64_view(&split(path)), split(path), "{path}");
    }
    for (path, view) in [
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X"),
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86"),
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows NT\\CurrentVersion"),
        // The COM keys of the classes (#483).
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}\\InprocServer32", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}\\InprocServer32"),
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{2}", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\Interface\\{2}"),
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\clsid", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\clsid"),
        ("HKEY_CLASSES_ROOT\\CLSID\\{1}", "HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}"),
        ("HKEY_CLASSES_ROOT\\Media Type\\X", "HKEY_CLASSES_ROOT\\WOW6432Node\\Media Type\\X"),
        ("HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\CLSID\\{1}", "HKEY_USERS\\S-1-5-21-1\\Software\\Classes\\WOW6432Node\\CLSID\\{1}"),
        // WOW6432Node\Classes links to the 32-bit view of the classes.
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\CLSID\\{1}", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}"),
        ("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\.txt", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.txt"),
    ] {
        assert_eq!(wow64_view(&split(path)), split(view), "{path}");
    }
    assert_eq!(wow64_key("HKLM\\SOFTWARE\\Vendor"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Vendor");
    assert_eq!(wow64_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\X"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\X");
    assert_eq!(wow64_key("HKEY_CLASSES_ROOT\\X"), "HKEY_CLASSES_ROOT\\X");
    assert_eq!(wow64_key("HKCR\\CLSID\\{1}"), "HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}");
    assert_eq!(wow64_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{1}"), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}");
    // A 64-bit process's KEY_WOW64_64KEY-less open of WOW6432Node\Classes.
    assert_eq!(in_view(split("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Classes\\CLSID\\{1}"), 0, false), split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{1}"));
    assert_eq!(in_view(split("HKEY_CLASSES_ROOT\\CLSID\\{1}"), 0, false), split("HKEY_CLASSES_ROOT\\CLSID\\{1}"));
    // A 32-bit class key falls back on the shared one.
    assert_eq!(wow64_fallback(&split("HKEY_CLASSES_ROOT\\WOW6432Node\\CLSID\\{1}")), Some(split("HKEY_CLASSES_ROOT\\CLSID\\{1}")));
    assert_eq!(wow64_fallback(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\Interface\\{2}")), Some(split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{2}")));
    assert_eq!(wow64_fallback(&split("HKEY_CLASSES_ROOT\\.txt")), None);
}

/// #483: a 32-bit and a 64-bit COM server registered under one class
/// ID keep their own `InprocServer32` (the 32-bit one's in the 32-bit
/// view of the classes); each kind of process, and OTW's COM for it,
/// finds its own; a class registered before the views were apart is
/// still found by a 32-bit process.
#[test]
fn a_32_bit_and_a_64_bit_com_server_keep_their_own_registrations() {
    const HKCR: u32 = 0x8000_0000;
    const CLASS: &str = "{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}";
    let root = drive("wow64-classes");
    let token = user(1000, true);
    let mut x86 = Calls::new(token.clone());
    let mut x64 = Calls64::new(token.clone());
    let server = format!("CLSID\\{CLASS}\\InprocServer32");
    let key = x64.create(HKCR, &server, 0).unwrap();
    assert_eq!(x64.set(key, "", "C:\\Program Files\\App\\server.dll"), SUCCESS);
    let key = x86.create(HKCR, &server).unwrap();
    assert_eq!(x86.set(key, "", "C:\\Program Files (x86)\\App\\server.dll"), SUCCESS);
    assert_eq!(query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{server}"), "").map(|(_, d)| d), Some(b"C:\\Program Files\\App\\server.dll".to_vec()));
    assert_eq!(
        query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\{server}"), "").map(|(_, d)| d),
        Some(b"C:\\Program Files (x86)\\App\\server.dll".to_vec())
    );
    let key = x86.open(HKCR, &server, 1).unwrap();
    assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
    let key = x64.open(HKCR, &server, 1).unwrap();
    assert_eq!(x64.get(key, "").as_deref(), Some("C:\\Program Files\\App\\server.dll"));
    // The machine's classes opened by their full name, and through
    // WOW6432Node\Classes.
    let key = x86.open(HKLM, &format!("SOFTWARE\\Classes\\{server}"), 1).unwrap();
    assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
    let key = x64.open(HKLM, &format!("SOFTWARE\\WOW6432Node\\Classes\\{server}"), 1).unwrap();
    assert_eq!(x64.get(key, "").as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
    let key = x86.open(HKCR, &server, 1 | KEY_WOW64_64KEY).unwrap();
    assert_eq!(x86.get(key, "").as_deref(), Some("C:\\Program Files\\App\\server.dll"));
    // OTW's COM, for each kind of process.
    let clsid = crate::win32::com::guid(CLASS);
    assert_eq!(crate::win32::com::server_of(&clsid, true).as_deref(), Some("C:\\Program Files (x86)\\App\\server.dll"));
    assert_eq!(crate::win32::com::server_of(&clsid, false).as_deref(), Some("C:\\Program Files\\App\\server.dll"));
    // A class registered before the views were apart.
    const OLD: &str = "{11111111-2222-3333-4444-555555555555}";
    set_string(&format!("HKEY_CLASSES_ROOT\\CLSID\\{OLD}\\InprocServer32"), "", b"C:\\WINDOWS\\SYSTEM\\old.dll");
    let key = x86.open(HKCR, &format!("CLSID\\{OLD}\\InprocServer32"), 1).unwrap();
    assert_eq!(x86.get(key, "").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\old.dll"));
    assert_eq!(crate::win32::com::server_of(&crate::win32::com::guid(OLD), true).as_deref(), Some("C:\\WINDOWS\\SYSTEM\\old.dll"));
    // A 64-bit process does not see a 32-bit server's registration.
    const ONLY32: &str = "{22222222-2222-3333-4444-555555555555}";
    x86.create(HKCR, &format!("CLSID\\{ONLY32}\\InprocServer32")).unwrap();
    assert_eq!(x64.open(HKCR, &format!("CLSID\\{ONLY32}"), 1), Err(NOT_FOUND));
    assert!(x86.open(HKCR, &format!("CLSID\\{ONLY32}"), 1).is_ok());
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// #591: a new computer's HKEY_CLASSES_ROOT has CLSID, Interface and
/// TypeLib, which COM servers open to register under (axvlc.dll's
/// DllRegisterServer failed with SELFREG_E_CLASS without CLSID).
#[test]
fn com_servers_find_the_keys_they_register_under() {
    const HKCR: u32 = 0x8000_0000;
    const KEY_CREATE_SUB_KEY: u32 = 4;
    let root = drive("com-roots");
    let token = user(1000, true);
    let mut x64 = Calls64::new(token.clone());
    let mut x86 = Calls::new(token);
    for key in ["CLSID", "Interface", "TypeLib"] {
        assert!(x64.open(HKCR, key, KEY_CREATE_SUB_KEY).is_ok(), "{key}");
        assert!(x86.open(HKCR, key, KEY_CREATE_SUB_KEY).is_ok(), "{key}, 32-bit");
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// #483: `ProgramFilesDir` is `C:\Program Files (x86)` in the 32-bit
/// view, `C:\Program Files` in the 64-bit one; a Windows 95 program
/// has one view, Windows 95's.
#[test]
fn each_view_has_its_program_files_folder() {
    const CURRENT: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion";
    let root = drive("wow64-program-files");
    let token = user(1000, true);
    let mut x86 = Calls::new(token.clone());
    let mut x64 = Calls64::new(token);
    let key = x86.open(HKLM, CURRENT, 1).unwrap();
    assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files (x86)"));
    assert_eq!(x86.get(key, "CommonFilesDir").as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
    assert_eq!(x86.get(key, "ProgramW6432Dir").as_deref(), Some("C:\\Program Files"));
    // What the 32-bit view does not have comes from the 64-bit one.
    assert_eq!(x86.get(key, "SystemRoot").as_deref(), Some("C:\\WINDOWS"));
    let key = x86.open(HKLM, CURRENT, 1 | KEY_WOW64_64KEY).unwrap();
    assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
    let key = x64.open(HKLM, CURRENT, 1).unwrap();
    assert_eq!(x64.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
    assert_eq!(x64.get(key, "ProgramFilesDir (x86)").as_deref(), Some("C:\\Program Files (x86)"));
    // A Windows 95 program.
    WINDOWS_95.with(|w| w.set(true));
    let key = x86.open(HKLM, CURRENT, 1).unwrap();
    assert_eq!(x86.get(key, "ProgramFilesDir").as_deref(), Some("C:\\Program Files"));
    let key = x86.create(HKLM, "SOFTWARE\\Old95").unwrap();
    assert_eq!(x86.set(key, "X", "1"), SUCCESS);
    WINDOWS_95.with(|w| w.set(false));
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old95"));
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old95"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// What OTW kept in its one view before #465 stays a 32-bit program's:
/// a key a 32-bit installer wrote then (and the Windows version OTW
/// keeps in the 64-bit view) is read where the 32-bit view has none,
/// a value of its own coming first; a write makes the 32-bit view's
/// key; its uninstaller deletes the old key and values.
#[test]
fn a_32_bit_process_reads_the_64_bit_view_where_its_own_has_nothing() {
    let root = drive("wow64-fallback");
    set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Path", REG_SZ, b"C:\\Old");
    set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Colour", REG_SZ, b"blue");
    create_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App\\Plugins");
    let mut x86 = Calls::new(user(1000, true));
    let key = x86.open(HKLM, "SOFTWARE\\Old\\App", 1).unwrap();
    assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Old"));
    let version = x86.open(HKLM, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", 1).unwrap();
    assert_eq!(x86.get(version, "CurrentBuild").as_deref(), Some("19045"));
    // Listing: the subkey of the old key.
    let _ = x86.memory.write_u32(0x24, 0x40);
    assert_eq!(call(&mut x86.memory, &x86.token, "RegEnumKeyEx", false, &[key, 0, 0x500, 0x24, 0, 0, 0, 0]), SUCCESS);
    assert_eq!(read_cstr(&mut x86.memory, 0x500), b"Plugins");
    // A write through the handle makes the 32-bit view's key; its
    // value comes first, the others still show.
    assert_eq!(x86.set(key, "Colour", "red"), SUCCESS);
    assert_eq!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old\\App", "Colour").map(|(_, d)| d), Some(b"red".to_vec()));
    assert_eq!(x86.get(key, "Colour").as_deref(), Some("red"));
    assert_eq!(x86.get(key, "Path").as_deref(), Some("C:\\Old"));
    // Its uninstaller: the old value, then the old key.
    x86.put(VALUE, "Path");
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteValue", false, &[key, VALUE]), SUCCESS);
    assert!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App", "Path").is_none());
    x86.put(NAME, "SOFTWARE\\Old\\App");
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Old\\App"));
    // The old key has a subkey, which goes first (#2279).
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), ACCESS_DENIED);
    x86.put(NAME, "SOFTWARE\\Old\\App\\Plugins");
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
    x86.put(NAME, "SOFTWARE\\Old\\App");
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), SUCCESS);
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Old\\App"));
    assert_eq!(call(&mut x86.memory, &x86.token, "RegDeleteKey", false, &[HKLM, NAME]), NOT_FOUND);
    // A 64-bit process sees the 32-bit view as it is.
    set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Only64", "X", REG_SZ, b"1");
    let mut x64 = Calls64::new(user(1000, true));
    assert_eq!(x64.open(HKLM, "SOFTWARE\\WOW6432Node\\Only64", 1), Err(NOT_FOUND));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// What NotepadNext's NSIS installer (MultiUser plug-in, `SetRegView
/// 64`) does with its Uninstall entry: RegCreateKeyEx with
/// KEY_WOW64_64KEY in samDesired, from its elevated copy into the
/// machine's key (all users) or unelevated into the user's own ("For
/// me"); its uninstaller takes the key away again with RegDeleteKey
/// (#54).
#[test]
fn an_nsis_uninstall_entry_is_made_in_the_64_bit_view_and_taken_away_again() {
    const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext";
    const KEY_WRITE_64: u32 = 0x20006 | 0x100;
    let create_ex = |calls: &mut Calls, root: u32| -> Result<u32, u32> {
        calls.put(NAME, UNINSTALL);
        let status = call(&mut calls.memory, &calls.token, "RegCreateKeyEx", false, &[root, NAME, 0, 0, 0, KEY_WRITE_64, 0, OUT, 0]);
        if status == SUCCESS { Ok(calls.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    };
    let root = drive("nsis-uninstall");
    // All users, from the elevated copy: the 64-bit view is the
    // machine's own key, not WOW6432Node.
    let mut elevated = Calls::new(user(1000, true));
    let key = create_ex(&mut elevated, HKLM).unwrap();
    assert_eq!(elevated.set(key, "DisplayName", "Notepad Next"), SUCCESS);
    assert_eq!(elevated.set(key, "QuietUninstallString", "\"C:\\Program Files\\Notepad Next\\uninstall.exe\" /allusers /S"), SUCCESS);
    assert!(key_exists("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
    // Its unelevated copy cannot write there.
    let mut unelevated = Calls::new(user(1000, false));
    assert_eq!(create_ex(&mut unelevated, HKLM), Err(ACCESS_DENIED));
    // For the user alone: the user's own key.
    let key = create_ex(&mut unelevated, HKCU).unwrap();
    assert_eq!(unelevated.set(key, "DisplayName", "Notepad Next"), SUCCESS);
    assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
    // The uninstallers take them away.
    for (calls, root) in [(&mut elevated, HKLM), (&mut unelevated, HKCU)] {
        calls.put(NAME, UNINSTALL);
        assert_eq!(call(&mut calls.memory, &calls.token, "RegDeleteKey", false, &[root, NAME]), SUCCESS);
    }
    assert!(!key_exists("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
    assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn old_programs_write_hklm_software_into_their_virtual_store() {
    let root = drive("virtual");
    let mut admin = Calls::new(user(1000, true));
    let key = admin.create(HKLM, "SOFTWARE\\Game").unwrap();
    assert_eq!(admin.set(key, "Path", "C:\\Game"), SUCCESS);
    assert_eq!(admin.set(key, "Level", "1"), SUCCESS);
    let mut token = user(1000, false);
    token.virtualized = true;
    let mut game = Calls::new(token);
    let key = game.create(HKLM, "SOFTWARE\\Game").unwrap();
    assert_eq!(game.set(key, "Level", "7"), SUCCESS);
    // Its own value wins; the others still come from the real key.
    assert_eq!(game.get(key, "Level").as_deref(), Some("7"));
    assert_eq!(game.get(key, "Path").as_deref(), Some("C:\\Game"));
    // A 32-bit program's key, and its copy, in the 32-bit view.
    assert_eq!(query("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Game", "Level").unwrap().1, b"1");
    assert_eq!(
        query("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Classes\\VirtualStore\\MACHINE\\SOFTWARE\\WOW6432Node\\Game", "Level").unwrap().1,
        b"7"
    );
    // Deleting the real key is not the program's to do.
    game.put(NAME, "Path");
    assert_eq!(call(&mut game.memory, &game.token, "RegDeleteValue", false, &[key, NAME]), ACCESS_DENIED);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn hkey_classes_root_is_the_users_classes_over_the_machines() {
    const HKCR: u32 = 0x8000_0000;
    let root = drive("classes");
    // The machine's .html (an installer, elevated).
    let mut admin = Calls::new(user(1000, true));
    let key = admin.create(HKLM, "SOFTWARE\\Classes\\.html").unwrap();
    assert_eq!(admin.set(key, "", "htmlfile"), SUCCESS);
    // Firefox, unelevated, may not write the machine's classes...
    let mut firefox = Calls::new(user(1000, false));
    assert_eq!(firefox.create(HKCR, "FirefoxURL-1\\shell\\open\\command"), Err(ACCESS_DENIED));
    // ...so it registers its class in the user's.
    let key = firefox.create(HKCU, "Software\\Classes\\FirefoxURL-1\\shell\\open\\command").unwrap();
    assert_eq!(firefox.set(key, "", "\"C:\\ff\\firefox.exe\" -osint -url \"%1\""), SUCCESS);
    // Through HKEY_CLASSES_ROOT it sees both.
    let key = firefox.open(HKCR, "FirefoxURL-1\\shell\\open\\command", 1).unwrap();
    assert_eq!(firefox.get(key, "").as_deref(), Some("\"C:\\ff\\firefox.exe\" -osint -url \"%1\""));
    let key = firefox.open(HKCR, ".html", 1).unwrap();
    assert_eq!(firefox.get(key, "").as_deref(), Some("htmlfile"));
    // A write to a class that is the user's goes there; to the
    // machine's, it is refused.
    let key = firefox.open(HKCR, "FirefoxURL-1", 0x2_0006).unwrap();
    assert_eq!(firefox.set(key, "FriendlyTypeName", "Firefox URL"), SUCCESS);
    assert_eq!(query("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Classes\\FirefoxURL-1", "FriendlyTypeName").map(|(_, d)| d), Some(b"Firefox URL".to_vec()));
    assert_eq!(firefox.open(HKCR, ".html", 0x2_0006), Err(ACCESS_DENIED));
    // Elevated, a new class goes to the machine's, as before.
    let key = admin.create(HKCR, "Elevated").unwrap();
    assert_eq!(admin.set(key, "", "x"), SUCCESS);
    assert!(key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Elevated"));
    // The subsystem's own lookups of HKEY_CLASSES_ROOT read the machine's.
    assert!(key_exists("HKEY_CLASSES_ROOT\\.html"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}
