//! Where CreateProcess looks for the program it is given, replayed against
//! what `launch2546.c` found on Windows (`testdata/launch2546-windows.txt`,
//! which says how it is written): each case's files on a drive of the
//! test's own, the call made, the program that started deleted, and the
//! call made again until it fails (#2546).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::launch::{first_program, shell_candidates};
use super::unicode_command_lines::{started, Program, ARG, ARG2, OUT};
use crate::win32::{crt::host_path, env};

const WINDOWS: &str = include_str!("../testdata/launch2546-windows.txt");
const ENVIRONMENT: u32 = 0x0002_4000;
const FOLDER: u32 = 0x0002_8000;

/// Where OTW differs from Windows: what runs and the last error here.
const DIFFERENT: [(&str, &str, u32); 13] = [
    // A full path starts what it always started: `.exe` is added to a name
    // without a dot and to no other. Windows tries the name as it is
    // first, then with `.exe` whatever it has.
    ("full-noext", r"cur\x2546.exe", 2),
    ("full-noext-quoted", r"cur\x2546.exe", 2),
    ("full-dot-name", "-", 2),
    ("program-rule-bare", r"quoted cur\pro gram\x2546.exe", 2),
    // ... as an application name too, where Windows adds nothing and
    // takes no quotes.
    ("app-full-noext", r"p1\x2546.exe", 2),
    ("app-quoted", r"p1\x2546.exe", 2),
    // An empty application name is none.
    ("app-empty", "own:x2546.exe", 2),
    // A folder is passed by.
    ("folder-first", r"cur\x2546.exe, p1\x2546.exe", 2),
    // The search stops at a file that is no program, as on Windows; it is
    // the launcher that refuses it, and the tests' starts anything.
    ("text-first", r"prog\x2546.exe, cur\x2546.exe", 2),
    ("text-on-path", r"p1\x2546.exe, p2\x2546.exe", 2),
    // Other error codes.
    ("blank-first", "-", 2),
    ("none-app-folder", "-", 2),
    ("app-noline", r"cur\x2546.exe", 2),
];

/// The kinds of program that call.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Caller {
    X64,
    Wow64,
    Windows95,
}

/// The guest path of `PLACE\NAME`.
fn guest(caller: Caller, item: &str) -> String {
    let (place, name) = item.split_once('\\').unwrap();
    match place {
        "sys" if caller == Caller::Wow64 => format!("C:\\WINDOWS\\SysWOW64\\{name}"),
        // OTW's 64-bit system folder is SYSTEM.
        "sys" | "system" => format!("C:\\WINDOWS\\SYSTEM\\{name}"),
        "windir" => format!("C:\\WINDOWS\\{name}"),
        "other" => format!("C:\\WINDOWS\\SysWOW64\\{name}"),
        _ => format!("C:\\o2546\\{item}"),
    }
}

/// The places a list of the table names, in order.
fn places(list: &str) -> Vec<String> {
    let mut all = Vec::new();
    for item in list.split(", ").filter(|&item| item != "-") {
        let (mark, item) = item.strip_prefix("quoted ").map_or(("", item), |item| ("quoted ", item));
        let (folders, name): (&[&str], &str) = if let Some(name) = item.strip_prefix("own:") {
            (&["prog", "cur", "p1", "p2"], name)
        } else if let Some(name) = item.strip_prefix("all:") {
            (&["prog", "cur", "p1", "p2", "sys", "system", "windir", "other"], name)
        } else if let Some(name) = item.strip_prefix("searched:") {
            (&["prog", "cur", "sys", "system", "windir", "p1", "p2"], name)
        } else {
            all.push(format!("{mark}{item}"));
            continue;
        };
        all.extend(folders.iter().map(|folder| format!("{mark}{folder}\\{name}")));
    }
    all
}

/// The text in brackets, with `@` as the folder it stands for.
fn text(field: &str) -> Option<String> {
    Some(field.strip_prefix('[')?.strip_suffix(']')?.replace('@', "C:\\o2546"))
}

fn write(guest: &str) {
    let host = host_path(guest.as_bytes()).unwrap();
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    std::fs::write(host, b"MZ").unwrap();
}

fn program(tag: &str, caller: Caller) -> Program {
    let mut p = Program::new(tag, caller == Caller::X64);
    for folder in ["o2546/prog", "o2546/cur", "WINDOWS/SYSTEM", "WINDOWS/SysWOW64"] {
        std::fs::create_dir_all(p.root.join(folder)).unwrap();
    }
    p.launches();
    let mut shared = p.ctx.shared.borrow_mut();
    shared.needs_nt = caller != Caller::Windows95;
    shared.program_path = b"C:\\o2546\\prog\\parent.exe".to_vec();
    shared.current_dir = b"C:\\o2546\\cur".to_vec();
    drop(shared);
    env::set(&p.ctx, "PATH", Some("C:\\o2546\\p1;C:\\o2546\\p2"));
    p
}

