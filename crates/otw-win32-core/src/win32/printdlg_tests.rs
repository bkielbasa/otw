//! PrintDlg and PrintDlgEx against what Windows' answered (#2643), for a
//! 32-bit program and a 64-bit one with all it has above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::controls;
use crate::win32::finddlg::item;
use crate::win32::printdlg_testing::{call, case, context, kept, kept_controls, keys, owner, Memory, METHODS, OWNER_PROC};
use crate::win32::printdlg_ui::{pages_text, parse_pages, set_text, CLIENT, CMB4, EX, OLD, PSH_HELP};
use std::cell::RefCell;
use std::rc::Rc;

const PD: u64 = 0x1_0000;
const RANGES: u64 = 0x2_0000;
const OBJECT: u64 = 0x3_0000;
const WIDTHS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

/// What the user (the test's hook) does to a dialog that is up.
type Act = fn(&ApiContext, &mut Memory, u32);

fn press(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32) {
    user::send(ctx, m, dialog, 0x111, id, item(ctx, dialog, id));
}

fn type_in(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32, text: &str) {
    set_text(ctx, dialog, id, text);
    user::send(ctx, m, dialog, 0x111, 0x300 << 16 | id, item(ctx, dialog, id));
}

fn check(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32, on: bool) {
    user::send(ctx, m, item(ctx, dialog, id), 0xF1, u32::from(on), 0);
}

fn state_of(ctx: &ApiContext, dialog: u32, id: u32) -> (bool, bool) {
    ctx.shared.borrow().gui.window(item(ctx, dialog, id)).map_or((false, false), |w| (w.visible, !w.disabled))
}

/// The probe's PRINTDLG: pages 2 to 3 of 1 to 9, one copy, a hook.
fn print_dlg_at(ctx: &ApiContext, m: &mut Memory, flags: u32) -> View {
    let x64 = m.ptr_size() == 8;
    let owner = owner(ctx, m);
    let view = View::new_at(m, &PRINTDLG, m.at(PD));
    for (index, value) in [(0, if x64 { 120 } else { 66 }), (1, owner), (5, flags), (6, 2), (7, 3), (8, 1), (9, 9), (10, 1)] {
        view.set(m, index, value);
    }
    let (at, hook) = (m.at(PD) + if x64 { 72 } else { 42 }, m.hook());
    m.put_ptr(at, hook);
    view
}

/// A DEVMODE as the probe gives: landscape, three copies.
fn give_devmode(ctx: &ApiContext, m: &mut Memory, wide: bool) -> u32 {
    let (mode, _) = give_blocks(ctx, m, (0, 0), wide, Page { landscape: true, ..Page::default() }, false).unwrap();
    let fields = u64::from(block(ctx, mode).0) + if wide { 64 } else { 32 };
    m.write_bytes_at(fields + 22, &3u16.to_le_bytes());
    mode
}

fn out(m: &mut Memory, view: &View) -> String {
    let [flags, from, to, min, max, copies] = [5, 6, 7, 8, 9, 10].map(|index| view.get32(m, index));
    format!("flags={flags:x} from={from} to={to} min={min} max={max} copies={copies}")
}

/// What is compared of a DEVMODE: orientation and copies. (The probe's
/// printer collates by default, OTW's does not say.)
fn devmode(ctx: &ApiContext, m: &mut Memory, handle: u32, wide: bool) -> String {
    let (data, size) = block(ctx, handle);
    assert_eq!(size, if wide { 220 } else { 156 });
    let (page, copies) = page_of(ctx, m, handle, wide);
    assert!(data != 0);
    format!("size={size} orient={} copies={}", if page.landscape { 2 } else { 1 }, copies.unwrap_or(1))
}

fn kept_devmode(name: &str) -> String {
    let line = kept(name, "out devmode: ");
    let field = |key: &str| line.split(' ').find(|word| word.starts_with(key)).unwrap();
    format!("{} {} {}", field("size="), field("orient="), field("copies="))
}

