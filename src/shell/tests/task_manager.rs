//! Task Manager and programs that stop responding.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Task Manager and programs that stop responding ──────────────────────

/// A program's description, as its process would publish it (`procs`).
fn running(name: &str, token: crate::win32::security::Token) -> crate::win32::procs::Info {
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let info = crate::win32::procs::Info {
        pid,
        path: format!("C:\\Program Files\\{name}"),
        token,
        threads: vec![1],
        windows: vec![crate::win32::procs::Window { hwnd: 0x30_0002 + pid, thread: 1, title: format!("{name} - window"), visible: true }],
        ..Default::default()
    };
    crate::win32::procs::put(info.clone());
    info
}

fn task_row(shell: &Shell, pid: u32) -> Rect {
    let window = shell.task_manager().expect("open");
    let index = window.rows.iter().position(|r| r.pid == pid).expect("listed");
    window.row_rect(index).expect("shown")
}

#[test]
fn ctrl_shift_escape_and_the_menu_open_task_manager_over_the_other_windows() {
    let mut f = fixture("taskmgr-open");
    let info = running("ALPHA.EXE", Token::legacy());
    f.shell.key(Key::Escape, Mods { ctrl: true, shift: true, ..Mods::default() });
    let window = f.shell.task_manager().expect("Ctrl+Shift+Esc opens it");
    assert!(window.rows.iter().any(|r| r.pid == info.pid && r.title == "ALPHA.EXE - window"));
    assert!(!f.shell.menu_open(), "not the Menu button's menu");
    // It has the keyboard: keys move its selection, a program gets none.
    assert!(f.shell.wants_keyboard() && f.shell.has_focus());
    press(&mut f.shell, Key::Down);
    assert!(f.shell.task_manager().unwrap().selected.is_some());
    // It stays on top: a click in it is its own, even over the folder window.
    f.shell.open_settings_home();
    let (x, y) = center(f.shell.task_manager().unwrap().tab_rect(taskmgr::Tab::Performance));
    click(&mut f.shell, (x, y));
    assert_eq!(f.shell.task_manager().unwrap().tab, taskmgr::Tab::Performance);
    let (x, y) = center(f.shell.task_manager().unwrap().close_rect());
    click(&mut f.shell, (x, y));
    assert!(f.shell.task_manager().is_none());
    // The Menu button's menu, and its search, have it.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Task Manager");
    assert!(f.shell.task_manager().is_some());
    crate::win32::procs::terminate(info.pid, 0);
}

/// #2058: Task Manager (its own process's window on Windows) closed while
/// it has the keyboard over the program in use: the program's window
/// that had the foreground before it gets it back (the desktop asks,
/// `take_hand_on`), as when any foreground window is destroyed (measured:
/// sendmsg.c `after`). Opened over the desktop or the folder window in
/// use, those keep the keyboard; with the program picked meanwhile (a
/// click into it), nothing is handed on.
#[test]
fn task_manager_closed_over_the_program_in_use_hands_the_keyboard_back_to_it() {
    let alt_f4 = |shell: &mut Shell| shell.key(Key::F4, Mods { alt: true, ..Mods::default() });
    let mut f = fixture("taskmgr-hand-on");
    // Over the program in use, closed by Alt+F4.
    f.shell.focus_program();
    assert!(!f.shell.has_focus());
    f.shell.key(Key::Escape, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(f.shell.task_manager().is_some() && f.shell.has_focus());
    assert!(!f.shell.take_hand_on(), "not while it is open");
    assert!(alt_f4(&mut f.shell));
    assert!(f.shell.task_manager().is_none() && !f.shell.has_focus());
    assert!(f.shell.take_hand_on(), "the program's window gets the foreground back");
    assert!(!f.shell.take_hand_on(), "once");
    // Over the desktop: the desktop keeps it.
    f.shell.focus_desktop();
    f.shell.open_task_manager();
    assert!(alt_f4(&mut f.shell));
    assert!(f.shell.has_focus() && !f.shell.take_hand_on());
    // Over the folder window in use: it keeps it.
    f.shell.focus_program();
    assert!(f.shell.key(Key::Char('e'), Mods { logo: true, ..Mods::default() }));
    f.shell.open_task_manager();
    assert!(alt_f4(&mut f.shell));
    assert!(f.shell.foreground_explorer() && !f.shell.take_hand_on());
    f.shell.explorer = None;
    // The program picked while it is open: it has the keyboard already.
    f.shell.focus_program();
    f.shell.open_task_manager();
    f.shell.focus_program();
    f.shell.close_task_manager();
    assert!(!f.shell.take_hand_on());
    // Closed when it is not open: nothing.
    f.shell.close_task_manager();
    assert!(!f.shell.take_hand_on());
}

/// #2058, #2077: Ctrl+Shift+Esc and Ctrl+Alt+Del over the program in
/// use: the program saw the modifiers go down, and the shell's window
/// takes the foreground (the program is deactivated) with the keyboard
/// and their releases. As on Windows (keys2058.c round 2077: Task
/// Manager and the Run dialog over a window) the program is typed
/// nothing (`keys_after_shortcut`): no key between, no key-up; its keys
/// are the keyboard's when it is activated again (`keystate::held`).
#[test]
fn task_manager_and_the_security_screen_take_the_foreground_and_type_the_program_nothing() {
    let mut f = fixture("taskmgr-mods");
    let ctrl_shift = Mods { ctrl: true, shift: true, ..Mods::default() };
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard() && !f.shell.has_focus(), "the program has it");
    f.shell.key(Key::Escape, ctrl_shift);
    assert!(f.shell.task_manager().is_some() && f.shell.wants_keyboard() && f.shell.has_focus());
    assert_eq!(crate::shell::launcher::keys_after_shortcut(ctrl_shift, f.shell.wants_keyboard(), f.shell.has_focus()), Vec::<(u32, bool)>::new());
    assert!(f.shell.key(Key::F4, Mods { alt: true, ..Mods::default() }));
    assert!(!f.shell.wants_keyboard() && f.shell.take_hand_on(), "back to the program");
    // Ctrl+Alt+Del: the security screen.
    let ctrl_alt = Mods { ctrl: true, alt: true, ..Mods::default() };
    f.shell.security_options();
    assert!(f.shell.wants_keyboard() && f.shell.has_focus());
    assert_eq!(crate::shell::launcher::keys_after_shortcut(ctrl_alt, f.shell.wants_keyboard(), f.shell.has_focus()), Vec::<(u32, bool)>::new());
}

