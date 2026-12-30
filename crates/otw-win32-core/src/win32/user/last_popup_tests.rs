//! Tests of the last active popup and what the shell's switch activates
//! (#3027).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::activation_tests::history_program;
use super::windowpos_tests::OrderProgram;

const KEPT: &str = include_str!("testdata/lastpopup3027-windows.txt");

const M: u32 = 0x10;
const D: u32 = 0x20;
const E: u32 = 0x30;

fn name(hwnd: u32) -> &'static str {
    match hwnd {
        M => "M",
        D => "D",
        E => "E",
        _ => "other",
    }
}

/// The value of `key=` in the kept line that starts with `start`.
fn measured(start: &str, key: &str) -> &'static str {
    let line = KEPT.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line {start}"));
    line.split(' ').find_map(|word| word.strip_prefix(key)).unwrap()
}

fn add(gui: &mut GuiState, hwnd: u32, owner: u32) {
    gui.windows.push(GuestWindow { hwnd, owner, title: name(hwnd).into(), visible: true, width: 300, height: 200, ..Default::default() });
}

fn window(gui: &mut GuiState, hwnd: u32) -> &mut GuestWindow {
    gui.window_mut(hwnd).unwrap()
}

/// The probe's windows as its case `case` leaves them.
fn built(case: &str) -> GuiState {
    let ctx = ApiContext::default();
    let mut gui = std::mem::take(&mut ctx.shared.borrow_mut().gui);
    let g = &mut gui;
    add(g, M, 0);
    note_activated(g, M);
    if case == "no-popup" {
        window(g, M).disabled = true;
        return gui;
    }
    add(g, D, M);
    if case == "never-active" {
        window(g, M).disabled = true;
        return gui;
    }
    note_activated(g, D);
    match case {
        "modeless-popup" => return gui,
        "modeless-main" => {
            note_activated(g, M);
            return gui;
        }
        "modeless-under" => {
            add(g, E, M);
            return gui;
        }
        _ => {}
    }
    window(g, M).disabled = true;
    match case {
        "nested" => {
            add(g, E, D);
            window(g, D).disabled = true;
            note_activated(g, E);
        }
        "popup-hidden" => window(g, D).visible = false,
        "popup-disabled" => window(g, D).disabled = true,
        "two-popups" => {
            add(g, E, M);
            note_activated(g, E);
            note_activated(g, D);
        }
        "destroyed" => {
            add(g, E, M);
            note_activated(g, E);
            g.windows.retain(|w| w.hwnd != E);
            note_activated(g, D);
        }
        "main-after" => note_activated(g, M),
        "modal" => {}
        "other-thread" => window(g, D).thread = 7,
        _ => panic!("no case {case}"),
    }
    gui
}

#[test]
fn the_last_active_popup_and_alt_tabs_choice_are_windows() {
    let cases = ["modal", "nested", "modeless-popup", "modeless-main", "never-active", "popup-disabled", "two-popups", "destroyed", "main-after", "no-popup", "other-thread", "modeless-under"];
    for case in cases {
        let gui = built(case);
        assert_eq!(name(last_active_popup(&gui, M)), measured(&format!("{case} glap "), "M="), "{case}");
        assert_eq!(name(shell_target(&gui, M)), measured(&format!("{case} alttab "), "fg="), "{case}");
    }
}

#[test]
fn a_hidden_popup_stays_the_last_active_and_is_not_switched_to() {
    let gui = built("popup-hidden");
    assert_eq!(name(last_active_popup(&gui, M)), measured("popup-hidden glap ", "M="));
    assert_eq!(shell_target(&gui, M), M);
}

#[test]
fn an_owned_window_is_its_own_last_active_popup() {
    let gui = built("nested");
    assert_eq!(name(last_active_popup(&gui, D)), measured("nested glap ", "D="));
}

#[test]
fn a_closed_popup_is_no_longer_named() {
    let mut gui = built("modal");
    gui.windows.retain(|w| w.hwnd != D);
    assert_eq!(last_active_popup(&gui, M), M);
}

#[test]
fn the_taskbar_button_of_an_active_popups_owner_stands_for_it() {
    let mut gui = built("nested");
    gui.active_hwnd = E;
    assert_eq!(active_task(&gui), M);
    // A popup with a button of its own stands for itself.
    window(&mut gui, D).ex_style = WS_EX_APPWINDOW;
    assert_eq!(active_task(&gui), D);
    gui.active_hwnd = 0;
    assert_eq!(active_task(&gui), 0);
}

/// A few GetMessages (not all: WM_PAINT stays until it is handled): the
/// shell's request is taken at the start of the first.
fn pump(ctx: &ApiContext, program: &mut OrderProgram) {
    for _ in 0..10 {
        if fetch_message(ctx, program, 0, 0, 0, true, false).is_none() {
            return;
        }
    }
}

/// A main window and its modal dialog, the dialog activated, and then
/// another program in the foreground.
fn modal(ctx: &ApiContext) -> OrderProgram<'_> {
    let mut program = history_program(ctx, &[M, D], &[D]);
    activate(ctx, &mut program, M, 1);
    ctx.shared.borrow_mut().gui.window_mut(M).unwrap().disabled = true;
    activate(ctx, &mut program, D, 1);
    deactivate_program(ctx, &mut program);
    program
}

#[test]
fn the_taskbar_activates_the_open_dialog_not_its_disabled_owner() {
    let ctx = ApiContext::default();
    let mut program = modal(&ctx);
    assert_eq!(shell_target(&ctx.shared.borrow().gui, M), D);
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, M);
    pump(&ctx, &mut program);
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((gui.active_hwnd, gui.focus_hwnd), (D, D));
}

#[test]
fn a_call_activates_the_window_it_names_popup_or_not() {
    assert_eq!(measured("modal sfw ", "fg="), "M");
    let ctx = ApiContext::default();
    let mut program = modal(&ctx);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        gui.pending_activate = Some(M);
        gui.pending_restore = false;
    }
    pump(&ctx, &mut program);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, M);
}

#[test]
fn a_minimized_owner_comes_back_and_its_dialog_is_activated() {
    let ctx = ApiContext::default();
    let mut program = modal(&ctx);
    ctx.shared.borrow_mut().gui.window_mut(M).unwrap().minimized = true;
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, M);
    pump(&ctx, &mut program);
    let gui = &ctx.shared.borrow().gui;
    assert!(!gui.window(M).unwrap().minimized);
    assert_eq!(gui.active_hwnd, D);
}

#[test]
fn another_threads_dialog_is_left_for_that_thread_to_activate() {
    let ctx = ApiContext::default();
    let mut program = modal(&ctx);
    ctx.shared.borrow_mut().gui.window_mut(D).unwrap().thread = 7;
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, M);
    pump(&ctx, &mut program);
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((gui.active_hwnd, gui.pending_activate, gui.pending_restore), (0, Some(D), false));
}
