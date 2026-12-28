//! RegisterHotKey, UnregisterHotKey and WM_HOTKEY against what Windows
//! Server 2022 gave `scripts/windows-oracle/hotkey2438.c` (run
//! 52308563644, `testdata/hotkey2438-windows.txt`, #2438): the probe's
//! two processes are two test processes here, a 64-bit and a 32-bit one
//! each way round, calling the functions as programs do.
//!
//! The probe's keys are typed as the bare-metal desktop types them: each
//! is asked about ([`key`]) when it is typed, and is the foreground
//! process's input when it is nobody's hot key. So the messages come in
//! Windows' order (the hot key before the keys typed around it, taken
//! later). `a_process_without_a_desktop_...` types into a process's own
//! input instead, as the headless runner and SendInput there do.
//!
//! Not replayed: the `LL` lines (a hook that swallows the key is the
//! key never asked about: the producers ask only about what the hooks let
//! go), `clipboard` (the screenshot is the shell's), WM_CHAR (nothing
//! here translates) and what B's waits said right after it took a hot key
//! (a wait that ended for the hot key taken: mwmo2497.c, which asked the
//! same of a posted WM_HOTKEY, could not repeat it). Of Print Screen and
//! the logo key only the hot keys are compared: which key messages a
//! window gets of them is the keyboard's business, not the hot keys'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, GuestMemory, GuestWindow};

const ORACLE: &str = include_str!("testdata/hotkey2438-windows.txt");
const U32: &str = "USER32.dll";
const MSG: u32 = 0x2_0000;
const WM_APP_1: u32 = 0x8001;
const BAD: u32 = 0x12345;
/// QS_TIMER in both words: a timer of Windows' own showed in one line.
const TIMER_BITS: u32 = 0x0010_0010;

/// A test process's memory, with the thread that calls.
struct Program {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// A process with a top-level window made by its first thread.
struct Process {
    ctx: ApiContext,
    program: Program,
    pid: u32,
    x64: bool,
    first: u32,
    second: u32,
    hwnd: u32,
}

fn add_window(process: &Process, hwnd: u32, thread: u32) {
    process.ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, thread, visible: true, width: 100, height: 100, ..Default::default() });
    kobj::with(|k| k.add_window(hwnd, process.pid));
}

fn process(x64: bool) -> Process {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(1, false));
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().x64 = x64;
    let (first, second) = (crate::win32::tid::first_thread(pid), crate::win32::tid::new_thread(pid));
    let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
    let process = Process { ctx, program: Program { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: first }, pid, x64, first, second, hwnd };
    add_window(&process, hwnd, first);
    process
}

/// `name` of USER32 as `thread` of the process calls it: its answer, and
/// the last error after it (0 was set before).
fn call(process: &mut Process, thread: u32, name: &str, args: &[u32]) -> (u32, u32) {
    process.program.thread = thread;
    process.ctx.shared.borrow_mut().last_error = 0;
    let import = ImportName::ByName(name.into());
    let value = if process.x64 {
        let wide = Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(&process.ctx, &mut process.program, U32, &import, &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        assert_eq!(SystemCalls::arg_count(&process.ctx, U32, &import), Some(args.len()), "{name}'s stack arguments");
        SystemCalls::call(&process.ctx, &mut process.program, U32, &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name} (32-bit)")).value
    };
    (value, process.ctx.shared.borrow().last_error)
}

/// A message as the probe prints it: its name, the window it is for (a
/// hot key's), wParam whole and lParam.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Got {
    name: &'static str,
    hwnd: u32,
    wparam: u64,
    lparam: u32,
}

fn name_of(message: u32) -> Option<&'static str> {
    Some(match message {
        0x0100 => "KEYDOWN",
        0x0101 => "KEYUP",
        0x0104 => "SYSKEYDOWN",
        0x0105 => "SYSKEYUP",
        WM_HOTKEY => "HOTKEY",
        WM_APP_1 => "APP",
        _ => return None,
    })
}

