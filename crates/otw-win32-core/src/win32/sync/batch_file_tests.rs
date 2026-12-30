//! Batch files started by CreateProcess, replayed against what
//! `bat2963.c` printed on Windows (`testdata/bat2963-windows.txt`, #2963):
//! the same files on a drive of the test's own, each of the probe's calls,
//! and the program and command line the launcher is given.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::unicode_command_lines::{started, Program, ARG, ARG2, OUT};

const WINDOWS: &str = include_str!("../testdata/bat2963-windows.txt");
/// The probe itself, its ComSpec for most cases.
const SELF: &str = "C:\\tools\\bat2963.exe";

/// The probe's folder and its program in the place of their names.
fn named(text: &str) -> String {
    text.replace('~', "C:\\b2963").replace("SELF", SELF)
}

/// The text between `from` and the next `to`.
fn between<'a>(line: &'a str, from: &str, to: &str) -> &'a str {
    let rest = line.split_once(from).unwrap_or_else(|| panic!("{from}: {line}")).1;
    rest.split_once(to).unwrap_or_else(|| panic!("{to}: {line}")).0
}

#[test]
fn a_batch_file_is_started_as_on_windows() {
    let cases: Vec<&str> = WINDOWS.lines().filter(|line| line.contains(" -> ")).collect();
    assert_eq!(cases.len(), 20);
    for x64 in [false, true] {
        for case in &cases {
            let name = case.split(':').next().unwrap();
            let mut p = Program::new(&format!("bat-{name}"), x64);
            for folder in ["b2963/with space", "tools", "WINDOWS/system32", "WINDOWS/SysWOW64"] {
                std::fs::create_dir_all(p.root.join(folder)).unwrap();
            }
            for (file, bytes) in [
                ("b2963/x.bat", "@echo off"),
                ("b2963/UP.BAT", "@echo off"),
                ("b2963/with space/y.cmd", "@echo off"),
                ("b2963/none.bat", ""),
                ("b2963/t.txt", "text"),
                ("b2963/prog.bat", "MZ"),
                ("tools/bat2963.exe", "MZ"),
                ("WINDOWS/system32/cmd.exe", "MZ"),
                ("WINDOWS/SysWOW64/cmd.exe", "MZ"),
            ] {
                std::fs::write(p.root.join(file), bytes).unwrap();
            }
            p.launches();
            p.ctx.shared.borrow_mut().needs_nt = true;
            p.ctx.shared.borrow_mut().current_dir = b"C:\\b2963".to_vec();
            let comspec = match name {
                "no-comspec" => None,
                "comspec-missing" => Some("C:\\gone\\cmd.exe"),
                _ => Some(SELF),
            };
            crate::win32::env::set(&p.ctx, "ComSpec", comspec);
            let application = match between(case, "app ", " line ") {
                "NULL" => 0,
                app => p.wide(ARG2, &named(app)),
            };
            let line = match between(case, " line ", " -> ") {
                "NULL" => 0,
                line => p.wide(ARG, &named(&line[1..line.len() - 1])),
            };
            let made = p.call("KERNEL32.dll", "CreateProcessW", &[application, line, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]);
            if let Some((_, error)) = case.split_once(" err=") {
                // (A file that is no program: the launcher itself says so,
                // which the test's does not.)
                if error == "193" {
                    assert!(!started()[0].1.contains("/c"), "x64 {x64}: {case}");
                } else {
                    assert_eq!((made, p.ctx.shared.borrow().last_error), (0, error.parse().unwrap()), "x64 {x64}: {case}");
                    assert!(started().is_empty(), "x64 {x64}: {case}");
                }
                continue;
            }
            assert_eq!(made, 1, "x64 {x64}: {case}");
            let (program, child, _) = started()[0].clone();
            if name == "no-comspec" {
                assert!(program.to_ascii_lowercase().ends_with("\\cmd.exe"), "x64 {x64}: {program}");
                assert_eq!(child.to_ascii_lowercase(), "c:\\windows\\system32\\cmd.exe /c x.bat a", "x64 {x64}");
                continue;
            }
            assert_eq!(program, named(between(case, " image ", " said ")), "x64 {x64}: {case}");
            assert_eq!(child, named(between(case, " said [", "] line-after ")), "x64 {x64}: {case}");
        }
    }
}