/// A DEVNAMES' strings: the driver, the device, the port.
fn names(ctx: &ApiContext, m: &mut Memory, handle: u32, wide: bool) -> Vec<String> {
    let data = u64::from(block(ctx, handle).0);
    assert_eq!(m.read_u16_at(data + 6), Some(1), "wDefault");
    (0..3)
        .map(|index| {
            let at = u64::from(m.read_u16_at(data + index * 2).unwrap());
            m.text(data + at * if wide { 2 } else { 1 }, wide)
        })
        .collect()
}

/// The strings of a DEVNAMES are where Windows puts them.
#[test]
fn devnames_begins_as_windows_does() {
    let at = |bytes: &[u8], index: usize| u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
    for (wide, name) in [(true, "pd-default"), (false, "pd-default-a")] {
        let bytes = devnames(wide, false);
        assert!(kept(name, "out devnames: ").contains(&format!(" driver@{} device@{} ", at(&bytes, 0), at(&bytes, 1))));
        assert_eq!(at(&bytes, 3), 1);
        assert!(wide || at(&bytes, 2) % 2 == 0);
    }
}

/// PD_RETURNDEFAULT, and all that is refused before a dialog is made.
#[test]
fn print_dlg_answers_without_a_dialog_as_windows_does() {
    for (x64, wide) in WIDTHS {
        let function = if wide { "PrintDlgW" } else { "PrintDlgA" };
        for name in [
            "pd-null", "pd-size-less", "pd-size-more", "pd-default", "pd-default-a", "pd-default-dc", "pd-default-ic", "pd-default-noowner", "pd-default-badowner",
            "pd-default-devmode", "pd-nohook", "pd-outofrange", "pd-minmax",
        ] {
            let ctx = context(x64);
            let mut m = Memory::new(&ctx, x64);
            let flags = match name {
                "pd-default-dc" => PD_RETURNDEFAULT | PD_RETURNDC,
                "pd-default-ic" => PD_RETURNDEFAULT | PD_RETURNIC,
                "pd-nohook" => PD_ENABLEPRINTHOOK,
                "pd-outofrange" => PD_PAGENUMS,
                "pd-minmax" => 0,
                _ => PD_RETURNDEFAULT,
            };
            let view = print_dlg_at(&ctx, &mut m, flags);
            let size = view.get32(&mut m, 0);
            match name {
                "pd-size-less" => view.set(&mut m, 0, size - 1),
                "pd-size-more" => view.set(&mut m, 0, size + 1),
                "pd-default-noowner" => view.set(&mut m, 1, 0),
                "pd-default-badowner" => view.set(&mut m, 1, 0xDEAD),
                "pd-default-devmode" => {
                    let mode = give_devmode(&ctx, &mut m, wide);
                    view.set(&mut m, 2, mode);
                }
                "pd-nohook" => {
                    let at = m.at(PD) + if x64 { 72 } else { 42 };
                    m.put_ptr(at, 0);
                }
                "pd-outofrange" => view.set(&mut m, 7, 12),
                "pd-minmax" => view.set(&mut m, 8, 10),
                _ => {}
            }
            let at = if name == "pd-null" { 0 } else { m.at(PD) };
            let (answer, error) = call(&ctx, &mut m, function, at);
            assert_eq!(format!("{answer} error={error:x}"), kept(name, "answer "), "{name} x64={x64} wide={wide}");
            if case(name).iter().any(|line| line.starts_with("out: ")) {
                assert_eq!(out(&mut m, &view), kept(name, "out: "), "{name}");
            }
            if answer == 1 {
                let mode = view.get32(&mut m, 2);
                assert_eq!(devmode(&ctx, &mut m, mode, wide), kept_devmode(if wide { "pd-default" } else { "pd-default-a" }));
                let given = view.get32(&mut m, 3);
                assert_eq!(names(&ctx, &mut m, given, wide), ["winspool", printer::NAME, printer::PORT]);
                let dc = view.get32(&mut m, 4);
                assert_eq!(dc != 0, case(name).iter().any(|line| line.starts_with("dc: ")), "{name}");
                assert_eq!(ctx.shared.borrow().gdi.printers.contains_key(&dc), dc != 0);
            }
            m.low_halves_untouched();
        }
    }
}

