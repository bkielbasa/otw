//! The program in use under the security screen (Ctrl+Alt+Del), the
//! locked screen, a session-ending screen, the User Account Control
//! prompt and the shell's own windows: the keys it gets after they go
//! (#2093).
//!
//! `Bench` does what the desktop does with each key and step
//! (baremetal's `key_event`, `shell_takes` and the activation step): the
//! keyboard's keys told to `keystate::held`, Ctrl+Alt+Del and the shell's
//! shortcuts through `Shell::take_for_shortcut`, the other keys to the
//! program while the shell does not want the keyboard, else to the shell;
//! then `Activation::step`'s answer carried out on the program (its
//! deactivation, its window activated again and the foreground given
//! back), and the program's thread pumping its messages through
//! DefWindowProc.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::activation::{Activation, Change};
use crate::win32::{ApiContext, GuestMemory, RawInput};

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_ACTIVATE: u32 = 0x0006;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_CLOSE: u32 = 0xF060;
const WM_NCHITTEST: u32 = 0x0084;

const LCTRL: u32 = 0xA2;
const LALT: u32 = 0xA4;
const DEL: u32 = 0x2E;
const ESC: u32 = 0x1B;
const ENTER: u32 = 0x0D;
const F4: u32 = 0x73;
const T: u32 = 0x54;
const TAB: u32 = 0x09;
const SPACE: u32 = 0x20;
const UP: u32 = 0x26;
const DOWN: u32 = 0x28;

const PROC: u32 = 0x40_9000;
const MAIN: u32 = 0x10;

/// The program's memory: its window procedure (at `PROC`) notes each
/// message it is sent and answers 0.
#[derive(Default)]
struct Program {
    memory: Option<crate::win32::nt6::testing::Sparse>,
    sent: Vec<(u32, u32, u32)>,
}

impl Program {
    fn memory(&mut self) -> &mut crate::win32::nt6::testing::Sparse {
        self.memory.get_or_insert_with(|| crate::win32::nt6::testing::Sparse::new(4))
    }
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory().read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory().write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory().write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        self.sent.push((args[1], args[2], args[3]));
        Some(if args[1] == WM_NCHITTEST { 1 } else { 0 })
    }
}

struct Bench {
    f: Fixture,
    activation: Activation,
    ctx: ApiContext,
    program: Program,
    /// How many programs the shell started, as `desktop::LAUNCHES` counts them.
    launches: u64,
    /// The keyboard's Ctrl, Alt and Shift, as the desktop's keyboard has them.
    mods: Mods,
    /// The key messages the program's window took, and whether it was
    /// sent SC_CLOSE.
    keys: Vec<(u32, u32)>,
}

