//! Tests of the security of files, keys and kernel objects as programs read and set it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

#[test]
fn files_grant_access_as_firefoxs_installer_does() {
    // The NSIS AccessControl plug-in (GrantOnFile): the folder's DACL,
    // an entry built by name, merged, set back.
    let drive = crate::win32::crt::TestDir::drive("fx-grant-452");
    std::fs::create_dir_all(drive.join("Otw452Fx")).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(true);
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    // The folder, and the trustee: the user running the installer.
    wide_at(&mut m, 0x3400, "C:\\Otw452Fx");
    wide_at(&mut m, 0x3000, "CURRENT_USER");
    // (path, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, .., &DACL, .., &descriptor)
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3400, 1, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
    let dacl = m.read_u32(0x1000).unwrap();
    assert_ne!(m.read_u32(0x1004), Some(0), "a descriptor to free");
    // GENERIC_READ | GENERIC_EXECUTE, GRANT_ACCESS, inherited by
    // folders and files.
    call(&mut m, "BuildExplicitAccessWithNameW", &[0x2000, 0x3000, 0xA000_0000, 1, 3]);
    assert_eq!((m.read_u32(0x2000), m.read_u32(0x2004), m.read_u32(0x2008)), (Some(0xA000_0000), Some(1), Some(3)));
    assert_eq!((m.read_u32(0x200C), m.read_u32(0x2014), m.read_u32(0x201C)), (Some(0), Some(1), Some(0x3000)), "a trustee by name");
    assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, dacl, 0x1008]), 0);
    let acl = m.read_u32(0x1008).unwrap();
    let entries = super::super::acl::parse(&m.read_bytes(acl, 512).unwrap()).unwrap();
    // The new entry, then what the folder had (#452: what C:\ hands
    // down, not a NULL DACL).
    assert_eq!((entries[0].mask, entries[0].flags), (0xA000_0000, 3));
    assert!(entries.len() > 1 && entries[1..].iter().all(|e| e.flags & super::super::acl::INHERITED != 0), "{entries:?}");
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3400, 1, 4, 0, 0, acl, 0]), 0, "ERROR_SUCCESS");
    // (name, information, the descriptor GetNamedSecurityInfo gave).
    let descriptor = m.read_u32(0x1004).unwrap();
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, descriptor]), 1);
    // Not a descriptor: ERROR_INVALID_SECURITY_DESCR.
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x1004]), 0);
    assert_eq!(ctx.shared.borrow().last_error, INVALID_SECURITY_DESCR);
    // A trustee by SID.
    call(&mut m, "BuildTrusteeWithSidW", &[0x4000, 0x5000]);
    assert_eq!((m.read_u32(0x4008), m.read_u32(0x4010)), (Some(0), Some(0x5000)));
}

#[test]
fn acls_are_checked_and_trustees_built() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    let acl = super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::USERS).unwrap())]);
    memory.write_bytes(0x100, &acl);
    assert_eq!(call(&ctx, &mut memory, "IsValidAcl", &[0x100]), 1);
    memory.write_bytes(0x200, &[9, 0, 8, 0, 0, 0, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "IsValidAcl", &[0x200]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1336);
    // TRUSTEE_IS_SID: the SID's address in ptstrName.
    assert_eq!(call(&ctx, &mut memory, "BuildTrusteeWithSidW", &[0x300, 0x1234]), 0);
    assert_eq!(memory.read_u64(0x300 + 24), Some(0x1234));
    assert_eq!(memory.read_u32(0x300 + 12), Some(0), "TRUSTEE_IS_SID");
}

/// The Get…SecurityInfo descriptor whose pointer is at `at`, as SDDL
/// (the parts `information` names).
fn shown_at(m: &mut Sparse, at: u32, information: u32) -> String {
    let block = m.read_u32(at).unwrap();
    descriptor::to_sddl(&m.read_bytes(block, 4096).unwrap(), information).unwrap()
}

/// A SECURITY_ATTRIBUTES at 0x7F00 (32-bit layout) for the descriptor
/// `sddl` (at 0x8000).
fn attributes_at(m: &mut Sparse, sddl: &str) -> u32 {
    let bytes = descriptor::from_sddl(sddl).unwrap_or_else(|| panic!("{sddl}"));
    m.write_bytes(0x8000, &bytes).unwrap();
    for (at, value) in [(0x7F00, 12), (0x7F04, 0x8000), (0x7F08, 0)] {
        m.write_u32(at, value).unwrap();
    }
    0x7F00
}

