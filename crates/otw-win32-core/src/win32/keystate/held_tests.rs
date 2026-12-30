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

/// #3012: a key held says so with each press after its first, until it is
/// let go; another key pressed meanwhile is its own first press.
#[test]
fn a_key_that_goes_down_again_without_coming_up_repeats() {
    let _keyboard = keyboard();
    let repeats = || now().unwrap().repeats();
    pressed(0x0D, true);
    assert!(!repeats(), "the first press");
    pressed(0x0D, true);
    assert!(repeats());
    pressed(0x09, true);
    assert!(!repeats(), "Tab with Enter held");
    pressed(0x0D, true);
    assert!(repeats(), "Enter still held");
    pressed(0x0D, false);
    assert!(!repeats(), "let go");
    pressed(0x0D, true);
    assert!(!repeats(), "pressed afresh");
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

/// Two scripted runs one after another in the same host process (#2104,
/// Notepad++'s test): the first ends its program with Alt+F4, the
/// script's Alt-up never fed (the program had ended), F4's release not
/// delivered either (the dbg run: Alt 0x81, F4 0x81 as the second run's
/// window took the foreground). The second run's program, taking the
/// keyboard's keys as its window takes the foreground before it reads
/// its script, has no Alt held: its Ctrl+O is Ctrl+O.
#[test]
fn a_runs_script_starts_on_a_keyboard_the_run_before_left_nothing_held_on() {
    let _keyboard = keyboard();
    let key = |vk, down| RawInput::Key { vk, down, ch: None, origin: None, given: None };
    fed_by_script();
    for (vk, down) in [(0x12, true), (0x73, true)] {
        delivered(&key(vk, down));
    }
    assert_eq!(now().unwrap().keys[0x12] & 0x80, 0x80, "Alt still down as the first run ends");
    // The next run starts; its program's window takes the foreground (a
    // new process: generation 1), then it reads its script; Ctrl and O come.
    run_starts();
    let mut gui = GuiState::default();
    foreground_taken(&mut gui, 1);
    assert_eq!((gui.keys[0x12], gui.keys[0xA4], gui.keys[0x73]), (0, 0, 0), "nothing held from the run before");
    fed_by_script();
    delivered(&key(0x11, true));
    delivered(&key(0x4F, true));
    let held = now().unwrap();
    assert_eq!((held.keys[0x12], held.keys[0x11] & 0x80, held.alt_with_key), (0, 0x80, false));
    // With the desktop telling of the keyboard, its keys are the real
    // ones: a new run does not forget them.
    pressed(0xA4, true);
    run_starts();
    assert_eq!(now().unwrap().keys[0x12] & 0x80, 0x80);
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
                before_reading(&mut gui, 2, 1);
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

/// keys2088.c's round 2097, run right after the first round on the same
/// desktop (Server 2025's; 2022's the same keys).
const KEYS2097: &str = include_str!("../user/testdata/keys2097-windows.txt");

/// The keys a read of either round names, and their virtual keys.
const NAMED: [(&str, usize); 14] = [
    ("ctrl", 0x11),
    ("lctrl", 0xA2),
    ("shift", 0x10),
    ("k", 0x4B),
    ("a", 0x41),
    ("1", 0x31),
    ("f5", 0x74),
    ("space", 0x20),
    ("caps", 0x14),
    ("num", 0x90),
    ("scroll", 0x91),
    ("lbutton", 0x01),
    ("rbutton", 0x02),
    ("xbutton1", 0x05),
];

/// A read's GetKeyState values: each key's virtual key and value.
fn key_states(line: &str) -> Vec<(usize, u16)> {
    let ks = line.split(" | ").next().unwrap();
    let words: Vec<&str> = ks.split(' ').skip_while(|w| *w != "ks").skip(1).collect();
    words.chunks(2).map(|c| (NAMED.iter().find(|n| n.0 == c[0]).unwrap().1, u16::from_str_radix(c[1], 16).unwrap())).collect()
}

/// The mouse's buttons as `buttons` takes them, after a SendInput line of
/// either round (`sent`: what follows "-- SendInput ").
fn button_sent(flags: &mut u8, sent: &str) -> bool {
    let bit = if sent.starts_with("left button") {
        1
    } else if sent.starts_with("right button") {
        2
    } else if sent.starts_with("X button 1") {
        8
    } else {
        return false;
    };
    if sent.contains(" down") {
        *flags |= bit;
    } else {
        *flags &= !bit;
    }
    true
}

/// #2097, #2088: every read of the threads that are not the foreground
/// and get no input (Q, a queue and no window; T and T2, a GetKeyState
/// their only USER32 call before; F, a new thread for each read; C, the
/// second process), both rounds in turn against the keyboard told of the
/// keys and buttons SendInput typed: the same values, down and toggle
/// bits. A new one (F each time, and each of them at its first read)
/// starts with the toggles of Ctrl, Shift, the locks and the buttons
/// only: F's K, A, 1, F5 and Space 0 whatever the keyboard's, and at the
/// second round's start everybody's K 0, the keyboard's toggled by the
/// first round's five presses. One made before the last key went down
/// reads the keyboard's from the next change on.
#[test]
fn threads_not_in_front_read_as_both_rounds_did_new_ones_their_first_toggles() {
    let _keyboard = keyboard();
    let mut reads = 0;
    let mut flags = 0u8;
    for run in [KEYS2088, KEYS2097] {
        // (Each round a process of its own: its threads new.)
        let mut threads: Vec<(&str, GuiState)> = Vec::new();
        for line in run.lines() {
            if let Some(sent) = line.strip_prefix("-- SendInput ") {
                if button_sent(&mut flags, sent) {
                    buttons(flags);
                } else {
                    let words: Vec<&str> = sent.split(' ').collect();
                    pressed(u32::from_str_radix(words[0], 16).unwrap(), words[1] == "down:");
                }
                continue;
            }
            let Some(read) = line.strip_prefix("R ").filter(|l| !l.contains("timed out")) else { continue };
            let who = read.split(' ').next().unwrap();
            if !["F", "Q", "T", "T2", "C"].contains(&who) {
                continue;
            }
            let at = match threads.iter().position(|t| t.0 == who) {
                Some(at) if who != "F" => at,
                _ => {
                    threads.retain(|t| t.0 != who);
                    threads.push((who, GuiState::default()));
                    threads.len() - 1
                }
            };
            let gui = &mut threads[at].1;
            before_reading(gui, 2, 1);
            for (vk, windows) in key_states(line) {
                let state = super::super::side_state(&gui.keys, vk).unwrap_or(gui.keys[vk]);
                let ours = (if state & 0x80 != 0 { 0xFF80 } else { 0 }) | u16::from(state & 1);
                assert_eq!(ours, windows, "vk {vk:#x}: {line}");
            }
            reads += 1;
        }
    }
    assert!(reads > 50, "{reads}");
}

/// What a new thread's state starts with, key by key (round 2097): the
/// keyboard's down bits, and its toggle bits for the modifiers, the
/// locks and the mouse's buttons only; once taken, every key's.
#[test]
fn a_process_never_given_the_keys_takes_only_some_toggles_first() {
    let mut held = Held::new();
    for vk in [0x4B, 0x41, 0xA2, 0x14, 0x90] {
        held.key(vk, true);
        held.key(vk, false);
    }
    held.key(0x41, true);
    held.button(0x02, true);
    let mut gui = GuiState::default();
    take(&mut gui, &held);
    assert_eq!((gui.keys[0x4B], gui.keys[0x41]), (0, 0x80), "K's toggle 0; A held (toggled twice)");
    assert_eq!((gui.keys[0x11], gui.keys[0xA2], gui.keys[0x14], gui.keys[0x90], gui.keys[0x02]), (0x01, 0x01, 0x01, 0x01, 0x81));
    assert_eq!(gui.keyboard_seen, Some(held.changes));
    take(&mut gui, &held);
    assert_eq!(gui.keys[0x4B], 0x01, "the second time, the keyboard's");
}

/// A process not in front takes the keyboard's keys only once a key or
/// button changed since it last did (round 2097's start: T, B, Q and C,
/// made before it, read K's toggle 0 though the keyboard's was on), and
/// not while a button's input or message waits for it (B, pressed over:
/// its own state, the button up).
#[test]
fn a_process_not_in_front_takes_the_keys_after_a_change_and_not_with_a_button_waiting() {
    let _keyboard = keyboard();
    let mut gui = GuiState::default();
    pressed(0x4B, true);
    pressed(0x4B, false);
    assert!(before_reading(&mut gui, 2, 1), "the first time");
    assert_eq!(gui.keys[0x4B], 0, "a new thread's: K's toggle 0");
    assert!(!before_reading(&mut gui, 2, 1), "nothing changed since");
    assert_eq!(gui.keys[0x4B], 0);
    buttons(1);
    gui.input.push_back(RawInput::Button { x: 0, y: 0, button: 0, down: true });
    assert!(!before_reading(&mut gui, 2, 1), "the button's input waits");
    gui.input.clear();
    gui.queue.push_back(crate::win32::GuestMessage { hwnd: 0x10, message: 0x0201, wparam: 1, lparam: 0 });
    assert!(!before_reading(&mut gui, 2, 1), "its message waits");
    assert_eq!(gui.keys[0x01], 0);
    gui.queue.clear();
    assert!(before_reading(&mut gui, 2, 1));
    assert_eq!((gui.keys[0x4B], gui.keys[0x01]), (0x01, 0x81), "the keyboard's, every toggle");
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