fn got(name: &'static str, hwnd: u32, wparam: u64, lparam: u32) -> Got {
    match name {
        "HOTKEY" => Got { name, hwnd, wparam, lparam },
        "APP" => Got { name, hwnd: 0, wparam: 0, lparam: 0 },
        _ => Got { name, hwnd: 0, wparam, lparam: 0 },
    }
}

/// PeekMessageW by `thread`: whether there was one, and the message.
fn peek(process: &mut Process, thread: u32, hwnd: u32, range: (u32, u32), flags: u32) -> Option<(u32, u32, u64, u32)> {
    let (found, _) = call(process, thread, "PeekMessageW", &[MSG, hwnd, range.0, range.1, flags]);
    if found == 0 {
        return None;
    }
    let memory = &mut process.program.memory;
    let word = |memory: &mut Sparse, at: u32| memory.read_u32(MSG + at).unwrap();
    Some(if process.x64 {
        (word(memory, 0), word(memory, 8), u64::from(word(memory, 20)) << 32 | u64::from(word(memory, 16)), word(memory, 24))
    } else {
        (word(memory, 0), word(memory, 4), u64::from(word(memory, 8)), word(memory, 12))
    })
}

/// Every message waiting for the process's first thread, taken; those
/// the probe prints.
fn drain(process: &mut Process) -> Vec<Got> {
    let mut all = Vec::new();
    let thread = process.first;
    while let Some((hwnd, message, wparam, lparam)) = peek(process, thread, 0, (0, 0), 1) {
        if let Some(name) = name_of(message) {
            all.push(got(name, hwnd, wparam, lparam));
        }
        assert!(all.len() < 100, "messages without end");
    }
    all
}

/// The probe's two processes, and the window of B's second thread.
struct Two {
    a: Process,
    b: Process,
    t: u32,
}

impl Two {
    fn hwnd(&self, name: &str) -> u32 {
        match name {
            "A" => self.a.hwnd,
            "B" => self.b.hwnd,
            "T" => self.t,
            "0" => 0,
            "bad" => BAD,
            other => panic!("window {other}"),
        }
    }

    /// A `got` line as a message: a 32-bit process's wParam is 32 bits.
    fn expected(&self, of_b: bool, line: &str) -> Option<Got> {
        let x64 = if of_b { self.b.x64 } else { self.a.x64 };
        let words: Vec<&str> = line.split(' ').collect();
        let name = name_of_text(words[2])?;
        Some(if name == "HOTKEY" {
            let field = |at: usize| words[at].split_once('=').unwrap().1;
            let wparam = u64::from_str_radix(field(4), 16).unwrap();
            got(name, self.hwnd(field(3)), if x64 { wparam } else { wparam & 0xFFFF_FFFF }, u32::from_str_radix(field(5), 16).unwrap())
        } else if name == "APP" {
            got(name, 0, 0, 0)
        } else {
            got(name, 0, u64::from_str_radix(words[3], 16).unwrap(), 0)
        })
    }
}

fn name_of_text(text: &str) -> Option<&'static str> {
    ["KEYDOWN", "KEYUP", "SYSKEYDOWN", "SYSKEYUP", "HOTKEY", "APP"].into_iter().find(|name| *name == text)
}

/// `reg hwnd=A id=1 mods=0003 vk=4B -> 1 0` and `unreg hwnd=A id=1 -> 1 0`
/// (after the `B ` of process B's): the call's arguments and the answer.
fn registration(two: &Two, line: &str) -> (&'static str, Vec<u32>, (u32, u32)) {
    let (call, answer) = line.split_once(" -> ").unwrap();
    let (result, error) = answer.split_once(' ').unwrap();
    let mut words = call.split(' ');
    let name = if words.next() == Some("reg") { "RegisterHotKey" } else { "UnregisterHotKey" };
    let fields: Vec<&str> = words.map(|w| w.split_once('=').unwrap().1).collect();
    let mut args = vec![two.hwnd(fields[0]), fields[1].parse::<i32>().unwrap() as u32];
    for field in &fields[2..] {
        args.push(u32::from_str_radix(field, 16).unwrap());
    }
    (name, args, (result.parse().unwrap(), error.parse().unwrap()))
}

