//! GenerateConsoleCtrlEvent and process groups against what Windows
//! answered `scripts/windows-oracle/pipe2382.c ctrl` and `ctrl2`
//! (`testdata/pipe2382-windows.txt`, #2382): the probe's sender and its
//! children are processes of one console here, the events they got are
//! what waits in their queues, and each case is printed as the probe
//! printed it (a child that got an event it does not take ends with
//! STATUS_CONTROL_C_EXIT, one whose handler took it with 7 and 0x10 for
//! a Ctrl+C or 0x40 for a Ctrl+Break, any other with 7).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/pipe2382-windows.txt");
const NEW_GROUP: u32 = 0x200;
const NOTHING: u32 = 0x7FFF_FFF0;

/// What Windows printed for `case` (the line that starts with it).
fn windows(case: &str) -> &'static str {
    let start = format!("{case}: ");
    WINDOWS.lines().find(|line| line.starts_with(start.as_str())).unwrap_or_else(|| panic!("no line for {case}"))
}

struct Process {
    ctx: ApiContext,
    memory: Sparse,
    pid: u32,
}

impl Process {
    /// `name`: its value and the last error (57005 when it set none).
    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.value, self.ctx.shared.borrow().last_error)
    }

    /// How many Ctrl+C and Ctrl+Break events wait for it.
    fn got(&self) -> (usize, usize) {
        with(|s| {
            let events = &s.processes[&self.pid].events;
            (events.iter().filter(|&&e| e == CTRL_C_EVENT).count(), events.iter().filter(|&&e| e == CTRL_BREAK_EVENT).count())
        })
    }

    /// The exit code the probe's child of `mode` ended with.
    fn ended(&self, mode: char) -> u32 {
        match (self.got(), mode) {
            ((0, 0), _) => 7,
            ((c, b), 'h' | 't') => 7 + 0x10 * c as u32 + 0x40 * b as u32,
            _ => STATUS_CONTROL_C_EXIT,
        }
    }
}

/// The sender: a process with a console of its own and a handler.
fn sender() -> Process {
    let ctx = ApiContext::default();
    // (Made by a process outside its console, whose group it is in, as
    // the probe's: a process nothing made would lead its own, #2404.)
    let maker = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
    let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(maker, false));
    ctx.shared.borrow_mut().pid = pid;
    with(|s| {
        s.child_group(maker, pid, 0);
        let id = s.create("pipe2382");
        s.attach(pid, id);
    });
    let mut sender = Process { ctx, memory: Sparse::new(4), pid };
    assert_eq!(sender.call("SetConsoleCtrlHandler", &[0x5000, 1]).0, 1);
    sender
}

/// A child of `parent` made with `flags`, set up as the probe's child of
/// `mode` (d: nothing; e: SetConsoleCtrlHandler(NULL, FALSE); i: (NULL,
/// TRUE); h, t: a handler).
fn child(parent: &Process, flags: u32, mode: char) -> Process {
    let ctx = ApiContext::default();
    let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(parent.pid, false));
    ctx.shared.borrow_mut().pid = pid;
    child_created(parent.pid, pid, flags, false, None);
    process_starting(&ctx, true, "child");
    let mut child = Process { ctx, memory: Sparse::new(4), pid };
    match mode {
        'e' => assert_eq!(child.call("SetConsoleCtrlHandler", &[0, 0]).0, 1),
        'i' => assert_eq!(child.call("SetConsoleCtrlHandler", &[0, 1]).0, 1),
        'h' | 't' => assert_eq!(child.call("SetConsoleCtrlHandler", &[0x6000, 1]).0, 1),
        _ => {}
    }
    child
}

fn end(processes: Vec<Process>) {
    for process in processes {
        process_ended(process.pid);
    }
}

/// One case of the probe's `ctrl` section, as it printed it.
fn case(flags: u32, mode: char, event: u32, group: usize, parent_ignores: bool) {
    let mut host = sender();
    if parent_ignores {
        host.call("SetConsoleCtrlHandler", &[0, 1]);
    }
    let kid = child(&host, flags, mode);
    if parent_ignores {
        host.call("SetConsoleCtrlHandler", &[0, 0]);
    }
    let to = [0, kid.pid, NOTHING][group];
    let (ok, error) = host.call("GenerateConsoleCtrlEvent", &[event, to]);
    let label = format!(
        "ctrl {} child {mode}{}, {} to group {}",
        if flags == 0 { "same group" } else { "new group" },
        if parent_ignores { " (parent ignored Ctrl+C)" } else { "" },
        if event == CTRL_C_EVENT { "Ctrl+C" } else { "Ctrl+Break" },
        ["0", "the child", "nothing's"][group]
    );
    let (c, b) = host.got();
    assert_eq!(format!("{label}: {ok} error {error}, child ended {:X}, sender saw C {c} Break {b}", kid.ended(mode)), windows(&label));
    end(vec![kid, host]);
}