fn replay(caller: Caller, case: &str) {
    let fields: Vec<&str> = case.split(" | ").collect();
    let [label, files, path, also, application, line, ran, error] = fields[..] else { panic!("{case}") };
    let (ran, error) = DIFFERENT.iter().find(|known| known.0 == label).map_or((ran, error.parse().unwrap()), |known| (known.1, known.2));
    let mut p = program(&format!("search-{label}"), caller);
    for file in places(files) {
        if let Some(folder) = file.strip_prefix("folder:") {
            std::fs::create_dir_all(host_path(guest(caller, folder).as_bytes()).unwrap()).unwrap();
        } else if caller == Caller::X64 || !file.starts_with("other\\") {
            // (A 32-bit program's other system folder is SYSTEM here,
            // which has the file as C:\Windows\System.)
            write(&guest(caller, file.strip_prefix("text:").unwrap_or(&file)));
        }
    }
    match path {
        "-" => {}
        "unset" => env::set(&p.ctx, "PATH", None),
        path => env::set(&p.ctx, "PATH", text(path).as_deref()),
    }
    let (mut flags, mut environment, mut directory) = (0, 0, 0);
    match also {
        "-" => {}
        "safe" => assert_eq!(p.call("KERNEL32.dll", "SetSearchPathMode", &[1]), 1),
        "nodefault" => env::set(&p.ctx, "NoDefaultCurrentDirectoryInExePath", Some("1")),
        "dlldir" => {
            let folder = p.wide(FOLDER, "C:\\o2546\\dll");
            assert_eq!(p.call("KERNEL32.dll", "SetDllDirectoryW", &[folder]), 1);
        }
        "dir" => directory = p.wide(FOLDER, "C:\\o2546\\dir"),
        "given" => (flags, environment) = (0x400, p.wide(ENVIRONMENT, "PATH=C:\\o2546\\p2\0")),
        _ => panic!("{case}"),
    }
    let application = text(application).map_or(0, |name| p.wide(ARG2, &name));
    let given = text(line);
    let line = given.as_ref().map_or(0, |line| p.wide(ARG, line));

    // (Two of the places may be one folder here.)
    let mut expected: Vec<(String, bool)> = Vec::new();
    for item in places(ran) {
        let place = item.strip_prefix("quoted ").unwrap_or(&item);
        let path = guest(caller, place);
        if expected.last().is_none_or(|last| last.0 != path) {
            expected.push((path, place != item));
        }
    }
    for (path, quoted) in &expected {
        let made = p.call("KERNEL32.dll", "CreateProcessW", &[application, line, 0, 0, 0, flags, environment, directory, OUT + 0x100, OUT]);
        assert_eq!(made, 1, "{caller:?}: {path} not found: {case}");
        let (program, command_line, _) = started().pop().unwrap();
        assert!(program.eq_ignore_ascii_case(path), "{caller:?}: {program}, not {path}: {case}");
        if let Some(given) = &given {
            let whole = given.rsplit_once(' ').map(|(name, rest)| format!("\"{name}\" {rest}"));
            assert_eq!(&command_line, if *quoted { whole.as_ref().unwrap() } else { given }, "{caller:?}: {case}");
        }
        std::fs::remove_file(host_path(program.as_bytes()).unwrap()).unwrap();
    }
    let made = p.call("KERNEL32.dll", "CreateProcessW", &[application, line, 0, 0, 0, flags, environment, directory, OUT + 0x100, OUT]);
    assert_eq!((made, p.ctx.shared.borrow().last_error), (0, error), "{caller:?}: {case}, then {:?}", started().last());
}

#[test]
fn create_process_looks_for_a_program_where_windows_does_and_in_its_order() {
    let cases: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
    assert_eq!(cases.len(), 71);
    for (label, ..) in DIFFERENT {
        assert!(cases.iter().any(|case| case.split(" | ").next() == Some(label)), "{label}");
    }
    for caller in [Caller::X64, Caller::Wow64, Caller::Windows95] {
        for case in &cases {
            replay(caller, case);
        }
    }
}

/// CreateProcessAsUser is CreateProcess with a token: `git` on `PATH`.
#[test]
fn create_process_as_user_finds_a_program_on_path() {
    for caller in [Caller::X64, Caller::Wow64] {
        let mut p = program("search-as-user", caller);
        write("C:\\o2546\\p2\\git.exe");
        let line = p.wide(ARG, "git status");
        assert_eq!(p.call("ADVAPI32.dll", "CreateProcessAsUserW", &[0, 0, line, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]), 1);
        assert_eq!(started().pop().unwrap().0, "C:\\o2546\\p2\\git.exe");
    }
}

/// ShellExecute's search is another one (#2400): what `shell_start` looks
/// through is as it was, the current folder first and no `PATH`.
#[test]
fn the_shells_own_starts_look_where_they_did() {
    let p = program("search-shell", Caller::X64);
    for folder in ["cur", "prog", "p1"] {
        write(&format!("C:\\o2546\\{folder}\\x2546.exe"));
    }
    write("C:\\o2546\\p1\\x 1.exe");
    let found = |name: &str| first_program(shell_candidates(&p.ctx, name.as_bytes())).map(|path| String::from_utf8(path).unwrap());
    // A whole name, blanks and all, with `.exe` when it has no extension.
    for name in ["C:\\o2546\\p1\\x 1.exe", "C:\\o2546\\p1\\x 1", "\"C:\\o2546\\p1\\x 1.exe\""] {
        assert_eq!(found(name).as_deref(), Some("C:\\o2546\\p1\\x 1.exe"), "{name}");
    }
    for folder in ["cur", "prog"] {
        let path = format!("C:\\o2546\\{folder}\\x2546.exe");
        assert_eq!(found("x2546").as_deref(), Some(path.as_str()));
        std::fs::remove_file(host_path(path.as_bytes()).unwrap()).unwrap();
    }
    assert_eq!(found("x2546"), None);
}
