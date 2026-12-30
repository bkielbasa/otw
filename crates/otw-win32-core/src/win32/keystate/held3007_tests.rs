//! The keyboard's keys when the program typed to ends, or another takes
//! the foreground, before it took a key's release (#3007): no key stays
//! held for the program after it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Forgets the test's keyboard when it ends, however it ends.
struct Keyboard;

impl Drop for Keyboard {
    fn drop(&mut self) {
        forget();
    }
}

/// A keyboard the headless runner's script types on.
fn script() -> Keyboard {
    forget();
    fed_by_script();
    Keyboard
}

fn key(vk: u32, down: bool) -> RawInput {
    RawInput::Key { vk, down, ch: None, origin: None, given: None }
}

fn button(down: bool) -> RawInput {
    RawInput::Button { x: 5, y: 5, button: 0, down }
}

/// A step of the script queues `event` for the program (`feed_script`).
fn queue(gui: &mut GuiState, event: RawInput) {
    gui.input.push_back(event);
    fed(&event);
}

/// The program takes its next input (`user::take_input`).
fn take_one(gui: &mut GuiState) {
    let event = gui.input.pop_front().expect("input waits");
    delivered(&event);
}

/// The keys down in `gui`, in GetKeyState's state and GetAsyncKeyState's.
fn down(gui: &GuiState) -> Vec<usize> {
    (0..256).filter(|&vk| gui.keys[vk] & 0x80 != 0 || gui.async_keys[vk] & 0x80 != 0).collect()
}

/// The keys down on the keyboard.
fn held_down() -> Vec<usize> {
    let held = now().expect("the keyboard is told");
    (0..256).filter(|&vk| held.keys[vk] & 0x80 != 0).collect()
}

/// `kd 18; k 78; ku 18`: the program took Alt and N going down and is
/// busy with them (it closes its box, starts another program); N's and
/// Alt's releases wait in its input. The program whose window takes the
/// foreground meanwhile has neither key held: their releases will never
/// come to it. The first program, taking the foreground again with the
/// releases still waiting for it, has them held until it takes them.
#[test]
fn a_release_queued_for_a_busy_program_is_up_for_the_one_that_takes_the_foreground() {
    let _keyboard = script();
    let mut first = GuiState::default();
    queue(&mut first, key(0x12, true));
    take_one(&mut first);
    queue(&mut first, key(0x4E, true));
    queue(&mut first, key(0x4E, false));
    take_one(&mut first);
    queue(&mut first, key(0x12, false));
    assert_eq!(held_down(), [0x12, 0x4E, 0xA4], "told as the program takes them: both still down");

    let mut next = GuiState::default();
    assert!(foreground_taken(&mut next, 1));
    assert_eq!(down(&next), [] as [usize; 0], "Alt and N are let go for the next program");
    assert!(next.alt_with_key, "N went down under Alt: its release is no menu key");

    assert!(foreground_taken(&mut first, 2));
    assert_eq!(down(&first), [0x12, 0x4E, 0xA4], "its own releases still wait for it");
    take_one(&mut first);
    take_one(&mut first);
    assert_eq!(held_down(), [] as [usize; 0]);
    // Taken: nothing is counted as queued any more.
    queue(&mut first, key(0x12, true));
    take_one(&mut first);
    let mut third = GuiState::default();
    assert!(foreground_taken(&mut third, 3));
    assert_eq!(down(&third), [0x12, 0xA4], "Alt held again is held for the next program");
}

/// A program that is not the foreground reads the keyboard's keys: one
/// whose release waits in another program's input is up for it.
#[test]
fn a_release_queued_for_another_program_is_up_for_a_program_that_reads_the_keyboard() {
    let _keyboard = script();
    let mut first = GuiState::default();
    queue(&mut first, key(0x11, true));
    take_one(&mut first);
    let mut reader = GuiState::default();
    assert!(before_reading(&mut reader, 7, 3));
    assert_eq!(down(&reader), [0x11, 0xA2], "Ctrl is held");
    queue(&mut first, key(0x11, false));
    let mut other = GuiState::default();
    assert!(before_reading(&mut other, 8, 3));
    assert_eq!(down(&other), [] as [usize; 0], "let go by the script, though the first program has not taken it");
}