#[test]
fn a_ctrl_event_goes_to_the_processes_windows_sends_it_to() {
    let mut cases = 0;
    for flags in [0, NEW_GROUP] {
        for mode in ['d', 'e', 'h'] {
            for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
                for group in [0, 1] {
                    case(flags, mode, event, group, false);
                    cases += 1;
                }
            }
        }
    }
    case(0, 'i', CTRL_C_EVENT, 0, false);
    case(0, 'i', CTRL_BREAK_EVENT, 0, false);
    case(0, 'd', CTRL_C_EVENT, 2, false);
    case(0, 'd', CTRL_BREAK_EVENT, 2, false);
    case(0, 'd', CTRL_C_EVENT, 0, true);
    case(0, 'e', CTRL_C_EVENT, 0, true);
    case(0, 'd', CTRL_BREAK_EVENT, 0, true);
    // Every `ctrl` case the probe printed, but its two of an event that
    // is none.
    assert_eq!(cases + 7, WINDOWS.lines().filter(|line| line.starts_with("ctrl ") && !line.starts_with("ctrl event")).count());
}

#[test]
fn an_event_that_is_none_is_refused() {
    let mut host = sender();
    for event in [2, 7] {
        let (ok, error) = host.call("GenerateConsoleCtrlEvent", &[event, 0]);
        assert_eq!(format!("ctrl event {event}: {ok} error {error}"), windows(&format!("ctrl event {event}")));
    }
    assert_eq!(host.got(), (0, 0));
    end(vec![host]);
}

#[test]
fn an_id_that_leads_no_group_and_a_group_s_leader() {
    // The sender's own id: it leads no group, and its parent is not of
    // the console.
    let mut host = sender();
    let kid = child(&host, 0, 'h');
    let (ok, error) = host.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, host.pid]);
    let line = format!("ctrl2 the parent to its own id: {ok} error {error}, child {:X}, the parent saw Break {}", kid.ended('h'), host.got().1);
    assert_eq!(line, windows("ctrl2 the parent to its own id"));
    end(vec![kid, host]);

    // A child sends to its parent's id: refused (+0x100), nobody gets it.
    let host = sender();
    let mut kid = child(&host, 0, 't');
    let sibling = child(&host, 0, 'h');
    let (ok, _) = kid.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, host.pid]);
    let code = kid.ended('t') + if ok == 0 { 0x100 } else { 0 };
    let line = format!("ctrl2 a child to its parent's id: child {code:X}, its sibling {:X}, their parent saw Break {}", sibling.ended('h'), host.got().1);
    assert_eq!(line, windows("ctrl2 a child to its parent's id"));
    end(vec![kid, sibling, host]);

    // A group's leader, a sibling outside the group.
    let mut host = sender();
    let leader = child(&host, NEW_GROUP, 'h');
    let sibling = child(&host, 0, 'h');
    let (ok, error) = host.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, leader.pid]);
    let line = format!(
        "ctrl2 the parent to a group's leader: {ok} error {error}, leader {:X}, its sibling {:X}, their parent saw Break {}",
        leader.ended('h'),
        sibling.ended('h'),
        host.got().1
    );
    assert_eq!(line, windows("ctrl2 the parent to a group's leader"));
    end(vec![leader, sibling, host]);

    // The leader sends to its own group.
    let host = sender();
    let mut leader = child(&host, NEW_GROUP, 't');
    let sibling = child(&host, 0, 'h');
    let (ok, _) = leader.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, leader.pid]);
    let code = leader.ended('t') + if ok == 0 { 0x100 } else { 0 };
    let line = format!("ctrl2 a leader to its own group: leader {code:X}, its sibling {:X}, their parent saw Break {}", sibling.ended('h'), host.got().1);
    assert_eq!(line, windows("ctrl2 a leader to its own group"));
    end(vec![leader, sibling, host]);
}

#[test]
fn a_group_is_its_leader_s_children_too() {
    // (Not in the probe: a member that is not the leader.)
    let mut host = sender();
    let leader = child(&host, NEW_GROUP, 'h');
    let member = child(&leader, 0, 'h');
    let outsider = child(&host, 0, 'h');
    assert_eq!(host.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, leader.pid]).0, 1);
    assert_eq!((leader.got().1, member.got().1, outsider.got().1, host.got().1), (1, 1, 0, 0));
    // The member started ignoring Ctrl+C as its maker did: none comes.
    assert_eq!(host.call("GenerateConsoleCtrlEvent", &[CTRL_C_EVENT, 0]).0, 1);
    assert_eq!((leader.got().0, member.got().0, outsider.got().0, host.got().0), (0, 0, 1, 1));
    end(vec![member, leader, outsider, host]);
}

#[test]
fn a_child_that_got_ctrl_break_and_takes_none_ends_as_windows_ends_it() {
    let mut host = sender();
    let kid = child(&host, NEW_GROUP, 'd');
    assert_eq!(host.call("GenerateConsoleCtrlEvent", &[CTRL_BREAK_EVENT, kid.pid]).0, 1);
    // The next call it makes ends it.
    let mut kid = kid;
    let args = Args::new(vec![], false);
    let outcome = SystemCalls::call(&kid.ctx, &mut kid.memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &args, 0).unwrap();
    assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT));
    end(vec![kid, host]);
}
