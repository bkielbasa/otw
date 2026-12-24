//! #2026: when a window counts as not responding while the desktop looks
//! at its program (`published::Answering`, `procs::Heartbeat`). Windows
//! takes a window for hung once its thread made no look for messages that
//! counts for 5 s (hung2005.c, testdata/hung2005-windows.txt); how often
//! the desktop looks, a desktop that stalls, or another thread keeping
//! the process's lock must not say so by themselves. Times are made up
//! (microseconds), no clock is read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::procs::{self, Heartbeat, Info, Window, HUNG_AFTER_US, NOT_RESPONDING};
use crate::win32::{ApiContext, GuestWindow};

const S: u64 = 1_000_000;
const UI: u32 = 7;
const WORKER: u32 = 9;
const HWND: u32 = 0x10;

/// A desktop's look as `note_look` makes it: the lock had (`got`) or
/// found busy in hold `hold`, at `at`.
fn look(a: &Answering, beat: &Arc<Heartbeat>, got: bool, hold: u64, at: u64) -> Turn {
    a.note(got, hold, at, || Some(beat.clone()))
}

/// A process with one shown window of thread [`UI`], told of in the
/// process table (what Task Manager and other processes read).
fn listed(pid: u32) -> Arc<Heartbeat> {
    let window = Window { hwnd: HWND, thread: UI, title: "Mozilla Firefox".into(), visible: true };
    procs::put(Info { pid, path: "C:\\FIREFOX.EXE".into(), windows: vec![window], ..Info::default() });
    procs::heartbeat_of(pid).expect("listed")
}

fn task_manager_hung(pid: u32, at: u64) -> bool {
    procs::find(pid).expect("listed").hung(at)
}

/// The desktop looked rarely (once at 0 s, once at 5 s, nothing between,
/// a slow frame or a busy disk), each time finding the lock busy, but in
/// other holds: the lock was given up in between, so it was not kept for
/// 5 s. The old rule took these two looks for 5 s of one hold.
#[test]
fn sparse_looks_that_find_the_lock_busy_in_other_holds_are_not_five_seconds() {
    let a = Answering::default();
    let beat = Arc::new(Heartbeat::default());
    beat.pumped(UI, 0);
    assert_eq!(look(&a, &beat, false, 100, 0), Turn::Busy);
    beat.pumped(UI, 4 * S);
    assert_eq!(look(&a, &beat, false, 5_000, 5 * S), Turn::Busy, "another hold: the time begins anew");
    assert_eq!(a.busy_since(), Some(5 * S));
    assert!(!a.unanswered());
    assert_eq!(beat.kept(), None);
    assert!(!beat.hung(UI, 5 * S));
    // Busy in yet other holds, a second apart, for a minute: never.
    for (n, at) in (6..66).enumerate() {
        assert_ne!(look(&a, &beat, false, 6_000 + n as u64, at * S), Turn::Unanswered);
        beat.pumped(UI, at * S);
    }
    assert!(!a.unanswered() && !beat.hung(UI, 66 * S));
    // The same two sparse looks in one hold: it was kept all along.
    let a = Answering::default();
    assert_eq!(look(&a, &beat, false, 42, 70 * S), Turn::Busy);
    assert_eq!(look(&a, &beat, false, 42, 75 * S), Turn::Unanswered);
    assert_eq!(beat.kept(), Some(70 * S));
}

/// The desktop itself stalled for 6 s between two looks (its own frame,
/// a disk it waited on) while the program went on: its looks found the
/// lock busy before and after, in other holds, and the UI thread looked
/// for messages meanwhile. Nothing does not respond; the first look of
/// the stall's end finds the lock had again at once.
#[test]
fn a_desktop_that_stalls_for_six_seconds_does_not_make_a_program_hung() {
    let a = Answering::default();
    let beat = Arc::new(Heartbeat::default());
    beat.pumped(UI, 10 * S);
    assert_eq!(look(&a, &beat, false, 1, 10 * S), Turn::Busy);
    // (The stall: the program's thread looks every 100 ms.)
    for tenth in 1..=60 {
        beat.pumped(UI, 10 * S + tenth * S / 10);
    }
    assert_eq!(look(&a, &beat, false, 4_321, 16 * S), Turn::Busy);
    assert!(!beat.hung(UI, 16 * S) && !beat.hung(0, 16 * S));
    assert_eq!(beat.kept(), None);
    assert_eq!(look(&a, &beat, true, 4_322, 16 * S + 1), Turn::Same);
    // The desktop stalled, the program's thread did not look either: it
    // is not responding by its own looks, whatever the desktop saw.
    let silent = Arc::new(Heartbeat::default());
    silent.pumped(UI, 10 * S);
    assert!(silent.hung(UI, 16 * S));
}

