//! Every line of the measured testdata/run2413-windows.txt (#2413)
//! replayed through ShellExecuteA/W, ShellExecuteExA/W and
//! FindExecutableA/W, for a 32-bit and a 64-bit program, on the same files
//! and classes (a drive and a registry of the test's own; the launcher
//! only records what it is asked to start).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, SHELLEXECUTEINFO};
use crate::win32::{prompt, registry};

const MEASURED: &str = include_str!("testdata/run2413-windows.txt");
const CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
/// The last error before each call, as in the probe.
const UNTOUCHED: u32 = 4660;
const NO_UI: u32 = 0x400;

thread_local! {
    static STARTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recorder;

impl crate::win32::Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, path: &[u8], _command_line: &[u8], _directory: &[u8], _options: crate::win32::LaunchOptions) -> Result<u32, String> {
        let path = String::from_utf8_lossy(path).into_owned();
        if path.ends_with("r13denied.exe") {
            return Err("access denied".into());
        }
        if path.ends_with("r13bad.exe") || path.ends_with("r13mz.exe") {
            return Err("no program".into());
        }
        STARTED.with(|s| s.borrow_mut().push(path));
        Ok(0x7A8)
    }
}

/// The probe's files and classes, and a program (32-bit or 64-bit) whose
/// current folder is {work}.
fn program(x64: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(&format!("run2413-{x64}"));
    let host = |path: &str| crt::host_path(path.as_bytes()).unwrap();
    std::fs::create_dir_all(host("C:\\WORK\\r13dir")).unwrap();
    std::fs::create_dir_all(host("C:\\WINDOWS\\SYSTEM")).unwrap();
    for file in ["r13ok.exe", "r13denied.exe", "r13bad.exe", "r13mz.exe", "r13a.r13none", "r13noext", "r13a.r13ok", "r13a.r13bare", "r13a.r13gone", "r13a.r13edit", "r13a b.r13none"] {
        std::fs::write(host(&format!("C:\\WORK\\{file}")), b"MZ").unwrap();
    }
    // (A 32-bit program's System32 is SysWOW64.)
    std::fs::create_dir_all(host("C:\\WINDOWS\\SysWOW64")).unwrap();
    for folder in ["SYSTEM", "SysWOW64"] {
        std::fs::write(host(&format!("C:\\WINDOWS\\{folder}\\notepad.exe")), b"MZ").unwrap();
    }
    let set = |key: &str, value: &str, data: &str| registry::set_string(&format!("{CLASSES}\\{key}"), value, data.as_bytes());
    let (there, gone) = ("\"C:\\WORK\\r13ok.exe\" \"%1\"", "\"C:\\WORK\\r13missing.exe\" \"%1\"");
    for kind in ["ok", "bare", "gone", "edit"] {
        set(&format!(".r13{kind}"), "", &format!("r13{kind}file"));
    }
    set("r13okfile\\shell\\open\\command", "", there);
    set("r13barefile", "", "a class without a verb");
    set("r13gonefile\\shell\\open\\command", "", gone);
    set("r13editfile\\shell\\edit\\command", "", there);
    for scheme in ["r13url", "r13prot", "r13goneurl"] {
        set(scheme, "URL Protocol", "");
    }
    set("r13url\\shell\\open\\command", "", there);
    set("r13goneurl\\shell\\open\\command", "", gone);
    set("r13plain\\shell\\open\\command", "", there);
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.current_dir = b"C:\\WORK".to_vec();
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

/// `text` at `at`, 0 for NULL.
fn put(memory: &mut Sparse, at: u32, text: Option<&str>, wide: bool) -> u32 {
    let Some(text) = text else { return 0 };
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().chain([0]).collect() };
    memory.write_bytes(at, &bytes).unwrap();
    at
}

/// A name of a measured line: NULL, or its text in quotes.
fn name(text: &str) -> Option<String> {
    (text != "NULL").then(|| text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or_else(|| panic!("{text}")).replace("{work}", "C:\\WORK"))
}

/// `FILE [in DIRECTORY]`.
fn file_and_directory(text: &str) -> (Option<String>, Option<String>) {
    match text.split_once(" in \"") {
        Some((file, directory)) => (name(file), name(&format!("\"{directory}"))),
        None => (name(text), None),
    }
}

/// What a call did: the program started, or what the shell was asked.
fn done() -> (Vec<String>, Option<Request>) {
    (STARTED.with(|s| std::mem::take(&mut *s.borrow_mut())), explorer::take_next())
}

