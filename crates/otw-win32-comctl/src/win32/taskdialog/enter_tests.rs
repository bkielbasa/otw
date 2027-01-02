//! What Enter and Tab do in a task dialog (#3022, #3026), replayed from Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{CALLBACK, DATA, Program, program, result, units};

const MEASURED: &str = include_str!("testdata/entkey3022-windows.txt");

/// The probe's dialog for a case: command links (or ordinary buttons) 101
/// to 103, Cancel, two radio buttons, a verification box and an expander.
fn probes(case: &str) -> Config {
    let default = if case.contains("no-default") {
        0
    } else if case.contains("unknown-default") {
        999
    } else if case.contains("default-cancel") {
        IDCANCEL
    } else {
        102
    };
    Config {
        flags: TDF_ALLOW_DIALOG_CANCELLATION | if case.starts_with("link") { TDF_USE_COMMAND_LINKS } else { 0 },
        common: TDCBF_CANCEL_BUTTON,
        main: units("main"),
        buttons: vec![(101, units("First")), (102, units("Second")), (103, units("Third"))],
        default_button: default,
        radios: vec![(201, units("RadioOne")), (202, units("RadioTwo"))],
        verification: units("Verify"),
        expanded: units("expanded"),
        collapsed_label: units("More"),
        expanded_label: units("Less"),
        callback: CALLBACK,
        data: DATA,
        ..Config::default()
    }
}

/// The control the case puts the focus on with SetFocus before Enter
/// (None: where the dialog opened with it, or moved by Tab).
fn focused(case: &str, task: &Task) -> Option<u32> {
    let button = |id: u32| task.buttons.iter().find(|b| b.0 == id).unwrap().1;
    match &case[case.find('-').unwrap() + 1..] {
        "focus-first" | "disabled-default-first" => Some(button(101)),
        "focus-third" => Some(button(103)),
        "focus-cancel" => Some(button(IDCANCEL)),
        "focus-radio1" => Some(task.radios[0].1),
        "focus-radio2" => Some(task.radios[1].1),
        _ => None,
    }
}

/// How many times the case presses Tab before Enter.
fn tabs_of(case: &str) -> usize {
    case.split_once("-tab").and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

fn press_key(ctx: &ApiContext, p: &mut Program, dialog: u32, vk: u32, shift: bool) {
    ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    // (A 64-bit MSG: hwnd, message, wParam, lParam 8 apart.)
    p.write_bytes(0x5_0000, &[0; 48]).unwrap();
    for (k, value) in [focus, 0x0100, vk, 1].into_iter().enumerate() {
        p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
    }
    controls::is_dialog_message_for(ctx, p, dialog, 0x5_0000);
    ctx.shared.borrow_mut().gui.keys[0x10] = 0;
}

fn press(ctx: &ApiContext, p: &mut Program, dialog: u32, vk: u32) {
    press_key(ctx, p, dialog, vk, false);
}

#[test]
fn enter_presses_in_a_task_dialog_what_it_presses_on_windows() {
    let mut cases = 0;
    let mut tabbed: std::collections::HashMap<&str, &str> = Default::default();
    for line in MEASURED.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.split(' ');
        let (case, what, third) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
        if what == "tabbed:" {
            tabbed.insert(case, third.strip_prefix("focus=").unwrap());
            continue;
        }
        let value: u32 = third.parse().unwrap();
        let (ctx, mut p) = program(8);
        let dialog = open(&ctx, &mut p, probes(case));
        if case.contains("disabled-default") {
            task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 102, 0);
        }
        let default = probes(case).default_button();
        user::set_focus(&ctx, &mut p, start_focus(&ctx, dialog, default));
        let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
        if let Some(control) = focused(case, &task) {
            user::set_focus(&ctx, &mut p, control);
        }
        for _ in 0..tabs_of(case) {
            press(&ctx, &mut p, dialog, 0x09);
        }
        if let Some(&wanted) = tabbed.get(case) {
            let focus = ctx.shared.borrow().gui.focus_hwnd;
            if wanted == "DirectUIHWND" {
                assert!(focus == task.expander || focus == task.verification, "{case}: {focus:#x}");
            } else {
                let title = ctx.shared.borrow().gui.window(focus).unwrap().title.clone();
                assert_eq!(title, wanted, "{case}");
            }
        }
        p.seen.clear();
        press(&ctx, &mut p, dialog, 0x0D);
        let seen: Vec<(u32, u32)> = p.seen.iter().copied().filter(|s| s.0 == TDN_BUTTON_CLICKED || s.0 == TDN_EXPANDO_BUTTON_CLICKED).collect();
        if what == "expando:" {
            assert_eq!((seen.as_slice(), result(&ctx, dialog)), (&[(TDN_EXPANDO_BUTTON_CLICKED, value)][..], None), "{case}");
        } else {
            assert_eq!((seen.as_slice(), result(&ctx, dialog)), (&[(TDN_BUTTON_CLICKED, value)][..], Some(value)), "{case}");
        }
        cases += 1;
    }
    assert_eq!((cases, tabbed.len()), (21, 7));
}

