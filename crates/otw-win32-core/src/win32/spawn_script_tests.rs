//! The scripted input handed to the process with the foreground window,
//! and where it goes when that process ends (#2309).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::parent;
use super::*;
use crate::win32::kobj::{Kernel, TopLevel};

fn steps(commands: &[&str]) -> VecDeque<String> {
    commands.iter().map(|c| c.to_string()).collect()
}

fn script(commands: &[&str]) -> Script {
    Script { commands: steps(commands), wait: 0, until: None }
}

fn window(k: &mut Kernel, pid: u32) {
    k.add_top_level(TopLevel { hwnd: pid.wrapping_mul(16), pid, class: "W".into(), title: String::new(), message_only: false, owned: false });
}

fn given(k: &Kernel, pid: u32) -> Option<VecDeque<String>> {
    k.scripts.get(&pid).map(|s| s.commands.clone())
}

fn has(ctx: &ApiContext) -> (bool, Option<VecDeque<String>>) {
    let shared = ctx.shared.borrow();
    (shared.gui.script_lent, shared.gui.script.clone())
}

/// A process of the runner's with a window, holding `commands`, and a
/// program it started with one too (`helper`: as a GIMP plug-in is).
fn two(commands: &[&str], helper: bool) -> (ApiContext, u32, Rc<RefCell<SharedState>>) {
    let (ctx, _) = parent(|_, _| 0);
    ctx.shared.borrow_mut().gui.script = Some(VecDeque::new());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), helper);
    let state = child.state();
    reclaim(&state);
    ctx.shared.borrow_mut().gui.script_lent = false;
    ctx.shared.borrow_mut().gui.script = Some(steps(commands));
    let me = ctx.shared.borrow().pid;
    kobj::with(|k| {
        window(k, me);
        window(k, child.pid);
    });
    (ctx, child.pid, state)
}

/// GIMP handed its script to file-png.exe for the PNG options dialog; the
/// plug-in ended during a `t 45`, and `s` and `q` never ran.
#[test]
fn a_helper_handed_the_input_gives_the_rest_back_when_it_ends() {
    let (ctx, child, state) = two(&["t 45", "s a.ppm", "q"], true);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(9);
    ctx.shared.borrow_mut().gui.script_until = Some(until);
    hand_over(&ctx, child, "k 13".into());
    assert_eq!(has(&ctx), (true, Some(VecDeque::new())));
    assert!(reclaim(&state));
    assert_eq!(state.borrow().gui.script, Some(steps(&["k 13", "t 45", "s a.ppm", "q"])));
    // It feeds one step and ends.
    state.borrow_mut().gui.script.as_mut().unwrap().pop_front();
    ended(&state, 0);
    assert!(reclaim_script(&ctx));
    assert_eq!(has(&ctx), (false, Some(steps(&["t 45", "s a.ppm", "q"]))), "no step lost or run again");
    assert_eq!(ctx.shared.borrow().gui.script_until, Some(until), "the timed wait still counts");
    // Once only.
    reclaim(&ctx.shared);
    assert_eq!(ctx.shared.borrow().gui.script, Some(steps(&["t 45", "s a.ppm", "q"])));
    ended(&ctx.shared, 0);
}

#[test]
fn a_process_given_up_leaves_the_input_it_had_not_taken_up() {
    let (ctx, child, _state) = two(&["q"], false);
    hand_over(&ctx, child, "k 13".into());
    ended_pid(child, 0xC000_0005, None);
    assert!(reclaim_script(&ctx));
    assert_eq!(has(&ctx), (false, Some(steps(&["k 13", "q"]))));
    ended(&ctx.shared, 0);
}

/// What it had taken up is lost with its state: the one that handed it
/// over waits no longer.
#[test]
fn a_process_given_up_with_the_input_taken_up_is_not_waited_for() {
    let (ctx, child, state) = two(&["q"], false);
    hand_over(&ctx, child, "k 13".into());
    reclaim(&state);
    ended_pid(child, 0xC000_0005, None);
    assert!(reclaim_script(&ctx));
    assert_eq!(has(&ctx), (false, Some(VecDeque::new())));
    ended(&ctx.shared, 0);
}

#[test]
fn a_hand_over_to_a_process_that_has_ended_stays_with_the_one_handing() {
    let (ctx, child, state) = two(&["q"], false);
    ended(&state, 0);
    reclaim(&ctx.shared);
    hand_over(&ctx, child, "k 13".into());
    assert!(reclaim_script(&ctx));
    assert_eq!(has(&ctx), (false, Some(steps(&["k 13", "q"]))));
    ended(&ctx.shared, 0);
}

/// The runner's first program ends with what a program it started handed
/// back to it: that one has windows and gets it, and the run waits.
#[test]
fn the_first_programs_handed_input_goes_on_when_it_ends() {
    let (ctx, child, state) = two(&[], false);
    let first = ctx.shared.borrow().pid;
    state.borrow_mut().gui.script = Some(steps(&["q"]));
    state.borrow_mut().gui.script_lent = false;
    ctx.shared.borrow_mut().gui.script_lent = true;
    hand_over(&ApiContext { shared: state.clone(), ..Default::default() }, first, "k 13".into());
    runner_program_ended(ctx.shared.clone(), 0);
    assert_eq!(kobj::with(|k| given(k, child)), Some(steps(&["k 13", "q"])));
    assert!(kobj::with(|k| k.script_held_under(first)));
    ended(&state, 0);
    assert!(!kobj::with(|k| k.script_held_under(first)), "its last process ended");
}