#[test]
fn files_and_keys_made_with_descriptors_show_what_windows_showed() {
    // #452: namedsec.exe appcontainer-objects (#449) on the
    // windows-latest runner made C:\otw449 and the files and keys
    // below it, with descriptors and without, as its elevated built-in
    // Administrator, and printed GetNamedSecurityInfo's DACL and label
    // for each. OTW, made the same way, must show the same: a DACL as
    // it was made (generic rights the kind's, protected only if it
    // was), what one without inherits from its folder or key (unmarked:
    // they were made with descriptors), labels.
    const ORACLE: &str = include_str!("../testdata/namedsec-appcontainer-objects-windows.txt");
    let field = |head: &str| ORACLE.lines().find_map(|l| l.strip_prefix(head)).unwrap().split(' ').nth(1).unwrap().to_string();
    let (package, capability) = (field("package "), field("capability "));
    let user = Sid::parse("S-1-5-21-305700462-3032579219-2959144209-500").unwrap();
    let expected = |what: &str| -> String {
        let line = ORACLE.lines().find_map(|l| l.strip_prefix(&format!("  {what}: "))).unwrap_or_else(|| panic!("{what} in the oracle"));
        line.replace(";LA)", &format!(";{user})"))
    };
    let expand = |sddl: &str, protect: bool| {
        let text = sddl.replace("%P", &package).replace("%C", &capability);
        if protect && text.starts_with("D:(") { format!("D:P{}", &text[2..]) } else { text }
    };
    // namedsec.c's descriptors: ac_vars (each file and key made with
    // its DACL protected), inh_files, inh_keys.
    let vars: &[(&str, Option<&str>)] = &[
        ("nosa", None),
        ("everyone", Some("D:(A;;GA;;;WD)")),
        ("everyone-low", Some("D:(A;;GA;;;WD)S:(ML;;NW;;;LW)")),
        ("acp", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)")),
        ("acp-low", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
        ("acp-medium", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;ME)")),
        ("acp-medium-nr", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;ME)")),
        ("acp-high", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;HI)")),
        ("acp-read-low", Some("D:(A;;GA;;;WD)(A;;GR;;;AC)S:(ML;;NW;;;LW)")),
        ("acp-no-user-low", Some("D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
        ("arap-low", Some("D:(A;;GA;;;WD)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)")),
        ("package-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)")),
        ("package-read", Some("D:(A;;GA;;;WD)(A;;GR;;;%P)")),
        ("capability-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%C)S:(ML;;NW;;;LW)")),
        ("deny-package-low", Some("D:(D;;GW;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
        ("deny-acp-low", Some("D:(D;;GW;;;AC)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
        ("deny-capability-low", Some("D:(D;;GW;;;%C)(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)")),
        ("deny-package-all-low", Some("D:(D;;GA;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
        ("package-then-deny-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%P)(D;;GW;;;%P)S:(ML;;NW;;;LW)")),
        ("nulldacl", Some("D:NO_ACCESS_CONTROL")),
        ("nulldacl-low", Some("D:NO_ACCESS_CONTROLS:(ML;;NW;;;LW)")),
    ];
    let inh_files: &[(&str, Option<&str>)] = &[
        ("inh", Some("D:P(A;OICI;FA;;;WD)(A;OICI;FA;;;%P)")),
        ("inh\\inherited", None),
        ("inh\\protected", Some("D:P(A;;FA;;;WD)")),
        ("inh\\explicit", Some("D:(A;;FA;;;WD)")),
        ("inh-acp-read", Some("D:P(A;OICI;FA;;;WD)(A;OICI;FR;;;AC)")),
        ("inh-acp-read\\inherited", None),
        ("inh-acp-read\\explicit-package", Some("D:(A;;FA;;;%P)")),
        ("inh-acp-read\\deny-package", Some("D:(D;;FW;;;%P)")),
    ];
    let inh_keys: &[(&str, Option<&str>)] = &[
        ("inh", Some("D:P(A;CI;GA;;;WD)(A;CI;GA;;;%P)")),
        ("inh\\inherited", None),
        ("inh\\protected", Some("D:P(A;;GA;;;WD)")),
        ("inh\\explicit", Some("D:(A;;GA;;;WD)")),
        ("inh-acp-read", Some("D:P(A;CI;GA;;;WD)(A;CI;GR;;;AC)")),
        ("inh-acp-read\\inherited", None),
        ("inh-acp-read\\explicit-package", Some("D:(A;;GA;;;%P)")),
        ("inh-acp-read\\deny-package", Some("D:(D;;GW;;;%P)")),
    ];
    let drive = crate::win32::crt::TestDir::drive("namedsec-objects-452");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = Token::user("Administrator", user.clone(), true, "C:\\Users\\Administrator", true);
    let mut m = Sparse::default();
    let information = descriptor::DACL_SECURITY_INFORMATION | descriptor::LABEL_SECURITY_INFORMATION;
    let make_file = |m: &mut Sparse, name: &str, sddl: Option<String>, folder: bool| {
        let host = drive.join(name.replace('\\', "/"));
        if folder {
            std::fs::create_dir_all(&host).unwrap();
        } else {
            std::fs::write(&host, b"otw449").unwrap();
        }
        let attributes = sddl.map_or(0, |sddl| attributes_at(m, &sddl));
        let path = format!("C:\\{name}");
        secure_new_file(&ctx, m, path.as_bytes(), attributes);
        wide_at(m, 0x3000, &path);
        assert_eq!(dispatch(&ctx, m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, information, 0, 0, 0, 0, 0x1004]).unwrap().value, 0);
        assert_eq!(shown_at(m, 0x1004, information), expected(&path), "{path}");
    };
    make_file(&mut m, "otw449", Some("D:(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;WD)(A;OICI;GRGX;;;AC)(A;OICI;GRGX;;;S-1-15-2-2)".into()), true);
    for (tag, sddl) in vars {
        make_file(&mut m, &format!("otw449\\f_{tag}"), sddl.map(|s| expand(s, true)), false);
    }
    for (name, sddl) in inh_files {
        make_file(&mut m, &format!("otw449\\{name}"), sddl.map(|s| expand(s, false)), !name.contains('\\'));
    }
    let make_key = |m: &mut Sparse, sub: &str, sddl: Option<String>| {
        let mut path: Vec<String> = ["HKEY_USERS", &user.to_string(), "Software", "otw449"].map(String::from).to_vec();
        path.extend(sub.split('\\').filter(|p| !p.is_empty()).map(String::from));
        let attributes = sddl.map_or(0, |sddl| attributes_at(m, &sddl));
        secure_new_key(&ctx, m, &path, attributes);
        let name = format!("CURRENT_USER\\Software\\otw449{}{sub}", if sub.is_empty() { "" } else { "\\" });
        wide_at(m, 0x3000, &name);
        assert_eq!(dispatch(&ctx, m, "GetNamedSecurityInfoW", &[0x3000, SE_REGISTRY_KEY, information, 0, 0, 0, 0, 0x1004]).unwrap().value, 0);
        let shown = format!("HKCU\\Software\\otw449{}{sub}", if sub.is_empty() { "" } else { "\\" });
        assert_eq!(shown_at(m, 0x1004, information), expected(&shown), "{shown}");
    };
    make_key(&mut m, "", None);
    for (tag, sddl) in vars {
        make_key(&mut m, tag, sddl.map(|s| expand(s, true)));
    }
    for (name, sddl) in inh_keys {
        make_key(&mut m, name, sddl.map(|s| expand(s, false)));
    }
    super::super::object_acl::forget_tree(&super::super::object_acl::key(&["HKEY_USERS".to_string(), user.to_string(), "Software".into(), "otw449".into()]));
}

#[test]
fn a_dacl_read_changed_and_set_back_keeps_the_places_entries() {
    // #452: GetNamedSecurityInfo gives what Windows would show for a
    // place (a file in a profile inherits its user's, SYSTEM's and
    // Administrators' full control, marked INHERITED), so an
    // installer's read-modify-write (GetNamedSecurityInfo,
    // SetEntriesInAcl, SetNamedSecurityInfo) keeps them; the INHERITED
    // ones are worked out again from above, a protected DACL keeps
    // them as its own, and a grant it adds counts.
    use super::super::access::{self, Decision, FileOp};
    let drive = crate::win32::crt::TestDir::drive("read-modify-write-452");
    std::fs::create_dir_all(drive.join("Users/Bob/Documents")).unwrap();
    std::fs::write(drive.join("Users/Bob/Documents/notes.txt"), b"x").unwrap();
    std::fs::create_dir_all(drive.join("Program Files/Otw452App")).unwrap();
    std::fs::write(drive.join("Program Files/Otw452App/app.exe"), b"MZ").unwrap();
    let bob_sid = Sid::parse("S-1-5-21-7-8-9-1001").unwrap();
    let bob = Token::user("Bob", bob_sid.clone(), false, "C:\\Users\\Bob", false);
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = bob.clone();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let all = descriptor::OWNER_SECURITY_INFORMATION | descriptor::DACL_SECURITY_INFORMATION;
    wide_at(&mut m, 0x3000, "C:\\Users\\Bob\\Documents\\notes.txt");
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 0);
    assert_eq!(shown_at(&mut m, 0x1004, all), format!("O:{bob_sid}D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;{bob_sid})"));
    // A file that is not there: ERROR_FILE_NOT_FOUND.
    wide_at(&mut m, 0x3000, "C:\\Users\\Bob\\Documents\\gone.txt");
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 2);
    // A program under C:\Program Files, as an elevated installer put it.
    wide_at(&mut m, 0x3000, "C:\\Program Files\\Otw452App\\app.exe");
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 0);
    assert_eq!(shown_at(&mut m, 0x1004, all), "O:BAD:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;AC)(A;ID;0x1200a9;;;S-1-15-2-2)");

    // The installer, elevated, gives Users its folder: the folder's
    // DACL, Users' modify right merged in, set back.
    ctx.shared.borrow_mut().token = Token::user("Bob", bob_sid.clone(), true, "C:\\Users\\Bob", true);
    let folder = "C:\\Program Files\\Otw452App";
    wide_at(&mut m, 0x3000, folder);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
    let old = m.read_u32(0x1000).unwrap();
    let inherited = super::super::acl::parse(&read_acl(&mut m, old).unwrap()).unwrap();
    assert!(!inherited.is_empty() && inherited.iter().all(|a| a.flags & super::super::acl::INHERITED != 0));
    wide_at(&mut m, 0x3400, "BUILTIN\\Users");
    call(&mut m, "BuildExplicitAccessWithNameW", &[0x2000, 0x3400, 0x0013_01BF, 1, 3]);
    assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, old, 0x1008]), 0);
    let acl = m.read_u32(0x1008).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, acl, 0]), 0);
    // Kept: its own entry; the inherited ones are worked out again.
    let object = super::super::object_acl::file(folder).unwrap();
    let kept = super::super::acl::parse(&super::super::object_acl::dacl(&object).unwrap().unwrap()).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
    let shown = shown_at(&mut m, 0x1004, 4);
    // TrustedInstaller's `(A;CIIO;GA;;;TI)` above, split as Windows
    // splits it (icacls: `(I)(F)`, `(I)(CI)(IO)(F)`).
    assert!(shown.starts_with("D:AI(A;OICI;0x1301bf;;;BU)(A;ID;FA;;;S-1-5-80-"), "{shown}");
    assert!(shown.contains("(A;CIIOID;GA;;;S-1-5-80-"), "{shown}");
    assert_eq!(shown.matches("ID;").count(), inherited.len(), "{shown}");
    // So Bob's unelevated program may write its settings there now.
    let settings = "C:\\Program Files\\Otw452App\\settings.ini";
    assert_eq!(access::file(&bob, FileOp::Write, settings, &|_| false), Decision::Allow);
    assert_eq!(access::file(&bob, FileOp::Write, "C:\\Program Files\\Otw452Other\\settings.ini", &|_| false), Decision::Deny);

    // Protected, with what it inherited: kept as its own.
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
    let whole = m.read_u32(0x1000).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x8000_0004, 0, 0, whole, 0]), 0);
    let kept = super::super::acl::parse(&super::super::object_acl::dacl(&object).unwrap().unwrap()).unwrap();
    assert_eq!(kept.len(), inherited.len() + 1);
    assert!(kept.iter().all(|a| a.flags & super::super::acl::INHERITED == 0));
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
    let shown = shown_at(&mut m, 0x1004, 4);
    assert!(shown.starts_with("D:PAI(A;OICI;0x1301bf;;;BU)") && !shown.contains("ID;"), "{shown}");
    // Set again without saying: it stays protected; UNPROTECTED_DACL
    // lets it inherit again.
    m.write_bytes(0x6000, &super::super::acl::build(&[])).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x6000, 0]), 0);
    assert!(super::super::object_acl::protected(&object));
    assert_eq!(access::file(&bob, FileOp::Read, "C:\\Program Files\\Otw452App\\app.exe", &|_| true), Decision::Deny, "protected and empty");
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x2000_0004, 0, 0, 0x6000, 0]), 0);
    assert!(!super::super::object_acl::protected(&object));
    assert_eq!(access::file(&bob, FileOp::Read, "C:\\Program Files\\Otw452App\\app.exe", &|_| true), Decision::Allow);

    // The owner: the elevated installer's folder is the
    // administrators'; it may give it to Bob, Bob may not take it.
    let owner_of = |m: &mut Sparse| {
        assert_eq!(call(m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x1010, 0, 0, 0, 0x1004]), 0);
        shown_at(m, 0x1004, 1)
    };
    assert_eq!(owner_of(&mut m), "O:BA");
    m.write_bytes(0x5000, &bob_sid.to_bytes()).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x5000, 0, 0, 0]), 0);
    assert_eq!(owner_of(&mut m), format!("O:{bob_sid}"));
    ctx.shared.borrow_mut().token = bob.clone();
    m.write_bytes(0x5000, &Sid::parse(sid::LOCAL_SYSTEM).unwrap().to_bytes()).unwrap();
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x5000, 0, 0, 0]), INVALID_OWNER);
    super::super::object_acl::forget_tree(&object);
}

