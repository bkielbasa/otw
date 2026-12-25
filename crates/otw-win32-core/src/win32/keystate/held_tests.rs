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

fn keyboard() -> Keyboard {
    forget();
    Keyboard
}

#[test]
fn the_keyboard_is_unknown_until_told_and_keeps_each_sides_key() {
    let _keyboard = keyboard();
    assert_eq!(now(), None);
    pressed(0xA5, true);
    let held = now().unwrap();
    assert_eq!((held.keys[0x12] & 0x80, held.keys[0xA5] & 0x80, held.keys[0xA4] & 0x80), (0x80, 0x80, 0));
    pressed(0xA4, true);
    pressed(0xA5, false);
    let held = now().unwrap();
    assert_eq!((held.keys[0x12] & 0x80, held.keys[0xA5] & 0x80, held.keys[0xA4] & 0x80), (0x80, 0, 0x80), "the left Alt still held");
    pressed(0xA4, false);
    assert_eq!(now().unwrap().keys[0x12] & 0x80, 0);
}

/// keys2058.c round 2077 (Windows Server 2025 and 2022): Alt's release is
/// a system key's (WM_SYSKEYUP) only with no other key down since Alt
/// went down; a key held before it (Shift) does not count, Ctrl or a
/// letter or F4 pressed under it does.
#[test]
fn alt_is_with_a_key_when_another_went_down_after_it() {
    let with = |keys: &[(u32, bool)]| {
        let mut held = Held::new();
        for &(vk, down) in keys {
            held.key(vk, down);
        }
        held.alt_with_key
    };
    assert!(!with(&[(0xA4, true)]), "Alt alone");
    assert!(!with(&[(0xA0, true), (0xA4, true)]), "Shift, then Alt");
    assert!(!with(&[(0xA4, true), (0xA4, true), (0xA4, true)]), "Alt repeating");
    assert!(with(&[(0xA4, true), (0x73, true)]), "Alt+F4");
    assert!(with(&[(0xA4, true), (0xA2, true)]), "Alt, Ctrl");
    assert!(with(&[(0xA4, true), (0x58, true), (0x58, false)]), "Alt+X");
    // Alt down again afresh.
    assert!(!with(&[(0xA4, true), (0x58, true), (0xA4, false), (0xA4, true)]));
    // A key let go under Alt is none pressed.
    assert!(!with(&[(0x58, true), (0xA4, true), (0x58, false)]));
}

/// keys2088.c (#2088): what a thread that is not the foreground reads is
/// the keyboard's toggles too (Shift's after one press: 0xFF81), and its
/// mouse buttons; the buttons stay the process's while nothing tells of
/// them.
#[test]
fn taking_the_keyboards_keys_takes_their_toggles_and_the_told_mouse_buttons() {
    let mut gui = GuiState::default();
    // The program's: Ctrl and Shift down and toggled, the left button down.
    for vk in [0x11, 0xA2, 0x10, 0xA0] {
        gui.keys[vk] = 0x81;
        gui.async_keys[vk] = 0x81;
    }
    gui.keys[0x01] = 0x80;
    gui.async_keys[0x01] = 0x80;
    let mut held = Held::new();
    held.key(0xA4, true);
    held.key(0x73, true);
    held.key(0x73, false);
    held.key(0x73, true);
    take(&mut gui, &held);
    for keys in [&gui.keys, &gui.async_keys] {
        assert_eq!((keys[0x11], keys[0xA2], keys[0x10], keys[0xA0]), (0, 0, 0, 0), "Ctrl and Shift up, never pressed on the keyboard");
        assert_eq!((keys[0x12], keys[0xA4], keys[0x73]), (0x81, 0x81, 0x80), "Alt held, toggled once; F4 held, toggled twice");
        assert_eq!(keys[0x01], 0x80, "the button: nothing told of the mouse");
    }
    assert!(gui.alt_with_key);
    held.button(0x01, false);
    take(&mut gui, &held);
    assert_eq!((gui.keys[0x01], gui.async_keys[0x01]), (0, 0), "the mouse told: its button is up");
}

