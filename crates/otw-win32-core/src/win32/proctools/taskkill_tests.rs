//! TASKKILL.EXE's options, rights, messages and exit codes, pinned to what
//! Windows did (#3053; `scripts/windows-oracle/proctools3053.c`, kept as
//! testdata/proctools3053-windows.txt). The processes are made here; their
//! ending is a fake, so nothing real is ended.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::taskkill::{self, Ops, Pick};
use super::tasklist;
use crate::win32::procs::{Info, Window};
use crate::win32::security::{Sid, Token};

/// Asks and ends are recorded; `windows` are the processes with a window
/// that answers a close request, `outside` those the caller's sandbox
/// keeps it from, `services` those a service runs in.
#[derive(Default)]
struct Fake {
    windows: Vec<u32>,
    outside: Vec<u32>,
    services: Vec<u32>,
    asked: Vec<u32>,
    ended: Vec<u32>,
}

impl Ops for Fake {
    fn reaches(&self, info: &Info) -> bool {
        !self.outside.contains(&info.pid)
    }

    fn hosts_service(&self, pid: u32) -> bool {
        self.services.contains(&pid)
    }

    fn ask_to_close(&mut self, pid: u32) -> bool {
        self.asked.push(pid);
        self.windows.contains(&pid)
    }

    fn end(&mut self, pid: u32) -> bool {
        self.ended.push(pid);
        true
    }
}

fn words(line: &str) -> Vec<String> {
    let mut words = crate::win32::services::sc::words(line);
    words.remove(0);
    words
}

fn user(name: &str, rid: u32, elevated: bool) -> Token {
    Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), false, &format!("C:\\Users\\{name}"), elevated)
}

fn process(pid: u32, parent: u32, path: &str, token: Token, window: bool) -> Info {
    Info {
        pid,
        parent,
        path: path.into(),
        token,
        windows: if window { vec![Window { hwnd: pid + 0x1000, thread: 1, title: format!("{path} window"), visible: true }] } else { Vec::new() },
        ..Info::default()
    }
}

fn system_token() -> Token {
    let mut token = Token::legacy();
    token.user.sid = tasklist::system_sid();
    token.user.name = "SYSTEM".into();
    token
}

/// Ann's processes (unelevated), Bob's elevated one, and the system's.
fn table() -> Vec<Info> {
    vec![
        process(4, 0, "System", system_token(), false),
        process(100, 4, "C:\\apps\\tkchild.exe", user("ann", 1001, false), true),
        process(101, 4, "C:\\apps\\tkchild.exe", user("ann", 1001, false), false),
        process(102, 100, "C:\\apps\\other.exe", user("ann", 1001, false), false),
        process(200, 4, "C:\\apps\\tkchild.exe", user("bob", 1002, true), true),
        process(300, 4, "C:\\apps\\ann-elevated.exe", user("ann", 1001, true), true),
    ]
}

fn ann() -> Token {
    user("ann", 1001, false)
}

fn run(line: &str, infos: &[Info], actor: &Token, ops: &mut Fake) -> (String, u32) {
    let options = taskkill::parse(&words(line)).expect("options");
    let (said, code) = taskkill::run(&options, infos, actor, 9999, ops);
    // Errors, and nothing else, go to the standard error.
    for said in &said {
        assert_eq!(said.error, said.text.starts_with("ERROR:"), "{said:?}");
    }
    (said.into_iter().map(|said| said.text).collect(), code)
}

/// The exit codes Windows gave, by the name the kept output has them
/// under, against what the same command comes to here.
#[test]
fn the_measured_exit_codes_come_out() {
    let kept = include_str!("testdata/proctools3053-windows.txt");
    let measured = |name: &str| -> u32 {
        let line = kept.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')).unwrap_or_else(|| panic!("{name} is kept"));
        line.trim().parse().unwrap()
    };
    for (name, line) in [
        ("pid.not_found", "/pid 999999 /f"),
        ("pid.text", "/pid abc"),
        ("image.not_found", "/im nosuch.exe"),
        ("image.wildcard.without_fi", "/im tkc* /f"),
        ("image.wildcard.with_fi", "/im tkc* /fi \"IMAGENAME eq tkchild.exe\" /f"),
        ("fi.no_match", "/fi \"IMAGENAME eq nosuch.exe\" /f"),
        ("fi.ended", "/fi \"IMAGENAME eq tkc*\" /f"),
        ("noforce.window_asked", "/pid 100"),
        ("noforce.no_window", "/pid 101"),
        ("system_pid4", "/pid 4"),
        ("elevated_from_unelevated", "/pid 300 /f"),
        ("mix.ended_and_refused", "/pid 101 /pid 300 /f"),
        ("mix.ended_and_no_window", "/pid 100 /pid 101"),
        ("mix.not_found_and_ended", "/im tkchild.exe /im nosuch.exe /f"),
        ("mix.not_found_and_refused", "/pid 999999 /pid 4"),
        ("noargs", ""),
        ("help", "/?"),
        ("badoption", "/bogus"),
        ("badfilter", "/fi \"BOGUS eq x\" /f"),
    ] {
        let code = match taskkill::parse(&words(&format!("taskkill {line}"))) {
            Ok(options) => taskkill::run(&options, &table(), &ann(), 9999, &mut Fake { windows: vec![100], ..Fake::default() }).1,
            Err(_) => taskkill::EXIT_ERROR,
        };
        assert_eq!(code, measured(&format!("taskkill.exit.{name}")), "{line}");
    }
}

