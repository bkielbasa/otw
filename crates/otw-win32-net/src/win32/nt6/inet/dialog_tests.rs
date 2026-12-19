//! The credential dialog against Windows' (`auth1005.cpp`'s UI
//! Automation dump of the broker's dialog: rectangles in its window, at
//! 96 DPI; OTW's client area starts below its caption, 49 pixels lower
//! than Windows' own title row).

#[allow(unused_imports)]
use crate::platform as std;
use super::*;
use crate::win32::nt6::testing::Sparse;

fn prompt(kind: Kind) -> Prompt {
    Prompt { program: "auth1005".into(), host: "localhost".into(), kind, remember: false, user: String::new(), password: String::new() }
}

fn basic() -> Prompt {
    prompt(Kind::Basic { realm: "otw1005".into(), plain: true })
}

/// Windows' rectangle (left, top, right, bottom in its window) of an
/// item, from OTW's.
fn windows_rect(items: &[Item], id: u32) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = items.iter().find(|i| i.id == id).unwrap().rect;
    (x, y + 49, x + w, y + 49 + h)
}

#[test]
fn internet_error_dlg_asks_only_for_a_401_or_a_407_with_a_window() {
    // Measured: a NULL window, ERROR_INVALID_PARAMETER; NO_UI or a 200,
    // ERROR_SUCCESS with no dialog; a 401 or a 407 whatever the flags.
    assert_eq!(decide(0, true, Some(401), 0, 7), Decision::Return(ERROR_INVALID_PARAMETER));
    assert_eq!(decide(0x10, true, Some(401), 0, 7 | FLAGS_NO_UI), Decision::Return(0));
    assert_eq!(decide(0x10, true, Some(200), 0, 7), Decision::Return(0));
    assert_eq!(decide(0x10, true, None, 0, 7), Decision::Return(0));
    assert_eq!(decide(0x10, true, Some(401), 0, 0), Decision::Ask { proxy: false });
    assert_eq!(decide(0x10, true, Some(401), 12014, 5), Decision::Ask { proxy: false });
    assert_eq!(decide(0x10, true, Some(407), 0, 7), Decision::Ask { proxy: true });
}

#[test]
fn the_rows_are_where_windows_puts_them() {
    // Basic over http (the warning): the window 456 x 488.
    let ((w, h), items) = layout(&basic());
    assert_eq!((w, h + 49), (456, 488));
    assert_eq!(windows_rect(&items, ID_PROGRAM), (25, 57, 431, 84));
    assert_eq!(windows_rect(&items, ID_USER_LABEL), (25, 237, 371, 256));
    assert_eq!(windows_rect(&items, ID_USER), (25, 256, 371, 288));
    assert_eq!(windows_rect(&items, ID_PASSWORD_LABEL), (25, 300, 371, 319));
    assert_eq!(windows_rect(&items, ID_PASSWORD), (25, 319, 371, 351));
    assert_eq!(windows_rect(&items, ID_REMEMBER), (25, 363, 371, 395));
    assert_eq!(windows_rect(&items, ID_OK), (25, 431, 226, 463));
    assert_eq!(windows_rect(&items, ID_CANCEL), (230, 431, 431, 463));
    // Digest (no warning): its message (25,96)-(431,152), the window 432
    // high.
    let ((_, h), items) = layout(&prompt(Kind::Digest { realm: "otw1005".into() }));
    assert_eq!(h + 49, 432);
    assert_eq!(windows_rect(&items, ID_MESSAGE), (25, 96, 431, 152));
    assert_eq!(windows_rect(&items, ID_USER), (25, 200, 371, 232));
    // NTLM: one line (25,96)-(431,115), the fields from 144, the window
    // 395 high.
    let ((_, h), items) = layout(&prompt(Kind::Other));
    assert_eq!(h + 49, 395);
    assert_eq!(windows_rect(&items, ID_MESSAGE), (25, 96, 431, 115));
    assert_eq!(windows_rect(&items, ID_USER_LABEL), (25, 144, 371, 163));
    assert_eq!(windows_rect(&items, ID_OK), (25, 338, 226, 370));
}

