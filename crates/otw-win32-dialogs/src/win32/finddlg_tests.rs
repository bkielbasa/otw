//! Find and Replace against what Windows' did (#2643), for a 32-bit
//! program and a 64-bit one with all it has above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::printdlg::testing::{call, case, context, kept, kept_controls, owner, Memory, OWNER_PROC};
use std::cell::RefCell;
use std::rc::Rc;

const FR: u64 = 0x1_0000;
const WHAT: u64 = 0x2_0000;
const WITH: u64 = 0x3_0000;
const CUSTOM: u64 = 42;

struct Find {
    ctx: ApiContext,
    m: Memory,
    owner: u32,
    view: View,
    replace: bool,
    wide: bool,
    /// What the owner was told, in the probe's words.
    told: Rc<RefCell<Vec<String>>>,
}

impl Find {
    /// The probe's FINDREPLACE: "abc" to be looked for, "xyz" instead,
    /// buffers of 32 characters.
    fn new(x64: bool, wide: bool, replace: bool, flags: u32) -> Find {
        let ctx = context(x64);
        let mut m = Memory::new(&ctx, x64);
        let owner = owner(&ctx, &mut m);
        let view = View::new_at(&m, &FINDREPLACE, m.at(FR));
        view.set(&mut m, 0, if x64 { 80 } else { 40 });
        view.set(&mut m, 1, owner);
        view.set(&mut m, 3, flags);
        let (what, with, hook) = (m.at(WHAT), m.at(WITH), m.hook());
        view.set_wide(&mut m, 4, what);
        view.set_wide(&mut m, 5, with);
        view.set(&mut m, 6, 32);
        view.set(&mut m, 7, 32);
        view.set_wide(&mut m, 8, CUSTOM);
        view.set_wide(&mut m, 9, hook);
        m.put_text(what, "abc", wide);
        m.put_text(with, "xyz", wide);
        let told = Rc::new(RefCell::new(Vec::new()));
        let (find, help) = (user::register_message(&ctx, FINDMSGSTRING), user::register_message(&ctx, HELPMSGSTRING));
        let said = told.clone();
        m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
            if func == u64::from(OWNER_PROC) && args[1] == u64::from(find) {
                assert_eq!(args[3], m.at(FR), "the FINDREPLACE whole");
                let flags = View::new_at(m, &FINDREPLACE, args[3]).get32(m, 3);
                let (what, with) = (m.text(m.at(WHAT), wide), m.text(m.at(WITH), wide));
                said.borrow_mut().push(format!("findmsgstring w={} flags={flags:x} find=[{what}] with=[{with}]", args[2]));
            } else if func == u64::from(OWNER_PROC) && args[1] == u64::from(help) {
                assert_eq!(args[3], m.at(FR));
                said.borrow_mut().push("helpmsgstring".into());
            }
            0
        }));
        Find { ctx, m, owner, view, replace, wide, told }
    }

    fn open(&mut self) -> (u32, u32) {
        let name = format!("{}{}", if self.replace { "ReplaceText" } else { "FindText" }, if self.wide { 'W' } else { 'A' });
        let at = self.m.at(FR);
        call(&self.ctx, &mut self.m, &name, at)
    }

    fn press(&mut self, dialog: u32, id: u32) {
        let button = item(&self.ctx, dialog, id);
        user::send(&self.ctx, &mut self.m, dialog, WM_COMMAND, id, button);
    }

    fn type_in(&mut self, dialog: u32, id: u32, text: &str) {
        let edit = item(&self.ctx, dialog, id);
        controls::edit_set_text(&self.ctx, edit, text.encode_utf16().collect());
        user::send(&self.ctx, &mut self.m, dialog, WM_COMMAND, EN_CHANGE << 16 | id, edit);
    }

    fn check(&mut self, dialog: u32, id: u32, on: bool) {
        user::send(&self.ctx, &mut self.m, item(&self.ctx, dialog, id), BM_SETCHECK, u32::from(on), 0);
    }

    fn enabled(&self, dialog: u32, id: u32) -> bool {
        self.ctx.shared.borrow().gui.window(item(&self.ctx, dialog, id)).is_some_and(|w| !w.disabled)
    }

    fn shown(&self, window: u32) -> bool {
        self.ctx.shared.borrow().gui.window(window).is_some_and(|w| w.visible)
    }

    /// The dialog gone and all it told as Windows' did in `name`.
    fn ended_as(&mut self, dialog: u32, name: &str) {
        let windows: Vec<&str> = case(name).into_iter().filter_map(|line| line.strip_prefix("told: ")).collect();
        assert_eq!(*self.told.borrow(), windows, "{name}");
        let after = format!("window={} flags={:x}", u32::from(user::is_window(&self.ctx, dialog)), self.view.get32(&mut self.m, 3));
        assert_eq!(after, kept(name, "after: "), "{name}");
        self.m.low_halves_untouched();
    }
}

