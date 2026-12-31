//! Which processes a Ctrl event reaches and how a console that closes
//! ends its programs, against what Windows answered
//! `scripts/windows-oracle/ctrl2404.c` (`testdata/ctrl2404-windows.txt`,
//! #2404): the probe's processes are made here as it made them (a first
//! process, its child with a console, that one's child in a new console:
//! the sender), the events they got are what waits in their queues, and
//! each case is printed as the probe printed it (a child that got an
//! event it does not take ends with STATUS_CONTROL_C_EXIT, one whose
//! handler took it with 7 and 0x10 for a Ctrl+C or 0x40 for a
//! Ctrl+Break, any other with 7).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/ctrl2404-windows.txt");
const NEW_GROUP: u32 = 0x200;
/// The probe's creation flags and what it calls them.
const FLAGS: [(u32, &str); 5] = [(0, "no flags"), (NEW_GROUP, "new group"), (DETACHED_PROCESS, "detached"), (CREATE_NEW_CONSOLE, "new console"), (CREATE_NO_WINDOW, "no window")];

/// What Windows printed for `case` (after `case: `), if that line is kept.
fn windows(case: &str) -> Option<&'static str> {
    let start = format!("{case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str()))
}

/// How many lines Windows printed that start with `start`.
fn kept(start: &str) -> usize {
    WINDOWS.lines().filter(|line| line.starts_with(start)).count()
}

struct Process {
    ctx: ApiContext,
    memory: Sparse,
    pid: u32,
    parent: u32,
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
            ((c, b), 'h') => 7 + 0x10 * c as u32 + 0x40 * b as u32,
            _ => STATUS_CONTROL_C_EXIT,
        }
    }

    fn has_console(&self) -> u8 {
        u8::from(console_of(self.pid).is_some())
    }

    /// The probe's `relation`: the group it is in, against its parent.
    fn group(&self) -> &'static str {
        match group_of(self.pid) {
            0 => "0",
            group if group == self.pid => "its own id",
            group if group == self.parent => "its parent's id",
            group if group == group_of(self.parent) => "its parent's group",
            _ => "another",
        }
    }
}

/// GenerateConsoleCtrlEvent(`event`, `group`) by `sender`, as the call
/// answers it (its value and the last error), the events queued and
/// nothing woken: the many cases of a section leave the tests that run
/// beside them alone. (The call itself: the senders of `nocon`.)
fn send(sender: &Process, event: u32, group: u32) -> (u32, u32) {
    let Some(console) = console_of(sender.pid) else { return (0, ERROR_INVALID_HANDLE) };
    match queue(console, event, group) {
        Ok(_) => (1, 0xDEAD),
        Err(error) => (0, error),
    }
}

/// A process `parent` (0: nothing) makes with `flags`, a console program
/// or a GUI one.
fn spawn(parent: u32, flags: u32, console_program: bool) -> Process {
    // (Ids of their own, known to the consoles alone: the hundreds of
    // processes made here are none of the kernel objects' and take no id
    // from the tests that run beside them.)
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x7A40_0000);
    let ctx = ApiContext::default();
    let pid = NEXT.fetch_add(4, Ordering::Relaxed);
    ctx.shared.borrow_mut().pid = pid;
    if parent != 0 {
        child_created(parent, pid, flags, true, None);
        process_starting(&ctx, console_program, "ctrl2404");
    }
    Process { ctx, memory: Sparse::new(4), pid, parent }
}

/// The probe's child of `mode` (e: SetConsoleCtrlHandler(NULL, FALSE);
/// h: a handler; d: nothing).
fn child(parent: &Process, flags: u32, console_program: bool, mode: char) -> Process {
    let mut child = spawn(parent.pid, flags, console_program);
    match mode {
        'e' => assert_eq!(child.call("SetConsoleCtrlHandler", &[0, 0]).0, 1),
        'h' => assert_eq!(child.call("SetConsoleCtrlHandler", &[0x6000, 1]).0, 1),
        _ => {}
    }
    child
}

/// The probe's processes: a first one, its child in a console (the
/// section's process) and that one's child in a new console, the sender
/// (`lead`: made with CREATE_NEW_PROCESS_GROUP too), which takes Ctrl+C
/// and has a handler.
struct Probe {
    first: Process,
    section: Process,
    host: Process,
}

fn probe(lead: bool) -> Probe {
    let first = spawn(0, 0, true);
    with(|s| {
        let id = s.create("ctrl2404");
        s.attach(first.pid, id);
    });
    let section = spawn(first.pid, 0, true);
    let mut host = spawn(section.pid, CREATE_NEW_CONSOLE | if lead { NEW_GROUP } else { 0 }, true);
    assert_eq!(host.call("SetConsoleCtrlHandler", &[0, 0]).0, 1);
    assert_eq!(host.call("SetConsoleCtrlHandler", &[0x5000, 1]).0, 1);
    Probe { first, section, host }
}

