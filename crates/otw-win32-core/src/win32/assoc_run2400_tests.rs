//! Where ShellExecuteEx finds a bare program name (#2400): every line of
//! the measured testdata/run2400-windows.txt replayed on `find_program`
//! with the same files and App Paths keys (a set of names and the test's
//! registry; nothing runs), and what programs get of it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use super::assoc::{find_program, follows_user_app_paths, for_shell_execute, search_order};
use super::registry;

const MEASURED: &str = include_str!("testdata/run2400-windows.txt");
const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
const HKLM: &str = "HKEY_LOCAL_MACHINE";
const USER: &str = "{work}\\user\\r24user.exe";
const MACHINE: &str = "{work}\\machine\\r24machine.exe";

fn key(root: &str, name: &str) -> String {
    format!("{root}\\Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{name}")
}

/// The files the probe puts out for `label` (without the two targets, which
/// are always there), and the values under the root tested and the other
/// root.
fn set_up(label: &str) -> (Vec<String>, Vec<(&'static str, String)>, Vec<(&'static str, String)>) {
    let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    let all = |folder: &str, name: &str, extensions: &[&str]| extensions.iter().map(|e| format!("{{work}}\\{folder}\\{name}.{e}")).collect::<Vec<_>>();
    let user = || USER.to_string();
    let gone = || "{work}\\gone\\r24gone.exe".to_string();
    match label {
        "extension" => (all("cwd", "r24e", &["cmd", "bat", "exe", "com", "pif"]), vec![], vec![]),
        "PATHEXT=.CMD;.EXE" => (all("path1", "r24p", &["cmd", "bat", "exe", "com"]), vec![], vec![]),
        "cwd .cmd, path1 .exe" => (files(&["{work}\\cwd\\r24f.cmd", "{work}\\path1\\r24f.exe"]), vec![], vec![]),
        "path1 .bat, path2 .com" => (files(&["{work}\\path1\\r24g.bat", "{work}\\path2\\r24g.com"]), vec![], vec![]),
        "r24d1.5.exe on PATH" => (files(&["{work}\\path1\\r24d1.5.exe"]), vec![], vec![]),
        "r24d1.5.exe in cwd" => (files(&["{work}\\cwd\\r24d1.5.exe"]), vec![], vec![]),
        "key r24d1.5.exe" => (vec![], vec![("r24d1.5.exe", user())], vec![]),
        "key r24d1.5" => (vec![], vec![("r24d1.5", user())], vec![]),
        "r24t.exe in cwd" => (files(&["{work}\\cwd\\r24t.exe"]), vec![], vec![]),
        "key without .exe" => (vec![], vec![("r24k", user())], vec![]),
        "key r24k.com" => (vec![], vec![("r24k.com", user())], vec![]),
        "value in quotes" => (vec![], vec![("r24k.exe", format!("\"{USER}\""))], vec![]),
        "REG_SZ with a variable" => (vec![], vec![("r24k.exe", "%R2400_USER%".into())], vec![]),
        "the program is gone" => (vec![], vec![("r24k.exe", gone())], vec![]),
        "the program is gone, one in path1" => (files(&["{work}\\path1\\r24k.exe"]), vec![("r24k.exe", gone())], vec![]),
        "gone here, there under the other root" => (vec![], vec![("r24k.exe", gone())], vec![("r24k.exe", MACHINE.into())]),
        "empty here, there under the other root" => (vec![], vec![("r24k.exe", String::new())], vec![("r24k.exe", MACHINE.into())]),
        "only under the other root" => (vec![], vec![], vec![("r24k.exe", MACHINE.into())]),
        "a bare name and a Path value" => (vec![], vec![("r24k.exe", "r24user.exe".into())], vec![]),
        "nothing" => (vec![], vec![], vec![]),
        _ => panic!("no set-up for {label:?}"),
    }
}