impl Bench {
    /// The shell with a program's main window in front, active, with the
    /// focus and the foreground.
    fn new(tag: &str) -> Bench {
        crate::win32::keystate::held::forget();
        let mut f = fixture(tag);
        f.shell.focus_program();
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: MAIN, class: "Main".into(), wndproc: PROC, visible: true, width: 400, height: 300, ..Default::default() });
            // Activated by its thread, as from its taskbar button.
            assert!(crate::win32::user::activate_again(&mut shared.gui, MAIN));
        }
        let pid = ctx.shared.borrow().pid;
        crate::win32::foreground::set_by_user(pid, MAIN);
        let mut bench = Bench { f, activation: Activation::default(), ctx, program: Program::default(), launches: 0, mods: Mods::default(), keys: Vec::new() };
        bench.step();
        assert!(bench.in_front(), "the program is in use");
        bench
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// The program's window is the foreground one (its taskbar button
    /// the active one) and its active window.
    fn in_front(&self) -> bool {
        let fg = crate::win32::foreground::current();
        (fg.pid, fg.hwnd) == (self.pid(), MAIN) && self.ctx.shared.borrow().gui.active_hwnd == MAIN
    }

    /// A key from the keyboard, as the desktop takes it.
    fn key(&mut self, vk: u32, down: bool) {
        crate::win32::keystate::held::pressed(vk, down);
        match vk {
            LCTRL => self.mods.ctrl = down,
            LALT => self.mods.alt = down,
            _ => {}
        }
        let mods = self.mods;
        if vk == DEL && mods.ctrl && mods.alt {
            if down {
                let (_, typed) = self.f.shell.take_for_shortcut(true, mods, |shell| {
                    shell.security_options();
                    true
                });
                self.to_program(&typed);
            }
        } else if !self.f.shell.wants_keyboard() {
            self.to_program(&[(vk, down)]);
        } else if down && !matches!(vk, LCTRL | LALT) {
            let key = match vk {
                ESC => Key::Escape,
                ENTER => Key::Enter,
                DEL => Key::Delete,
                F4 => Key::F4,
                TAB => Key::Tab,
                UP => Key::Up,
                DOWN => Key::Down,
                _ => Key::Char(char::from_u32(vk).unwrap().to_ascii_lowercase()),
            };
            self.f.shell.key(key, mods);
        }
        self.step();
    }

    fn keys(&mut self, keys: &[(u32, bool)]) {
        for &(vk, down) in keys {
            self.key(vk, down);
        }
    }

    /// A shortcut of the shell's taken with `mods` held (Win+R: the logo
    /// key goes to no program).
    fn shortcut(&mut self, key: Key, mods: Mods) {
        let (_, typed) = self.f.shell.take_for_shortcut(true, mods, |shell| shell.key(key, mods));
        self.to_program(&typed);
        self.step();
    }

    fn to_program(&mut self, keys: &[(u32, bool)]) {
        for &(vk, down) in keys {
            self.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
    }

    /// The desktop's step (what `Activation` answers), then the program's
    /// thread takes its messages.
    fn step(&mut self) {
        let fg = crate::win32::foreground::current();
        let launches = self.launches + u64::from(self.f.shell.launch_pending());
        match self.activation.step(self.f.shell.has_focus(), self.f.shell.dialog_over_program(), true, (fg.pid, fg.hwnd), launches) {
            Change::None => {}
            Change::Deactivate => {
                crate::win32::foreground::set_by_user(0, 0);
                let mut shared = self.ctx.shared.borrow_mut();
                if shared.gui.active_hwnd != 0 {
                    shared.gui.pending_deactivate = true;
                }
            }
            Change::GiveBack { pid, hwnd } => {
                assert_eq!(pid, self.pid());
                if crate::win32::user::activate_again(&mut self.ctx.shared.borrow_mut().gui, hwnd) {
                    crate::win32::foreground::set_by_user(pid, hwnd);
                }
            }
        }
        if self.f.shell.take_hand_on() {
            crate::win32::foreground::shell_window_gone();
        }
        while let Some(m) = crate::win32::user::fetch_message(&self.ctx, &mut self.program, 0, 0, 0, true, false) {
            if matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
                self.keys.push((m.message, m.wparam));
            }
            if m.message == WM_SYSCOMMAND {
                self.program.sent.push((m.message, m.wparam, m.lparam));
            } else {
                crate::win32::user::def_window_proc(&self.ctx, &mut self.program, m.hwnd, m.message, m.wparam, m.lparam);
            }
        }
    }

    fn held(&self, vk: u32) -> bool {
        self.ctx.shared.borrow().gui.keys[vk as usize] & 0x80 != 0
    }

    fn activations(&self) -> Vec<u32> {
        self.program.sent.iter().filter(|m| m.0 == WM_ACTIVATE).map(|m| m.1 & 0xFFFF).collect()
    }

    /// Ctrl+Alt+Del over the program: the security screen takes the
    /// foreground from it (WM_ACTIVATE WA_INACTIVE) and it is typed no
    /// key-up (#2077).
    fn ctrl_alt_del(&mut self) {
        self.keys(&[(LCTRL, true), (LALT, true), (DEL, true)]);
        assert!(matches!(self.f.shell.power_screen(), Some(power::Screen::Options { .. })), "the security screen");
        assert!(!self.in_front() && self.activations().last() == Some(&0), "deactivated: {:x?}", self.program.sent);
        self.keys(&[(DEL, false), (LALT, false), (LCTRL, false)]);
        assert_eq!(self.keys, [(WM_KEYDOWN, 0x11), (WM_KEYDOWN, 0x12)], "Ctrl and Alt down, nothing more");
        assert!(self.held(0x11) && self.held(0x12), "its keys as it was routed them, meanwhile");
    }

    /// The program in front again with the keyboard's keys (Ctrl, Alt and
    /// Del up), and Ctrl+T then Alt+F4 reach it: Alt+F4 ends in SC_CLOSE.
    fn takes_the_next_keys(&mut self, what: &str) {
        assert!(self.in_front(), "{what}: the program's window is the foreground one again");
        assert_eq!(self.activations().last(), Some(&1), "{what}: WM_ACTIVATE WA_ACTIVE: {:x?}", self.program.sent);
        assert!(!self.held(0x11) && !self.held(0x12) && !self.held(DEL), "{what}: Ctrl, Alt and Del up for it");
        self.keys.clear();
        self.keys(&[(LCTRL, true), (T, true), (T, false), (LCTRL, false)]);
        assert_eq!(self.keys, [(WM_KEYDOWN, 0x11), (WM_KEYDOWN, T), (WM_KEYUP, T), (WM_KEYUP, 0x11)], "{what}: Ctrl+T");
        self.keys.clear();
        self.keys(&[(LALT, true), (F4, true), (F4, false), (LALT, false)]);
        assert_eq!(self.keys[..2], [(WM_SYSKEYDOWN, 0x12), (WM_SYSKEYDOWN, F4)], "{what}: Alt+F4 system keys");
        assert!(self.program.sent.iter().any(|&(m, w, _)| m == WM_SYSCOMMAND && w & 0xFFF0 == SC_CLOSE), "{what}: SC_CLOSE");
    }
}