/// #3026: Tab and Shift+Tab walk a task dialog's controls in Windows'
/// order: content, expanded information (when above), the chosen radio
/// button, command links, the expander, the verification box, the row's
/// buttons, the footer, and expanded information in the footer area —
/// as opened, after the expander is pressed and after TDM_NAVIGATE_PAGE.
#[test]
fn tab_and_shift_tab_go_through_a_task_dialog_in_windows_order() {
    let title = |ctx: &ApiContext| -> String {
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        ctx.shared.borrow().gui.window(focus).unwrap().title.clone()
    };
    let walk = |ctx: &ApiContext, p: &mut Program, dialog: u32, steps: usize, shift: bool| -> Vec<String> {
        (0..steps)
            .map(|_| {
                press_key(ctx, p, dialog, 0x09, shift);
                title(ctx)
            })
            .collect()
    };

    // Command links (`entkey3022.c`): from Second, through Third, the
    // expander, the verification box, Cancel, the radio group, First.
    let (ctx, mut p) = program(8);
    let dialog = open(&ctx, &mut p, probes("link"));
    user::set_focus(&ctx, &mut p, start_focus(&ctx, dialog, 102));
    assert_eq!(walk(&ctx, &mut p, dialog, 7, false), ["Third", "More", "Verify", "Cancel", "RadioOne", "First", "Second"]);
    assert_eq!(walk(&ctx, &mut p, dialog, 7, true), ["First", "RadioOne", "Cancel", "Verify", "More", "Third", "Second"]);

    // With the second radio button chosen, Tab reaches that one instead,
    // without telling of another radio click; toggling the expander keeps
    // the order.
    task_proc(&ctx, &mut p, dialog, TDM_CLICK_RADIO_BUTTON, 202, 0);
    p.seen.clear();
    assert_eq!(walk(&ctx, &mut p, dialog, 7, false), ["Third", "More", "Verify", "Cancel", "RadioTwo", "First", "Second"]);
    assert!(p.seen.is_empty(), "{:?}", p.seen);
    press(&ctx, &mut p, dialog, 0x09);
    press(&ctx, &mut p, dialog, 0x09);
    assert_eq!(title(&ctx), "More");
    press(&ctx, &mut p, dialog, 0x0D);
    assert_eq!(title(&ctx), "Less");
    assert_eq!(walk(&ctx, &mut p, dialog, 7, false), ["Verify", "Cancel", "RadioTwo", "First", "Second", "Third", "Less"]);

    // Ordinary buttons (`entkey3022.c` variant 1): the expander and the
    // verification box sit before the row's buttons, after the radios.
    let dialog = open(&ctx, &mut p, probes("button"));
    user::set_focus(&ctx, &mut p, start_focus(&ctx, dialog, 102));
    assert_eq!(walk(&ctx, &mut p, dialog, 7, false), ["Third", "Cancel", "RadioOne", "More", "Verify", "First", "Second"]);
    assert_eq!(walk(&ctx, &mut p, dialog, 7, true), ["First", "Verify", "More", "RadioOne", "Cancel", "Third", "Second"]);

    // TDM_NAVIGATE_PAGE builds the new page in the same order.
    navigate(&ctx, &mut p, dialog, probes("link"));
    assert_eq!(walk(&ctx, &mut p, dialog, 7, false), ["Third", "More", "Verify", "Cancel", "RadioOne", "First", "Second"]);

    // Hyperlinks in content, expanded information and footer: expanded
    // information is after content normally, and after the footer with
    // TDF_EXPAND_FOOTER_AREA.
    for (extra, expected) in [
        (0, ["Less", "Verify", "OK", "<a href=\"foot\">foot</a>", "<a href=\"body\">body</a>", "<a href=\"exp\">exp</a>", "Less"]),
        (TDF_EXPAND_FOOTER_AREA, ["Less", "Verify", "OK", "<a href=\"foot\">foot</a>", "<a href=\"exp\">exp</a>", "<a href=\"body\">body</a>", "Less"]),
    ] {
        let config = Config {
            flags: TDF_ENABLE_HYPERLINKS | TDF_EXPANDED_BY_DEFAULT | extra,
            content: units("<a href=\"body\">body</a>"),
            expanded: units("<a href=\"exp\">exp</a>"),
            footer: units("<a href=\"foot\">foot</a>"),
            verification: units("Verify"),
            collapsed_label: units("More"),
            expanded_label: units("Less"),
            ..Config::default()
        };
        let dialog = open(&ctx, &mut p, config);
        let exp = with_task(&ctx, dialog, |t| t.elements[1]).unwrap();
        let expander = with_task(&ctx, dialog, |t| t.expander).unwrap();
        user::set_focus(&ctx, &mut p, if extra == 0 { exp } else { expander });
        if extra == 0 {
            assert_eq!(walk(&ctx, &mut p, dialog, 7, false), expected);
        } else {
            assert_eq!(walk(&ctx, &mut p, dialog, 6, false), &expected[1..]);
        }
    }
}