/// The keys of a `type +A2 +4B -4B -A2` line: asked about as the desktop
/// asks, and the foreground process A's input when nobody's hot key.
/// `kept`: a key a low-level hook kept (never asked about, told of as
/// `llhook::poll` does).
fn type_keys(two: &Two, line: &str, kept: Option<u32>) {
    for word in line.split(' ').skip(1) {
        let (down, vk) = (word.starts_with('+'), u32::from_str_radix(&word[1..], 16).unwrap());
        if kept == Some(vk) {
            if down {
                swallowed(vk);
            }
            continue;
        }
        if key(vk, down) {
            continue;
        }
        two.a.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
}

/// The test is the desktop until it is dropped.
struct Desktop;

impl Drop for Desktop {
    fn drop(&mut self) {
        testing_desktop(false);
    }
}

fn replay(a_x64: bool, b_x64: bool) {
    testing_reset();
    testing_desktop(true);
    let _desktop = Desktop;
    let (a, b) = (process(a_x64), process(b_x64));
    let t = b.hwnd + 0x10;
    add_window(&b, t, b.second);
    {
        let mut shared = a.ctx.shared.borrow_mut();
        shared.gui.active_hwnd = a.hwnd;
        shared.gui.focus_hwnd = a.hwnd;
    }
    let mut two = Two { a, b, t };
    let a_hwnd = two.a.hwnd;
    let lines: Vec<&str> = ORACLE.lines().skip(1).collect();
    let (mut section, mut a_thread) = ("", two.a.first);
    let (mut replayed, mut waits) = (0, 0);
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        let what = format!("{section}: line {} `{line}` (A {}-bit, B {}-bit)", at + 1, if a_x64 { 64 } else { 32 }, if b_x64 { 64 } else { 32 });
        if let Some(title) = line.strip_prefix("## ") {
            section = title;
            a_thread = two.a.first;
            match title {
                "keys: a posted message before the hot key" => assert_eq!(call(&mut two.a, a_thread, "PostMessageW", &[a_hwnd, WM_APP_1, 0, 0]).0, 1),
                "two processes: B ended" => {
                    kobj::with(|k| k.end(two.b.pid, 0));
                }
                _ => {}
            }
        } else if line == "== a second thread of A" {
            a_thread = two.a.second;
        } else if line.starts_with("reg ") || line.starts_with("unreg ") || line.starts_with("B reg ") {
            let of_b = line.starts_with("B ");
            let (name, args, windows) = registration(&two, line.trim_start_matches("B "));
            let (process, thread) = if of_b {
                // (Its second thread registered ids 3 and 4.)
                let thread = if matches!(args[1], 3 | 4) { two.b.second } else { two.b.first };
                (&mut two.b, thread)
            } else {
                (&mut two.a, a_thread)
            };
            let (result, error) = call(process, thread, name, &args);
            assert_eq!((result, if result == 0 { error } else { 0 }), windows, "{what}");
            replayed += 1;
            // (The second thread of A ends after its last call.)
            if a_thread == two.a.second && args[1] == 43 {
                crate::win32::sync::thread_exited(&two.a.ctx, two.a.second, 0);
                a_thread = two.a.first;
            }
        } else if line.starts_with("type ") {
            let swallowed = (section == "keys: a low-level hook that swallows K").then_some(0x4B);
            type_keys(&two, line, swallowed);
            if section == "keys: a posted message behind the hot key" {
                assert_eq!(call(&mut two.a, a_thread, "PostMessageW", &[a_hwnd, WM_APP_1, 0, 0]).0, 1);
            }
        } else if line.starts_with("A queue: ") || line.starts_with("B queue") {
            let process = if line.starts_with("A ") { &mut two.a } else { &mut two.b };
            let windows = u32::from_str_radix(line.rsplit_once(' ').unwrap().1, 16).unwrap();
            let thread = process.first;
            // (Its two waits for one kind of input, with no time.)
            for (kind, mask) in [("wait QS_POSTMESSAGE ", 0x0008), ("wait QS_HOTKEY ", 0x0080)] {
                let Some((_, rest)) = line.split_once(kind) else { continue };
                let windows: u32 = rest.split(',').next().unwrap().parse().unwrap();
                assert_eq!(call(process, thread, "MsgWaitForMultipleObjects", &[0, 0, 0, 0, mask]).0, windows, "{kind}: {what}");
                waits += 1;
            }
            let (status, _) = call(process, thread, "GetQueueStatus", &[0x04FF]);
            assert_eq!(format!("{:08X}", status & !TIMER_BITS), format!("{:08X}", windows & !TIMER_BITS), "{what}");
            replayed += 1;
        } else if line.starts_with("A got ") || line.starts_with("B got ") {
            let of_b = line.starts_with("B ");
            let prefix = &line[..6];
            // The run of this process's lines, and what it has.
            at -= 1;
            let mut windows = Vec::new();
            while at < lines.len() && lines[at].starts_with(prefix) {
                windows.extend(two.expected(of_b, lines[at]));
                at += 1;
                replayed += 1;
            }
            let mut ours = drain(if of_b { &mut two.b } else { &mut two.a });
            if section.starts_with("Print Screen") || section.starts_with("the logo key's") {
                windows.retain(|m| m.name == "HOTKEY");
                ours.retain(|m| m.name == "HOTKEY");
            }
            assert_eq!(ours, windows, "{what}");
        } else if let Some(peeked) = line.strip_prefix("B peek ") {
            let (how, windows) = peeked.split_once(" -> ").unwrap();
            let (hwnd, range, kinds) = match how {
                "PM_QS_INPUT" => (0, (0, 0), 0x0407),
                "PM_QS_SENDMESSAGE" => (0, (0, 0), 0x0040),
                "PM_QS_PAINT" => (0, (0, 0), 0x0020),
                "PM_QS_POSTMESSAGE" => (0, (0, 0), 0x0098),
                "WM_KEYFIRST..WM_KEYLAST" => (0, (0x0100, 0x0109), 0),
                "WM_HOTKEY" => (0, (WM_HOTKEY, WM_HOTKEY), 0),
                "window B" => (two.b.hwnd, (0, 0), 0),
                "window -1 (the thread's)" => (u32::MAX, (0, 0), 0),
                other => panic!("{other}"),
            };
            let thread = two.b.first;
            let found = peek(&mut two.b, thread, hwnd, range, kinds << 16).is_some();
            assert_eq!(u32::from(found), windows.parse::<u32>().unwrap(), "{what}");
            replayed += 1;
        } else if line == "B DestroyWindow B: 1" {
            crate::win32::user::testing_destroy_window_record(&two.b.ctx, two.b.hwnd);
        } else if line == "B's second thread ended" {
            crate::win32::sync::thread_exited(&two.b.ctx, two.b.second, 0);
        }
    }
    assert_eq!(replayed, 367, "the lines replayed");
    let of_lines: usize = lines.iter().filter(|line| line.contains(" queue: ")).map(|line| line.matches("wait QS_").count()).sum();
    assert_eq!((waits, of_lines), (50, 50), "the waits replayed");
    kobj::with(|k| k.end(two.a.pid, 0));
    testing_reset();
}