/// The dialog's controls are at Windows' places with its ids; OTW's own
/// are the icon and the spinner it does without, a wider copies field in
/// their place, a wider Collate and Help where Windows shows it.
#[test]
fn the_controls_are_where_windows_has_them() {
    let ctx = context(false);
    let mut m = Memory::new(&ctx, false);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (heard, inner) = (seen.clone(), ctx.clone());
    m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
        if m.is_hook(func) && args[1] == 0x110 {
            let dialog = args[0] as u32;
            assert_eq!(args[2] as u32, item(&inner, dialog, CMB4), "initdialog w=473");
            for control in kept_controls("old-cancel") {
                let shared = inner.shared.borrow();
                let found = shared.gui.window(item(&inner, dialog, control.id)).map(|w| (w.class.to_ascii_lowercase(), (w.x, w.y, w.width)));
                heard.borrow_mut().push((control, found));
            }
        }
        0
    }));
    let _view = print_dlg_at(&ctx, &mut m, PD_ENABLEPRINTHOOK);
    assert_eq!(kept("old-cancel", "hook: "), "initdialog w=473 custdata=42");
    keys(&ctx, "\x1b");
    let at = m.at(PD);
    assert_eq!(call(&ctx, &mut m, "PrintDlgW", at), (0, 0));
    assert!(kept("old-cancel", "dialog: ").starts_with(&format!("client={}x{} ", CLIENT.0, CLIENT.1)));
    let seen = seen.borrow();
    assert_eq!(seen.len(), kept_controls("old-cancel").len());
    for (control, found) in seen.iter() {
        let (x, y, w, _) = control.rect;
        match (control.id, found) {
            (0x43E | 0x270F, None) => {}
            (PSH_HELP | 0x482 | 0x411, Some(_)) => {}
            (_, Some((class, rect))) => assert_eq!((class.as_str(), *rect), (control.class.to_ascii_lowercase().as_str(), (x, y, w)), "{:x}", control.id),
            (id, None) => panic!("no control {id:x}"),
        }
    }
}

/// PrintDlg with its hook doing `act` once it is up, then `then` typed.
fn printed(x64: bool, wide: bool, flags: u32, set_up: impl FnOnce(&ApiContext, &mut Memory, &View), act: Act, then: &str) -> (ApiContext, Memory, View, (u32, u32)) {
    let ctx = context(x64);
    let mut m = Memory::new(&ctx, x64);
    let view = print_dlg_at(&ctx, &mut m, flags | PD_ENABLEPRINTHOOK);
    set_up(&ctx, &mut m, &view);
    let inner = ctx.clone();
    m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
        if m.is_hook(func) && args[1] == 0x110 {
            assert_eq!(args[3], m.at(PD), "the PRINTDLG whole");
            act(&inner, m, args[0] as u32);
        }
        0
    }));
    keys(&ctx, then);
    let at = m.at(PD);
    let answer = call(&ctx, &mut m, if wide { "PrintDlgW" } else { "PrintDlgA" }, at);
    m.low_halves_untouched();
    (ctx, m, view, answer)
}