/// Arrow keys stay within each group (radio buttons, command links, the
/// expander, the verification box, the row's buttons), never stepping
/// into the expander, verification box, footer or scroll bar beside them.
#[test]
fn arrows_stay_in_each_group_of_a_task_dialog() {
    let (ctx, mut p) = program(8);
    let tall_footer = Config {
        content: units(&(0..60).map(|k| format!("line {k}")).collect::<Vec<_>>().join("\n")),
        footer: units("Footer text"),
        common: 0x1 | TDCBF_CANCEL_BUTTON,
        ..probes("link")
    };
    let dialog = open(&ctx, &mut p, tall_footer);
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    assert_ne!(task.scroll_bar, 0);
    let title = |ctx: &ApiContext| ctx.shared.borrow().gui.window(ctx.shared.borrow().gui.focus_hwnd).unwrap().title.clone();

    user::set_focus(&ctx, &mut p, task.radios[0].1);
    press(&ctx, &mut p, dialog, 0x28);
    assert_eq!(title(&ctx), "RadioTwo");
    press(&ctx, &mut p, dialog, 0x28);
    assert_eq!(title(&ctx), "RadioOne");

    user::set_focus(&ctx, &mut p, task.buttons[0].1);
    for wanted in ["Second", "Third", "First"] {
        press(&ctx, &mut p, dialog, 0x28);
        assert_eq!(title(&ctx), wanted);
    }

    for &(solo, name) in &[(task.expander, "More"), (task.verification, "Verify")] {
        user::set_focus(&ctx, &mut p, solo);
        press(&ctx, &mut p, dialog, 0x28);
        assert_eq!(title(&ctx), name);
        press(&ctx, &mut p, dialog, 0x26);
        assert_eq!(title(&ctx), name);
    }

    let ok = task.buttons.iter().find(|b| b.0 == IDOK).unwrap().1;
    user::set_focus(&ctx, &mut p, ok);
    press(&ctx, &mut p, dialog, 0x27);
    assert_eq!(title(&ctx), "Cancel");
    press(&ctx, &mut p, dialog, 0x27);
    assert_eq!(title(&ctx), "OK");
}

/// A dialog opens with the focus on its default button, one that is turned
/// off passed over for the next, round the end; with all off, on none.
#[test]
fn a_task_dialog_opens_with_the_focus_past_a_button_turned_off() {
    let (ctx, mut p) = program(8);
    let dialog = open(&ctx, &mut p, probes("link"));
    let buttons = with_task(&ctx, dialog, |t| t.buttons.clone()).unwrap();
    assert_eq!(start_focus(&ctx, dialog, 102), buttons[1].1);
    for id in [IDCANCEL, 103, 102] {
        task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, id, 0);
    }
    assert_eq!(start_focus(&ctx, dialog, 102), buttons[0].1);
    task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 101, 0);
    assert_eq!(start_focus(&ctx, dialog, 102), 0);
}