/// Processes of the run's: `giver` and `taker`, children of its first.
fn kernel() -> (Kernel, u32, u32, u32) {
    let first = crate::win32::tid::first_program();
    let mut k = Kernel::default();
    let giver = k.new_pid(first, false);
    let taker = k.new_pid(first, false);
    k.script_givers.insert(taker, giver);
    (k, first, giver, taker)
}

#[test]
fn handed_input_goes_back_to_the_giver_that_has_windows() {
    let (mut k, first, giver, taker) = kernel();
    window(&mut k, first);
    window(&mut k, giver);
    k.set_foreground(first, first.wrapping_mul(16));
    k.give_back_script(taker, script(&["q"]));
    assert_eq!(given(&k, giver), Some(steps(&["q"])), "not the parent");
    assert!(k.script_holders.contains(&giver));
    assert!(!k.script_givers.contains_key(&taker));
}

#[test]
fn without_a_giver_that_has_windows_it_goes_to_the_foreground_process() {
    let (mut k, first, giver, taker) = kernel();
    let other = k.new_pid(first, false);
    window(&mut k, other);
    window(&mut k, first);
    k.set_foreground(other, other.wrapping_mul(16));
    k.give_back_script(taker, script(&["q"]));
    assert_eq!(given(&k, other), Some(steps(&["q"])));
    assert_eq!(given(&k, giver), None);
}

#[test]
fn a_giver_that_ended_is_passed_over_for_a_process_with_windows() {
    let (mut k, first, giver, taker) = kernel();
    let other = k.new_pid(giver, false);
    window(&mut k, giver);
    window(&mut k, other);
    k.end(giver, 0);
    // (The parent, the first program, has no window.)
    k.give_back_script(taker, script(&["q"]));
    assert_eq!(given(&k, other), Some(steps(&["q"])));
    assert_eq!(given(&k, first), None);
}

#[test]
fn with_no_window_anywhere_it_waits_with_the_giver_then_the_ancestor() {
    let (mut k, first, giver, taker) = kernel();
    k.give_back_script(taker, script(&["q"]));
    assert_eq!(given(&k, giver), Some(steps(&["q"])));
    let (mut k, _, giver, taker) = kernel();
    k.end(giver, 0);
    k.give_back_script(taker, script(&["q"]));
    assert_eq!(given(&k, first), Some(steps(&["q"])));
}

#[test]
fn with_no_process_left_the_input_is_dropped_and_the_run_ends() {
    let (mut k, first, giver, taker) = kernel();
    window(&mut k, giver);
    k.end(giver, 0);
    k.processes.entry(first).or_default().exit = Some(0);
    k.give_back_script(taker, script(&["q"]));
    assert!(k.scripts.is_empty(), "{:?}", k.scripts.keys().collect::<Vec<_>>());
    k.end(taker, 0);
    assert!(!k.script_held());
}

/// Lent at its start and never handed over: back to the parent, which may
/// have no window yet (#2034), whoever else has one.
#[test]
fn lent_input_still_goes_back_to_the_parent() {
    let (mut k, first, giver, _) = kernel();
    let child = k.new_pid(giver, false);
    window(&mut k, first);
    k.give_back_script(child, script(&["q"]));
    assert_eq!(given(&k, giver), Some(steps(&["q"])));
}

/// Thunderbird shows its save dialog from a helper process, which is lent
/// no input: the dialog was cancelled before it came up. It waits while
/// the program above it has steps left, and no longer (#2939).
#[test]
fn a_helpers_dialog_is_answered_while_the_program_above_has_input_left() {
    let (ctx, child, state) = two(&["w 0", "w 0"], true);
    let helper = ApiContext { shared: state.clone(), ..Default::default() };
    let memory = crate::win32::nt6::testing::Sparse::new(8);
    let me = ctx.shared.borrow().pid;
    assert!(!crate::win32::user::interactive(&helper, &memory), "the program has not begun its script");
    assert!(crate::win32::user::feed_script(&ctx));
    assert!(crate::win32::user::interactive(&helper, &memory), "a step is left");
    assert!(!kobj::with(|k| k.script_above(me)), "the program itself has nobody above");
    assert!(crate::win32::user::feed_script(&ctx));
    assert!(!crate::win32::user::interactive(&helper, &memory), "played out: nobody is left to answer");
    assert!(kobj::with(|k| k.running(child)));
}

/// What counts is input left with a running process above, played by it
/// or waiting for it; one beside or below, or ended, does not answer.
#[test]
fn only_a_running_process_above_has_input_for_a_helper() {
    let (mut k, first, above, beside) = kernel();
    let helper = k.new_pid(above, false);
    assert!(!k.script_above(helper));
    k.note_script(beside, true);
    k.note_script(helper, true);
    assert!(!k.script_above(helper), "beside it, and its own");
    k.note_script(above, true);
    assert!(k.script_above(helper));
    k.note_script(above, false);
    assert!(!k.script_above(helper));
    k.scripts.insert(first, Script::default());
    assert!(!k.script_above(helper), "nothing in it");
    k.scripts.insert(first, script(&["q"]));
    assert!(k.script_above(helper), "waiting for its grandparent");
    k.scripts.clear();
    k.note_script(above, true);
    k.end(above, 0);
    assert!(!k.script_above(helper), "it ended");
}

/// A script played out unblocks both who may wait for it.
#[test]
fn an_empty_script_is_told_to_the_giver_and_the_parent() {
    let (mut k, first, giver, taker) = kernel();
    k.give_back_script(taker, Script::default());
    assert_eq!((given(&k, giver), given(&k, first)), (Some(VecDeque::new()), Some(VecDeque::new())));
    assert!(k.script_holders.is_empty());
}