fn end(processes: Vec<Process>) {
    for process in processes {
        process_ended(process.pid);
    }
}

impl Probe {
    fn end(self) {
        end(vec![self.host, self.section, self.first]);
    }
}

/// The probe's `grp` or `lead` section: every case whose line is kept.
fn section(name: &str, lead: bool) {
    let mut cases = 0;
    for gui in [false, true] {
        for (flags, label) in FLAGS.iter().take(if gui { 3 } else { 5 }) {
            for mode in ['e', 'h', 'd'] {
                for (event, event_name) in [(CTRL_C_EVENT, "Ctrl+C"), (CTRL_BREAK_EVENT, "Ctrl+Break")] {
                    for (target, target_name) in ["0", "the child", "the sender's"].into_iter().enumerate() {
                        let case = format!("{name} {} child, {label}, mode {mode}, {event_name} to group {target_name}", if gui { "gui" } else { "con" });
                        let Some(expected) = windows(&case) else { continue };
                        let probe = probe(lead);
                        let kid = child(&probe.host, *flags, !gui, mode);
                        let to = [0, kid.pid, group_of(probe.host.pid)][target];
                        let (ok, error) = send(&probe.host, event, to);
                        let (c, b) = probe.host.got();
                        assert_eq!(format!("{ok} error {error}, child ended {:X}, sender saw C {c} Break {b}", kid.ended(mode)), expected, "{case}");
                        end(vec![kid]);
                        probe.end();
                        cases += 1;
                    }
                }
            }
        }
    }
    let probe = probe(lead);
    assert_eq!(Some(format!("its group is {}", probe.host.group()).as_str()), windows(&format!("{name} the sender")));
    probe.end();
    // Every line of the section that is kept.
    assert_eq!(cases + 1, kept(&format!("{name} ")));
    assert!(cases >= 30);
}

#[test]
fn an_event_for_the_senders_group_a_child_s_id_or_group_0_goes_where_windows_sends_it() {
    section("grp", false);
}

#[test]
fn a_sender_that_leads_its_group_sends_as_one_that_inherited_it() {
    section("lead", true);
}

#[test]
fn a_process_nothing_made_leads_its_own_group_and_reaches_it() {
    // (As `lead`'s sender: OTW's first process.)
    let first = spawn(0, 0, true);
    with(|s| {
        let id = s.create("ctrl2404");
        s.attach(first.pid, id);
    });
    assert_eq!(first.group(), "its own id");
    let kid = child(&first, 0, true, 'e');
    let leader = child(&first, NEW_GROUP, true, 'e');
    assert_eq!(send(&first, CTRL_C_EVENT, first.pid), (1, 0xDEAD));
    assert_eq!((first.got(), kid.got(), leader.got()), ((1, 0), (1, 0), (0, 0)));
    end(vec![kid, leader, first]);
}

#[test]
fn a_child_is_in_its_parents_group_whatever_it_is_made_with() {
    let probe = probe(false);
    assert_eq!(Some(format!("its group is {}", probe.host.group()).as_str()), windows("pgid a process in a new console"));
    let mut lines = 1;
    for (flags, label) in FLAGS {
        let kid = spawn(probe.host.pid, flags, true);
        assert_eq!(Some(format!("its group is {}, it has a console {}", kid.group(), kid.has_console()).as_str()), windows(&format!("pgid a child {label}")), "{label}");
        lines += 1;
        if flags == NEW_GROUP {
            let member = spawn(kid.pid, 0, true);
            assert_eq!(Some(format!("its group is {}, it has a console {}", member.group(), member.has_console()).as_str()), windows("pgid a child of a group's leader"));
            lines += 1;
            end(vec![member]);
        }
        end(vec![kid]);
    }
    probe.end();
    // (Where the group id is: `procparams_tests`.)
    assert_eq!(lines + 2, kept("pgid "));
}

/// One of the probe's senders: its four events, as it printed them; how
/// many Ctrl+C and Ctrl+Break events it got itself (its handler takes
/// each before its next call).
fn sends(who: &str, sender: &mut Process, lines: &mut usize) -> (usize, usize) {
    let targets = [("Ctrl+C to group 0", CTRL_C_EVENT, 0), ("Ctrl+Break to group 0", CTRL_BREAK_EVENT, 0), ("Ctrl+Break to its group", CTRL_BREAK_EVENT, group_of(sender.pid)), ("Ctrl+Break to its parent's id", CTRL_BREAK_EVENT, sender.parent)];
    let mut got = (0, 0);
    for (what, event, group) in targets {
        let (ok, error) = sender.call("GenerateConsoleCtrlEvent", &[event, group]);
        assert_eq!(Some(format!("{ok} error {error}").as_str()), windows(&format!("nocon {who}, {what}")), "{who}, {what}");
        *lines += 1;
        let events = take_event_list(&sender.ctx);
        got.0 += events.iter().filter(|&&e| e == CTRL_C_EVENT).count();
        got.1 += events.iter().filter(|&&e| e == CTRL_BREAK_EVENT).count();
    }
    got
}