/// Another thread of the process keeps the lock in one long call (a file
/// read on a slow disk) for 6 s. The UI thread waits for a message
/// meanwhile (MsgWaitForMultipleObjects): its window answers, in the
/// taskbar, Task Manager and for the close button. A UI thread that was
/// not waiting and did not look since the hold began (it could not: a
/// look needs the lock) does not answer, as on Windows after 5 s.
#[test]
fn a_lock_kept_by_another_thread_does_not_hang_a_waiting_ui_thread() {
    let pid = 0x2026_0001;
    let beat = listed(pid);
    let threads = [(HWND, UI)];
    let a = Answering::default();
    beat.pumped(WORKER, 19 * S);
    beat.waits(UI, 19 * S + S / 2);
    assert_eq!(look(&a, &beat, false, 77, 20 * S), Turn::Busy);
    assert_eq!(look(&a, &beat, false, 77, 23 * S), Turn::Same);
    assert_eq!(look(&a, &beat, false, 77, 25 * S), Turn::Unanswered, "one hold for 5 s");
    assert_eq!(beat.kept(), Some(20 * S));
    let at = 26 * S;
    assert!(!beat.hung(UI, at), "waiting for a message answers");
    assert!(!kept_window_hung(Some(&beat), &threads, HWND, at), "its window, drawn as it was");
    assert!(!task_manager_hung(pid, at));
    assert!(beat.hung(WORKER, at), "the thread that keeps the lock looked last before it");
    // The same with the UI thread busy, not waiting: it last looked
    // before the hold, and does not answer.
    beat.pumped(UI, 19 * S + S / 2);
    assert!(beat.hung(UI, at) && kept_window_hung(Some(&beat), &threads, HWND, at) && task_manager_hung(pid, at));
    // Given up: the next look has the lock, all answer by their looks.
    assert_eq!(look(&a, &beat, true, 78, 27 * S), Turn::Answered);
    assert_eq!(beat.kept(), None);
    beat.pumped(UI, 27 * S);
    assert!(!beat.hung(UI, 27 * S) && !task_manager_hung(pid, 27 * S));
    procs::forget(pid);
}

/// A UI thread that truly stops looking for messages (a loop, a long
/// call, Sleep) does not answer once 5 s have passed since its last look
/// that counts, not before, whether the desktop looked or not: its own
/// heartbeat says so; a window that never was a thread's own (none
/// listed) is taken as any thread's.
#[test]
fn a_silent_ui_thread_does_not_answer_after_five_seconds_of_its_own() {
    let pid = 0x2026_0002;
    let beat = listed(pid);
    beat.pumped(UI, 30 * S);
    let at = 30 * S + HUNG_AFTER_US;
    assert!(!beat.hung(UI, at - 1) && !task_manager_hung(pid, at - 1));
    assert!(beat.hung(UI, at) && task_manager_hung(pid, at));
    assert!(kept_window_hung(Some(&beat), &[(HWND, UI)], HWND, at));
    assert!(kept_window_hung(Some(&beat), &[], HWND, at), "any thread's: the only one stopped");
    assert!(!kept_window_hung(None, &[(HWND, UI)], HWND, at), "a process not told of answers");
    // A desktop look that has the lock now and then changes nothing.
    let a = Answering::default();
    assert_eq!(look(&a, &beat, true, 3, at), Turn::Same);
    assert!(beat.hung(UI, at + 1));
    procs::forget(pid);
}

/// A window taken for not responding answers at its thread's next look
/// that counts, at once: its heartbeat, the taskbar's title, Task
/// Manager, the close button (the window with the keyboard), and while
/// the lock is still busy; and the lock path's "not responding" ends at
/// the desktop's next look that has the lock, or finds another hold.
#[test]
fn a_hung_window_answers_at_its_threads_next_look() {
    let pid = 0x2026_0003;
    let beat = listed(pid);
    beat.pumped(UI, 40 * S);
    let at = 46 * S;
    assert!(beat.hung(UI, at));
    assert_eq!(procs::shown_title("Mozilla Firefox", true), format!("Mozilla Firefox{NOT_RESPONDING}"));
    beat.pumped(UI, at);
    assert!(!beat.hung(UI, at) && !task_manager_hung(pid, at));
    assert!(!kept_window_hung(Some(&beat), &[(HWND, UI)], HWND, at));
    assert_eq!(procs::shown_title("Mozilla Firefox", beat.hung(UI, at)), "Mozilla Firefox");

    // The close button's window (`front_window_hung`), of a process's own state.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: HWND, thread: UI, visible: true, ..GuestWindow::default() });
    let own = ctx.shared.borrow().procs.heartbeat.clone();
    own.pumped(UI, 40 * S);
    assert!(procs::front_window_hung(&ctx.shared.borrow(), HWND, at));
    own.pumped(UI, at);
    assert!(!procs::front_window_hung(&ctx.shared.borrow(), HWND, at));

    // One hold kept the lock 5 s: answered at the next look that has it,
    // or that finds the lock in another hold (it was given up).
    for (got, hold) in [(true, 51), (false, 52)] {
        let a = Answering::default();
        assert_eq!(look(&a, &beat, false, 50, 50 * S), Turn::Busy);
        assert_eq!(look(&a, &beat, false, 50, 55 * S), Turn::Unanswered);
        assert!(beat.hung(UI, 55 * S) && beat.hung(0, 55 * S));
        assert_eq!(look(&a, &beat, got, hold, 55 * S + 1), Turn::Answered, "{got}");
        assert!(!a.unanswered() && beat.kept().is_none());
    }
    procs::forget(pid);
}

/// What the desktop keeps of a program for when its lock is busy: each
/// top-level window's thread, not its children's.
#[test]
fn the_desktop_keeps_each_top_level_windows_thread() {
    let mut gui = GuiState::default();
    gui.windows.push(GuestWindow { hwnd: 1, thread: UI, ..GuestWindow::default() });
    gui.windows.push(GuestWindow { hwnd: 2, thread: UI, parent: 1, style: WS_CHILD, ..GuestWindow::default() });
    gui.windows.push(GuestWindow { hwnd: 3, thread: WORKER, parent: 1, ..GuestWindow::default() });
    assert_eq!(window_threads(&gui), [(1, UI), (3, WORKER)]);
    let beat = Heartbeat::default();
    beat.pumped(UI, 0);
    beat.waits(WORKER, 0);
    let threads = window_threads(&gui);
    assert!(kept_window_hung(Some(&beat), &threads, 1, 10 * S));
    assert!(!kept_window_hung(Some(&beat), &threads, 3, 10 * S), "its owned popup's thread waits");
}
