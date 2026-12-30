//! What Enter presses in a task dialog (#3022), replayed from Windows'.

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
        callback: CALLBACK,
        data: DATA,
        ..Config::default()
    }
}

/// The control the case puts the focus on before Enter (None: where the
/// dialog opened with it). The probe's Tab cases are named by where
/// Windows' Tab order took them: its expander and verification box are
/// drawn, not windows, so only Tab reaches them there.
fn focused(case: &str, task: &Task) -> Option<u32> {
    let button = |id: u32| task.buttons.iter().find(|b| b.0 == id).unwrap().1;
    match &case[case.find('-').unwrap() + 1..] {
        "focus-first" | "disabled-default-first" | "tab6" => Some(button(101)),
        "focus-third" | "tab1" => Some(button(103)),
        "focus-cancel" | "tab4" => Some(button(IDCANCEL)),
        "focus-radio1" | "tab5" => Some(task.radios[0].1),
        "focus-radio2" => Some(task.radios[1].1),
        "tab2" => Some(task.expander),
        "tab3" => Some(task.verification),
        _ => None,
    }
}

fn press(ctx: &ApiContext, p: &mut Program, dialog: u32, vk: u32) {
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    // (A 64-bit MSG: hwnd, message, wParam, lParam 8 apart.)
    p.write_bytes(0x5_0000, &[0; 48]).unwrap();
    for (k, value) in [focus, 0x0100, vk, 1].into_iter().enumerate() {
        p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
    }
    controls::is_dialog_message_for(ctx, p, dialog, 0x5_0000);
}

#[test]
fn enter_presses_in_a_task_dialog_what_it_presses_on_windows() {
    let mut cases = 0;
    for line in MEASURED.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.split(' ');
        let (case, what, value) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap().parse::<u32>().unwrap());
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
    assert_eq!(cases, 21);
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
