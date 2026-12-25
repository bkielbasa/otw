//! Tests of what the file dialogs keep (`filedlg_kept`): whose it is,
//! and where it is kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::security::{Sid, Token};

fn user(ctx: &ApiContext, name: &str, rid: u32) {
    ctx.shared.borrow_mut().token = Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), false, &format!("C:\\Users\\{name}"), false);
}

/// A GUID is named as Windows writes it, a program by its file name in
/// small letters, its hooked dialogs apart.
#[test]
fn a_client_is_named_by_the_programs_file_name_or_its_guid() {
    let _drive = crate::win32::crt::TestDir::drive("filedlg-kept");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().program_path = b"C:\\Program Files\\Notepad++\\Notepad++.EXE".to_vec();
    let guid = [0x14, 0x23, 0x1F, 0x6C, 1, 0, 0x5A, 0x4E, 0x91, 0x10, 0x23, 0x14, 0, 0, 0, 1];
    assert_eq!(guid_text(&guid), "{6C1F2314-0001-4E5A-9110-231400000001}");
    assert_eq!(name(&ctx, &Client::Program), "notepad++.exe");
    assert_eq!(name(&ctx, &Client::Hooked), "notepad++.exe|hook");
    assert_eq!(name(&ctx, &Client::Guid(guid)), "{6C1F2314-0001-4E5A-9110-231400000001}");
}

/// The folder kept is the program's (another program has none), a
/// GUID's is any program's, the hooked dialogs' is apart; it is in the
/// user's hive, so another user has none and the first one's is there
/// again; a name past ASCII stays whole; ClearClientData forgets a
/// GUID's only.
#[test]
fn a_folder_is_kept_per_program_or_guid_and_per_user() {
    let _drive = crate::win32::crt::TestDir::drive("filedlg-kept");
    let ctx = ApiContext::default();
    user(&ctx, "Alice", 1000);
    ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
    let guid = Client::Guid([7; 16]);
    assert_eq!(folder(&ctx, &Client::Program), None, "nothing kept yet");
    keep_folder(&ctx, &Client::Program, "C:\\Users\\Alice\\Zażółć 😀");
    keep_folder(&ctx, &Client::Hooked, "C:\\Hooked");
    keep_folder(&ctx, &guid, "C:\\Guid");
    assert_eq!(folder(&ctx, &Client::Program).as_deref(), Some("C:\\Users\\Alice\\Zażółć 😀"));
    assert_eq!(folder(&ctx, &Client::Hooked).as_deref(), Some("C:\\Hooked"));

    ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\WRITE.EXE".to_vec();
    assert_eq!(folder(&ctx, &Client::Program), None, "another program");
    assert_eq!(folder(&ctx, &guid).as_deref(), Some("C:\\Guid"), "a GUID's whatever the program");

    user(&ctx, "Bob", 1001);
    ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
    assert_eq!((folder(&ctx, &Client::Program), folder(&ctx, &guid)), (None, None), "another user");
    keep_folder(&ctx, &Client::Program, "C:\\Users\\Bob");

    user(&ctx, "Alice", 1000);
    assert_eq!(folder(&ctx, &Client::Program).as_deref(), Some("C:\\Users\\Alice\\Zażółć 😀"), "the first user's is still hers");
    // It is in her hive, under OTW's own key.
    let hive = ctx.shared.borrow().token.hkcu().join("\\");
    assert!(registry::query(&format!("{hive}\\Software\\OTW\\FileDialogs\\Folders"), "notepad.exe").is_some());

    clear(&ctx, &Client::Program);
    assert!(folder(&ctx, &Client::Program).is_some(), "ClearClientData without a GUID clears nothing");
    clear(&ctx, &guid);
    assert_eq!(folder(&ctx, &guid), None);
}