/// Each modifier (either side), the logo key, a letter, Enter and the
/// left button: pressed for a program that ended on the press, the
/// release left in its input. The keyboard has it up from then on, and
/// the program started next has no key held.
#[test]
fn a_key_whose_press_ended_the_program_is_not_held_for_the_next_one() {
    for vk in [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x10, 0x11, 0x12, 0x5B, 0x4E, 0x0D] {
        let _keyboard = script();
        let mut first = GuiState::default();
        queue(&mut first, key(vk, true));
        queue(&mut first, key(vk, false));
        take_one(&mut first);
        assert!(held_down().contains(&(vk as usize)), "{vk:#x} is down");
        process_ended(first.input.iter());
        assert_eq!(held_down(), [] as [usize; 0], "{vk:#x} after the program ended");
        let mut next = GuiState::default();
        foreground_taken(&mut next, 1);
        assert_eq!(down(&next), [] as [usize; 0], "{vk:#x} for the next program");
        // And the count of queued releases is even again.
        let mut reader = GuiState::default();
        delivered(&key(vk, true));
        before_reading(&mut reader, 7, 3);
        assert!(down(&reader).contains(&(vk as usize)), "{vk:#x} pressed again is down");
    }
    let _keyboard = script();
    let mut first = GuiState::default();
    queue(&mut first, button(true));
    queue(&mut first, button(false));
    take_one(&mut first);
    assert_eq!(held_down(), [0x01]);
    process_ended(first.input.iter());
    assert_eq!(held_down(), [] as [usize; 0]);
}

/// Alt+N as the script types it, the program ending on N's press with
/// N's release in its input and `ku 18` not fed yet: N is let go, Alt is
/// still held (the script's next step lets it go, for whoever has the
/// keyboard then).
#[test]
fn the_keys_a_program_never_took_are_typed_in_order_when_it_ends() {
    let _keyboard = script();
    let mut first = GuiState::default();
    queue(&mut first, key(0x12, true));
    take_one(&mut first);
    queue(&mut first, key(0x4E, true));
    queue(&mut first, key(0x4E, false));
    queue(&mut first, key(0x58, true));
    take_one(&mut first);
    process_ended(first.input.iter());
    assert_eq!(held_down(), [0x12, 0x58, 0xA4], "N let go, X pressed and not let go, Alt as it was");
}

/// With a desktop the keyboard is told of each key as it is typed: what a
/// program left in its input changes nothing, and nothing is counted as
/// queued.
#[test]
fn a_desktops_keyboard_is_not_told_twice() {
    let _keyboard = script();
    pressed(0xA4, true);
    let mut first = GuiState::default();
    queue(&mut first, key(0xA4, true));
    queue(&mut first, key(0xA4, false));
    process_ended(first.input.iter());
    assert_eq!(held_down(), [0x12, 0xA4], "Alt is still held on the keyboard");
    let mut next = GuiState::default();
    assert!(foreground_taken(&mut next, 1));
    assert_eq!(down(&next), [0x12, 0xA4]);
}

/// A run's releases never taken are not the next run's (`run_starts`).
#[test]
fn a_new_run_starts_with_no_release_queued() {
    let _keyboard = script();
    let mut first = GuiState::default();
    queue(&mut first, key(0x12, false));
    run_starts();
    delivered(&key(0x12, true));
    let mut next = GuiState::default();
    assert!(foreground_taken(&mut next, 1));
    assert_eq!(down(&next), [0x12, 0xA4], "held in the new run");
}

/// A program whose only window went with the foreground still its own
/// makes its next window: its keys are the keyboard's then, unless key
/// input still waits for it.
#[test]
fn a_program_that_takes_the_foreground_back_with_a_new_window_has_the_keyboards_keys() {
    let _keyboard = script();
    pressed(0xA4, true);
    pressed(0x4E, true);
    let mut gui = GuiState::default();
    assert!(foreground_taken(&mut gui, 1));
    assert_eq!(down(&gui), [0x12, 0x4E, 0xA4]);
    // Its window went on N's press; the keys came up for another program.
    pressed(0x4E, false);
    pressed(0xA4, false);
    assert!(!foreground_taken(&mut gui, 1), "the foreground was no other program's");
    assert_eq!(down(&gui), [0x12, 0x4E, 0xA4]);
    gui.input.push_back(key(0x41, true));
    assert!(!foreground_regained(&mut gui), "a key waits for it: its own state until it took it");
    gui.input.clear();
    assert!(foreground_regained(&mut gui));
    assert_eq!(down(&gui), [] as [usize; 0]);
}

/// Nothing tells of the keyboard: a program keeps its own keys.
#[test]
fn without_a_keyboard_told_nothing_is_taken() {
    forget();
    let mut gui = GuiState::default();
    gui.keys[0x12] = 0x80;
    queue(&mut gui, key(0x12, false));
    process_ended(gui.input.iter());
    assert_eq!(now(), None);
    assert!(!foreground_regained(&mut gui));
    assert_eq!(gui.keys[0x12], 0x80);
}
