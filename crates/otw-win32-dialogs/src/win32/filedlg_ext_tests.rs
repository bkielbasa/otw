//! The item Save As dialog against Windows' (#2953): the extension of the
//! name, replayed from `testdata/lo2953-names-windows.txt`, and a file the
//! program itself holds open (`scripts/windows-oracle/lo2953.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, OFN};
use super::*;
use crate::win32::registry;

const KEPT: &str = include_str!("testdata/lo2953-names-windows.txt");

std::thread_local! {
    /// What the listener heard, and whether it sets the default extension
    /// in OnTypeChange, as the probe's "follows" rounds do.
    static HEARD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static FOLLOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn hear(ctx: &ApiContext, _: &mut dyn GuestMemory, _: u32, dialog: u32, event: &Event<'_>) -> u32 {
    let said = match event {
        Event::TypeChange => format!("type {}", file_name(ctx, dialog)),
        Event::Overwrite(path) => format!("overwrite {path}"),
        Event::ShareViolation(path) => format!("share {path}"),
        Event::FileOk(choice) => format!("ok {}", choice.paths.join("|")),
        _ => return 0,
    };
    HEARD.with(|h| h.borrow_mut().push(said));
    if matches!(event, Event::TypeChange) && FOLLOWS.get() {
        let ext = if state(ctx, dialog).unwrap().filter_index == 2 { "lodx" } else { "lodt" };
        extension::set_default(ctx, dialog, ext);
    }
    // Overwriting is accepted (FDEOR_ACCEPT).
    matches!(event, Event::Overwrite(_)) as u32
}

/// An item Save As dialog in C:\Dokumenty with the probe's two types.
fn save_as(ctx: &ApiContext, memory: &mut Memory, name: &str, index: u32, default: Option<&str>) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", index);
    set_flags(memory, OFN_EXPLORER | OFN_HIDEREADONLY | OFN_OVERWRITEPROMPT);
    listen(ctx, OFN, hear, 7);
    let mut request = read_request(ctx, memory, OFN, true, true);
    request.filter = vec![("first".into(), "*.lodt".into()), ("second".into(), "*.lodx".into())];
    request.filter_index = index;
    request.default_ext = default.map(str::to_string);
    let dialog = open(ctx, memory, &request, 0).unwrap().0;
    set_file_name(ctx, dialog, name);
    HEARD.take();
    dialog
}

/// The type `index` (from 1) chosen by the user.
fn choose(ctx: &ApiContext, memory: &mut Memory, dialog: u32, index: u32) {
    let types = controls::dialog_item_of(ctx, dialog, TYPE_ID);
    user::send(ctx, memory, types, CB_SETCURSEL, index - 1, 0);
    user::send(ctx, memory, dialog, user::WM_COMMAND,CBN_SELCHANGE << 16 | TYPE_ID, types);
}

#[test]
fn the_name_gets_the_extension_windows_gives_it() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    for ext in ["lodt", "lodx", "txt"] {
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\Software\\Classes\\.{ext}"), "", b"lo2953");
    }
    let mut rounds = 0;
    let mut lines = KEPT.lines().filter(|l| !l.starts_with('#')).peekable();
    while let Some(line) = lines.next() {
        let name = line.split('"').nth(1).unwrap();
        let after = |what: &str| line.split_once(what).map(|(_, rest)| rest.split([' ', ',']).next().unwrap());
        let default = after("default extension ").filter(|ext| *ext != "none");
        let index = after("\" type ").unwrap().parse().unwrap();
        FOLLOWS.set(line.ends_with("follows"));
        let dialog = save_as(&ctx, &mut memory, name, index, default);
        if FOLLOWS.get() {
            // (The first OnTypeChange, as the dialog came up.)
            extension::set_default(&ctx, dialog, "lodt");
        }
        if let Some(told) = lines.next_if(|l| l.contains("OnTypeChange")) {
            choose(&ctx, &mut memory, dialog, 2);
            assert_eq!(HEARD.take(), [format!("type {}", told.split('"').nth(1).unwrap())], "{line}");
        }
        accept(&ctx, &mut memory, dialog);
        let result = lines.next().unwrap().rsplit('\\').next().unwrap();
        assert_eq!(HEARD.take(), [format!("ok C:\\Dokumenty\\{result}")], "{line}");
        finish(&ctx, dialog);
        rounds += 1;
    }
    FOLLOWS.set(false);
    assert_eq!(rounds, 14);
}

/// A name with a dot that is no extension: the type's is added, so the
/// file opens in its program.
#[test]
fn a_date_or_a_version_in_a_name_is_no_extension() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    for name in ["letter 30.12.2026", "Report v1.2"] {
        let dialog = save_as(&ctx, &mut memory, name, 1, Some("lodt"));
        accept(&ctx, &mut memory, dialog);
        assert_eq!(HEARD.take(), [format!("ok C:\\Dokumenty\\{name}.lodt")]);
        finish(&ctx, dialog);
    }
}

/// Group open: whatever the file is held with, OnOverwrite and no
/// OnShareViolation.
#[test]
fn saving_over_a_file_the_program_holds_open_only_asks_to_replace_it() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let path = "C:\\Dokumenty\\Żaba.txt";
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\Classes\\.txt", "", b"lo2953");
    let host = host_folder(&ctx, path).unwrap().to_string_lossy().into_owned();
    let owner = (0x7_2953, 0x48);
    for share in [0, crate::win32::shares::FILE_SHARE_READ] {
        crate::win32::shares::with(|s| s.open(&host, owner, share, 0)).unwrap();
        let dialog = save_as(&ctx, &mut memory, "Żaba.txt", 1, Some("lodt"));
        accept(&ctx, &mut memory, dialog);
        assert_eq!(HEARD.take(), [format!("overwrite {path}"), format!("ok {path}")], "share {share}");
        finish(&ctx, dialog);
        crate::win32::shares::with(|s| s.release(owner.0, None));
    }
}
