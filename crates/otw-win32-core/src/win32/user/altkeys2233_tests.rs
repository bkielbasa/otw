//! Tests of what a window that handles Alt itself (a browser drawing its
//! own menu bar: Firefox) sees of Alt, Alt+F, the right Alt and F10,
//! replaying what Windows gave (windows-oracle altkeys2233.c, run
//! 51839884206, #2233).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::keyboard_tests::Keyboard;
use super::windowpos_tests::PROGRAM_PROC;
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("testdata/altkeys2233-windows.txt");
const MSG: u32 = 0x2_A000;
const NEXT: u32 = 0x2_A040;
const KEYS: u32 = 0x2_A100;
const INPUT: u32 = 0x2_A200;
const WINDOW: u32 = 0x10;

const EAT: &str = "#### eat: the procedure answers the keys itself";
const DEF: &str = "#### def: the keys go to DefWindowProc";

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

fn name(message: u32) -> Option<&'static str> {
    Some(match message {
        WM_KEYDOWN => "WM_KEYDOWN",
        WM_KEYUP => "WM_KEYUP",
        WM_SYSKEYDOWN => "WM_SYSKEYDOWN",
        WM_SYSKEYUP => "WM_SYSKEYUP",
        WM_CHAR => "WM_CHAR",
        WM_SYSCHAR => "WM_SYSCHAR",
        WM_DEADCHAR => "WM_DEADCHAR",
        WM_SYSDEADCHAR => "WM_SYSDEADCHAR",
        WM_SYSCOMMAND => "WM_SYSCOMMAND",
        0x0211 => "WM_ENTERMENULOOP",
        0x0212 => "WM_EXITMENULOOP",
        0x0116 => "WM_INITMENU",
        0x0117 => "WM_INITMENUPOPUP",
        0x011F => "WM_MENUSELECT",
        0x0120 => "WM_MENUCHAR",
        0x0215 => "WM_CAPTURECHANGED",
        _ => return None,
    })
}

fn is_key(message: u32) -> bool {
    (WM_KEYDOWN..=WM_SYSDEADCHAR).contains(&message)
}

/// Alt, the left Alt, the right Alt, Ctrl and the left Ctrl, as the probe
/// names them.
const KEYS_READ: [(u32, &str); 5] = [(0x12, "alt"), (0xA4, "lalt"), (0xA5, "ralt"), (0x11, "ctrl"), (0xA2, "lctrl")];

/// The probe's program: its memory, and its window procedure (at
/// [`PROGRAM_PROC`]) printing what the probe's prints, answering the key
/// and character messages itself (`eat`, as Firefox does) or handing them
/// to DefWindowProc, as it does every other message.
struct Browser<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    eat: bool,
    lines: Vec<String>,
}

impl GuestMemory for Browser<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let ctx = self.ctx;
        let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        // The probe types Esc 200 ms into the menu loop SC_KEYMENU starts
        // (from a timer the loop hands out): here it waits in the input
        // as the loop starts.
        if message == 0x0211 {
            let mut shared = ctx.shared.borrow_mut();
            for down in [true, false] {
                shared.gui.push_input(RawInput::Key { vk: 0x1B, down, ch: down.then_some(0x1B), origin: None, given: None });
            }
        }
        let Some(name) = name(message) else {
            return Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam));
        };
        if !is_key(message) {
            self.lines.push(match message {
                0x0116 | 0x0117 => format!("A: {name} menu {} {lparam:08x}", u32::from(wparam != 0)),
                0x011F => format!("A: {name} {wparam:08x} menu {}", u32::from(lparam != 0)),
                0x0120 => format!("A: {name} {wparam:08x}"),
                0x0215 => format!("A: {name} to {}", if lparam == 0 { "none" } else if lparam == WINDOW { "A" } else { "other" }),
                _ => format!("A: {name} {wparam:04x} {lparam:08x}"),
            });
            return Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam));
        }
        let mut line = format!("A: {name} {wparam:04x} {lparam:08x} ks");
        for (vk, key) in KEYS_READ {
            line += &format!(" {key} {:04X}", api(ctx, self, "GetKeyState", &[vk]) & 0xFFFF);
        }
        self.memory.write_bytes(KEYS, &[0; 256]).unwrap();
        assert_eq!(api(ctx, self, "GetKeyboardState", &[KEYS]), 1);
        let state = self.memory.read_bytes(KEYS, 256).unwrap();
        line += " | kb";
        for (vk, key) in KEYS_READ {
            line += &format!(" {key} {:02X}", state[vk as usize]);
        }
        line += " | as";
        for (vk, key) in KEYS_READ {
            line += &format!(" {key} {:04X}", api(ctx, self, "GetAsyncKeyState", &[vk]) & 0x8000);
        }
        if message == WM_KEYDOWN || message == WM_SYSKEYDOWN {
            // PM_NOREMOVE | PM_NOYIELD of the window's key messages: how
            // Firefox looks for the key's character.
            if api(ctx, self, "PeekMessageA", &[NEXT, hwnd, WM_KEYDOWN, 0x0109, 2]) != 0 {
                let (next, wparam, lparam) = (self.memory.read_u32(NEXT + 4).unwrap(), self.memory.read_u32(NEXT + 8).unwrap(), self.memory.read_u32(NEXT + 12).unwrap());
                line += &format!(" | next {} {wparam:04x} {lparam:08x}", name_of(next));
            } else {
                line += " | next none";
            }
        }
        self.lines.push(line);
        if self.eat {
            return Some(0);
        }
        Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam))
    }
}

