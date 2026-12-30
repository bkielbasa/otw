//! #3036: the activation changes owed to a program whose lock the desktop
//! could not have.

use super::Owed;
use crate::win32::{GuestWindow, GuiState};

const WINDOW: u32 = 0x10;

fn in_use() -> GuiState {
    let mut gui = GuiState::default();
    gui.windows.push(GuestWindow { hwnd: WINDOW, width: 100, height: 100, visible: true, ..Default::default() });
    gui.active_hwnd = WINDOW;
    gui
}

#[test]
fn a_program_busy_under_a_question_hears_of_both_changes() {
    let owed = Owed::default();
    let mut gui = in_use();
    owed.owe_deactivation();
    owed.owe_activation(WINDOW);
    assert!(owed.any());
    assert!(owed.settle_activation(&mut gui));
    // Its threads take the deactivation first: in use again after both.
    assert!(gui.pending_deactivate);
    assert_eq!(gui.pending_activate, Some(WINDOW));
    assert!(!owed.any());
    assert!(!owed.settle_activation(&mut gui), "once");
}

#[test]
fn an_activation_alone_is_owed_too() {
    let owed = Owed::default();
    let mut gui = in_use();
    owed.owe_activation(WINDOW);
    assert!(owed.any());
    assert!(owed.settle_activation(&mut gui));
    assert!(!gui.pending_deactivate);
    assert_eq!(gui.pending_activate, Some(WINDOW));
}

#[test]
fn the_shell_taking_the_keyboard_again_cancels_the_activation() {
    let owed = Owed::default();
    let mut gui = in_use();
    owed.owe_deactivation();
    owed.owe_activation(WINDOW);
    owed.owe_deactivation();
    owed.settle_activation(&mut gui);
    assert!(gui.pending_deactivate);
    assert_eq!(gui.pending_activate, None);
    owed.owe_activation(WINDOW);
    owed.forget_activation();
    assert!(!owed.any());
}

#[test]
fn a_window_minimized_meanwhile_is_not_activated() {
    let owed = Owed::default();
    let mut gui = in_use();
    gui.windows[0].minimized = true;
    owed.owe_activation(WINDOW);
    assert!(!owed.settle_activation(&mut gui));
    assert_eq!(gui.pending_activate, None);
}

#[test]
fn a_switch_the_user_chose_afterwards_replaces_the_activation() {
    // #3027's switch, with the lock free (done at once) or busy (owed).
    let owed = Owed::default();
    owed.owe_activation(WINDOW);
    owed.switch_done();
    assert!(!owed.any());
    owed.owe_activation(WINDOW);
    owed.switch_to(0x20);
    let mut gui = in_use();
    assert!(!owed.settle_activation(&mut gui));
    assert_eq!(gui.pending_activate, None);
    assert!(owed.switch_waits());
}