/// #2093: Ctrl+Alt+Del then Esc. The screen took the foreground and the
/// keyboard from the program, and nothing gave them back when it went:
/// the program stayed inactive with no window of its own having the keys
/// (its taskbar button inactive), so Ctrl+T and Alt+F4 reached nothing.
#[test]
fn ctrl_alt_del_then_esc_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-esc");
    b.ctrl_alt_del();
    b.keys(&[(ESC, true), (ESC, false)]);
    assert!(b.f.shell.power_screen().is_none());
    b.takes_the_next_keys("Esc");
}

/// #2097: the security screen's Cancel has the keyboard focus when it
/// opens, so Enter closes it, and the program is in front again.
#[test]
fn ctrl_alt_del_then_enter_presses_cancel_and_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-enter");
    b.ctrl_alt_del();
    let screen = b.f.shell.power_screen().cloned().unwrap();
    let (_, buttons) = screen.layout(b.f.shell.screen);
    assert_eq!(screen.focused(), Some(buttons.len() - 1), "Cancel, the last button");
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(b.f.shell.power_screen().is_none(), "Enter pressed Cancel");
    b.takes_the_next_keys("Enter");
}

/// Tab and the arrows move the focus round the buttons (each a redraw),
/// Space presses the focused one.
#[test]
fn ctrl_alt_del_then_tab_and_arrows_move_the_focus_and_space_presses_it() {
    let mut b = Bench::new("sas-tab");
    b.ctrl_alt_del();
    let count = b.f.shell.power_screen().cloned().unwrap().layout(b.f.shell.screen).1.len();
    let focused = |b: &Bench| b.f.shell.power_screen().and_then(|s| s.focused());
    b.keys(&[(TAB, true), (TAB, false)]);
    assert_eq!(focused(&b), Some(0), "round to the first button");
    b.keys(&[(DOWN, true), (DOWN, false)]);
    assert_eq!(focused(&b), Some(1));
    b.keys(&[(UP, true), (UP, false), (UP, true), (UP, false)]);
    assert_eq!(focused(&b), Some(count - 1), "back round to Cancel");
    assert!(!b.in_front(), "the screen still up");
    b.keys(&[(SPACE, true), (SPACE, false)]);
    assert!(b.f.shell.power_screen().is_none(), "Space pressed Cancel");
    b.takes_the_next_keys("Space");
}

