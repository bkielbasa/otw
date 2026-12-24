//! Tests of the `Reg*` functions: names, access, DACLs, last write times and renaming.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::testing::{Calls, DATA, Flat, HKCU, HKLM, HKU, NAME, OUT, VALUE, drive, user};

#[test]
fn names_are_case_insensitive() {
    let mut root = Key::default();
    assert!(!root.create(&split("HKEY_USERS\\.Default\\Software")));
    assert!(root.create(&split("hkey_users\\.DEFAULT\\SOFTWARE")));
    assert_eq!(root.find(&split("HKEY_USERS\\.default")).unwrap().name, ".Default");
}

#[test]
fn hkcu_is_the_users_own_key_and_others_are_closed() {
    let root = drive("hkcu");
    let mut alice = Calls::new(user(1000, false));
    let key = alice.create(HKCU, "Software\\App").unwrap();
    assert_eq!(alice.set(key, "Colour", "blue"), SUCCESS);
    assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\App"));
    assert!(!key_exists("HKEY_USERS\\.DEFAULT\\Software\\App"));
    let mut bob = Calls::new(user(1001, false));
    assert_eq!(bob.open(HKU, "S-1-5-21-1-2-3-1000\\Software\\App", 1), Err(ACCESS_DENIED));
    assert_eq!(bob.create(HKU, "S-1-5-21-1-2-3-1000\\Software\\Evil"), Err(ACCESS_DENIED));
    let key = bob.open(HKCU, "Software\\App", 1);
    assert_eq!(key, Err(NOT_FOUND), "Bob's HKCU is his own");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_key_made_with_a_dacl_keeps_it_for_every_token_and_loses_it_when_deleted() {
    // #538: an elevated program makes HKLM\SOFTWARE\Otw538Made with
    // RegCreateKeyEx and SECURITY_ATTRIBUTES whose descriptor is
    // D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA). A standard user's program may
    // not read it; the administrator's may. Deleted and made again
    // without one, the key is everyone's to read as before. A user's
    // own key made so is shut to the user's Medium token too, until
    // its owner, the user, changes the DACL back.
    use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
    use crate::win32::security::{descriptor, object_acl, sid};
    let root = drive("made-dacl");
    let ctx = ApiContext::default();
    let elevated = user(1000, true);
    let standard = Token::user("S", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\S", false);
    let mut memory = Flat(vec![0; 0x1000]);
    let all = |text: &str| Ace::new(ACCESS_ALLOWED, 2, 0xF_003F, crate::win32::security::Sid::parse(text).unwrap());
    let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
    sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
    let _ = memory.write_bytes(0x700, &sd);
    let _ = memory.write_u32(0x600, 12);
    let _ = memory.write_u32(0x604, 0x700);
    let _ = memory.write_u32(0x608, 0);
    let mut subkey: &str;
    let mut run = |token: &Token, name: &str, key: &str, args: &[u32]| {
        ctx.shared.borrow_mut().token = token.clone();
        let _ = memory.write_bytes(NAME, &[key.as_bytes(), &[0]].concat());
        dispatch(&ctx, &mut memory, name, args).unwrap().value
    };
    // RegCreateKeyExA(root, name, 0, class, options, access, attributes, out, disposition).
    subkey = "SOFTWARE\\Otw538Made";
    assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0x600, OUT, 0]), SUCCESS);
    let object = object_acl::key(&split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Otw538Made"));
    assert!(object_acl::dacl(&object).is_some(), "kept");
    assert_eq!(object_acl::owner(&object).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS));
    // KEY_READ.
    assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED, "a standard user may not read it");
    assert_eq!(run(&elevated, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), SUCCESS);
    subkey = "SOFTWARE\\Otw538Made\\Sub";
    assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS, "what it hands down: SYSTEM, Administrators");
    assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED);
    // Deleted (and what is under it), and made again with nothing.
    assert_eq!(run(&elevated, "RegDeleteTreeA", subkey, &[HKLM, NAME]), SUCCESS);
    subkey = "SOFTWARE\\Otw538Made";
    assert_eq!(run(&elevated, "RegDeleteKeyA", subkey, &[HKLM, NAME]), SUCCESS);
    assert_eq!(object_acl::dacl(&object), None, "the old key's DACL went with it");
    assert_eq!(run(&elevated, "RegCreateKeyExA", subkey, &[HKLM, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
    assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKLM, NAME, 0, 0x2_0019, OUT]), SUCCESS, "the machine's keys: everyone reads");
    assert_eq!(object_acl::dacl(&object), None);
    // The user's own key, made with the same descriptor.
    subkey = "Software\\Otw538Mine";
    assert_eq!(run(&standard, "RegCreateKeyExA", subkey, &[HKCU, NAME, 0, 0, 0, 0xF003F, 0x600, OUT, 0]), SUCCESS);
    let mine = object_acl::key(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\Otw538Mine"));
    assert_eq!(object_acl::owner(&mine), Some(standard.user.sid.clone()), "its maker's");
    assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKCU, NAME, 0, 0x2_0019, OUT]), ACCESS_DENIED);
    assert!(crate::win32::security::access::may_change_security(&standard, &mine), "its owner may open it again");
    // Without SECURITY_ATTRIBUTES nothing is kept.
    subkey = "Software\\Otw538Plain";
    assert_eq!(run(&standard, "RegCreateKeyExA", subkey, &[HKCU, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
    assert_eq!(object_acl::dacl(&object_acl::key(&split("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\Otw538Plain"))), None);
    assert_eq!(run(&standard, "RegOpenKeyExA", subkey, &[HKCU, NAME, 0, 0x2_0019, OUT]), SUCCESS);
    object_acl::forget_tree(&mine);
    object_acl::forget_tree(&object);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_machines_keys_need_elevation() {
    let root = drive("hklm");
    let mut admin = Calls::new(user(1000, true));
    let key = admin.create(HKLM, "SOFTWARE\\Vendor").unwrap();
    assert_eq!(admin.set(key, "Version", "1"), SUCCESS);
    let mut limited = Calls::new(user(1000, false));
    let key = limited.open(HKLM, "SOFTWARE\\Vendor", 1).unwrap();
    assert_eq!(limited.get(key, "Version").as_deref(), Some("1"));
    assert_eq!(limited.set(key, "Version", "2"), ACCESS_DENIED);
    assert_eq!(limited.open(HKLM, "SOFTWARE\\Vendor", 0xF003F), Err(ACCESS_DENIED));
    // A key that is not there is missing, whatever access is asked for
    // (IE5's WinInet opens its cache settings with KEY_ALL_ACCESS).
    assert_eq!(limited.open(HKLM, "SOFTWARE\\Absent", 0xF003F), Err(NOT_FOUND));
    assert_eq!(limited.create(HKLM, "SOFTWARE\\Other"), Err(ACCESS_DENIED));
    assert_eq!(limited.create(HKLM, "SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\X"), Err(ACCESS_DENIED));
    // RegSetKeyValue (Firefox's default browser agent): the subkey is
    // made, the value set; the machine's keys still need elevation.
    let mut admin = Calls::new(user(1000, true));
    admin.put(NAME, "SOFTWARE\\SetKeyValue\\Default Browser Agent");
    admin.put(VALUE, "DisableTelemetry");
    admin.put(DATA, "1");
    let args = [HKLM, NAME, VALUE, REG_SZ, DATA, 2];
    assert_eq!(call(&mut admin.memory, &admin.token, "RegSetKeyValue", false, &args), SUCCESS);
    let key = admin.open(HKLM, "SOFTWARE\\SetKeyValue\\Default Browser Agent", 1).unwrap();
    assert_eq!(admin.get(key, "DisableTelemetry").as_deref(), Some("1"));
    let mut limited = Calls::new(user(1000, false));
    limited.put(NAME, "SOFTWARE\\SetKeyValueDenied");
    limited.put(VALUE, "Version");
    limited.put(DATA, "1");
    assert_eq!(call(&mut limited.memory, &limited.token, "RegSetKeyValue", false, &[HKLM, NAME, VALUE, REG_SZ, DATA, 2]), ACCESS_DENIED);
    // RegDeleteTree takes the subkey and what is under it; with no
    // subkey, what is under the key.
    let key = admin.create(HKLM, "SOFTWARE\\SetKeyValue").unwrap();
    assert_eq!(admin.set(key, "Kept", "no"), SUCCESS);
    admin.put(NAME, "Default Browser Agent");
    assert_eq!(call(&mut admin.memory, &admin.token, "RegDeleteTree", false, &[key, NAME]), SUCCESS);
    assert_eq!(admin.open(HKLM, "SOFTWARE\\SetKeyValue\\Default Browser Agent", 1), Err(NOT_FOUND));
    assert_eq!(admin.get(key, "Kept").as_deref(), Some("no"));
    assert_eq!(call(&mut admin.memory, &admin.token, "RegDeleteTree", false, &[key, 0]), SUCCESS);
    assert_eq!(admin.get(key, "Kept"), None);
    assert!(admin.open(HKLM, "SOFTWARE\\SetKeyValue", 1).is_ok(), "the key itself stays");
    assert_eq!(call(&mut limited.memory, &limited.token, "RegDeleteTree", false, &[key, 0]), ACCESS_DENIED);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn keys_keep_their_last_write_time_for_reg_query_info_key() {
    let root = drive("written");
    let mut app = Calls::new(user(1000, false));
    let before = crate::win32::clock::now_filetime();
    let key = app.create(HKCU, "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice").unwrap();
    assert_eq!(app.set(key, "ProgId", "FirefoxURL-1"), SUCCESS);
    // RegQueryInfoKey's last argument: the FILETIME of the last write.
    let mut args = [0u32; 12];
    args[0] = key;
    args[11] = 0x40;
    assert_eq!(call(&mut app.memory, &app.token, "RegQueryInfoKey", true, &args), SUCCESS);
    let reported = u64::from_le_bytes(app.memory.read_bytes(0x40, 8).unwrap().try_into().unwrap());
    assert!(reported >= before && reported <= crate::win32::clock::now_filetime(), "{reported:#x}");
    // It is kept in the registry's file (a comment line REGEDIT4
    // readers skip).
    let mut tree = Key::default();
    let path = split("HKEY_USERS\\S\\UserChoice");
    tree.create(&path);
    tree.find_mut(&path).unwrap().written = 0x01dd_82ff_df6d_4ed0;
    let text = format(&tree);
    assert!(text.contains(";LastWrite=01dd82ffdf6d4ed0"), "{text}");
    assert_eq!(parse(&text), tree);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_renamed_key_keeps_its_handles() {
    // Firefox: open UrlAssociations\https, rename it to a GUID, write
    // its UserChoice through the same handle, rename it back.
    let root = drive("rename");
    let mut app = Calls::new(user(1000, false));
    let parent = "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations";
    app.create(HKCU, &format!("{parent}\\https\\UserChoice")).unwrap();
    let key = app.open(HKCU, &format!("{parent}\\https"), 0x2_0019 | 0x2_0006).unwrap();
    let wide = |memory: &mut Flat, at: u32, text: &str| {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(at, &bytes);
    };
    wide(&mut app.memory, NAME, "{temp}");
    assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), SUCCESS);
    assert!(app.open(HKCU, &format!("{parent}\\https"), 1).is_err());
    assert!(app.open(HKCU, &format!("{parent}\\{{temp}}\\UserChoice"), 1).is_ok());
    let choice = app.create(key, "UserChoice").unwrap();
    assert_eq!(app.set(choice, "ProgId", "FirefoxURL-1"), SUCCESS);
    wide(&mut app.memory, NAME, "https");
    assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), SUCCESS);
    let choice = app.open(HKCU, &format!("{parent}\\https\\UserChoice"), 1).unwrap();
    assert_eq!(app.get(choice, "ProgId").as_deref(), Some("FirefoxURL-1"));
    // A sibling of that name already there: refused.
    app.create(HKCU, &format!("{parent}\\http")).unwrap();
    wide(&mut app.memory, NAME, "http");
    assert_eq!(call(&mut app.memory, &app.token, "RegRenameKey", true, &[key, 0, NAME]), ACCESS_DENIED);
    assert_eq!(arg_count("RegRenameKey"), Some(3));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_renamed_key_keeps_its_dacl_and_a_restart_keeps_it_too() {
    // #536 (#538's follow-up): a key's DACL moves with RegRenameKey,
    // and is there after a restart, with its subkeys'.
    use crate::win32::security::{acl, object_acl, sid};
    let root = drive("rename-dacl");
    let mut app = Calls::new(user(1000, false));
    let hkcu = app.token.hkcu().join("\\");
    app.create(HKCU, "Software\\Otw536\\Vault\\Inner").unwrap();
    let path = |p: &str| object_acl::key(&split(&format!("{hkcu}\\{p}")));
    let all = |text: &str| acl::Ace::new(acl::ACCESS_ALLOWED, 2, 0xF_003F, crate::win32::security::Sid::parse(text).unwrap());
    let shut = acl::build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)]);
    object_acl::set(path("Software\\Otw536\\Vault"), Some(&shut), true).unwrap();
    assert!(app.open(HKCU, "Software\\Otw536\\Vault\\Inner", 1).is_err(), "shut to its user's Medium token");
    // Its elevated program renames it.
    let mut admin = Calls::new(user(1000, true));
    let key = admin.open(HKCU, "Software\\Otw536", 0x2_0019 | 0x2_0006).unwrap();
    let bytes: Vec<u8> = "Moved".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = admin.memory.write_bytes(NAME, &bytes);
    let vault: Vec<u8> = "Vault".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = admin.memory.write_bytes(NAME + 0x80, &vault);
    assert_eq!(call(&mut admin.memory, &admin.token, "RegRenameKey", true, &[key, NAME + 0x80, NAME]), SUCCESS);
    assert!(admin.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_ok());
    assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Vault")), None);
    assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Moved")), Some(Some(shut.clone())));
    assert!(app.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_err(), "still shut under its new name");
    object_acl::restart();
    assert_eq!(object_acl::dacl(&path("Software\\Otw536\\Moved")), Some(Some(shut)), "after a restart");
    assert!(app.open(HKCU, "Software\\Otw536\\Moved\\Inner", 1).is_err());
    object_acl::forget_tree(&path("Software\\Otw536"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn reg_get_key_security_gives_what_windows_shows_and_labels_hold() {
    // #452: RegGetKeySecurity gives a key's descriptor as Windows shows
    // it (a user's key: what HKEY_USERS\<SID> hands down, unmarked, as
    // the windows-latest runner showed); RegSetKeySecurity's label is
    // kept and shown.
    use crate::win32::security::descriptor;
    let root = drive("get-key-security");
    let mut app = Calls::new(user(1000, false));
    let key = app.create(HKCU, "Software\\Otw452").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = app.token.clone();
    let mut m = Flat(vec![0; 0x2000]);
    let get = |m: &mut Flat, length: u32| {
        let _ = m.write_u32(0x10, length);
        let status = crate::win32::misc::dispatch(&ctx, m, "RegGetKeySecurity", &[key, 0x14, 0x100, 0x10]).unwrap().value;
        (status, m.read_u32(0x10).unwrap())
    };
    let (status, size) = get(&mut m, 4);
    assert_eq!(status, 122, "ERROR_INSUFFICIENT_BUFFER");
    assert_eq!(get(&mut m, size), (0, size));
    let user_sid = app.token.user.sid.to_string();
    let shown = descriptor::to_sddl(&m.read_bytes(0x100, size as usize).unwrap(), 0x14).unwrap();
    assert_eq!(shown, format!("D:(A;OICI;KA;;;{user_sid})(A;OICI;KA;;;SY)(A;OICI;KA;;;BA)(A;OICI;KR;;;RC)"));
    // A label from a descriptor (RegSetKeySecurity, LABEL_SECURITY_INFORMATION).
    let _ = m.write_bytes(0x800, &descriptor::from_sddl("S:(ML;CI;NW;;;LW)").unwrap());
    assert_eq!(crate::win32::misc::dispatch(&ctx, &mut m, "RegSetKeySecurity", &[key, 0x10, 0x800]).unwrap().value, 0);
    let (_, size) = get(&mut m, 0x400);
    let shown = descriptor::to_sddl(&m.read_bytes(0x100, size as usize).unwrap(), 0x10).unwrap();
    assert_eq!(shown, "S:AI(ML;CI;NW;;;LW)");
    let below = crate::win32::security::object_acl::key(&split(&format!("{}\\Software\\Otw452\\Inner", app.token.hkcu().join("\\"))));
    assert_eq!(crate::win32::security::object_acl::label(&below).map(|l| l.rid), Some(0x1000), "handed down to its subkeys");
    assert_eq!(crate::win32::misc::dispatch(&ctx, &mut m, "RegGetKeySecurity", &[0x1234, 4, 0x100, 0x10]).unwrap().value, 6);
    crate::win32::security::object_acl::forget_tree(&crate::win32::security::object_acl::key(&split(&format!("{}\\Software\\Otw452", app.token.hkcu().join("\\")))));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn reg_open_current_user_gives_a_new_handle_of_the_users_hive_each_time() {
    // As `api1884.c` `rocu-*` printed (#1884).
    let root = drive("open-current-user");
    let mut app = Calls::new(user(1000, false));
    let key = app.create(HKCU, "Software\\Otw1884").unwrap();
    assert_eq!(app.set(key, "Colour", "blue"), SUCCESS);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = app.token.clone();
    let mut m = Flat(vec![0; 0x1000]);
    let open = |m: &mut Flat, access: u32, out: u32| dispatch(&ctx, m, "RegOpenCurrentUser", &[access, out]).unwrap().value;
    // KEY_READ, KEY_ALL_ACCESS: two handles, neither HKCU itself.
    assert_eq!(open(&mut m, 0x2_0019, 0x10), SUCCESS);
    assert_eq!(open(&mut m, 0xF_003F, 0x14), SUCCESS);
    let (a, b) = (m.read_u32(0x10).unwrap(), m.read_u32(0x14).unwrap());
    assert!(a != HKCU && b != HKCU && a != b && a & 0x8000_0000 == 0, "{a:#x} {b:#x}");
    // Its Software is the user's.
    let _ = m.write_bytes(NAME, b"Software\\Otw1884\0");
    assert_eq!(dispatch(&ctx, &mut m, "RegOpenKeyExA", &[a, NAME, 0, 0x2_0019, 0x18]).unwrap().value, SUCCESS);
    assert_eq!(dispatch(&ctx, &mut m, "RegCloseKey", &[a]).unwrap().value, SUCCESS);
    assert_eq!(dispatch(&ctx, &mut m, "RegCloseKey", &[b]).unwrap().value, SUCCESS);
    // No access asked: ERROR_ACCESS_DENIED; no out pointer: ERROR_INVALID_PARAMETER.
    assert_eq!(open(&mut m, 0, 0x10), ACCESS_DENIED);
    assert_ne!(m.read_u32(0x10).unwrap(), HKCU);
    assert_eq!(open(&mut m, 0x2_0019, 0), 87);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}