fn name_of(message: u32) -> &'static str {
    name(message).unwrap_or("other")
}

/// The probe's window, without a menu, in front with the focus.
fn window() -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
        // WS_OVERLAPPEDWINDOW | WS_VISIBLE
        shared.gui.windows.push(GuestWindow { hwnd: WINDOW, class: "Main".into(), wndproc: PROGRAM_PROC, style: 0x10CF_0000, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        shared.gui.active_hwnd = WINDOW;
        shared.gui.focus_hwnd = WINDOW;
    }
    ctx
}

/// Where a section's keys come from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// A program's SendInput, each key a call, as the probe typed them.
    SendInput,
    /// The keyboard, as the bare-metal desktop hands its keys on: the left
    /// or right key's virtual key, and the character the key types with
    /// the Shift held (its `keymap::Keyboard::character`: Alt takes none
    /// away).
    Keyboard,
    /// The headless runner's script: `k 18` for Alt, `k 16` for Shift (no
    /// side), `k 165` for the right Alt, no character named.
    Script,
}

/// One key of a section: `-- SendInput A5 ext down: 1`.
#[derive(Clone, Copy)]
struct Key {
    vk: u32,
    extended: bool,
    down: bool,
}

struct Section {
    title: &'static str,
    keys: Vec<Key>,
    /// The `T:` and `A:` lines (WM_MENUCHAR's without its menu handle).
    lines: Vec<String>,
}

/// The sections of one of the probe's two rounds.
fn sections(round: &str) -> Vec<Section> {
    let mut found: Vec<Section> = Vec::new();
    for line in ORACLE.lines().skip_while(|l| *l != round).skip(1).take_while(|l| !l.starts_with("#### ") && !l.starts_with("exit=")) {
        if let Some(title) = line.strip_prefix("## ") {
            found.push(Section { title, keys: Vec::new(), lines: Vec::new() });
            continue;
        }
        let section = found.last_mut().expect("a section's title first");
        if let Some(sent) = line.strip_prefix("-- SendInput ") {
            if sent.starts_with("Esc") {
                continue;
            }
            let words: Vec<&str> = sent.split(' ').collect();
            section.keys.push(Key { vk: u32::from_str_radix(words[0], 16).unwrap(), extended: words.contains(&"ext"), down: words.contains(&"down:") });
        } else if line.starts_with("A: WM_MENUCHAR ") {
            section.lines.push(line.rsplit_once(' ').unwrap().0.to_string());
        } else if line.starts_with("T: ") || line.starts_with("A: ") {
            section.lines.push(line.to_string());
        }
    }
    found
}

