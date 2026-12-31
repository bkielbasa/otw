//! What Enter presses in a dialog with command links (#3022), replayed
//! from Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::tests::*;

const MEASURED: &str = include_str!("testdata/entkey3022-windows.txt");
const DIALOG: u32 = 0x40;

/// The probe's dialog for a case: its controls' handles are 0x1000 and
/// their ids.
fn probes(case: &str) -> ApiContext {
    let ctx = with_controls();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: DIALOG, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    let link_b = if case.contains("nodefault") || case.contains("setdefid-linka") { 0xE } else { 0xF };
    add_children(
        &ctx,
        DIALOG,
        &[
            (0x1065, "Button", WS_TABSTOP | 0xE, "LinkA", 101, true),
            (0x1066, "Button", WS_TABSTOP | link_b, "LinkB", 102, true),
            (0x1067, "Button", WS_TABSTOP | 0xC, "Split", 103, true),
            (0x1068, "Button", WS_TABSTOP | 0xC, "Split2", 104, true),
            (0x1069, "Button", WS_TABSTOP | 3, "Check", 105, true),
            (0x106A, "Edit", WS_TABSTOP, "Text", 106, true),
            (0x1001, "Button", WS_TABSTOP, "Ok", 1, true),
            (0x1002, "Button", WS_TABSTOP, "Cancel", 2, true),
        ],
    );
    ctx
}

/// Where the case has the focus when Enter is pressed.
fn focused(case: &str) -> u32 {
    match case {
        "plain-focus-linkb" | "plain-tab1" => 0x1066,
        "plain-tab2" => 0x1067,
        "plain-focus-edit" => 0x106A,
        "plain-nodefault-linka" => 0x1065,
        _ => 0x1069,
    }
}

fn enter(ctx: &ApiContext, program: &mut Program, hwnd: u32) -> Vec<(u32, u32, u32, u32)> {
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    let message = GuestMessage { hwnd, message: WM_KEYDOWN, wparam: 0x0D, lparam: user::key_lparam(0x0D) };
    assert!(is_dialog_message(ctx, program, DIALOG, message));
    program.commands()
}

#[test]
fn enter_presses_in_a_dialog_with_command_links_what_it_presses_on_windows() {
    let mut cases = 0;
    for line in MEASURED.lines().filter(|l| !l.starts_with('#')) {
        let case = line.split(' ').next().unwrap();
        let id: u32 = line.split("id=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        let ctx = probes(case);
        let mut program = Program::default();
        if case.contains("setdefid") {
            send(&ctx, &mut program, DIALOG, DM_SETDEFID, 101, 0);
        }
        let commands = enter(&ctx, &mut program, focused(case));
        assert_eq!(commands, [(DIALOG, id, BN_CLICKED, 0x1000 + id)], "{case}");
        cases += 1;
    }
    assert_eq!(cases, 9);
}

/// DM_SETDEFID moves the default look between command links, split buttons
/// and push buttons, each staying its kind; a check box keeps its own. A
/// default command link turned off is not pressed (`entkey3022.c`: the
/// dialog stayed open).
#[test]
fn dm_setdefid_keeps_each_buttons_kind() {
    let ctx = probes("plain");
    let mut program = Program::default();
    let kinds = |ctx: &ApiContext| [0x1065, 0x1066, 0x1068, 0x1001, 0x1069].map(|h| window_style(ctx, h) & 0xF);
    assert_eq!(kinds(&ctx), [0xE, 0xF, 0xC, 0, 3]);
    send(&ctx, &mut program, DIALOG, DM_SETDEFID, 101, 0);
    assert_eq!(kinds(&ctx), [0xF, 0xE, 0xC, 0, 3]);
    send(&ctx, &mut program, DIALOG, DM_SETDEFID, 104, 0);
    assert_eq!(kinds(&ctx), [0xE, 0xE, 0xD, 0, 3]);
    send(&ctx, &mut program, DIALOG, DM_SETDEFID, 1, 0);
    assert_eq!(kinds(&ctx), [0xE, 0xE, 0xC, 1, 3]);
    send(&ctx, &mut program, DIALOG, DM_SETDEFID, 105, 0);
    assert_eq!(kinds(&ctx), [0xE, 0xE, 0xC, 0, 3]);

    let ctx = probes("plain");
    ctx.shared.borrow_mut().gui.window_mut(0x1066).unwrap().disabled = true;
    assert!(enter(&ctx, &mut program, 0x1069).is_empty());

    // A default split button that is the dialog's only default one.
    let ctx = probes("plain-nodefault");
    ctx.shared.borrow_mut().gui.window_mut(0x1068).unwrap().style |= 0xD;
    assert_eq!(enter(&ctx, &mut program, 0x1069), [(DIALOG, 104, BN_CLICKED, 0x1068)]);
}
