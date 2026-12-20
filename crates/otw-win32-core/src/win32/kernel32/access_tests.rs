//! Tests of who may open, make, move and delete files and folders: sandboxed tokens, DACLs and the order of errors.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::security::{Sid, Token};
use super::common_tests::Small;

/// Firefox's content process, as its sandbox (level 9) leaves it: every
/// group deny-only, only the NULL SID (and a random one) restricting,
/// untrusted integrity; its first thread impersonating a same-access
/// token at low integrity until it lowers itself (RevertToSelf).
#[test]
fn a_sandboxed_content_process_cannot_open_files_outside_its_allowed_paths() {
    use crate::win32::security::{handles, token};
    let root = crate::win32::crt::TestDir::drive("kernel32-sandbox").kept();
    std::fs::create_dir_all(root.join("Users/U/Documents")).unwrap();
    std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(root.join("Users/U/Documents/secret.txt"), b"secret").unwrap();
    std::fs::write(root.join("Program Files/Mozilla Firefox/omni.ja"), b"omni").unwrap();
    let user = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let groups: Vec<Sid> = user.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
    let random = Sid::new(5, &[21, 9, 9, 9, 4242]);
    let mut lockdown = user.restricted(&groups, true, &[Sid::new(0, &[0]), random.clone()]);
    assert!(lockdown.set_integrity(token::LOW));
    let mut everything = groups.clone();
    everything.push(user.user.sid.clone());
    everything.push(random);
    let mut initial = user.restricted(&[], false, &everything);
    assert!(initial.set_integrity(token::LOW));
    initial.limits.impersonation = Some(token::SECURITY_IMPERSONATION);

    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().pid = 0x7301;
    ctx.shared.borrow_mut().token = lockdown;
    let mut memory = Small(Default::default());
    let mut open = |path: &str| {
        let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
        // CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0)
        let handle = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0x8000_0000, 1, 0, 3, 0, 0]).unwrap().value;
        let error = ctx.shared.borrow().last_error;
        if handle != INVALID {
            dispatch(&ctx, &mut memory, "CloseHandle", &[handle]);
        }
        (handle != INVALID, error)
    };
    // Starting up, its thread impersonates the initial token: it reads
    // what the user may (writing nothing medium).
    handles::set_thread_token(0x7301, 1, Some(initial));
    assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (true, 0));
    assert_eq!(open("C:\\Program Files\\Mozilla Firefox\\omni.ja"), (true, 0));
    // Lowered (RevertToSelf): nothing outside what its broker opens.
    handles::set_thread_token(0x7301, 1, None);
    assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (false, 5));
    assert_eq!(open("C:\\Program Files\\Mozilla Firefox\\omni.ja"), (false, 5));
    // The user's own processes are not confined.
    ctx.shared.borrow_mut().token = user;
    assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (true, 0));
    handles::process_ended(0x7301);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn create_directory_says_a_folder_is_there_before_whether_one_may_be_made() {
    // NSIS's plug-ins folder: it makes C:\Users, C:\Users\U, ... in
    // turn and stops at any error but ERROR_ALREADY_EXISTS.
    let root = crate::win32::crt::TestDir::drive("kernel32-mkdir").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    std::fs::create_dir_all(root.join("Users/U/AppData/Local/Temp")).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let mut memory = Small(Default::default());
    let mut mkdir = |path: &str| {
        let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
        let made = dispatch(&ctx, &mut memory, "CreateDirectoryA", &[0x100, 0]).unwrap().value;
        (made, ctx.shared.borrow().last_error)
    };
    assert_eq!(mkdir("C:\\Users"), (0, 183), "there, though a standard user may not make folders in C:\\");
    assert_eq!(mkdir("C:\\Users\\U\\AppData\\Local\\Temp"), (0, 183));
    assert_eq!(mkdir("C:\\Users\\U\\AppData\\Local\\Temp\\nsa1.tmp").0, 1);
    assert!(root.join("Users/U/AppData/Local/Temp/nsa1.tmp").is_dir());
    assert_eq!(mkdir("C:\\Program Files"), (0, 5), "not there, and not the user's to make");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_folder_made_with_a_dacl_keeps_it_for_every_token() {
    // #530: an elevated program makes a folder under C:\ProgramData
    // with SECURITY_ATTRIBUTES whose descriptor is
    // D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA) (as the App Center's elevated
    // helper does, #512). Its standard user's programs may not put a
    // file or folder in it, nor replace one there; it may. Once it is
    // gone, a folder a user makes by that name is the user's again.
    use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
    use crate::win32::security::{descriptor, object_acl, sid};
    let root = crate::win32::crt::TestDir::drive("kernel32-dacl").kept();
    std::fs::create_dir_all(root.join("ProgramData")).unwrap();
    std::fs::create_dir_all(root.join("Users/U")).unwrap();
    let ctx = ApiContext::default();
    let standard = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1001]), true, "C:\\Users\\A", true);
    let mut memory = Small(Default::default());
    let all = |text: &str| Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, Sid::parse(text).unwrap());
    let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
    sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
    let _ = memory.write_bytes(0x500, &sd);
    // SECURITY_ATTRIBUTES: length, descriptor, inherit.
    let _ = memory.write_u32(0x400, 12);
    let _ = memory.write_u32(0x404, 0x500);
    let _ = memory.write_u32(0x408, 0);
    let mut run = |token: &Token, name: &str, path: &str, rest: &[u32]| {
        ctx.shared.borrow_mut().token = token.clone();
        let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
        let mut args = vec![0x100];
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
        if name == "CreateFileA" && value != u32::MAX {
            let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
        }
        (value, ctx.shared.borrow().last_error)
    };
    let folder = "C:\\ProgramData\\Otw530Updater";
    assert_eq!(run(&elevated, "CreateDirectoryA", folder, &[0x400]).0, 1);
    let object = object_acl::file(folder).unwrap();
    assert!(object_acl::dacl(&object).is_some(), "kept");
    assert_eq!(object_acl::owner(&object).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS), "the administrators' folder");
    // CREATE_ALWAYS, GENERIC_WRITE.
    let file = format!("{folder}\\setup.exe");
    assert_eq!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]), (u32::MAX, 5), "a standard user may not put one there");
    assert_eq!(run(&standard, "CreateDirectoryA", &format!("{folder}\\sub"), &[0]), (0, 5));
    assert_ne!(run(&elevated, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]).0, u32::MAX, "an administrator may");
    assert_eq!(object_acl::owner(&object_acl::file(&file).unwrap()).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS));
    assert_eq!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]), (u32::MAX, 5), "nor replace it");
    assert_eq!(run(&standard, "CreateFileA", &file, &[0x8000_0000, 1, 0, 3, 0x80, 0]), (u32::MAX, 5), "nor read it");
    assert_eq!(run(&standard, "DeleteFileA", &file, &[]).0, 0);
    assert!(root.join("ProgramData/Otw530Updater/setup.exe").is_file());
    // Gone (removed behind OTW's back here), and made again by the user.
    std::fs::remove_dir_all(root.join("ProgramData/Otw530Updater")).unwrap();
    assert_eq!(run(&standard, "CreateDirectoryA", folder, &[0]).0, 1);
    assert_eq!(object_acl::dacl(&object), None, "the old folder's DACL went with it");
    assert_ne!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]).0, u32::MAX);
    object_acl::forget_tree(&object);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_folder_made_for_administrators_stays_theirs_after_a_restart_a_rename_and_a_copy() {
    // #536: an elevated program makes C:\ProgramData\Otw536Updater with
    // D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA) and puts a file in it. After
    // a restart a standard user may still not write there; renamed, the
    // folder keeps its DACL, and the old name is free; a copy out of it
    // gets its new folder's, one into it the folder's; deleting
    // forgets what was kept.
    use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
    use crate::win32::security::{descriptor, object_acl, sid};
    let root = crate::win32::crt::TestDir::drive("kernel32-dacl-restart").kept();
    std::fs::create_dir_all(root.join("ProgramData")).unwrap();
    std::fs::create_dir_all(root.join("Users/U")).unwrap();
    std::fs::write(root.join("Users/U/notes.txt"), b"notes").unwrap();
    let ctx = ApiContext::default();
    let standard = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1001]), true, "C:\\Users\\A", true);
    let mut memory = Small(Default::default());
    let all = |text: &str| Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, Sid::parse(text).unwrap());
    let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
    sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
    let _ = memory.write_bytes(0x500, &sd);
    let _ = memory.write_u32(0x400, 12);
    let _ = memory.write_u32(0x404, 0x500);
    let _ = memory.write_u32(0x408, 0);
    let mut run = |token: &Token, name: &str, paths: &[&str], rest: &[u32]| {
        ctx.shared.borrow_mut().token = token.clone();
        let mut args = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let at = 0x100 + 0x100 * i as u32;
            let _ = memory.write_bytes(at, &[path.as_bytes(), &[0]].concat());
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
        if name == "CreateFileA" && value != u32::MAX {
            let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
        }
        (value, ctx.shared.borrow().last_error)
    };
    // CREATE_ALWAYS, GENERIC_WRITE; OPEN_EXISTING, GENERIC_READ.
    let (write, read) = ([0x4000_0000, 0, 0, 2, 0x80, 0], [0x8000_0000, 1, 0, 3, 0x80, 0]);
    let folder = "C:\\ProgramData\\Otw536Updater";
    let setup = format!("{folder}\\setup.exe");
    assert_eq!(run(&elevated, "CreateDirectoryA", &[folder], &[0x400]).0, 1);
    assert_ne!(run(&elevated, "CreateFileA", &[&setup], &write).0, u32::MAX);
    object_acl::restart();
    assert_eq!(run(&standard, "CreateFileA", &[&format!("{folder}\\new.exe")], &write), (u32::MAX, 5), "after a restart: still shut");
    assert_eq!(run(&standard, "CreateFileA", &[&setup], &read), (u32::MAX, 5));
    assert_eq!(run(&standard, "CreateDirectoryA", &[folder], &[0]), (0, 183), "and there, so not made again");
    assert_ne!(run(&elevated, "CreateFileA", &[&setup], &read).0, u32::MAX);
    // Renamed: the DACL goes with it; the old name is anyone's.
    let renamed = "C:\\ProgramData\\Otw536Checked";
    assert_eq!(run(&elevated, "MoveFileA", &[folder, renamed], &[]).0, 1);
    assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\new.exe")], &write), (u32::MAX, 5));
    assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\setup.exe")], &read), (u32::MAX, 5));
    assert_eq!(run(&standard, "CreateDirectoryA", &[folder], &[0]).0, 1);
    assert_ne!(run(&standard, "CreateFileA", &[&format!("{folder}\\mine.txt")], &write).0, u32::MAX);
    object_acl::restart();
    assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\setup.exe")], &read), (u32::MAX, 5), "renamed, and restarted");
    // Copied out to the user's folder: the copy is the folder's, not
    // the source's. Copied in: the folder's.
    let copy = "C:\\Users\\U\\setup-copy.exe";
    assert_eq!(run(&elevated, "CopyFileA", &[&format!("{renamed}\\setup.exe"), copy], &[0]).0, 1);
    assert_ne!(run(&standard, "CreateFileA", &[copy], &read).0, u32::MAX);
    let into = format!("{renamed}\\notes.txt");
    assert_eq!(run(&elevated, "CopyFileA", &[r"C:\Users\U\notes.txt", &into], &[0]).0, 1);
    assert_eq!(run(&standard, "CreateFileA", &[&into], &read), (u32::MAX, 5));
    // A file moved out keeps what it inherited there (as on NTFS).
    let out = "C:\\Users\\U\\moved.txt";
    assert_eq!(run(&elevated, "MoveFileA", &[&into, out], &[]).0, 1);
    assert_eq!(run(&standard, "CreateFileA", &[out], &read), (u32::MAX, 5));
    assert_eq!(object_acl::dacl(&object_acl::file(&into).unwrap()), None);
    // Deleted: forgotten.
    assert_eq!(run(&elevated, "DeleteFileA", &[&format!("{renamed}\\setup.exe")], &[]).0, 1);
    assert_eq!(object_acl::owner(&object_acl::file(&format!("{renamed}\\setup.exe")).unwrap()), None);
    assert_eq!(run(&elevated, "RemoveDirectoryA", &[renamed], &[]).0, 1);
    assert_eq!(object_acl::dacl(&object_acl::file(renamed).unwrap()), None);
    object_acl::forget_tree(&object_acl::file(out).unwrap());
    object_acl::forget_tree(&object_acl::file(folder).unwrap());
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_a_user_makes_in_programdata_is_theirs_and_the_all_users_startup_is_shut() {
    // #537: Bob's program makes a folder and a file in C:\ProgramData;
    // Carol's may read them and add her own beside them, but not
    // replace or delete his; his may. Neither may put a program in the
    // all-users Startup folder; an elevated one may.
    let root = crate::win32::crt::TestDir::drive("kernel32-programdata").kept();
    std::fs::create_dir_all(root.join("ProgramData/Microsoft/Windows/Start Menu/Programs/Startup")).unwrap();
    std::fs::create_dir_all(root.join("Users/Bob")).unwrap();
    std::fs::create_dir_all(root.join("Users/Carol")).unwrap();
    let ctx = ApiContext::default();
    let bob = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1537]), false, "C:\\Users\\Bob", false);
    let carol = Token::user("Carol", Sid::new(5, &[21, 1, 2, 3, 1538]), false, "C:\\Users\\Carol", false);
    let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1539]), true, "C:\\Users\\A", true);
    let mut memory = Small(Default::default());
    let mut run = |token: &Token, name: &str, path: &str, rest: &[u32]| {
        ctx.shared.borrow_mut().token = token.clone();
        let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
        let mut args = vec![0x100];
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
        if name == "CreateFileA" && value != u32::MAX {
            let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
        }
        (value, ctx.shared.borrow().last_error)
    };
    // CREATE_ALWAYS, GENERIC_WRITE; OPEN_EXISTING, GENERIC_READ.
    let (write, read) = ([0x4000_0000, 0, 0, 2, 0x80, 0], [0x8000_0000, 1, 0, 3, 0x80, 0]);
    assert_eq!(run(&bob, "CreateDirectoryA", "C:\\ProgramData\\Otw537Bob", &[0]).0, 1);
    let settings = "C:\\ProgramData\\Otw537Bob\\settings.ini";
    assert_ne!(run(&bob, "CreateFileA", settings, &write).0, u32::MAX);
    assert_eq!(run(&carol, "CreateFileA", settings, &write), (u32::MAX, 5), "not hers to replace");
    assert_eq!(run(&carol, "DeleteFileA", settings, &[]), (0, 5));
    assert_ne!(run(&carol, "CreateFileA", settings, &read).0, u32::MAX, "but to read");
    assert_ne!(run(&carol, "CreateFileA", "C:\\ProgramData\\Otw537Bob\\carol.ini", &write).0, u32::MAX, "and to add her own");
    assert_eq!(run(&bob, "CreateFileA", "C:\\ProgramData\\Otw537Bob\\carol.ini", &write), (u32::MAX, 5), "which Bob may not replace");
    assert_ne!(run(&bob, "CreateFileA", settings, &write).0, u32::MAX, "his own");
    assert_ne!(run(&elevated, "CreateFileA", settings, &write).0, u32::MAX, "an administrator's");
    assert_eq!(run(&bob, "DeleteFileA", settings, &[]).0, 1);
    // The all-users Startup folder.
    let startup = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\run.lnk";
    assert_eq!(run(&bob, "CreateFileA", startup, &write), (u32::MAX, 5));
    assert_ne!(run(&elevated, "CreateFileA", startup, &write).0, u32::MAX);
    assert_ne!(run(&bob, "CreateFileA", startup, &read).0, u32::MAX, "read at logon");
    assert_eq!(run(&bob, "DeleteFileA", startup, &[]), (0, 5));
    crate::win32::security::object_acl::forget_tree(&crate::win32::security::object_acl::file("C:\\ProgramData\\Otw537Bob").unwrap());
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_that_is_not_there_is_not_found_before_access_is_denied() {
    // #162: a standard user deleting, opening, renaming or changing a
    // file that is not there in Program Files gets ERROR_FILE_NOT_FOUND,
    // as on Windows; one that is there is still access denied.
    let root = crate::win32::crt::TestDir::drive("kernel32-lookup").kept();
    std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(root.join("Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let mut memory = Small(Default::default());
    let mut run = |name: &str, paths: &[&str], rest: &[u32]| {
        let mut args = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let at = 0x100 + 0x100 * i as u32;
            let _ = memory.write_bytes(at, &[path.as_bytes(), &[0]].concat());
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
        (value, ctx.shared.borrow().last_error)
    };
    let lock = "C:\\Program Files\\Mozilla Firefox\\updated.update_in_progress.lock";
    let exe = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
    assert_eq!(run("DeleteFileA", &[lock], &[]), (0, 2));
    assert_eq!(run("DeleteFileA", &["C:\\Program Files\\Gone\\x.lock"], &[]), (0, 3));
    assert_eq!(run("DeleteFileA", &[exe], &[]), (0, 5));
    assert_eq!(run("RemoveDirectoryA", &["C:\\Program Files\\Mozilla Firefox\\updated"], &[]), (0, 2));
    assert_eq!(run("MoveFileA", &[lock, "C:\\Users\\U\\x.lock"], &[]), (0, 2));
    assert_eq!(run("SetFileAttributesA", &[lock], &[0x80]), (0, 2));
    // CreateFileA(lock, GENERIC_WRITE, 0, 0, OPEN_EXISTING, 0, 0) and
    // the same with OPEN_ALWAYS (making it: denied).
    assert_eq!(run("CreateFileA", &[lock], &[0x4000_0000, 0, 0, 3, 0, 0]), (INVALID, 2));
    assert_eq!(run("CreateFileA", &[lock], &[0x4000_0000, 0, 0, 4, 0, 0]), (INVALID, 5));
    assert!(root.join("Program Files/Mozilla Firefox/firefox.exe").exists());
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn move_file_takes_two_arguments_and_copy_file_three() {
    // IE5's setup calls MoveFileA with its two arguments only; reading a
    // third (CopyFileA's bFailIfExists) went past the argument list.
    let root = crate::win32::crt::TestDir::drive("kernel32-move").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    std::fs::write(root.join("a.txt"), b"a").unwrap();
    let ctx = ApiContext::default();
    let mut memory = Small(Default::default());
    let _ = memory.write_bytes(0x100, b"C:\\a.txt\0");
    let _ = memory.write_bytes(0x200, b"C:\\b.txt\0");
    let _ = memory.write_bytes(0x300, b"C:\\c.txt\0");
    assert_eq!(dispatch(&ctx, &mut memory, "MoveFileA", &[0x100, 0x200]).unwrap().value, 1);
    assert!(root.join("b.txt").is_file() && !root.join("a.txt").exists());
    assert_eq!(dispatch(&ctx, &mut memory, "CopyFileA", &[0x200, 0x300, 0]).unwrap().value, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "CopyFileA", &[0x200, 0x300, 1]).unwrap().value, 0, "bFailIfExists");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}