/// #2077: Win+R over the program in use opens the Run dialog, which takes
/// the foreground as Windows' does (measured: the window under it gets
/// WM_ACTIVATE WA_INACTIVE after the Win key's WM_KEYDOWN, and no key-up
/// or key between): the program is typed nothing.
#[test]
fn win_r_takes_the_foreground_and_types_the_program_nothing() {
    let mut f = fixture("taskmgr-win-r");
    let logo = Mods { logo: true, ..Mods::default() };
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    assert!(f.shell.key(Key::Char('r'), logo));
    assert!(f.shell.wants_keyboard() && f.shell.has_focus(), "the Run dialog has the keyboard");
    assert_eq!(crate::shell::launcher::keys_after_shortcut(logo, f.shell.wants_keyboard(), f.shell.has_focus()), Vec::<(u32, bool)>::new());
}

#[test]
fn end_task_asks_the_program_to_close_and_ends_it_if_it_does_not() {
    let mut f = fixture("taskmgr-end");
    let info = running("STUBBORN.EXE", Token::legacy());
    f.shell.open_task_manager();
    let row = center(task_row(&f.shell, info.pid));
    click(&mut f.shell, row);
    let end = center(f.shell.task_manager().unwrap().end_task_rect());
    click(&mut f.shell, end);
    // Asked first: WM_CLOSE to its window, and it still runs.
    let inbox = crate::win32::kobj::with(|k| k.inbox.get(&info.pid).cloned().unwrap_or_default());
    assert!(inbox.iter().any(|m| m.message == 0x0010 && m.hwnd == info.windows[0].hwnd));
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    assert_eq!(f.shell.closing.len(), 1);
    // Five seconds later it is ended.
    f.shell.closing[0].deadline = crate::shell::now();
    f.shell.tick();
    assert_eq!(crate::win32::kobj::exit_code(info.pid), Some(1));
    assert!(f.shell.task_manager().unwrap().rows.iter().all(|r| r.pid != info.pid));
}

#[test]
fn end_process_tree_asks_and_ends_the_program_with_those_it_started() {
    let mut f = fixture("taskmgr-tree");
    let parent = running("PARENT.EXE", Token::legacy());
    let child_pid = crate::win32::kobj::with(|k| k.new_pid(parent.pid, false));
    crate::win32::procs::put(crate::win32::procs::Info { pid: child_pid, parent: parent.pid, path: "C:\\CHILD.EXE".into(), ..Default::default() });
    f.shell.open_task_manager();
    let row = center(task_row(&f.shell, parent.pid));
    click(&mut f.shell, row);
    let tree = center(f.shell.task_manager().unwrap().end_tree_rect());
    click(&mut f.shell, tree);
    assert_eq!(f.shell.dialog_title(), Some("Task Manager"));
    assert_eq!(crate::win32::kobj::exit_code(parent.pid), None, "not before the answer");
    press(&mut f.shell, Key::Char('y'));
    assert!(crate::win32::kobj::exit_code(parent.pid).is_some());
    assert!(crate::win32::kobj::exit_code(child_pid).is_some());
}