/// What OK writes, case by case as the probe pressed it.
#[test]
fn ok_writes_what_windows_writes() {
    let nothing: Act = |_, _, _| {};
    let pages: Act = |ctx, m, dialog| {
        type_in(ctx, m, dialog, OLD.from, "4");
        type_in(ctx, m, dialog, OLD.to, "6");
        type_in(ctx, m, dialog, OLD.copies, "2");
    };
    let cases: [(&str, u32, Act); 7] = [
        ("old-pages", PD_COLLATE, |ctx, m, dialog| {
            type_in(ctx, m, dialog, OLD.from, "4");
            type_in(ctx, m, dialog, OLD.to, "6");
            type_in(ctx, m, dialog, OLD.copies, "2");
            check(ctx, m, dialog, OLD.collate, false);
        }),
        ("old-range", PD_PAGENUMS | PD_COLLATE | PD_NOSELECTION, |ctx, m, dialog| type_in(ctx, m, dialog, OLD.copies, "3")),
        ("old-flags", PD_NOPAGENUMS | PD_NOSELECTION | PD_HIDEPRINTTOFILE | PD_SHOWHELP, |ctx, _, dialog| {
            assert_eq!(state_of(ctx, dialog, OLD.pages), (true, false));
            assert_eq!(state_of(ctx, dialog, OLD.selection), (true, false));
            assert!(!state_of(ctx, dialog, OLD.file).0);
            assert!(state_of(ctx, dialog, PSH_HELP).0);
        }),
        ("old-selection", PD_SELECTION | PD_PRINTTOFILE | PD_COLLATE, |ctx, _, dialog| {
            assert_eq!(state_of(ctx, dialog, OLD.pages), (true, false), "one page");
            assert!(!state_of(ctx, dialog, OLD.collate).0);
        }),
        ("old-devmodecopies", PD_USEDEVMODECOPIESANDCOLLATE | PD_COLLATE, nothing),
        ("old-dc", PD_RETURNDC, nothing),
        ("old-devmode", 0, nothing),
    ];
    for (x64, wide) in WIDTHS {
        for (name, flags, act) in cases {
            let set_up = |ctx: &ApiContext, m: &mut Memory, view: &View| match name {
                "old-selection" => [6, 7, 9].into_iter().for_each(|index| view.set(m, index, 1)),
                "old-devmodecopies" => view.set(m, 10, 3),
                "old-devmode" => {
                    let mode = give_devmode(ctx, m, wide);
                    view.set(m, 2, mode);
                }
                _ => {}
            };
            let (ctx, mut m, view, (answer, error)) = printed(x64, wide, flags, set_up, act, "\n");
            assert_eq!(format!("{answer} error={error:x}"), kept(name, "answer "), "{name} x64={x64} wide={wide}");
            assert_eq!(out(&mut m, &view), kept(name, "out: "), "{name} x64={x64} wide={wide}");
            let mode = view.get32(&mut m, 2);
            let windows = kept_devmode(name).replace("size=220", if wide { "size=220" } else { "size=156" });
            assert_eq!(devmode(&ctx, &mut m, mode, wide), windows, "{name}");
            let given = view.get32(&mut m, 3);
            assert_eq!(names(&ctx, &mut m, given, wide)[2], if name == "old-selection" { "FILE:" } else { printer::PORT });
            assert_eq!(view.get32(&mut m, 4) != 0, name == "old-dc");
        }
        // The ANSI one's own case.
        let (_, mut m, view, _) = printed(x64, false, 0, |_, _, _| {}, pages, "\n");
        assert_eq!(out(&mut m, &view), kept("old-a", "out: "));
    }
}

/// Cancelled: FALSE, no error, nothing written.
#[test]
fn cancel_writes_nothing() {
    for (x64, wide) in WIDTHS {
        let (_, mut m, view, answer) = printed(x64, wide, PD_RETURNDC, |_, _, _| {}, |ctx, m, dialog| type_in(ctx, m, dialog, OLD.copies, "7"), "\x1b");
        assert_eq!(answer, (0, 0));
        assert_eq!(out(&mut m, &view), "flags=1100 from=2 to=3 min=1 max=9 copies=1");
        assert_eq!([2, 3, 4].map(|index| view.get32(&mut m, index)), [0; 3]);
    }
}

/// Pages that are not there and no copies are said, and the dialog stays:
/// Enter closes the message, Escape then the dialog.
#[test]
fn wrong_pages_and_no_copies_keep_the_dialog_up() {
    let acts: [Act; 4] = [
        |ctx, m, dialog| type_in(ctx, m, dialog, OLD.to, "12"),
        |ctx, m, dialog| type_in(ctx, m, dialog, OLD.from, "5"),
        |ctx, m, dialog| type_in(ctx, m, dialog, OLD.from, "x"),
        |ctx, m, dialog| type_in(ctx, m, dialog, OLD.copies, "0"),
    ];
    for act in acts {
        assert_eq!(printed(true, true, 0, |_, _, _| {}, act, "\n\n\x1b").3, (0, 0));
    }
}