/// The same with the screen's Cancel clicked.
#[test]
fn ctrl_alt_del_then_cancel_clicked_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-cancel");
    b.ctrl_alt_del();
    let screen = b.f.shell.power_screen().cloned().unwrap();
    let (_, buttons) = screen.layout(b.f.shell.screen);
    click(&mut b.f.shell, center(*buttons.last().unwrap()));
    assert!(b.f.shell.power_screen().is_none(), "Cancel is the last button");
    b.step();
    b.takes_the_next_keys("Cancel");
}

/// Ctrl+Alt+Del, Lock, then the user unlocks: the program is in front
/// again, as after Win+L and unlocking.
#[test]
fn ctrl_alt_del_lock_then_unlock_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-lock");
    with_accounts(&mut b.f);
    create_first(&mut b.f, "Alice", "secret");
    b.f.shell.focus_program();
    b.step();
    assert!(b.in_front());
    b.ctrl_alt_del();
    b.keys(&[(0x4C, true), (0x4C, false)]);
    assert_eq!(b.f.shell.login_screen().map(|l| l.mode), Some(login::Mode::Locked));
    assert!(!b.in_front(), "locked");
    type_text(&mut b.f.shell, "secret");
    b.step();
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(!b.f.shell.login_shown(), "unlocked");
    b.takes_the_next_keys("unlocked");
    end_accounts();
}

/// A shut down the program holds up (the "programs are keeping it" screen)
/// cancelled: the session goes on and the program is in front again.
#[test]
fn a_shut_down_cancelled_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-shutdown");
    b.f.shell.show_power(Some(power::Screen::Blocked { ending: power::Ending::ShutDown, programs: vec![("PROGRAM.EXE".into(), power::Holding::Refused)] }));
    b.step();
    assert!(!b.in_front(), "the screen took the foreground");
    b.keys(&[(ESC, true)]);
    assert_eq!(b.f.shell.take_power_choice(), Some(power::Choice::Cancel));
    // (The desktop's session ending: the programs are told, the screen goes.)
    b.f.shell.show_power(None);
    b.key(ESC, false);
    b.takes_the_next_keys("shut down cancelled");
}

