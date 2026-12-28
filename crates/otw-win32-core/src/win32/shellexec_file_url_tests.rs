//! ShellExecute's lines of the measured testdata/fileurl2435-windows.txt
//! (#2435) replayed through ShellExecuteA/W and ShellExecuteExA/W for a
//! 32-bit and a 64-bit program, on the same files and classes (a drive and
//! a registry of the test's own; the launcher only records what it is
//! asked to start).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, SHELLEXECUTEINFO};
use crate::win32::{prompt, registry, unicode};

const MEASURED: &str = include_str!("testdata/fileurl2435-windows.txt");
/// The last error before each call, as in the probe.
const UNTOUCHED: u32 = 4660;
const NO_UI: u32 = 0x400;

thread_local! {
    static STARTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recorder;

impl crate::win32::Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, _path: &[u8], command_line: &[u8], _directory: &[u8], _options: crate::win32::LaunchOptions) -> Result<u32, String> {
        STARTED.with(|s| s.borrow_mut().push(String::from_utf8(command_line.to_vec()).unwrap()));
        Ok(0x7A8)
    }
}

/// The probe's files and classes, and a program whose current folder is
/// C:\r35w.
fn program(x64: bool) -> (ApiContext, Sparse, crt::TestDir) {
    let drive = crt::TestDir::drive(&format!("fileurl2435-{x64}"));
    let host = |path: &str| crt::host_path(path.as_bytes()).unwrap();
    for folder in ["r35w\\r35dir", "r35w\\r35 dir", "WINDOWS\\SYSTEM"] {
        std::fs::create_dir_all(host(&format!("C:\\{folder}"))).unwrap();
    }
    for file in [
        "a.r35ok", "sp ace+b.r35ok", "c%41.r35ok", "cA.r35ok", "d#e.r35ok", "\u{E9}.r35ok", "\u{17C}.r35ok", "a.r35none", "a.r35gone", "g.html", "g h.html",
        "noext", "r35ok.exe", "semi;x=1&y.r35ok", "r35dir\\in.r35ok",
    ] {
        std::fs::write(host(&format!("C:\\r35w\\{file}")), b"MZ").unwrap();
    }
    let set = |key: &str, data: &str| registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{key}"), "", data.as_bytes());
    let commands = [
        ("r35ok", "open", "r35ok.exe\" open \"%1\""),
        ("r35ok", "edit", "r35ok.exe\" edit %1"),
        ("r35ok", "print", "r35ok.exe\" print \"%L\""),
        ("r35gone", "open", "r35missing.exe\" \"%1\""),
        ("html", "open", "r35ok.exe\" browser \"%1\""),
    ];
    for (kind, verb, command) in commands {
        set(&format!(".{kind}"), &format!("{kind}2435file"));
        set(&format!("{kind}2435file\\shell\\{verb}\\command"), &format!("\"C:\\r35w\\{command}"));
    }
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.current_dir = b"C:\\r35w".to_vec();
        shared.launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(Recorder)));
    }
    prompt::attach_host();
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), drive)
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    // (A 64-bit program's last error is in its TEB.)
    ctx.shared.borrow_mut().last_error = UNTOUCHED;
    let teb = memory.current_tib();
    memory.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, UNTOUCHED).unwrap();
    let args = if ctx.shared.borrow().x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
    SystemCalls::call(ctx, memory, "SHELL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled: {args:?}")).value
}

/// `text` at `at`, 0 for None.
fn put(memory: &mut Sparse, at: u32, text: Option<&[u16]>, wide: bool) -> u32 {
    let Some(text) = text else { return 0 };
    if wide {
        unicode::write_wide(memory, at, text, true);
    } else {
        memory.write_bytes(at, &[unicode::wide_to_cp(unicode::ACP, text).as_slice(), &[0]].concat()).unwrap();
    }
    at
}

/// `\uXXXX` in the text a line expects.
fn plain(text: &str) -> String {
    String::from_utf16(&crate::win32::nt6::file_url::tests_units(&format!("\"{text}\""))).unwrap()
}