/// Copies are collated only when there are more than one.
#[test]
fn collate_is_for_more_copies_than_one() {
    printed(
        false,
        true,
        0,
        |_, _, _| {},
        |ctx, m, dialog| {
            assert_eq!(state_of(ctx, dialog, OLD.collate), (true, false));
            type_in(ctx, m, dialog, OLD.copies, "2");
            assert_eq!(state_of(ctx, dialog, OLD.collate), (true, true));
        },
        "\x1b",
    );
}

/// With no one to ask (no screen, no script) the dialog is as if
/// cancelled, and nothing is left of it.
#[test]
fn nobody_to_ask_is_cancel() {
    let ctx = context(true);
    let mut m = Memory::new(&ctx, true);
    let view = print_dlg_at(&ctx, &mut m, 0);
    let windows = ctx.shared.borrow().gui.windows.len();
    let at = m.at(PD);
    assert_eq!(call(&ctx, &mut m, "PrintDlgW", at), (0, 0));
    assert_eq!(view.get32(&mut m, 2), 0);
    assert_eq!(ctx.shared.borrow().gui.windows.len(), windows);
}

#[test]
fn pages_are_typed_as_numbers_and_ranges() {
    let all = |text| parse_pages(text, (1, 9), 4);
    assert_eq!(all("2-3"), Some(vec![(2, 3)]));
    assert_eq!(all(" 1, 4 - 6 ;9,"), Some(vec![(1, 1), (4, 6), (9, 9)]));
    for wrong in ["", ",", "0", "10", "3-2", "x", "2-", "-2", "1,2,3,4,5"] {
        assert_eq!(all(wrong), None, "{wrong:?}");
    }
    assert_eq!(pages_text(&[(1, 1), (4, 6)]), "1, 4-6");
}

// ── PrintDlgEx ───────────────────────────────────────────────────────────

/// The probe's PRINTDLGEX: pages 2 to 3, room for two ranges.
fn print_dlg_ex_at(ctx: &ApiContext, m: &mut Memory, flags: u32) -> View {
    let x64 = m.ptr_size() == 8;
    let owner = owner(ctx, m);
    let view = View::new_at(m, &PRINTDLGEX, m.at(PD));
    for (index, value) in [(0, if x64 { 136 } else { 84 }), (1, owner), (5, flags), (8, 1), (9, 2), (11, 1), (12, 9), (13, 1), (19, START_PAGE_GENERAL)] {
        view.set(m, index, value);
    }
    let ranges = m.at(RANGES);
    view.set_wide(m, 10, ranges);
    m.write_bytes_at(ranges, &[2u32.to_le_bytes(), 3u32.to_le_bytes()].concat());
    view
}

fn ex_out(m: &mut Memory, view: &View) -> String {
    let [action, flags, flags2, excl, copies, count] = [20, 5, 6, 7, 13, 8].map(|index| view.get32(m, index));
    let ranges = m.at(RANGES);
    let [a, b, c, d] = [0, 4, 8, 12].map(|at| m.read_u32_at(ranges + at).unwrap());
    format!("action={action} flags={flags:x} flags2={flags2:x} excl={excl:x} copies={copies} ranges={count} {a}-{b} {c}-{d}")
}