/// GetAsyncKeyState's low bit (keys2088.c): set by a press, given to the
/// first caller only (of any thread, any process), each key's (Ctrl's and
/// the left Ctrl's apart), and cleared by a change of foreground window.
#[test]
fn the_async_pressed_bit_goes_to_the_first_caller_after_a_press() {
    let _keyboard = keyboard();
    assert_eq!(asked(0x11), None, "nothing told");
    pressed(0xA2, true);
    assert_eq!((asked(0x11), asked(0x11), asked(0xA2)), (Some(0x8001), Some(0x8000), Some(0x8001)));
    pressed(0x4B, true);
    pressed(0x4B, false);
    assert_eq!((asked(0x4B), asked(0x4B)), (Some(0x0001), Some(0)), "pressed and let go");
    pressed(0x4B, true);
    foreground_changed();
    assert_eq!(asked(0x4B), Some(0x8000), "pressed before the foreground changed");
    // The mouse's buttons once told.
    assert_eq!(asked(0x01), None);
    buttons(1);
    assert_eq!((asked(0x01), asked(0x02)), (Some(0x8001), Some(0)));
    buttons(0);
    assert_eq!(asked(0x01), Some(0));
}

/// The headless runner's keys are the keyboard's as they are delivered,
/// not before; with the desktop telling of them, not twice.
#[test]
fn the_scripts_keys_are_the_keyboards_as_they_are_delivered() {
    let _keyboard = keyboard();
    let key = |vk, down| RawInput::Key { vk, down, ch: None, origin: None, given: None };
    delivered(&key(0x11, true));
    assert_eq!(now(), None, "no script: nothing known");
    fed_by_script();
    delivered(&key(0x11, true));
    assert_eq!(now().unwrap().keys[0x11], 0x81);
    delivered(&RawInput::Button { x: 0, y: 0, button: 0, down: true });
    assert_eq!(now().unwrap().keys[0x01], 0x81);
    // The desktop tells of the keyboard: delivered keys are told already.
    pressed(0xA2, false);
    delivered(&key(0x11, false));
    delivered(&key(0x4B, true));
    let held = now().unwrap();
    assert_eq!((held.keys[0x11], held.keys[0x4B]), (0x01, 0));
}

/// A process that is not the foreground reads the keyboard's keys, but
/// not while key input waits for it (keys2088.c: B, with a K-down in its
/// queue as A took the foreground, read its own state until it took it).
#[test]
fn a_process_not_in_front_reads_the_keyboard_once_its_key_input_is_taken() {
    let _keyboard = keyboard();
    let mut gui = GuiState::default();
    assert!(!before_reading(&mut gui, 2, 1), "nothing told");
    pressed(0xA2, true);
    assert!(!before_reading(&mut gui, 1, 1), "the foreground's own");
    assert_eq!(gui.keys[0x11], 0);
    gui.input.push_back(RawInput::Key { vk: 0x4B, down: true, ch: None, origin: None, given: None });
    assert!(!before_reading(&mut gui, 2, 1));
    gui.input.clear();
    gui.queue.push_back(crate::win32::GuestMessage { hwnd: 0x10, message: crate::win32::user::WM_KEYDOWN, wparam: 0x4B, lparam: 0x0025_0001 });
    assert!(!before_reading(&mut gui, 2, 1));
    assert_eq!(gui.keys[0x11], 0, "its own while the key waits");
    gui.queue.clear();
    assert!(before_reading(&mut gui, 2, 1));
    assert_eq!((gui.keys[0x11], gui.keys[0xA2]), (0x81, 0x81));
}

/// The kept Windows output (Server 2025's; 2022's the same).
const KEYS2088: &str = include_str!("../user/testdata/keys2088-windows.txt");

/// The keys keys2088.c reads, in the order of its columns.
const READ: [usize; 6] = [0x11, 0xA2, 0x10, 0x4B, 0x14, 0x01];