#[test]
fn labels_set_by_name_or_from_a_descriptor_are_kept_and_handed_down() {
    // #452: LABEL_SECURITY_INFORMATION by name (SetNamedSecurityInfo)
    // and from a descriptor (SetFileSecurity): a folder labelled Low,
    // handing it down (OICI), lets a Low process write what is in it;
    // GetNamedSecurityInfo shows the label, inherited below; a label
    // above the setter's own level is refused; one taken away is gone.
    use super::super::access::{self, Decision, FileOp};
    use super::super::object_acl::{self, Label};
    let drive = crate::win32::crt::TestDir::drive("labels-452");
    std::fs::create_dir_all(drive.join("Users/Bob/AppData/Local/Otw452Low/Cache")).unwrap();
    std::fs::write(drive.join("Users/Bob/AppData/Local/Otw452Low/Cache/a.bin"), b"x").unwrap();
    std::fs::create_dir_all(drive.join("Users/Bob/AppData/Local/Otw452Medium")).unwrap();
    let bob = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
    let mut low = bob.clone();
    assert!(low.set_integrity(super::super::token::LOW));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = bob.clone();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    let folder = "C:\\Users\\Bob\\AppData\\Local\\Otw452Low";
    let file = format!("{folder}\\Cache\\a.bin");
    assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Deny, "Medium, as the place is");
    let sacl = |m: &mut Sparse, label: Label, flags: u8| m.write_bytes(0x6000, &super::super::acl::build(&[label.ace(flags)])).unwrap();
    sacl(&mut m, Label { rid: super::super::token::LOW, policy: object_acl::NO_WRITE_UP }, 3);
    wide_at(&mut m, 0x3000, folder);
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x6000]), 0);
    assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Allow, "handed down");
    assert_eq!(access::file(&low, FileOp::Write, "C:\\Users\\Bob\\AppData\\Local\\Otw452Medium\\b.bin", &|_| false), Decision::Deny);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x1000, 0x1004]), 0);
    assert_ne!(m.read_u32(0x1000), Some(0), "the SACL");
    assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;OICI;NW;;;LW)");
    wide_at(&mut m, 0x3000, &file);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0, 0x1004]), 0);
    assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;ID;NW;;;LW)");
    wide_at(&mut m, 0x3000, &format!("{folder}\\Cache"));
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0, 0x1004]), 0);
    assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;OICIID;NW;;;LW)");
    // Above Bob's Medium level: ERROR_INVALID_LABEL, nothing changed.
    sacl(&mut m, Label { rid: super::super::token::HIGH, policy: object_acl::NO_WRITE_UP }, 3);
    wide_at(&mut m, 0x3000, folder);
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x6000]), INVALID_LABEL);
    assert_eq!(object_acl::label(&object_acl::file(&file).unwrap()).map(|l| l.rid), Some(super::super::token::LOW));
    // Taken away (no SACL): Medium again.
    assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0]), 0);
    assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Deny);
    // From a descriptor: SetFileSecurity with a label in its SACL, on
    // the file alone.
    let bytes = descriptor::from_sddl("S:(ML;;NW;;;LW)").unwrap();
    m.write_bytes(0x7000, &bytes).unwrap();
    wide_at(&mut m, 0x3000, &file);
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 0x10, 0x7000]), 1);
    assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Allow);
    let needed = |m: &mut Sparse, length: u32| {
        m.write_u32(0x1010, 0).unwrap();
        let ok = call(m, "GetFileSecurityW", &[0x3000, 0x14, 0x9000, length, 0x1010]);
        (ok, m.read_u32(0x1010).unwrap())
    };
    // GetFileSecurity: too small a buffer says how big; then the
    // descriptor, the DACL (inherited from the profile) and the label.
    let (ok, size) = needed(&mut m, 8);
    assert_eq!((ok, ctx.shared.borrow().last_error), (0, 122));
    assert_eq!(needed(&mut m, size), (1, size));
    let text = descriptor::to_sddl(&m.read_bytes(0x9000, size as usize).unwrap(), 0x14).unwrap();
    assert_eq!(text, "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;S-1-5-21-7-8-9-1001)S:AI(ML;;NW;;;LW)");
    for path in [folder, &file] {
        object_acl::forget_tree(&object_acl::file(path).unwrap());
    }
}