#[test]
fn print_dlg_ex_answers_without_a_dialog_as_windows_does() {
    for (x64, wide) in WIDTHS {
        let function = if wide { "PrintDlgExW" } else { "PrintDlgExA" };
        for name in ["ex-size-less", "ex-default", "ex-default-noowner", "ex-default-badowner", "ex-default-a"] {
            let ctx = context(x64);
            let mut m = Memory::new(&ctx, x64);
            let view = print_dlg_ex_at(&ctx, &mut m, PD_RETURNDEFAULT);
            // (The probe's action before the call; only the W function
            // minds.)
            let wide = match name {
                "ex-default" => true,
                "ex-default-a" => false,
                _ => wide,
            };
            let function = if name.starts_with("ex-default") && !name.ends_with("owner") { if wide { "PrintDlgExW" } else { "PrintDlgExA" } } else { function };
            view.set(&mut m, 20, 0x77);
            match name {
                "ex-size-less" => {
                    let size = view.get32(&mut m, 0);
                    view.set(&mut m, 0, size - 1);
                }
                "ex-default-noowner" => view.set(&mut m, 1, 0),
                "ex-default-badowner" => view.set(&mut m, 1, 0xDEAD),
                _ => {}
            }
            let at = m.at(PD);
            let (answer, error) = call(&ctx, &mut m, function, at);
            assert_eq!(format!("{answer:08x} error={error:x}"), kept(name, "answer "), "{name} x64={x64} wide={wide}");
            if answer == 0 {
                assert_eq!(ex_out(&mut m, &view), kept(name, "out: "));
                let (mode, given) = (view.get32(&mut m, 2), view.get32(&mut m, 3));
                assert_eq!(devmode(&ctx, &mut m, mode, wide), kept_devmode(name));
                assert_eq!(names(&ctx, &mut m, given, wide)[1], printer::NAME);
            }
            m.low_halves_untouched();
        }
    }
}

/// As documented: page ranges with nowhere to put them, a start page that
/// is not there, defaults asked for with a DEVMODE given; and no
/// structure at all.
#[test]
fn print_dlg_ex_refuses_what_its_documentation_says() {
    let ctx = context(true);
    let mut m = Memory::new(&ctx, true);
    assert_eq!(call(&ctx, &mut m, "PrintDlgExW", 0).0, E_INVALIDARG);
    for (flags, index, value) in [(0, 9, 0), (0, 10, 0), (0, 8, 3), (0, 19, 0), (PD_RETURNDEFAULT, 2, 0x1234)] {
        let view = print_dlg_ex_at(&ctx, &mut m, flags);
        view.set_wide(&mut m, index, value);
        let at = m.at(PD);
        assert_eq!(call(&ctx, &mut m, "PrintDlgExW", at).0, E_INVALIDARG, "{index}");
        view.set(&mut m, 2, 0);
    }
}

/// An object with an IPrintDialogCallback at OBJECT, which does `act` as
/// the dialog's page is ready; then `then` is typed.
fn printed_ex(x64: bool, wide: bool, flags: u32, act: Act, then: &str) -> (ApiContext, Memory, View, Vec<u64>) {
    let ctx = context(x64);
    let mut m = Memory::new(&ctx, x64);
    let view = print_dlg_ex_at(&ctx, &mut m, flags);
    let (object, size) = (m.at(OBJECT), u64::from(m.ptr_size()));
    let vtable = object + 0x100;
    m.put_ptr(object, vtable);
    for slot in 0..6 {
        m.put_ptr(vtable + slot * size, METHODS + slot * 16);
    }
    view.set_wide(&mut m, 16, object);
    let called = Rc::new(RefCell::new(Vec::new()));
    let (calls, inner) = (called.clone(), ctx.clone());
    m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
        if func < METHODS || func == u64::from(OWNER_PROC) || m.is_hook(func) {
            return 0;
        }
        let slot = (func - METHODS) / 16;
        assert_eq!(args[0], m.at(OBJECT), "this");
        match slot {
            0 => {
                let iid = m.read_bytes_at(args[1], 16).unwrap();
                assert_eq!(iid[..8], [0xC3, 0xA2, 0x52, 0x58, 0x30, 0x65, 0xD1, 0x11]);
                let object = m.at(OBJECT);
                m.put_ptr(args[2], object);
            }
            // HandleMessage: not taken (S_FALSE), but the first
            // Cancel when the object is so told.
            5 => {
                let takes = m.at(OBJECT) + 0x80;
                if args[2] != 0x111 || args[3] != 2 || m.read_u32_at(takes) != Some(1) {
                    return 1;
                }
                m.write_u32_at(takes, 0).unwrap();
                m.write_u32_at(args[5], 1).unwrap();
            }
            3 => {
                let dialog = inner.shared.borrow().gui.windows.iter().map(|w| w.hwnd).find(|&hwnd| item(&inner, hwnd, CMB4) != 0).unwrap();
                act(&inner, m, dialog);
            }
            _ => {}
        }
        calls.borrow_mut().push(slot);
        0
    }));
    keys(&ctx, then);
    let at = m.at(PD);
    assert_eq!(call(&ctx, &mut m, if wide { "PrintDlgExW" } else { "PrintDlgExA" }, at), (S_OK, 0));
    m.low_halves_untouched();
    let called = called.borrow().clone();
    (ctx, m, view, called)
}