const WIDTHS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

/// What Windows refuses, and with which error.
#[test]
fn a_wrong_findreplace_gives_windows_errors() {
    for (x64, wide) in WIDTHS {
        for (name, replace) in [
            ("fr-null", false),
            ("fr-size-less", false),
            ("fr-size-more", false),
            ("fr-noowner", false),
            ("fr-badowner", false),
            ("fr-nowhat", false),
            ("fr-whatlen", false),
            ("fr-nowith-find", false),
            ("fr-nowith-replace", true),
            ("fr-withlen-replace", true),
            ("fr-nohook", false),
        ] {
            let mut f = Find::new(x64, wide, replace, if name == "fr-nohook" { FR_ENABLEHOOK } else { 0 });
            let size = f.view.get32(&mut f.m, 0);
            match name {
                "fr-size-less" => f.view.set(&mut f.m, 0, size - 1),
                "fr-size-more" => f.view.set(&mut f.m, 0, size + 1),
                "fr-noowner" => f.view.set(&mut f.m, 1, 0),
                "fr-badowner" => f.view.set(&mut f.m, 1, 0xDEAD),
                "fr-nowhat" => f.view.set_wide(&mut f.m, 4, 0),
                "fr-whatlen" => f.view.set(&mut f.m, 6, 0),
                "fr-nowith-find" | "fr-nowith-replace" => f.view.set_wide(&mut f.m, 5, 0),
                "fr-withlen-replace" => f.view.set(&mut f.m, 7, 0),
                "fr-nohook" => f.view.set_wide(&mut f.m, 9, 0),
                _ => {}
            }
            let (window, error) = if name == "fr-null" { call(&f.ctx, &mut f.m, "FindTextW", 0) } else { f.open() };
            let answer = format!("{} error={error:x}", if window == 0 { "null" } else { "window" });
            assert_eq!(answer, kept(name, "answer "), "{name} x64={x64} wide={wide}");
        }
    }
}

/// The dialogs' controls have Windows' ids, classes and places. (A third
/// check box, 412, Windows never showed: OTW has none.)
#[test]
fn the_controls_are_where_windows_has_them() {
    for (name, client, table) in [("find-cancel", FIND_CLIENT, &FIND[..]), ("replace-cancel", REPLACE_CLIENT, &REPLACE[..])] {
        assert!(kept(name, "dialog: ").starts_with(&format!("client={}x{} ", client.0, client.1)));
        let windows: Vec<_> = kept_controls(name).into_iter().filter(|c| c.id != 0x412).map(|c| (c.id, c.class, c.rect)).collect();
        let ours: Vec<_> = table.iter().map(|c| (c.0, c.1, c.4)).collect();
        assert_eq!(ours, windows, "{name}");
    }
}

/// Find Next with a text, a whole word and a direction, then Cancel.
#[test]
fn find_next_tells_the_owner_and_cancel_ends_it() {
    for (x64, wide) in WIDTHS {
        let mut f = Find::new(x64, wide, false, FR_DOWN);
        let dialog = f.open().0;
        assert!(f.shown(dialog) && !f.ctx.shared.borrow().gui.window(f.owner).unwrap().disabled);
        f.type_in(dialog, EDT1, "");
        assert!(!f.enabled(dialog, 1), "nothing to look for");
        f.type_in(dialog, EDT1, "needle");
        assert!(f.enabled(dialog, 1));
        f.press(dialog, 1);
        for (id, on) in [(CHX1, true), (CHX2, true), (RAD1, true), (RAD2, false)] {
            f.check(dialog, id, on);
        }
        f.press(dialog, 1);
        f.press(dialog, 2);
        f.ended_as(dialog, "find-next");
    }
}