/// A reader's line of keys2088.c's output: the six GetKeyState values,
/// GetKeyboardState bytes and GetAsyncKeyState values.
fn reading(line: &str) -> ([u16; 6], [u8; 6], [u16; 6]) {
    let mut parts = line.split(" | ");
    let mut values = |skip: usize| -> Vec<u32> {
        let part = parts.next().unwrap();
        part.split(' ').skip(skip).collect::<Vec<_>>().chunks(2).map(|c| u32::from_str_radix(c[1], 16).unwrap()).collect()
    };
    let ks = values(2);
    let kb = values(1);
    let r#as = values(1);
    let pick = |v: &[u32]| core::array::from_fn(|i| v[i]);
    let ks: [u32; 6] = pick(&ks);
    let kb: [u32; 6] = pick(&kb);
    let r#as: [u32; 6] = pick(&r#as);
    (ks.map(|v| v as u16), kb.map(|v| v as u8), r#as.map(|v| v as u16))
}

/// One step of keys2088.c's run, as the keyboard sees it.
enum Step<'a> {
    Key(u32, bool),
    Button(bool),
    Foreground,
    /// A reader (A, B, Q, F, C) read the keys: its line.
    Read(char, &'a str),
    /// A took its messages, reading GetAsyncKeyState of the six keys.
    Pumped,
}

fn steps() -> Vec<Step<'static>> {
    let mut steps = Vec::new();
    for line in KEYS2088.lines() {
        if let Some(sent) = line.strip_prefix("-- SendInput left button ") {
            steps.push(Step::Button(sent.starts_with("down")));
        } else if let Some(sent) = line.strip_prefix("-- SendInput ") {
            let words: Vec<&str> = sent.split(' ').collect();
            steps.push(Step::Key(u32::from_str_radix(words[0], 16).unwrap(), words[1] == "down:"));
        } else if line.starts_with("-- SetForegroundWindow") {
            steps.push(Step::Foreground);
        } else if line.starts_with("-- A takes its messages") {
            steps.push(Step::Pumped);
        } else if let Some(read) = line.strip_prefix("R ") {
            let who = read.chars().next().unwrap();
            if !read.contains("timed out") {
                steps.push(Step::Read(who, &read[2..]));
            }
        }
    }
    steps
}

/// Every GetAsyncKeyState keys2088.c's threads and its second process
/// made, in order, against the keyboard told of the keys and buttons
/// SendInput typed and the changes of foreground window: the same values.
#[test]
fn get_async_key_state_replays_keys2088() {
    let _keyboard = keyboard();
    let mut reads = 0;
    for step in steps() {
        match step {
            Step::Key(vk, down) => pressed(vk, down),
            Step::Button(down) => buttons(u8::from(down)),
            Step::Foreground => foreground_changed(),
            Step::Pumped => {
                for vk in READ {
                    asked(vk);
                }
            }
            Step::Read(who, line) => {
                let (_, _, windows) = reading(line);
                let ours = READ.map(|vk| asked(vk).unwrap_or(0));
                assert_eq!(ours, windows, "{who}: {line}");
                reads += 1;
            }
        }
    }
    assert!(reads > 100, "{reads}");
}

/// The second process's every read (keys2088.c's C: a window not the
/// foreground, no key input ever for it): GetKeyState and
/// GetKeyboardState of the keyboard, down and toggle bits, Caps Lock's and
/// the mouse button's too.
#[test]
fn a_second_process_reads_the_keyboard_as_keys2088_did() {
    let _keyboard = keyboard();
    let mut gui = GuiState::default();
    let mut reads = 0;
    for step in steps() {
        match step {
            Step::Key(vk, down) => pressed(vk, down),
            Step::Button(down) => buttons(u8::from(down)),
            Step::Read('C', line) => {
                assert_eq!(before_reading(&mut gui, 2, 1), now().is_some());
                let (ks, kb, _) = reading(line);
                let state = READ.map(|vk| super::super::side_state(&gui.keys, vk).unwrap_or(gui.keys[vk]));
                let value = state.map(|s| (if s & 0x80 != 0 { 0xFF80 } else { 0 }) | u16::from(s & 1));
                assert_eq!((value, READ.map(|vk| gui.keys[vk])), (ks, kb), "{line}");
                reads += 1;
            }
            _ => {}
        }
    }
    assert!(reads > 20, "{reads}");
}

#[test]
fn a_process_takes_the_keyboards_keys_once_per_change_of_foreground() {
    let _keyboard = keyboard();
    let mut gui = GuiState::default();
    // Nothing told of the keyboard: the process keeps its own.
    gui.keys[0x11] = 0x80;
    assert!(!foreground_taken(&mut gui, 1));
    assert_eq!((gui.keys[0x11], gui.keyboard_generation), (0x80, 1));
    pressed(0xA4, true);
    // The same foreground: nothing changes.
    assert!(!foreground_taken(&mut gui, 1));
    assert_eq!(gui.keys[0x12], 0);
    // Taken back after another had it.
    assert!(foreground_taken(&mut gui, 3));
    assert_eq!((gui.keys[0x11], gui.keys[0x12], gui.async_keys[0x12]), (0, 0x81, 0x81), "Alt held, toggled by its press");
    gui.keys[0x12] = 0;
    assert!(!foreground_taken(&mut gui, 3));
    assert_eq!(gui.keys[0x12], 0);
}