#[test]
fn set_file_security_keeps_a_dacl_as_it_is() {
    // #452: SetFileSecurity (a low-level call, as RegSetKeySecurity
    // and SetKernelObjectSecurity) keeps the DACL as given: it
    // inherits nothing from the folder above, is shown protected only
    // if its descriptor was; one asking for inheritance
    // (SE_DACL_AUTO_INHERIT_REQ) inherits as SetNamedSecurityInfo's.
    use super::super::object_acl;
    let drive = crate::win32::crt::TestDir::drive("set-file-security-452");
    std::fs::create_dir_all(drive.join("Otw452Low")).unwrap();
    std::fs::write(drive.join("Otw452Low/a.txt"), b"x").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(true);
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    wide_at(&mut m, 0x3000, "C:\\Otw452Low\\a.txt");
    m.write_bytes(0x7000, &descriptor::from_sddl("D:(A;;FA;;;WD)").unwrap()).unwrap();
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x7000]), 1);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
    assert_eq!(shown_at(&mut m, 0x1004, 4), "D:(A;;FA;;;WD)");
    let object = object_acl::file("C:\\Otw452Low\\a.txt").unwrap();
    assert!(object_acl::protected(&object) && !object_acl::shown_protected(&object));
    m.write_bytes(0x7000, &descriptor::from_sddl("D:AR(A;;FA;;;WD)").unwrap()).unwrap();
    assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x7000]), 1);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
    let shown = shown_at(&mut m, 0x1004, 4);
    assert!(shown.starts_with("D:AI(A;;FA;;;WD)(A;ID;FA;;;BA)"), "{shown}");
    // ConvertSecurityDescriptorToStringSecurityDescriptor, as icacls
    // -like programs print one.
    let block = m.read_u32(0x1004).unwrap();
    assert_eq!(call(&mut m, "ConvertSecurityDescriptorToStringSecurityDescriptorW", &[block, 1, 4, 0x1100, 0x1104]), 1);
    let string = m.read_u32(0x1100).unwrap();
    let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut m, string));
    assert_eq!(text, shown);
    assert_eq!(m.read_u32(0x1104), Some(text.len() as u32 + 1));
    object_acl::forget_tree(&object);
}