#[test]
fn every_measured_name_is_found_where_windows_finds_it() {
    let _drive = crate::win32::crt::TestDir::drive("run2400");
    // The folders as the probe names them; Windows' as OTW has it.
    let named = |path: &str| path.replace("C:\\WINDOWS\\", "{win}\\");
    let (mut elevated, mut lines, mut last) = (true, 0, String::new());
    let mut there: BTreeSet<String> = BTreeSet::new();
    for line in MEASURED.lines().filter(|l| !l.starts_with('#')) {
        if line.starts_with("===") {
            elevated = line.starts_with("=== elevated");
            last.clear();
            continue;
        }
        let (case, expected) = line.split_once(" -> ").unwrap();
        let (case, name) = case.strip_suffix('"').unwrap().split_once(" \"").unwrap();
        let (label, round) = case.rsplit_once(' ').unwrap();
        let (root, other) = if elevated { (HKLM, HKCU) } else { (HKCU, HKLM) };
        if label != last || round == "1" {
            for (root, name) in [HKCU, HKLM].into_iter().flat_map(|r| ["r24x.exe", "r24k", "r24k.exe", "r24k.com", "r24d1.5", "r24d1.5.exe"].map(|n| (r, n))) {
                registry::delete_key(&key(root, name));
            }
            there = [USER, MACHINE].map(String::from).into();
            if matches!(label, "bare" | "exe" | "directory") {
                there.extend(["{work}\\app", "{work}\\cwd", "{work}\\dir", "{work}\\path1", "{work}\\path2", "{sys}", "{win}"].map(|f| format!("{f}\\r24x.exe")));
                registry::set_string(&key(HKCU, "r24x.exe"), "", USER.as_bytes());
                registry::set_string(&key(HKLM, "r24x.exe"), "", MACHINE.as_bytes());
            } else {
                let (files, here, elsewhere) = set_up(label);
                there.extend(files);
                for (root, values) in [(root, here), (other, elsewhere)] {
                    for (name, value) in values {
                        registry::set_string(&key(root, name), "", value.as_bytes());
                    }
                }
            }
            last = label.to_string();
        }
        let first = if label == "directory" { "{work}\\dir" } else { "{work}\\cwd" };
        let dirs = search_order(first, &["{sys}"], "{work}\\path1;{work}\\path2");
        let found = find_program(name, &dirs, (!elevated).then_some(HKCU), &|path| there.contains(&named(path))).map(|f| named(&f.program));
        assert_eq!(found.as_deref().unwrap_or("error 2"), expected, "elevated {elevated}: {line}");
        // The next round is without the copy that ran.
        match found.as_deref() {
            Some(USER) => registry::delete_key(&key(HKCU, "r24x.exe")),
            Some(MACHINE) => registry::delete_key(&key(HKLM, "r24x.exe")),
            Some(found) => drop(there.remove(found)),
            None => {}
        }
        lines += 1;
    }
    assert_eq!(lines, 95, "every line of the measurement");
}

/// The 32-bit build of the probe (the same run): Windows' `System` folder
/// too, after SysWOW64 and before the Windows folder.
#[test]
fn a_32_bit_program_looks_in_system_between_syswow64_and_windows() {
    let dirs = search_order("C:\\here", &["C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM"], "C:\\a;C:\\b");
    assert_eq!(dirs, ["C:\\here", "C:\\WINDOWS\\SYSTEM32", "C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS", "C:\\a", "C:\\b"]);
}