/// Cancel gives back nothing typed or checked since, and clears the
/// action the program left in Flags.
#[test]
fn cancel_gives_the_program_nothing_new() {
    for (x64, wide) in WIDTHS {
        let mut f = Find::new(x64, wide, false, FR_DOWN);
        let dialog = f.open().0;
        f.type_in(dialog, EDT1, "needle");
        f.check(dialog, CHX2, true);
        // The close box is Cancel.
        user::send(&f.ctx, &mut f.m, dialog, 0x10, 0, 0);
        if user::is_window(&f.ctx, dialog) {
            f.press(dialog, 2);
        }
        f.ended_as(dialog, "find-typed-cancel");

        let mut f = Find::new(x64, wide, false, FR_DOWN | FR_FINDNEXT | FR_REPLACE | FR_REPLACEALL | FR_DIALOGTERM);
        let dialog = f.open().0;
        f.press(dialog, 2);
        f.ended_as(dialog, "find-terms");
    }
}

/// Choices the program takes away are off or hidden, and their flags stay.
#[test]
fn choices_can_be_taken_away() {
    let mut f = Find::new(true, true, false, 0x1C86);
    let dialog = f.open().0;
    for id in [CHX1, CHX2, RAD1, RAD2] {
        assert!(!f.enabled(dialog, id) && f.shown(item(&f.ctx, dialog, id)), "{id:x}");
    }
    assert!(f.shown(item(&f.ctx, dialog, PSH_HELP)));
    f.press(dialog, 2);
    f.ended_as(dialog, "find-flags");

    let mut f = Find::new(false, true, false, 0x1_C000);
    let dialog = f.open().0;
    for id in [CHX1, CHX2, RAD1, RAD2, GRP1, PSH_HELP] {
        assert!(!f.shown(item(&f.ctx, dialog, id)), "{id:x}");
    }
    f.press(dialog, 2);
    f.ended_as(dialog, "find-hidden");
}

/// Replace, Replace All and Find Next say what to put instead too; Help
/// goes to the owner.
#[test]
fn replace_tells_both_texts() {
    for (x64, wide) in WIDTHS {
        let mut f = Find::new(x64, wide, true, FR_DOWN);
        let dialog = f.open().0;
        f.type_in(dialog, EDT1, "needle");
        f.type_in(dialog, EDT2, "thread");
        for id in [1, PSH1, PSH2] {
            f.press(dialog, id);
        }
        f.check(dialog, CHX2, true);
        f.press(dialog, PSH1);
        f.press(dialog, 2);
        f.ended_as(dialog, "replace-all");

        let mut f = Find::new(x64, wide, true, FR_DOWN | FR_SHOWHELP);
        let dialog = f.open().0;
        f.press(dialog, PSH_HELP);
        f.press(dialog, 2);
        f.ended_as(dialog, "replace-help");
    }
}

/// The hook hears WM_INITDIALOG with the first edit and the FINDREPLACE;
/// answering 0 it leaves the dialog hidden, for itself to show.
#[test]
fn a_hook_that_answers_0_shows_the_dialog_itself() {
    for (x64, wide) in WIDTHS {
        for answer in [0, 1] {
            let mut f = Find::new(x64, wide, false, FR_DOWN | FR_ENABLEHOOK);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let heard = seen.clone();
            f.m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
                if m.is_hook(func) && args[1] == u64::from(user::WM_INITDIALOG) {
                    let custom = View::new_at(m, &FINDREPLACE, args[3]).get(m, 8);
                    heard.borrow_mut().push((args[2] as u32, custom));
                    return answer;
                }
                0
            }));
            let dialog = f.open().0;
            assert!(user::is_window(&f.ctx, dialog));
            assert_eq!(kept("find-hook", "hook: "), "initdialog w=480 custdata=42");
            assert_eq!(*seen.borrow(), [(item(&f.ctx, dialog, EDT1), CUSTOM)]);
            let name = if answer == 0 { "find-hook-quiet" } else { "find-hook" };
            assert_eq!(kept(name, "answer "), format!("window error=0 visible={} flags=101", u32::from(f.shown(dialog))));
        }
    }
}

/// A text as long as the program's buffer takes, with its end.
#[test]
fn a_text_never_passes_its_buffer() {
    for (x64, wide) in WIDTHS {
        let mut f = Find::new(x64, wide, false, FR_DOWN);
        f.view.set(&mut f.m, 6, 5);
        let dialog = f.open().0;
        f.type_in(dialog, EDT1, "abcdefgh");
        f.press(dialog, 1);
        assert_eq!(*f.told.borrow(), ["findmsgstring w=0 flags=9 find=[abcd] with=[xyz]"]);
    }
}