#[test]
fn firefox_checks_a_moved_files_inherited_entries_as_on_windows() {
    // xul.dll's nsLocalFile::MoveTo after MoveFileExW: the file's
    // owner, group and DACL; its new folder's DACL; then
    // CreatePrivateObjectSecurityEx(folder, file, &new, NULL, FALSE,
    // 0x19, NULL, &FILE mapping), GetSecurityDescriptorDacl, and
    // DestroyPrivateObjectSecurity. Before #452 the DACLs were NULL
    // and it never got that far; OTW lacked the function after it.
    use super::super::object_acl;
    let drive = crate::win32::crt::TestDir::drive("fx-move-452");
    std::fs::create_dir_all(drive.join("Otw452Move/profile")).unwrap();
    std::fs::write(drive.join("Otw452Move/profile/prefs.js"), b"").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    wide_at(&mut m, 0x3000, "C:\\Otw452Move\\profile\\prefs.js");
    wide_at(&mut m, 0x3400, "C:\\Otw452Move\\profile");
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 7, 0, 0, 0x1000, 0, 0x1004]), 0);
    assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3400, SE_FILE_OBJECT, 4, 0, 0, 0x1010, 0, 0x1014]), 0);
    let file = shown_at(&mut m, 0x1004, 7);
    // FILE_GENERIC_READ, _WRITE, _EXECUTE, FILE_ALL_ACCESS.
    for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
        m.write_u32(0x2000 + 4 * i as u32, word).unwrap();
    }
    let (parent, creator) = (m.read_u32(0x1014).unwrap(), m.read_u32(0x1004).unwrap());
    assert_eq!(call(&mut m, "CreatePrivateObjectSecurityEx", &[parent, creator, 0x1020, 0, 0, 0x19, 0, 0x2000]), 1);
    let new = shown_at(&mut m, 0x1020, 7);
    assert_eq!(new, file, "what the folder hands down is what the file has: Firefox leaves it alone");
    assert!(file.matches("ID;").count() > 0, "{file}");
    let block = m.read_u32(0x1020).unwrap();
    assert_eq!(call(&mut m, "GetSecurityDescriptorDacl", &[block, 0x1030, 0x1034, 0x1038]), 1);
    assert_eq!(m.read_u32(0x1030), Some(1));
    assert_eq!(call(&mut m, "DestroyPrivateObjectSecurity", &[0x1020]), 1);

    // GetPrivateObjectSecurity: too small a buffer gives the size.
    assert_eq!(call(&mut m, "CreatePrivateObjectSecurity", &[parent, 0, 0x1040, 1, 0, 0x2000]), 1);
    let object = m.read_u32(0x1040).unwrap();
    assert_eq!(call(&mut m, "GetPrivateObjectSecurity", &[object, 4, 0x5000, 8, 0x1044]), 0);
    assert_eq!(ctx.shared.borrow().last_error, INSUFFICIENT_BUFFER);
    let needed = m.read_u32(0x1044).unwrap();
    assert_eq!(call(&mut m, "GetPrivateObjectSecurity", &[object, 4, 0x5000, needed, 0x1044]), 1);
    assert!(descriptor::to_sddl(&m.read_bytes(0x5000, needed as usize).unwrap(), 4).unwrap().starts_with("D:("), "a folder, not auto-inherited");
    // SetPrivateObjectSecurityEx puts a new descriptor in its place.
    let modification = descriptor::from_sddl("D:(A;;GA;;;WD)").unwrap();
    m.write_bytes(0x6000, &modification).unwrap();
    assert_eq!(call(&mut m, "SetPrivateObjectSecurityEx", &[4, 0x6000, 0x1040, 0, 0x2000, 0]), 1);
    assert_eq!(shown_at(&mut m, 0x1040, 4), "D:(A;;FA;;;WD)");
    // Another's owner: ERROR_INVALID_OWNER (no SEF_AVOID_OWNER_CHECK).
    let other = descriptor::from_sddl("O:SYD:(A;;FA;;;SY)").unwrap();
    m.write_bytes(0x6100, &other).unwrap();
    assert_eq!(call(&mut m, "CreatePrivateObjectSecurityEx", &[0, 0x6100, 0x1050, 0, 0, 0, 0, 0x2000]), 0);
    assert_eq!(ctx.shared.borrow().last_error, super::super::private::INVALID_OWNER);
    // ConvertToAutoInheritPrivateObjectSecurity of what the file shows.
    assert_eq!(call(&mut m, "ConvertToAutoInheritPrivateObjectSecurity", &[parent, creator, 0x1060, 0, 0, 0x2000]), 1);
    assert_eq!(shown_at(&mut m, 0x1060, 7), file);
    object_acl::forget_tree(&object_acl::file("C:\\Otw452Move").unwrap());
}