#[test]
fn shell_execute_looks_in_lpdirectory_and_for_an_elevated_program_past_the_users_keys() {
    let drive = crate::win32::crt::TestDir::drive("run2400-execute").kept();
    for file in ["here/tool.exe", "there/tool.exe", "mine/app.exe", "own/calc.exe"] {
        std::fs::create_dir_all(drive.join(file).parent().unwrap()).unwrap();
        std::fs::write(drive.join(file), b"MZ").unwrap();
    }
    let ctx = crate::win32::ApiContext::default();
    ctx.shared.borrow_mut().current_dir = b"C:\\here".to_vec();
    // What the process's PATHEXT says is nothing to ShellExecute.
    crate::win32::env::set(&ctx, "PATHEXT", Some(".TXT"));
    let execute = |file: &str, directory: &str| String::from_utf8(for_shell_execute(&ctx, b"open", file.as_bytes(), b"", directory.as_bytes()).0).unwrap();
    assert_eq!(execute("tool", ""), "C:\\here\\tool.exe");
    assert_eq!(execute("tool", "C:\\there"), "C:\\there\\tool.exe", "lpDirectory in place of the current folder");
    assert_eq!(execute("tool", "C:\\mine"), "tool", "and not the current folder after it");
    // The calling program's own folder is not looked in.
    ctx.shared.borrow_mut().program_path = b"C:\\own\\me.exe".to_vec();
    assert_eq!(execute("calc", ""), "calc");
    // The user's own App Paths key.
    let sid = crate::win32::security::sid::Sid::parse("S-1-5-21-1-2-3-1001").unwrap();
    let mut token = crate::win32::security::Token::user("Ann", sid, true, "C:\\Users\\Ann", false);
    registry::set_string(&key(&token.hkcu().join("\\"), "app.exe"), "", b"C:\\mine\\app.exe");
    ctx.shared.borrow_mut().token = token.clone();
    assert_eq!(execute("app", ""), "C:\\mine\\app.exe");
    token.elevated = true;
    assert!(!follows_user_app_paths(&token) && follows_user_app_paths(&crate::win32::security::Token::legacy()));
    ctx.shared.borrow_mut().token = token;
    assert_eq!(execute("app", ""), "app", "an elevated program does not follow it");
    let _ = std::fs::remove_dir_all(drive);
}

#[test]
fn the_shells_own_programs_are_asked_of_the_shell_when_no_file_has_their_name() {
    use super::explorer::{explorer_arguments, open_shell_program, shell_program, take_next, Request};
    assert_eq!(shell_program("TaskMgr.EXE"), Some("taskmgr"));
    assert_eq!(shell_program(" \"explorer\" "), Some("explorer"));
    assert_eq!([shell_program("notepad"), shell_program("C:\\explorer.exe"), shell_program("explorer.com")], [None; 3]);
    assert_eq!(explorer_arguments(""), (false, String::new()));
    assert_eq!(explorer_arguments("\"C:\\My Documents\""), (false, "C:\\My Documents".into()));
    assert_eq!(explorer_arguments("/e, /select,\"C:\\a b.txt\""), (true, "C:\\a b.txt".into()));
    assert_eq!(explorer_arguments("/e"), (false, String::new()));
    let ctx = crate::win32::ApiContext::default();
    ctx.shared.borrow_mut().current_dir = b"C:\\WORK".to_vec();
    let open = |verb: &str, file: &str, resolved: &str, parameters: &str| open_shell_program(&ctx, verb.as_bytes(), file.as_bytes(), b"", resolved.as_bytes(), parameters.as_bytes());
    // No shell there to ask: the call goes on, and fails as before.
    assert!(!open("open", "taskmgr", "taskmgr", ""));
    crate::win32::prompt::attach_host();
    assert!(open("", "taskmgr", "taskmgr", ""));
    assert_eq!(take_next(), Some(Request::Program { name: "taskmgr", arguments: String::new() }));
    // A path given to Explorer: in full, from the program's folder.
    assert!(open("open", "explorer.exe", "explorer.exe", "/select,a.txt"));
    assert_eq!(take_next(), Some(Request::Program { name: "explorer", arguments: "/select,C:\\WORK\\a.txt".into() }));
    // A URL stays as it is, a `file:` one with one slash or none too.
    for url in ["file:///C:/a%20b.txt", "file:C:\\a.txt", "mailto:ann@example.com"] {
        assert!(open("open", "explorer", "explorer", url));
        assert_eq!(take_next(), Some(Request::Program { name: "explorer", arguments: url.into() }));
    }
    // A file of that name was found, another verb, another program.
    assert!(!open("open", "explorer", "C:\\TOOLS\\explorer.exe", "") && !open("runas", "control", "control", "") && !open("open", "calc", "calc", ""));
    assert_eq!(take_next(), None);
}