/// `key` typed by `source`; `shift`: whether Shift is held.
fn type_key(browser: &mut Browser, source: Source, key: Key, shift: bool) {
    let ctx = browser.ctx;
    match source {
        Source::SendInput => {
            browser.memory.write_bytes(INPUT, &[0; 28]).unwrap();
            browser.memory.write_u32(INPUT, 1).unwrap(); // INPUT_KEYBOARD
            let scan = api(ctx, browser, "MapVirtualKeyA", &[key.vk, 0]) as u16;
            browser.memory.write_bytes(INPUT + 4, &(key.vk as u16).to_le_bytes()).unwrap();
            browser.memory.write_bytes(INPUT + 6, &scan.to_le_bytes()).unwrap();
            // KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP
            browser.memory.write_u32(INPUT + 8, u32::from(key.extended) | if key.down { 0 } else { 2 }).unwrap();
            assert_eq!(api(ctx, browser, "SendInput", &[1, INPUT, 28]), 1);
        }
        Source::Keyboard => {
            let ch = (key.down && key.vk == 0x46).then_some(if shift { 0x46 } else { 0x66 });
            // (A key of the main block comes with the layout it was
            // typed in, `keymap::Keyboard::origin`.)
            let origin = (key.vk == 0x46).then(|| crate::win32::KeyOrigin { hkl: crate::win32::kbdlayout::current(), scan: 0x21, shift, ..Default::default() });
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: key.vk, down: key.down, ch, origin, given: None });
        }
        Source::Script => {
            let vk = match key.vk {
                0xA4 => 0x12,
                0xA0 => 0x10,
                vk => vk,
            };
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down: key.down, ch: None, origin: None, given: None });
        }
    }
}

/// The probe's message loop until nothing waits: TranslateMessage's
/// answer for each key and character message (`T:`), then the message
/// dispatched.
fn pump(browser: &mut Browser) {
    let ctx = browser.ctx;
    for _ in 0..200 {
        let Some(m) = fetch_message(ctx, browser, 0, 0, 0, true, false) else {
            return;
        };
        write_message(ctx, browser, MSG, m);
        let translated = api(ctx, browser, "TranslateMessage", &[MSG]);
        if is_key(m.message) {
            browser.lines.push(format!("T: {} {:04x} -> {translated}", name_of(m.message), m.wparam));
        }
        api(ctx, browser, "DispatchMessageA", &[MSG]);
    }
    panic!("the queue never emptied: {:?}", browser.lines);
}

/// One section replayed: its round and title, the lines OTW gives and
/// Windows'.
struct Replayed {
    round: &'static str,
    title: &'static str,
    otw: Vec<String>,
    windows: Vec<String>,
}

/// Both rounds' sections typed by `source`, one after another in one
/// program as the probe did (the keys' toggle bits go on from section to
/// section and from the first round to the second).
fn replay(source: Source) -> Vec<Replayed> {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let mut browser = Browser { ctx: &ctx, memory: Sparse::new(4), eat: true, lines: Vec::new() };
    let mut out = Vec::new();
    for round in [EAT, DEF] {
        browser.eat = round == EAT;
        for section in sections(round) {
            let mut shift = false;
            for &key in &section.keys {
                if key.vk == 0xA0 {
                    shift = key.down;
                }
                type_key(&mut browser, source, key, shift);
            }
            pump(&mut browser);
            out.push(Replayed { round, title: section.title, otw: std::mem::take(&mut browser.lines), windows: section.lines });
        }
    }
    out
}

/// The sections OTW is not held to. Alt going down twice before the
/// program takes a message: Windows hands the two over as one
/// WM_SYSKEYDOWN with a repeat count of 2, OTW as two. A plain F from the
/// script: it types the characters the script names (`k 70 f`), none
/// here.
fn left_out(source: Source, title: &str) -> bool {
    title == "Alt held (a repeat), let go" || (source == Source::Script && title == "F")
}

/// What of a line OTW is held to (None: not the line at all).
///
/// Not GetAsyncKeyState's part: the probe's keys were all up again
/// before its window took the first message (all 0 on Windows), while
/// OTW's keyboard is as far as the keys the program has taken.
///
/// Not the Alt bit of Alt's own release seen waiting behind its key-down
/// (PM_NOREMOVE): Windows shows it set there (0xE0380001) and clear once
/// the message is taken (0xC0380001); OTW shows it as it will be taken.
///
/// Not the menu loop DefWindowProc's SC_KEYMENU runs in a window without
/// a menu bar (WM_ENTERMENULOOP to WM_EXITMENULOOP, and the Esc the probe
/// typed to leave it): OTW starts none there.
fn held_to(line: &str) -> Option<String> {
    const LOOP: [&str; 6] = ["A: WM_ENTERMENULOOP ", "A: WM_EXITMENULOOP ", "A: WM_INITMENU ", "A: WM_MENUSELECT ", "A: WM_MENUCHAR ", "A: WM_CAPTURECHANGED "];
    if LOOP.iter().any(|name| line.starts_with(name)) || line.contains(" 001b ") {
        return None;
    }
    let mut line = line.replace(" | next WM_SYSKEYUP 0012 e", " | next WM_SYSKEYUP 0012 c");
    if let Some(from) = line.find(" | as") {
        let to = line.find(" | next").unwrap_or(line.len());
        line.replace_range(from..to, "");
    }
    Some(line)
}