#[test]
fn the_message_says_who_asks_in_otws_words() {
    let lines = basic().message();
    assert_eq!(lines.len(), 6);
    assert!(lines[0].contains("localhost") && lines[2].contains("\"otw1005\""), "{lines:?}");
    assert_eq!(prompt(Kind::Basic { realm: "r".into(), plain: false }).message().len(), 3, "no warning over https");
    assert_eq!(prompt(Kind::Other).message(), ["Signing in to localhost."]);
}

#[test]
fn ok_gives_the_fields_and_cancel_nothing() {
    // (The built-in window procedures have addresses here.)
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut m = Sparse::new(4);
    let dialog = create(&ctx, &mut m, 0, &basic());
    assert_ne!(dialog, 0);
    assert!(is_credentials_dialog(&ctx, dialog));
    let (_, items) = layout(&basic());
    for item in &items {
        let control = controls::dialog_item_of(&ctx, dialog, item.id);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(control).unwrap_or_else(|| panic!("control {}", item.id));
        assert_eq!((window.x, window.y, window.width, window.height), item.rect, "control {}", item.id);
        assert!(window.class.eq_ignore_ascii_case(item.class), "control {}", item.id);
    }
    // Remember is not checked for a server (#1022).
    let remember = controls::dialog_item_of(&ctx, dialog, ID_REMEMBER);
    assert_eq!(user::send(&ctx, &mut m, remember, 0xF0, 0, 0), 0);
    let password = controls::dialog_item_of(&ctx, dialog, ID_PASSWORD);
    assert_ne!(ctx.shared.borrow().gui.window(password).unwrap().style & 0x20, 0, "ES_PASSWORD");
    for (id, text, at) in [(ID_USER, "Domain\\User", 0x5000u32), (ID_PASSWORD, "SecREt01", 0x5100)] {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let _ = m.write_bytes(at, &bytes);
        let control = controls::dialog_item_of(&ctx, dialog, id);
        user::send(&ctx, &mut m, control, user::WM_SETTEXT, 0, at);
    }
    assert_eq!(outcome(&ctx, dialog, ID_OK), Some(("Domain\\User".into(), "SecREt01".into())));
    assert_eq!(outcome(&ctx, dialog, ID_CANCEL), None);
    // OK and Cancel end the dialog with their ids; other commands not.
    command(&ctx, dialog, ID_REMEMBER, 0);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None);
    command(&ctx, dialog, ID_OK, 0);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(ID_OK));
}

#[test]
fn remember_is_checked_at_first_for_a_proxy() {
    // Measured (#1022): the box is checked in a proxy's dialog.
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut m = Sparse::new(4);
    let dialog = create(&ctx, &mut m, 0, &Prompt { remember: true, ..basic() });
    let remember = controls::dialog_item_of(&ctx, dialog, ID_REMEMBER);
    assert_eq!(user::send(&ctx, &mut m, remember, 0xF0, 0, 0), 1);
    assert!(remember_checked(&ctx, &mut m, dialog));
    assert_eq!(field(&ctx, dialog, ID_USER), "");
}

#[test]
fn a_remembered_servers_dialog_comes_filled_in() {
    // Measured (#1022): a later process's dialog for the server has the
    // name and the box checked (`remember`); the box clicked clears it.
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut m = Sparse::new(4);
    let prompt = Prompt { remember: true, user: "Domain\\User".into(), password: "SecREt01".into(), ..basic() };
    let dialog = create(&ctx, &mut m, 0, &prompt);
    assert_eq!(outcome(&ctx, dialog, ID_OK), Some(("Domain\\User".into(), "SecREt01".into())));
    assert!(remember_checked(&ctx, &mut m, dialog));
    let remember = controls::dialog_item_of(&ctx, dialog, ID_REMEMBER);
    user::send(&ctx, &mut m, remember, 0xF1, 0, 0);
    assert!(!remember_checked(&ctx, &mut m, dialog));
}