/// A sandbox's process gets no further with taskkill than on its own.
#[test]
fn a_process_outside_the_callers_sandbox_is_refused() {
    let mut ops = Fake { windows: vec![100], outside: vec![100], ..Fake::default() };
    assert_eq!(run("taskkill.exe /pid 100", &table(), &ann(), &mut ops).1, 1);
    assert_eq!(run("taskkill.exe /pid 100 /f", &table(), &ann(), &mut ops).1, 1);
    assert!(ops.asked.is_empty() && ops.ended.is_empty());
}

/// A service's process, running as SYSTEM: an administrator's to end;
/// SYSTEM's others nobody's.
#[test]
fn a_services_process_is_ended_by_an_administrator_only() {
    let mut infos = table();
    infos.push(process(400, 4, "C:\\apps\\service.exe", system_token(), false));
    let admin = Token::user("root", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\root", true);
    let mut ops = Fake { services: vec![400], ..Fake::default() };
    assert_eq!(run("taskkill.exe /im service.exe /f", &infos, &ann(), &mut ops).1, 1);
    assert!(ops.ended.is_empty());
    assert_eq!(run("taskkill.exe /im service.exe /f", &infos, &admin, &mut ops).1, 0);
    assert_eq!(ops.ended, vec![400]);
    let mut ops = Fake::default();
    assert_eq!(run("taskkill.exe /im service.exe /f", &infos, &admin, &mut ops).1, 1);
    assert!(ops.ended.is_empty());
}

/// Every program descends from the system's processes: `/t` on one of
/// those takes nothing with it.
#[test]
fn the_systems_tree_is_not_ended() {
    let mut infos = table();
    infos.insert(0, process(0, 0, "System Idle Process", system_token(), false));
    let mut ops = Fake::default();
    assert_eq!(run("taskkill.exe /pid 4 /pid 0 /t /f", &infos, &Token::legacy(), &mut ops).1, 1);
    assert!(ops.ended.is_empty());
}

#[test]
fn an_option_may_start_with_a_dash() {
    let o = taskkill::parse(&words("taskkill -F -im x.exe")).unwrap();
    assert_eq!((o.force, o.picks), (true, vec![Pick::Image("x.exe".into())]));
}

#[test]
fn options_are_read_and_wrong_ones_are_refused() {
    let o = taskkill::parse(&words("taskkill.exe /im x.exe /pid 12 /f /t")).unwrap();
    assert_eq!(o.picks, vec![Pick::Image("x.exe".into()), Pick::Pid("12".into())]);
    assert!(o.force && o.tree);
    assert!(taskkill::parse(&words("taskkill.exe /pid")).is_err());
    assert!(taskkill::parse(&words("taskkill.exe /bogus")).is_err());
    assert!(taskkill::parse(&words("taskkill.exe /fi \"PID eq abc\" /f")).is_err(), "a filter is checked");
    assert!(taskkill::parse(&words("taskkill.exe /?")).unwrap().help);
}

#[test]
fn nothing_to_end_is_an_error() {
    let mut ops = Fake::default();
    let (text, code) = run("taskkill.exe /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 1);
    assert!(text.starts_with("ERROR:"));
    assert!(ops.asked.is_empty() && ops.ended.is_empty());
}

#[test]
fn a_pid_that_is_not_there_is_not_found_and_gives_128() {
    let mut ops = Fake::default();
    let (text, code) = run("taskkill.exe /pid 999999 /f", &table(), &ann(), &mut ops);
    assert_eq!((code, text.as_str()), (128, "ERROR: The process \"999999\" not found.\r\n"));
    let (text, code) = run("taskkill.exe /pid abc", &table(), &ann(), &mut ops);
    assert_eq!((code, text.contains("\"abc\" not found")), (128, true), "a PID that is no number is not found");
    assert!(ops.ended.is_empty());
}

#[test]
fn an_image_name_is_exact_and_a_star_needs_a_filter() {
    let mut ops = Fake::default();
    let (_, code) = run("taskkill.exe /im \"tkc*\" /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 128, "without /fi the * is a letter (measured: not found)");
    let (_, code) = run("taskkill.exe /im tkchild /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 128, "the extension is part of the name");
    let (_, code) = run("taskkill.exe /im \"tkc*\" /fi \"IMAGENAME eq tkchild.exe\" /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 0, "with a filter the * is a wildcard (measured)");
}

#[test]
fn a_filter_with_no_match_is_the_info_line_and_0() {
    let mut ops = Fake::default();
    let (text, code) = run("taskkill.exe /fi \"IMAGENAME eq nosuch.exe\" /f", &table(), &ann(), &mut ops);
    assert_eq!((code, text.as_str()), (0, format!("{}\r\n", tasklist::NONE_MATCH).as_str()));
}

#[test]
fn the_system_and_other_users_are_refused_to_a_program_without_elevation() {
    let mut ops = Fake::default();
    let (text, code) = run("taskkill.exe /pid 4", &table(), &ann(), &mut ops);
    assert_eq!(code, 1, "the system's: Access is denied (measured for PID 4)");
    assert!(text.starts_with("ERROR: Access is denied to System (PID 4)"));
    let (_, code) = run("taskkill.exe /pid 200 /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 1, "another user's");
    let (_, code) = run("taskkill.exe /pid 300 /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 1, "an elevated program of the same user, by an unelevated one (measured)");
    assert!(ops.ended.is_empty(), "nothing was ended");
    let (_, code) = run("taskkill.exe /pid 101 /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 0, "its own unelevated program");
    assert_eq!(ops.ended, vec![101]);
    let admin = user("ann", 1001, true);
    let (_, code) = run("taskkill.exe /pid 300 /f", &table(), &admin, &mut ops);
    assert_eq!(code, 0, "an elevated one ends an elevated one of its user");
}

#[test]
fn without_f_a_window_is_asked_and_a_window_less_process_is_refused() {
    let mut ops = Fake { windows: vec![100], ..Fake::default() };
    let (text, code) = run("taskkill.exe /pid 100", &table(), &ann(), &mut ops);
    assert_eq!(code, 0);
    assert!(text.starts_with("SUCCESS: Asked "), "{text}");
    assert_eq!((ops.asked.clone(), ops.ended.len()), (vec![100], 0), "asked, not ended");
    let (text, code) = run("taskkill.exe /pid 101", &table(), &ann(), &mut ops);
    assert_eq!(code, 1);
    assert!(text.starts_with("ERROR:") && text.contains("/f"), "{text}");
    let (_, code) = run("taskkill.exe /pid 101 /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 0, "with /f it ends");
}

#[test]
fn f_ends_and_the_tree_is_ended_children_first() {
    let mut ops = Fake::default();
    let (text, code) = run("taskkill.exe /pid 100 /f /t", &table(), &ann(), &mut ops);
    assert_eq!(code, 0);
    assert_eq!(ops.ended, vec![102, 100], "the child before its parent (as Windows lists them)");
    let child = text.find("PID 102").expect("the child line");
    let root = text.find("PID 100)").expect("the root line");
    assert!(child < root && text.contains(", child of PID 100"), "{text}");
}

#[test]
fn a_mix_of_ended_and_refused_exits_0_and_not_found_wins() {
    let mut ops = Fake { windows: vec![100], ..Fake::default() };
    let (text, code) = run("taskkill.exe /fi \"IMAGENAME eq tkchild.exe\"", &table(), &ann(), &mut ops);
    assert_eq!(code, 0, "one asked to close and others refused (measured: exit 0)");
    assert!(text.contains("SUCCESS: Asked") && text.contains("ERROR:"), "{text}");
    let (_, code) = run("taskkill.exe /im tkchild.exe /im nosuch.exe /f", &table(), &ann(), &mut ops);
    assert_eq!(code, 128, "a name that is not there gives 128 (measured)");
}

#[test]
fn the_exit_codes_are_the_measured_ones() {
    assert_eq!(taskkill::exit_code(false, false, true), 1, "refused or without a window, nothing ended");
    assert_eq!(taskkill::exit_code(false, true, true), 0);
    assert_eq!(taskkill::exit_code(true, true, false), 128);
    assert_eq!(taskkill::exit_code(true, false, true), 128);
    assert_eq!(taskkill::exit_code(false, false, false), 0);
}

#[test]
fn a_program_does_not_end_itself() {
    let mut ops = Fake::default();
    let infos = vec![process(9999, 0, "C:\\me.exe", user("ann", 1001, false), false)];
    let (text, code) = run("taskkill.exe /pid 9999 /f", &infos, &ann(), &mut ops);
    assert_eq!(code, 1, "{text}");
    assert!(ops.ended.is_empty());
}