/// Where OTW's lines of `round` differ from Windows', for every source.
fn differences(round: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for source in [Source::SendInput, Source::Keyboard, Source::Script] {
        for section in replay(source) {
            if section.round != round || left_out(source, section.title) {
                continue;
            }
            let otw: Vec<String> = section.otw.iter().filter_map(|l| held_to(l)).collect();
            let windows: Vec<String> = section.windows.iter().filter_map(|l| held_to(l)).collect();
            assert!(windows.len() >= 2 * section_keys(round, section.title), "{}: Windows' lines {windows:?}", section.title);
            if otw != windows {
                wrong.push(format!("{source:?}, {}:\n  OTW:\n    {}\n  Windows:\n    {}", section.title, otw.join("\n    "), windows.join("\n    ")));
            }
        }
    }
    wrong
}

/// How many keys the probe typed in a section.
fn section_keys(round: &str, title: &str) -> usize {
    sections(round).iter().find(|s| s.title == title).map_or(0, |s| s.keys.len())
}

/// Alt alone, Alt+F, Alt+Shift+F, the right Alt alone and with F, F10,
/// Alt+Down and F, in a window that answers its key messages itself (as
/// Firefox's does): each key and character message with its lParam (the
/// context code, the previous state and transition bits, the scan code
/// and the right Alt's extended bit), TranslateMessage's answer for each
/// (nonzero for a key message, 0 for a character), GetKeyState and
/// GetKeyboardState of Alt and its sides (their toggle bits too), and the
/// message waiting behind each key-down (Alt+F's WM_SYSCHAR 'f'), as
/// Windows gives them: typed by SendInput, by the keyboard as the
/// bare-metal desktop hands its keys on, and by the headless runner's
/// script, which names no character (`kd 18; k 70; ku 18`).
#[test]
fn a_window_handling_alt_itself_sees_what_windows_gives_it() {
    let wrong = differences(EAT);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same keys handed to DefWindowProc: the same messages, and its
/// WM_SYSCOMMAND SC_KEYMENU 0 when Alt, the right Alt or F10 is let go
/// alone and SC_KEYMENU with the letter after Alt+F's WM_SYSCHAR (after
/// Alt+Shift+F's the capital), none after Alt+Down.
#[test]
fn def_window_proc_makes_sc_keymenu_of_them_as_windows_does() {
    let wrong = differences(DEF);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let def = sections(DEF);
    let commands = |title: &str| -> Vec<String> { def.iter().find(|s| s.title == title).unwrap().lines.iter().filter(|l| l.starts_with("A: WM_SYSCOMMAND ")).cloned().collect() };
    assert_eq!(commands("Alt alone"), ["A: WM_SYSCOMMAND f100 00000000"]);
    assert_eq!(commands("Right Alt alone"), ["A: WM_SYSCOMMAND f100 00000000"]);
    assert_eq!(commands("F10"), ["A: WM_SYSCOMMAND f100 00000000"]);
    assert_eq!(commands("Alt+F"), ["A: WM_SYSCOMMAND f100 00000066"]);
    assert_eq!(commands("Alt+Shift+F"), ["A: WM_SYSCOMMAND f100 00000046"]);
    assert!(commands("Alt+Down").is_empty() && commands("F").is_empty());
}

/// The headless runner's script holding Alt names no character and the
/// key types its system character all the same, in the program's layout
/// and with the Shift held as the program has it; with Ctrl too it types
/// none, and alone none (the script names those).
#[test]
fn the_scripts_key_under_alt_types_its_system_character() {
    let _keyboard = Keyboard::new();
    let typed = |keys: &[(u32, bool)]| -> Vec<(u32, u32, u32)> {
        let ctx = window();
        let mut browser = Browser { ctx: &ctx, memory: Sparse::new(4), eat: true, lines: Vec::new() };
        for &(vk, down) in keys {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
        let mut chars = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut browser, 0, 0, 0, true, false) {
            write_message(&ctx, &mut browser, MSG, m);
            api(&ctx, &mut browser, "TranslateMessage", &[MSG]);
            if matches!(m.message, WM_CHAR | WM_SYSCHAR) {
                chars.push((m.message, m.wparam, m.lparam));
            }
        }
        chars
    };
    assert_eq!(typed(&[(0x12, true), (0x46, true), (0x46, false), (0x12, false)]), [(WM_SYSCHAR, 0x66, 0x2021_0001)], "kd 18; k 70; ku 18");
    assert_eq!(typed(&[(0x12, true), (0x10, true), (0x46, true), (0x46, false), (0x10, false), (0x12, false)]), [(WM_SYSCHAR, 0x46, 0x2021_0001)]);
    assert_eq!(typed(&[(0x12, true), (0x20, true), (0x20, false), (0x12, false)]), [(WM_SYSCHAR, 0x20, 0x2039_0001)], "Alt+Space");
    assert_eq!(typed(&[(0x12, true), (0x73, true), (0x73, false), (0x12, false)]), [], "Alt+F4 types nothing");
    assert_eq!(typed(&[(0x12, true), (0x28, true), (0x28, false), (0x12, false)]), [], "Alt+Down types nothing");
    assert_eq!(typed(&[(0x11, true), (0x12, true), (0x46, true), (0x46, false), (0x12, false), (0x11, false)]), [], "Ctrl+Alt+F");
    assert_eq!(typed(&[(0x46, true), (0x46, false)]), [], "a plain key: the script names its character");
    assert_eq!(typed(&[(0x11, true), (0x46, true), (0x46, false), (0x11, false)]), [(WM_CHAR, 0x06, 0x0021_0001)], "Ctrl+F, as before (#2136)");
}

/// TranslateMessage's answer: nonzero for the four key messages whether
/// the key types or not, 0 for a character message and any other.
#[test]
fn translate_message_answers_nonzero_for_key_messages_only() {
    let ctx = window();
    let mut browser = Browser { ctx: &ctx, memory: Sparse::new(4), eat: true, lines: Vec::new() };
    let mut answer = |message: u32, wparam: u32| {
        write_message(&ctx, &mut browser, MSG, GuestMessage { hwnd: WINDOW, message, wparam, lparam: 1 });
        api(&ctx, &mut browser, "TranslateMessage", &[MSG])
    };
    for (message, wparam) in [(WM_KEYDOWN, 0x25), (WM_KEYUP, 0x41), (WM_SYSKEYDOWN, 0x12), (WM_SYSKEYUP, 0x12), (WM_SYSKEYDOWN, 0x79)] {
        assert_eq!(answer(message, wparam), 1, "{message:#x} {wparam:#x}");
    }
    for message in [WM_CHAR, WM_SYSCHAR, WM_DEADCHAR, WM_SYSCOMMAND, WM_PAINT, WM_TIMER, WM_MOUSEMOVE, 0] {
        assert_eq!(answer(message, 0x66), 0, "{message:#x}");
    }
}

/// What the measurement settles, and Firefox needs (#2233).
#[test]
fn the_measured_lines_say_what_alt_gives_a_program() {
    let eat = sections(EAT);
    let lines = |title: &str| eat.iter().find(|s| s.title == title).map(|s| s.lines.clone()).unwrap();
    // Alt alone: a system key down and up, GetKeyState's Alt down in the
    // first and up in the second, TranslateMessage nonzero for both.
    let alone = lines("Alt alone");
    assert_eq!(alone[0], "T: WM_SYSKEYDOWN 0012 -> 1");
    assert!(alone[1].starts_with("A: WM_SYSKEYDOWN 0012 20380001 ks alt FF81 lalt FF81 ralt 0000 "), "{}", alone[1]);
    assert_eq!(alone[2], "T: WM_SYSKEYUP 0012 -> 1");
    assert!(alone[3].starts_with("A: WM_SYSKEYUP 0012 c0380001 ks alt 0001 lalt 0001 ralt 0000 "), "{}", alone[3]);
    // Alt+F: the F's WM_SYSCHAR 'f' waits behind its WM_SYSKEYDOWN, with
    // the key-down's lParam; TranslateMessage answers 0 for it.
    let alt_f = lines("Alt+F");
    assert!(alt_f[3].starts_with("A: WM_SYSKEYDOWN 0046 20210001 ") && alt_f[3].ends_with(" | next WM_SYSCHAR 0066 20210001"), "{}", alt_f[3]);
    assert_eq!(alt_f[4], "T: WM_SYSCHAR 0066 -> 0");
    assert!(lines("Alt+Shift+F").iter().any(|l| l == "T: WM_SYSCHAR 0046 -> 0"));
    // The right Alt (US layout): VK_MENU with the extended bit, the right
    // Alt down and the left not.
    assert!(lines("Right Alt alone")[1].starts_with("A: WM_SYSKEYDOWN 0012 21380001 ks alt FF80 lalt 0001 ralt FF81 "));
}