#[test]
fn a_sender_without_a_console_sends_nothing_and_one_that_attached_does() {
    let mut lines = 0;
    for (mode, who) in [('s', "a detached sender"), ('r', "a sender after FreeConsole"), ('a', "a sender that attached to its parent's console")] {
        let probe = probe(false);
        let mut sender = spawn(probe.host.pid, if mode == 's' { DETACHED_PROCESS } else { 0 }, true);
        assert_eq!(sender.call("SetConsoleCtrlHandler", &[0x6000, 1]).0, 1);
        if mode != 's' {
            assert_eq!(Some(format!("{}", sender.call("FreeConsole", &[]).0).as_str()), windows(&format!("nocon {who}, FreeConsole")));
            lines += 1;
        }
        if mode == 'a' {
            // (The last error it left is not kept.)
            assert_eq!(sender.call("AttachConsole", &[probe.host.pid]).0, 1);
        }
        // (Both lines of a sender start the same: the first is this one.)
        assert_eq!(Some(format!("it has a console {}, its group is {}", sender.has_console(), sender.group()).as_str()), windows(&format!("nocon {who}")));
        let (c, b) = sends(who, &mut sender, &mut lines);
        let saw = format!("nocon {who}: it saw C {c} Break {b}");
        assert!(WINDOWS.lines().any(|line| line == saw), "{saw}");
        let (c, b) = probe.host.got();
        let ended = format!("nocon {who}: it ended 7, its parent saw C {c} Break {b}");
        assert!(WINDOWS.lines().any(|line| line == ended), "{ended}");
        lines += 3;
        end(vec![sender]);
        probe.end();
    }
    assert_eq!(lines, kept("nocon "));
}

#[test]
fn a_console_that_closes_ends_its_programs_whatever_their_handler_answers() {
    let cases = [
        ("a program in a console of its own, mode x, WM_CLOSE to the console's window", None),
        ("a program in a console of its own, mode y, WM_CLOSE to the console's window", Some(1)),
        ("a program in a console of its own, mode z, WM_CLOSE to the console's window", Some(0)),
        // (That ClosePseudoConsole sends the programs CTRL_CLOSE_EVENT:
        // `pseudo_tests`.)
        ("a program in a pseudoconsole, mode d, ClosePseudoConsole", None),
        ("a program in a pseudoconsole, mode h, ClosePseudoConsole", Some(1)),
        ("a program in a pseudoconsole, mode f, ClosePseudoConsole", Some(0)),
    ];
    for (case, answer) in cases {
        let probe = probe(false);
        let mut program = spawn(probe.host.pid, CREATE_NEW_CONSOLE, true);
        if answer.is_some() {
            assert_eq!(program.call("SetConsoleCtrlHandler", &[0x6000, 1]).0, 1);
        }
        // The handlers' chain, the handler answering `answer`.
        let (mut called, mut returned, mut saw) = (0, None, Vec::new());
        let code = loop {
            match ctrl_next(&program.ctx, CTRL_CLOSE_EVENT, called, returned) {
                CtrlStep::Call { function, argument, called: next } => {
                    assert_eq!(function, 0x6000);
                    saw.push(argument.to_string());
                    called = next;
                    returned = answer;
                }
                CtrlStep::Handled => break None,
                CtrlStep::Exit(code) => break Some(code),
            }
        };
        let saw = if saw.is_empty() { "nothing".to_string() } else { saw.join(",") };
        let line = format!("it ended {:X}, its handler saw {saw}", code.unwrap_or(7));
        assert_eq!(Some(line.as_str()), windows(&format!("close {case}")), "{case}");
        end(vec![program]);
        probe.end();
    }
    assert_eq!(cases.len(), kept("close "));
}

#[test]
fn a_handler_still_takes_ctrl_c_and_ctrl_break() {
    let probe = probe(false);
    let mut program = spawn(probe.host.pid, 0, true);
    assert_eq!(program.call("SetConsoleCtrlHandler", &[0x6000, 1]).0, 1);
    for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
        assert_eq!(ctrl_next(&program.ctx, event, 0, None), CtrlStep::Call { function: 0x6000, argument: event, called: 1 });
        assert_eq!(ctrl_next(&program.ctx, event, 1, Some(1)), CtrlStep::Handled);
    }
    end(vec![program]);
    probe.end();
}
