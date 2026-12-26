//! The child's command line, replayed against what `cmdline2210.c`
//! printed on Windows (`testdata/cmdline2210-windows.txt`): the same
//! files on a drive of the test's own, each of the probe's calls, and the
//! command line the program is started with.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::unicode_command_lines::{started, Program, ARG, ARG2, OUT};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../testdata/cmdline2210-windows.txt");

/// The text between the brackets that follow `field`, up to `end`.
fn between<'a>(line: &'a str, field: &str, end: &str) -> &'a str {
    let rest = line.split_once(field).unwrap_or_else(|| panic!("{field}: {line}")).1;
    rest.split_once(end).unwrap_or_else(|| panic!("{end}: {line}")).0
}

#[test]
fn a_program_found_past_a_space_is_quoted_for_the_child_as_on_windows() {
    let lines: Vec<&str> = WINDOWS.lines().collect();
    let cases: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].contains(" app=[")).collect();
    assert_eq!(cases.len(), 15);
    for x64 in [false, true] {
        for &at in &cases {
            let case = lines[at];
            let label = case.split(' ').next().unwrap();
            let mut p = Program::new(&format!("quoted-{label}"), x64);
            for folder in ["otw 2210/a b", "otw2210"] {
                std::fs::create_dir_all(p.root.join(folder)).unwrap();
            }
            for file in ["otw 2210/a b/plain.exe", "otw 2210/a b/sp ace.exe", "otw2210/plain.exe"] {
                std::fs::write(p.root.join(file), b"MZ").unwrap();
            }
            p.launches();
            if label.starts_with("current") {
                p.ctx.shared.borrow_mut().current_dir = b"C:\\otw 2210\\a b".to_vec();
            }
            let line = case.split_once("line=[").unwrap().1.strip_suffix(']').unwrap();
            let application = match between(case, "app=[", "] line=") {
                "NULL" => 0,
                name => p.wide(ARG2, name),
            };
            let made = if label == "ansi-spaces" {
                p.memory.write_bytes(ARG, &[line.as_bytes(), &[0]].concat()).unwrap();
                p.call("KERNEL32.dll", "CreateProcessA", &[0, ARG, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT])
            } else {
                let line = p.wide(ARG, line);
                p.call("KERNEL32.dll", "CreateProcessW", &[application, line, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT])
            };
            let answer = lines[at + 1].trim_start();
            if let Some(error) = answer.strip_prefix("failed ") {
                assert_eq!((made, p.ctx.shared.borrow().last_error), (0, error.parse().unwrap()), "{case}");
                assert!(started().is_empty(), "{case}");
                continue;
            }
            assert_eq!(made, 1, "x64 {x64}: {case}");
            assert_eq!(started()[0].1, between(answer, "child [", "] argc="), "x64 {x64}: {case}");
            if label != "ansi-spaces" {
                assert_eq!(p.read_wide(ARG), line, "the caller's buffer: {case}");
            }
        }
    }
}