#[test]
fn a_standard_user_needs_an_administrator_to_end_another_users_program() {
    let mut f = fixture("taskmgr-rights");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    let bob = f.shell.user().unwrap().clone();
    let mine = running("MINE.EXE", bob);
    let mut alice = Token::legacy();
    alice.user.name = "Alice".into();
    alice.user.sid = crate::win32::security::Sid::new(5, &[21, 9, 9, 9, 1000]);
    alice.user.profile = Some("C:\\Users\\Alice".into());
    alice.elevated = false;
    let theirs = running("THEIRS.EXE", alice);
    f.shell.open_task_manager();
    // His own: ended (it has a window: asked to close first).
    let row = center(task_row(&f.shell, mine.pid));
    click(&mut f.shell, row);
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(f.shell.closing.iter().filter(|c| c.pid == mine.pid).count(), 1);
    // Alice's: an administrator is asked for first.
    let row = center(task_row(&f.shell, theirs.pid));
    click(&mut f.shell, row);
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.elevation_shown().is_some(), "User Account Control");
    assert_eq!(crate::win32::kobj::exit_code(theirs.pid), None);
    for pid in [mine.pid, theirs.pid] {
        crate::win32::procs::terminate(pid, 0);
    }
    end_accounts();
}

#[test]
fn a_program_that_does_not_respond_can_be_closed_or_waited_for() {
    let mut f = fixture("not-responding");
    let info = running("HANG.EXE", Token::legacy());
    f.shell.program_not_responding(info.pid);
    assert_eq!(f.shell.dialog_title(), Some("HANG.EXE - window"));
    assert!(f.shell.dialog_button_rect("Close the program").is_some());
    // Wait: it is not asked about again while it does not respond.
    let wait = f.shell.dialog_button_rect("Wait").unwrap();
    click(&mut f.shell, center(wait));
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(f.shell.waited, vec![info.pid]);
    // (It answers again: the wait is forgotten.)
    f.shell.tick();
    assert!(f.shell.waited.is_empty());
    f.shell.program_not_responding(info.pid);
    let close = f.shell.dialog_button_rect("Close the program").unwrap();
    click(&mut f.shell, center(close));
    assert!(crate::win32::kobj::exit_code(info.pid).is_some(), "ended at once");
}

/// #872: Alt+F4 on a window that does not respond asks the same question
/// as a click on it (the desktop calls `close_not_responding` for the
/// process with the keyboard); the question has the keyboard and is
/// answered by key (Esc and W wait, C closes); the key asks again after
/// "Wait", which a click does not; and it leaves another question that
/// shows alone.
#[test]
fn alt_f4_on_a_program_that_does_not_respond_asks_to_close_it_or_wait() {
    let mut f = fixture("not-responding-key");
    let info = running("HANG.EXE", Token::legacy());
    assert!(f.shell.close_not_responding(info.pid), "the question shows");
    assert_eq!(f.shell.dialog_title(), Some("HANG.EXE - window"));
    assert!(f.shell.dialog_button_rect("Close the program").is_some() && f.shell.dialog_button_rect("Wait").is_some());
    assert!(f.shell.wants_keyboard(), "the next keys are the question's");
    // Asked while it shows: nothing new.
    assert!(!f.shell.close_not_responding(info.pid));
    // W: wait.
    press(&mut f.shell, Key::Char('w'));
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(f.shell.waited, vec![info.pid]);
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    // A click does not ask again, the key does.
    f.shell.program_not_responding(info.pid);
    assert!(f.shell.dialog_title().is_none());
    assert!(f.shell.close_not_responding(info.pid));
    assert!(f.shell.waited.is_empty());
    // Esc: wait, too.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    // C: the program is ended at once.
    assert!(f.shell.close_not_responding(info.pid));
    press(&mut f.shell, Key::Char('c'));
    assert!(f.shell.dialog_title().is_none());
    assert!(crate::win32::kobj::exit_code(info.pid).is_some(), "ended at once");
    // A process that is no more: no question.
    assert!(!f.shell.close_not_responding(0x7FFF_FFF0));
    assert!(f.shell.dialog_title().is_none());
}

#[test]
fn a_window_that_does_not_respond_is_washed_out_and_says_so() {
    let mut surface = Surface::new(400, 300, 24);
    surface.pixels.fill(0x101010);
    let window = crate::win32::GuestWindow { x: 50, y: 40, width: 200, height: 150, style: crate::win32::user::WS_CAPTION | 0x0008_0000, title: "Hang test".into(), visible: true, ..Default::default() };
    taskmgr::ghost(&mut surface, &taskmgr::Ghost::of(&window));
    assert_eq!(surface.pixels[10], 0x101010, "outside: as it was");
    let inside = surface.pixels[(150 * 400 + 100) as usize];
    assert!(inside > 0x707070, "washed out: {inside:#x}");
    // The caption bar is drawn again, with its text.
    let caption: Vec<u32> = (44..60).flat_map(|y| (60..200).map(move |x| (x, y))).map(|(x, y)| surface.pixels[(y * 400 + x) as usize]).collect();
    assert!(caption.iter().any(|&p| p == theme::caption_inactive()));
    assert!(caption.iter().any(|&p| p != theme::caption_inactive()));
}