fn replay_shell_execute(ctx: &ApiContext, memory: &mut Sparse, line: &str) {
    let (asked, answer) = line.split_once(" -> ").unwrap();
    let (verb, rest) = asked.split_once(' ').unwrap();
    let (verb, (file, directory)) = (name(verb), file_and_directory(rest));
    let (plain, _) = answer.split_once(" | ").unwrap_or((answer, ""));
    let (value, outcome) = plain.split_once(' ').unwrap_or((plain, ""));
    let value: u32 = value.parse().unwrap();
    for (function, flags) in [("ShellExecuteA", NO_UI), ("ShellExecuteW", NO_UI), ("ShellExecuteExA", NO_UI), ("ShellExecuteExW", NO_UI), ("ShellExecuteExA", 0), ("ShellExecuteExW", 0)] {
        let wide = function.ends_with('W');
        let (v, f, d) = (put(memory, 0x1000, verb.as_deref(), wide), put(memory, 0x2000, file.as_deref(), wide), put(memory, 0x3000, directory.as_deref(), wide));
        let got = if function.contains("ExecuteEx") {
            memory.write_bytes(0x4000, &[0; 128]).unwrap();
            let info = View::new(&*memory, &SHELLEXECUTEINFO, 0x4000);
            for (index, field) in [(1, flags), (3, v), (4, f), (6, d), (7, 1), (8, 30)] {
                info.set(memory, index, field);
            }
            let ok = call(ctx, memory, function, &[0x4000]);
            let value = info.get32(memory, 8);
            assert_eq!(ok, u32::from(value > 32), "{function}: {line}");
            value
        } else {
            call(ctx, memory, function, &[0, v, f, 0, d, 1])
        };
        let error = ctx.shared.borrow().last_error;
        let case = format!("{function} {flags:#x}: {line}");
        assert_eq!(got, value, "{case}");
        let (started, asked) = done();
        if value <= 32 {
            // (A box, the picker or another window: told, so cancelled.)
            let expected = if flags == 0 { ERROR_CANCELLED } else { outcome.parse().unwrap() };
            assert_eq!(error, expected, "{case}");
            assert_eq!((started, asked), (vec![], None), "{case}");
            continue;
        }
        assert_eq!(error, UNTOUCHED, "{case}");
        if outcome.is_empty() {
            assert_eq!((started, asked), (vec!["C:\\WORK\\r13ok.exe".to_string()], None), "{case}");
        } else if outcome == "picker" {
            // The shell's Open with picker is asked for (#2441).
            let (Some(Request::OpenWith { file: what, exec: true }), true) = (asked, started.is_empty()) else { panic!("{case}") };
            let file = file.clone().unwrap();
            assert!(what == file || what == format!("C:\\WORK\\{file}"), "{case}: {what}");
        } else {
            let Some(Request::Folder { path, .. }) = asked else { panic!("{case}") };
            match name(outcome.strip_prefix("folder ").unwrap()).unwrap().as_str() {
                "Documents" => assert_eq!(Some(path), crate::win32::unicode::special_folder(ctx, 5), "{case}"),
                "the drive of C:\\WORK" => assert_eq!(path, "C:\\", "{case}"),
                // (OTW's folder window shows the drives with C:'s root.)
                "This PC" => assert_eq!(path, "C:\\", "{case}"),
                folder => assert_eq!(path, folder, "{case}"),
            }
        }
    }
}

fn replay_find_executable(ctx: &ApiContext, memory: &mut Sparse, line: &str) {
    let (asked, answer) = line.split_once(" -> ").unwrap();
    let (file, directory) = file_and_directory(asked);
    let (value, rest) = answer.split_once(' ').unwrap();
    for wide in [false, true] {
        let (f, d) = (put(memory, 0x2000, file.as_deref(), wide), put(memory, 0x3000, directory.as_deref(), wide));
        memory.write_bytes(0x5000, &[0xCC; 16]).unwrap();
        let got = call(ctx, memory, if wide { "FindExecutableW" } else { "FindExecutableA" }, &[f, d, 0x5000]);
        let error = ctx.shared.borrow().last_error;
        let found = if wide { String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, 0x5000)) } else { String::from_utf8(crate::win32::read_cstr(memory, 0x5000)).unwrap() };
        assert_eq!(got, value.parse::<u32>().unwrap(), "wide {wide}: {line}");
        if got > 32 {
            let expected = name(rest).unwrap().replace("{sys}", crate::win32::system_directory(ctx));
            assert!(found.eq_ignore_ascii_case(&expected), "wide {wide}: {line}: {found}");
        } else {
            assert_eq!((error, found.as_str()), (rest.parse().unwrap(), ""), "wide {wide}: {line}");
        }
    }
    assert_eq!(done(), (vec![], None), "it starts nothing: {line}");
}