#[test]
fn hot_keys_are_registered_typed_and_told_as_windows_does_a_64_bit_program_and_a_32_bit_one() {
    replay(true, false);
}

#[test]
fn hot_keys_are_registered_typed_and_told_as_windows_does_a_32_bit_program_and_a_64_bit_one() {
    replay(false, true);
}

#[test]
fn a_process_without_a_desktop_asks_about_its_keys_as_it_takes_them() {
    testing_reset();
    let (mut a, mut b) = (process(true), process(false));
    {
        let mut shared = a.ctx.shared.borrow_mut();
        shared.gui.active_hwnd = a.hwnd;
        shared.gui.focus_hwnd = a.hwnd;
    }
    let (a_first, b_first, a_hwnd) = (a.first, b.first, a.hwnd);
    // A's own hot key, Ctrl+K under its window; B's, Ctrl+J for its thread.
    assert_eq!(call(&mut a, a_first, "RegisterHotKey", &[a_hwnd, 5, MOD_CONTROL, 0x4B]).0, 1);
    assert_eq!(call(&mut b, b_first, "RegisterHotKey", &[0, 6, MOD_CONTROL | MOD_NOREPEAT, 0x4A]).0, 1);
    // The script's keys (no side), or SendInput's: A's input.
    for (vk, down) in [(0x11, true), (0x4B, true), (0x4B, false), (0x4A, true), (0x4A, true), (0x4A, false), (0x4C, true), (0x4C, false), (0x11, false)] {
        a.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    let mut keys = drain(&mut a);
    // (The hot key is posted as the key is taken: it comes after the
    // keys taken before it.)
    let hot: Vec<Got> = keys.iter().filter(|m| m.name == "HOTKEY").cloned().collect();
    keys.retain(|m| m.name != "HOTKEY");
    assert_eq!(hot, [got("HOTKEY", a.hwnd, 5, 0x004B_0002)]);
    let typed = |name, vk| got(name, 0, vk, 0);
    assert_eq!(keys, [typed("KEYDOWN", 0x11), typed("KEYUP", 0x4B), typed("KEYUP", 0x4A), typed("KEYDOWN", 0x4C), typed("KEYUP", 0x4C), typed("KEYUP", 0x11)], "neither hot key's key going down");
    assert_eq!(drain(&mut b), [got("HOTKEY", 0, 6, 0x004A_0002)], "once: MOD_NOREPEAT");
    // B ends: its combination is anyone's.
    kobj::with(|k| k.end(b.pid, 0));
    assert_eq!(call(&mut a, a_first, "RegisterHotKey", &[0, 7, MOD_CONTROL, 0x4A]), (1, 0));
    kobj::with(|k| k.end(a.pid, 0));
    testing_reset();
}

#[test]
fn the_shells_own_combinations_are_taken_and_the_rest_are_a_programs() {
    let taken = [(MOD_CONTROL | MOD_ALT, 0x2E), (MOD_ALT, 0x09), (MOD_CONTROL | MOD_SHIFT, 0x1B), (MOD_ALT, 0x73), (0, 0x7B), (MOD_WIN, 0x52), (MOD_WIN | MOD_SHIFT, 0x53), (MOD_WIN | MOD_ALT, 0x44), (MOD_WIN, 0x20), (MOD_WIN, 0x2C), (MOD_WIN, 0x35)];
    for (mods, vk) in taken {
        assert!(shell_owns(mods, vk), "{mods:#x} {vk:#x}");
        assert_eq!(register(1, 1, 0, Window::Thread, 1, mods | MOD_NOREPEAT, vk), Err(ERROR_HOTKEY_ALREADY_REGISTERED), "{mods:#x} {vk:#x}");
    }
    // Print Screen, Alt+Print Screen, Alt+Space, Alt+Esc, the logo key
    // with F9, with D, with S; a media key.
    for (mods, vk) in [(0, 0x2C), (MOD_ALT, 0x2C), (MOD_ALT, 0x20), (MOD_ALT, 0x1B), (MOD_WIN, 0x78), (MOD_WIN, 0x44), (MOD_WIN, 0x53), (0, 0xB3)] {
        assert!(!shell_owns(mods, vk), "{mods:#x} {vk:#x}");
    }
}