fn replay(ctx: &ApiContext, memory: &mut Sparse, line: &str) {
    let units = crate::win32::nt6::file_url::tests_units;
    let (asked, answer) = line.split_once(" -> ").unwrap();
    let (verb, rest) = asked.split_once(' ').unwrap();
    let (file, directory) = rest.split_once(" in ").map_or((rest, None), |(file, directory)| (file, Some(units(directory))));
    let (verb, file) = ((verb != "NULL").then(|| units(verb)), units(file));
    let (value, outcome) = answer.split_once(' ').unwrap();
    let value: u32 = value.parse().unwrap();
    let in_code_page = unicode::cp_to_wide(unicode::ACP, &unicode::wide_to_cp(unicode::ACP, &file)) == file;
    for (function, flags) in [("ShellExecuteA", NO_UI), ("ShellExecuteW", NO_UI), ("ShellExecuteExA", NO_UI), ("ShellExecuteExW", NO_UI), ("ShellExecuteExW", 0)] {
        let wide = function.ends_with('W');
        if !wide && !in_code_page {
            continue;
        }
        let case = format!("{function} {flags:#x}: {line}");
        let (v, f, d) = (put(memory, 0x1000, verb.as_deref(), wide), put(memory, 0x2000, Some(&file), wide), put(memory, 0x3000, directory.as_deref(), wide));
        let got = if function.contains("ExecuteEx") {
            memory.write_bytes(0x4000, &[0; 128]).unwrap();
            let info = View::new(&*memory, &SHELLEXECUTEINFO, 0x4000);
            for (index, field) in [(1, flags), (3, v), (4, f), (6, d), (7, 1), (8, 30)] {
                info.set(memory, index, field);
            }
            let ok = call(ctx, memory, function, &[0x4000]);
            let value = info.get32(memory, 8);
            assert_eq!(ok, u32::from(value > 32), "{case}");
            value
        } else {
            call(ctx, memory, function, &[0, v, f, 0, d, 1])
        };
        let error = ctx.shared.borrow().last_error;
        assert_eq!(got, value, "{case}");
        let (started, asked) = (STARTED.with(|s| std::mem::take(&mut *s.borrow_mut())), explorer::take_next());
        if value <= 32 {
            let expected = if flags == 0 { ERROR_CANCELLED } else { outcome.parse().unwrap() };
            assert_eq!(error, expected, "{case}");
            assert_eq!((started, asked), (vec![], None), "{case}");
            continue;
        }
        assert_eq!(error, UNTOUCHED, "{case}");
        if let Some(title) = outcome.strip_prefix("folder ") {
            let path = match title.trim_matches('"') {
                // (OTW's folder window shows the drives with C:'s root.)
                "This PC" | "Windows (C:)" => "C:\\".to_string(),
                "r35w" => "C:\\r35w".to_string(),
                name => format!("C:\\r35w\\{name}"),
            };
            assert_eq!((started, asked), (vec![], Some(Request::Folder { path, select: Vec::new() })), "{case}");
        } else if outcome == "picker" {
            // The shell's Open with picker (#2441), for the file's path.
            let (Some(Request::OpenWith { file: what, exec: true }), true) = (&asked, started.is_empty()) else { panic!("{case}: {started:?} {asked:?}") };
            assert!(what == "C:\\r35w\\a.r35none" || what == "C:\\r35w\\noext", "{case}: {what}");
        } else {
            let command = outcome.strip_prefix("browser ").map_or_else(|| plain(outcome), |file| format!("\"C:\\r35w\\r35ok.exe\" browser {}", plain(file)));
            assert_eq!((started, asked), (vec![command], None), "{case}");
        }
    }
}

#[test]
fn every_measured_file_url_opens_as_on_windows() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drive) = program(x64);
        let lines: Vec<&str> = MEASURED.lines().filter_map(|l| l.strip_prefix("run ")).collect();
        for line in &lines {
            replay(&ctx, &mut memory, line);
        }
        assert_eq!(lines.len(), 124, "every line of the measurement");
    }
}