#[test]
fn every_measured_call_answers_as_windows() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drive) = program(x64);
        let mut lines = 0;
        for line in MEASURED.lines().filter(|l| !l.starts_with('#') && !l.starts_with("==")) {
            lines += 1;
            if line.contains("r13shared.exe") {
                // (The launcher knows no files in use; what its code
                // becomes is the start's own mapping.)
                assert_eq!(start_failure(ERROR_SHARING_VIOLATION), (26, 32));
                continue;
            }
            match line.strip_prefix("find ") {
                Some(line) => replay_find_executable(&ctx, &mut memory, line),
                None => replay_shell_execute(&ctx, &mut memory, line),
            }
        }
        assert_eq!(lines, 130, "every line of the measurement");
    }
}

/// The box: only ShellExecuteEx's without SEE_MASK_FLAG_NO_UI, titled with
/// the file as the caller named it.
#[test]
fn a_failures_box_is_titled_with_the_file_as_given() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().current_dir = b"C:\\WORK".to_vec();
    let mut boxes = 0;
    for line in MEASURED.lines().filter(|l| l.contains(" | box") && !l.contains("NULL ->") && !l.contains("\" \" ->")) {
        let (asked, answer) = line.split_once(" -> ").unwrap();
        let (file, _) = file_and_directory(asked.split_once(' ').unwrap().1);
        let titled = answer.split_once(" titled ").and_then(|(_, title)| name(title)).or(file.clone()).unwrap();
        let mut call = Call { file: file.map(String::into_bytes), tells: true, ..Call::default() };
        assert_eq!(title(&ctx, &call), titled, "{line}");
        let failure = NOT_THERE;
        assert!(matches!(told(&call, failure), (ERROR_CANCELLED, Some(_))));
        call.tells = false;
        assert_eq!(told(&call, failure), (2, None));
        boxes += 1;
    }
    assert!(boxes > 40, "{boxes}");
    // Who said no to elevating a program is not told that it failed.
    assert_eq!(told(&Call { tells: true, ..Call::default() }, (5, ERROR_CANCELLED)), (ERROR_CANCELLED, None));
}

/// With no desktop shell to ask which program opens a link or file, nobody
/// is told: the call fails, so that the program can.
#[test]
fn without_a_shell_what_nothing_opens_is_a_failure() {
    let _drive = crate::win32::crt::TestDir::drive("run2413-noshell");
    std::fs::write(crt::host_path(b"C:\\a.r13none").unwrap(), b"x").unwrap();
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for file in ["mailto:ann@example.com", "https://example.com/", "foo:bar", "C:\\a.r13none", "file:///C:/a.r13none"] {
        let answer = execute(&ctx, &mut memory, &Call { file: Some(file.into()), ..Call::default() });
        assert_eq!((answer.value, ctx.shared.borrow().last_error), (31, 1155), "{file}");
    }
}

/// A `mailto:` link opens in the program chosen for it, which was not
/// found before: only `scheme://` was a URL.
#[test]
fn a_mailto_link_opens_in_the_mail_program_registered() {
    let (ctx, mut memory, _drive) = program(true);
    registry::set_string(&format!("{CLASSES}\\mailto"), "URL Protocol", b"");
    registry::set_string(&format!("{CLASSES}\\mailto\\shell\\open\\command"), "", b"\"C:\\WORK\\r13ok.exe\" -mail \"%1\"");
    let answer = execute(&ctx, &mut memory, &Call { file: Some(b"mailto:ann@example.com".to_vec()), ..Call::default() });
    assert_eq!((answer.value, done().0), (42, vec!["C:\\WORK\\r13ok.exe".to_string()]));
}

#[test]
fn find_executable_takes_three_arguments_in_both_widths() {
    for name in ["FindExecutableA", "FindExecutableW"] {
        let import = ImportName::named(name);
        assert_eq!(crate::win32::arg_count("SHELL32.dll", &import), Some(3), "{name}");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        assert_eq!(crate::win32::x64::arg_count(&ctx, "SHELL32.dll", &import), Some(3), "{name}");
    }
}
