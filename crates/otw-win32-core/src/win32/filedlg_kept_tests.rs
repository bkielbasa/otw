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

/// The places kept come back as they were (with and without an owner,
/// either place missing), per client; a value that is not one is taken
/// for none; ClearClientData leaves a GUID's place (filedlg2314.c, k11
/// and k12).
#[test]
fn places_are_kept_whole_and_cleared_by_nothing() {
    let _drive = crate::win32::crt::TestDir::drive("filedlg-kept");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
    let guid = Client::Guid([9; 16]);
    assert_eq!(places(&ctx, &Client::Program), Places::default());
    let open = Place { rect: (-5, 70, 650, 350), owner: None };
    let low = Place { rect: (80, 80, 660, 250), owner: Some((-20, 10)) };
    keep_place(&ctx, &Client::Program, false, open, 306);
    assert_eq!(places(&ctx, &Client::Program), Places { large: Some(open), small: None, save_small: false });
    keep_place(&ctx, &Client::Program, true, low, 306);
    let both = Places { large: Some(open), small: Some(low), save_small: true };
    assert_eq!(places(&ctx, &Client::Program), both);
    assert_eq!((both.of(true), both.of(false)), (Some(low), Some(open)));
    // A Save As closed high enough is Open's too, and Save As's again.
    let high = Place { rect: (1, 2, 700, 306), owner: Some((0, 0)) };
    keep_place(&ctx, &Client::Program, true, high, 306);
    let after = places(&ctx, &Client::Program);
    assert_eq!((after.of(true), after.of(false), after.small), (Some(high), Some(high), Some(low)));

    assert_eq!(places(&ctx, &guid), Places::default(), "a GUID's are its own");
    keep_place(&ctx, &guid, true, low, 306);
    assert_eq!(places(&ctx, &guid).of(true), Some(low));
    assert_eq!(places(&ctx, &guid).of(false), None, "Open has none from a low Save As");
    clear(&ctx, &guid);
    assert_eq!(places(&ctx, &guid).of(true), Some(low), "ClearClientData leaves the place");

    set_value(&ctx, PLACES, &guid, &[1, 2, 3]);
    assert_eq!(places(&ctx, &guid), Places::default(), "not a value of ours");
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