/// Print: PD_RESULT_PRINT, the ranges, the copies, the blocks and the DC;
/// the callback asked for, told the page is ready, let go.
#[test]
fn print_dlg_ex_gives_ranges_and_says_print() {
    for (x64, wide) in WIDTHS {
        let act: Act = |ctx, m, dialog| {
            type_in(ctx, m, dialog, EX.from, "1, 4-6");
            type_in(ctx, m, dialog, EX.copies, "2");
        };
        let (ctx, mut m, view, called) = printed_ex(x64, wide, PD_RETURNDC, act, "\n");
        assert_eq!(ex_out(&mut m, &view), "action=1 flags=102 flags2=0 excl=0 copies=2 ranges=2 1-1 4-6");
        let [mode, given, dc] = [2, 3, 4].map(|index| view.get32(&mut m, index));
        assert_eq!(devmode(&ctx, &mut m, mode, wide), format!("size={} orient=1 copies=1", if wide { 220 } else { 156 }));
        assert_eq!(names(&ctx, &mut m, given, wide), ["winspool", printer::NAME, printer::PORT]);
        assert!(ctx.shared.borrow().gdi.printers.contains_key(&dc));
        assert_eq!(called, [0, 3, 2], "QueryInterface, InitDone, Release");
    }
}

/// Cancelled: S_OK, action 0, nothing else written.
#[test]
fn a_cancelled_print_dlg_ex_is_s_ok_and_no_print() {
    for (x64, wide) in WIDTHS {
        let (_, mut m, view, called) = printed_ex(x64, wide, 0, |ctx, m, dialog| type_in(ctx, m, dialog, EX.copies, "5"), "\x1b");
        assert_eq!(ex_out(&mut m, &view), kept("ex-flagsnone-a", "out: "));
        assert_eq!([2, 3, 4].map(|index| view.get32(&mut m, index)), [0; 3]);
        assert_eq!(called, [0, 3, 2]);
    }
}

/// The current page, and more ranges than the program has room for.
#[test]
fn the_current_page_and_too_many_ranges() {
    let act: Act = |ctx, m, dialog| {
        check(ctx, m, dialog, EX.all, false);
        check(ctx, m, dialog, EX.current, true);
        controls::edit_set_text(ctx, item(ctx, dialog, EX.from), "1,2,3".encode_utf16().collect());
    };
    let (_, mut m, view, _) = printed_ex(true, true, 0, act, "\n");
    assert!(ex_out(&mut m, &view).starts_with("action=1 flags=400000 "));
    let act: Act = |ctx, m, dialog| type_in(ctx, m, dialog, EX.from, "1,2,3");
    let (_, mut m, view, _) = printed_ex(true, true, PD_NOCURRENTPAGE | PD_NOSELECTION, act, "\n\n\x1b");
    assert!(ex_out(&mut m, &view).starts_with("action=0 "));
}

/// A message its callback takes (S_OK) goes no further.
#[test]
fn a_callback_can_take_a_message() {
    for (x64, wide) in WIDTHS {
        let act: Act = |_, m, _| {
            let takes = m.at(OBJECT) + 0x80;
            m.write_u32_at(takes, 1).unwrap();
        };
        // The first Escape is the callback's: the dialog is still there
        // for Enter, which prints.
        let (_, mut m, view, called) = printed_ex(x64, wide, 0, act, "\x1b\n");
        assert_eq!(called, [0, 3, 5, 2]);
        assert_eq!(view.get32(&mut m, 20), PD_RESULT_PRINT);
    }
}