/// Ctrl+Alt+Del over the Run dialog over the program, then Esc: the Run
/// dialog has the keyboard again, and when it goes the program does.
#[test]
fn ctrl_alt_del_over_the_run_dialog_leaves_the_program_under_it_the_keyboard() {
    let mut b = Bench::new("sas-run");
    b.shortcut(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(b.f.shell.dialog_title(), Some("Run"));
    b.keys(&[(LCTRL, true), (LALT, true), (DEL, true), (DEL, false), (LALT, false), (LCTRL, false)]);
    assert!(b.f.shell.power_screen().is_some());
    b.keys(&[(ESC, true), (ESC, false)]);
    assert_eq!(b.f.shell.dialog_title(), Some("Run"), "back to the Run dialog");
    assert!(!b.in_front());
    b.keys(&[(ESC, true), (ESC, false)]);
    b.takes_the_next_keys("Run closed");
}

/// The Run dialog closed by Enter with nothing typed starts nothing: the
/// program under it is in front again (#654).
#[test]
fn the_run_dialog_closed_by_enter_starting_nothing_gives_the_program_its_keyboard_back() {
    let mut b = Bench::new("sas-run-enter");
    b.shortcut(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(b.f.shell.dialog_title(), Some("Run"));
    assert!(!b.in_front());
    b.f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    b.f.shell.key(Key::Backspace, Mods::default());
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(b.f.shell.dialog_title().is_none(), "closed");
    b.takes_the_next_keys("Run, Enter");
}

/// The User Account Control prompt over the program in use never takes
/// its foreground (#1812): the keys it took are the screen's, the program
/// is not deactivated and has the keyboard once it goes.
#[test]
fn the_uac_prompt_leaves_the_program_its_keyboard() {
    let mut b = Bench::new("sas-uac");
    with_accounts(&mut b.f);
    create_first(&mut b.f, "Alice", "secret");
    b.f.shell.focus_program();
    b.step();
    let asked = prompt::post_elevation("App Center", "C:\\Apps\\app-center-gui.exe", "Unknown", "Alice", true);
    assert!(b.f.shell.poll_prompts());
    b.step();
    assert!(b.f.shell.elevation_shown().is_some() && b.in_front());
    press(&mut b.f.shell, Key::Tab);
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert_eq!(prompt::take_elevation(asked), Some(elevation::Answer::consent()));
    assert!(b.f.shell.elevation_shown().is_none());
    // (Its WM_ACTIVATE is the one it had at the start.)
    b.takes_the_next_keys("UAC");
    end_accounts();
}

/// Task Manager opened by Ctrl+Shift+Esc over the program and closed by
/// its X: the program's window has the foreground again (#2058).
#[test]
fn task_manager_closed_by_its_x_gives_the_program_its_keyboard_back() {
    const LSHIFT: u32 = 0xA0;
    let mut b = Bench::new("sas-taskmgr");
    b.keys(&[(LCTRL, true), (LSHIFT, true)]);
    b.shortcut(Key::Escape, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(b.f.shell.task_manager().is_some() && !b.in_front());
    b.keys(&[(LSHIFT, false), (LCTRL, false)]);
    let close = b.f.shell.task_manager().unwrap().close_rect();
    click(&mut b.f.shell, center(close));
    assert!(b.f.shell.task_manager().is_none());
    b.step();
    b.takes_the_next_keys("Task Manager's X");
}

impl Bench {
    /// Carry out `desktop::launch_with`'s foreground step for a program
    /// the shell asked to start (`LAUNCHES += 1`, `foreground = (0, 0)`).
    fn take_launch(&mut self) -> LaunchRequest {
        let request = self.f.shell.take_launch().expect("the shell asked to start a program");
        self.launches += 1;
        crate::win32::foreground::set_by_user(0, 0);
        request
    }

    /// Start `C:\blender.exe` from the shell (via Run or the Menu) while
    /// the setup window is open; `blender.exe` exits with 1 before making
    /// a window, and the desktop shows its notice or crash box.
    fn blender_failed(&mut self, via_run: bool, stopped: bool) {
        std::fs::write(disk(&self.f, "blender.exe"), b"MZ").unwrap();
        if via_run {
            self.shortcut(Key::Char('r'), Mods { logo: true, ..Mods::default() });
            self.f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
            self.f.shell.key(Key::Backspace, Mods::default());
            type_text(&mut self.f.shell, "C:\\blender.exe");
            self.keys(&[(ENTER, true), (ENTER, false)]);
        } else {
            self.f.shell.key(Key::Logo, Mods::default());
            type_text(&mut self.f.shell, "C:\\blender.exe");
            self.keys(&[(ENTER, true), (ENTER, false)]);
        }
        assert_eq!(self.take_launch().name, "blender.exe");
        if stopped {
            self.f.shell.show_stopped("blender.exe", "blender.exe has stopped working.");
        } else {
            self.f.shell.show_message("blender.exe", "blender.exe exited with code 1.");
        }
        self.step();
        assert_eq!(self.f.shell.dialog_title(), Some("blender.exe"));
        assert!(!self.in_front() && self.activations().last() == Some(&0), "the setup window is inactive while the box is up");
        self.keys.clear();
        self.keys(&[(T, true), (T, false)]);
        assert!(self.keys.is_empty(), "keys while the box is up do not reach the setup window");
    }
}

/// #2718: with PeaZip's setup open, `blender.exe` started from the shell
/// exits with code 1 before showing a window and the shell shows
/// `'blender.exe exited with code 1.'`. Dismissed by OK, Enter, Escape,
/// Space or its close button (and likewise for a `"has stopped working"`
/// box), the setup window becomes active again and takes the next keys.
#[test]
fn a_message_box_after_a_started_program_exits_with_an_error_gives_the_open_program_its_keyboard_back() {
    let mut b = Bench::new("notice-2718");
    for (how, via_run, stopped) in [
        ("OK clicked", false, false),
        ("Enter", true, false),
        ("Escape", false, false),
        ("Space", true, false),
        ("close button", false, false),
        ("Stopped clicked", false, true),
        ("Stopped Space", true, true),
    ] {
        b.blender_failed(via_run, stopped);
        match how {
            "OK clicked" => {
                let ok = b.f.shell.dialog_button_rect("OK").unwrap();
                click(&mut b.f.shell, center(ok));
                b.step();
            }
            "Enter" => b.keys(&[(ENTER, true), (ENTER, false)]),
            "Escape" => b.keys(&[(ESC, true), (ESC, false)]),
            "Space" | "Stopped Space" => b.keys(&[(SPACE, true), (SPACE, false)]),
            "close button" => {
                let dialog = b.f.shell.dialog.as_ref().unwrap();
                let close = dialog.on_screen(Shell::dialog_close_rect(dialog));
                click(&mut b.f.shell, center(close));
                b.step();
            }
            "Stopped clicked" => {
                let close = b.f.shell.dialog_button_rect("Close program").unwrap();
                click(&mut b.f.shell, center(close));
                b.step();
            }
            _ => unreachable!(),
        }
        assert!(b.f.shell.dialog_title().is_none(), "{how}: closed");
        b.takes_the_next_keys(how);
    }
}

/// #2718: when two shell message boxes arrive, answering the top one
/// brings up the other (keeping the keyboard from the program), and
/// answering the last gives the open program its keyboard back.
#[test]
fn queued_shell_message_boxes_stay_until_each_is_answered_and_then_give_the_program_its_keyboard_back() {
    let mut b = Bench::new("notice-2718-two");
    b.blender_failed(false, false);
    b.f.shell.show_message("helper.exe", "helper.exe exited with code 2.");
    b.step();
    assert_eq!(b.f.shell.dialog_title(), Some("helper.exe"));
    assert_eq!(b.f.shell.dialogs_under_titles(), ["blender.exe"]);
    let ok = b.f.shell.dialog_button_rect("OK").unwrap();
    click(&mut b.f.shell, center(ok));
    b.step();
    assert_eq!(b.f.shell.dialog_title(), Some("blender.exe"), "the earlier notice comes back");
    assert!(!b.in_front(), "the setup window waits until the last notice goes");
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(b.f.shell.dialog_title().is_none());
    b.takes_the_next_keys("second notice");
}

/// #2718: a program started over the open one asks to go through the
/// firewall before it has a window. "Allow access" closes the question
/// and takes the User Account Control screen; agreed to there, the open
/// program gets its keyboard back, as when it is refused.
#[test]
fn a_question_allowed_on_the_uac_screen_gives_the_open_program_its_keyboard_back() {
    let mut b = Bench::new("notice-2718-uac");
    with_accounts(&mut b.f);
    create_first(&mut b.f, "Alice", "secret");
    b.f.shell.focus_program();
    b.step();
    // (The shell started server.exe: the foreground is nobody's.)
    crate::win32::foreground::set_by_user(0, 0);
    b.launches += 1;
    let asked = prompt::post_change("OTW Firewall", "Blocked.", "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    assert!(b.f.shell.poll_prompts());
    b.step();
    assert!(b.f.shell.prompt_shown().is_some() && !b.in_front());
    b.f.shell.question_looked_at();
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(b.f.shell.elevation_shown().is_some() && !b.in_front(), "not under the screen");
    press(&mut b.f.shell, Key::Char('y'));
    b.step();
    assert_eq!(prompt::take_answer(asked), Some(0));
    b.takes_the_next_keys("allowed");
    end_accounts();
}

/// #2718: a box closed by a key and another shown before the desktop's
/// step (it takes the keys, then the notices): the program is not
/// activated under the new box, but when that one closes.
#[test]
fn a_box_shown_in_the_step_another_closed_keeps_the_program_inactive() {
    let mut b = Bench::new("notice-2718-same-step");
    b.blender_failed(false, false);
    b.f.shell.key(Key::Enter, Mods::default());
    b.f.shell.show_message("helper.exe", "helper.exe exited with code 2.");
    b.step();
    assert_eq!(b.f.shell.dialog_title(), Some("helper.exe"));
    assert!(!b.in_front(), "not under the box");
    b.keys(&[(ENTER, true), (ENTER, false)]);
    b.takes_the_next_keys("the box after it");
}

/// Alt+Space (a window's menu on Windows) presses no button of a shell
/// message box, as Space alone does: a question is not answered Yes. (The
/// launcher's shortcut until the user moves it.)
#[test]
fn alt_space_presses_no_button_of_a_shell_message_box() {
    let mut b = Bench::new("notice-2718-alt-space");
    b.f.shell.set_launcher_hotkey(crate::shell::launcher::model::Hotkey::CTRL_SPACE);
    b.f.shell.offer_to_open("OTW", "Show the report?", parse_path("C:\\OTW\\CRASH.TXT"));
    b.step();
    b.keys(&[(LALT, true), (SPACE, true), (SPACE, false), (LALT, false)]);
    assert_eq!(b.f.shell.dialog_title(), Some("OTW"), "still asking");
    b.keys(&[(ESC, true), (ESC, false)]);
    assert!(b.f.shell.dialog_title().is_none());
}

/// #2718, #654: Run starting a program must leave the foreground free for
/// that program rather than handing it back to the window under Run.
#[test]
fn run_starting_a_program_hands_nothing_back_to_the_window_under_it() {
    let mut b = Bench::new("notice-2718-launch");
    std::fs::write(disk(&b.f, "app.exe"), b"MZ").unwrap();
    b.shortcut(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    b.f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    b.f.shell.key(Key::Backspace, Mods::default());
    type_text(&mut b.f.shell, "C:\\app.exe");
    b.keys(&[(ENTER, true), (ENTER, false)]);
    assert!(!b.in_front(), "waiting for app.exe's window, not handed back");
    assert_eq!(b.take_launch().name, "app.exe");
}

/// #2718: when no guest program is left after a failed start, closing the
/// shell's message box leaves the open shell window (Settings, Explorer)
/// or the desktop with the keyboard.
#[test]
fn a_shell_message_box_with_no_program_left_leaves_the_open_shell_window_or_desktop_the_keyboard() {
    let mut f = fixture("notice-2718-empty");
    // Settings open, a program started and exited with 1: Settings gets it back.
    assert!(f.shell.key(Key::Char('i'), Mods { logo: true, ..Mods::default() }));
    assert_eq!(f.shell.focus, Focus::Settings);
    f.shell.focus_program();
    f.shell.show_message("blender.exe", "blender.exe exited with code 1.");
    f.shell.program_exited(None);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(f.shell.focus, Focus::Settings);
    assert!(f.shell.has_focus() && f.shell.wants_keyboard() && !f.shell.take_hand_on());
    f.shell.close_settings();
    // Minimized Explorer and no other window: the desktop gets it, not the minimized window.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.execute(Command::Minimize, Place::Explorer);
    f.shell.focus_program();
    f.shell.show_message("blender.exe", "blender.exe exited with code 1.");
    f.shell.program_exited(None);
    let ok = f.shell.dialog_button_rect("OK").unwrap();
    click(&mut f.shell, center(ok));
    assert_eq!(f.shell.focus, Focus::Desktop);
    assert!(f.shell.has_focus() && f.shell.wants_keyboard() && !f.shell.take_hand_on());
}
