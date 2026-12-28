//! What Windows says opens a kind (testdata/assoc2440-windows.txt, the
//! `query COMMAND` lines), replayed through ShellExecuteA/W for a 32-bit
//! and a 64-bit program: the command measured is the one started (#2461).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fixture;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::explorer::{self, Request};
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::{assoc, crt, prompt, ApiContext, GuestMemory};

thread_local! {
    static STARTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recorder;

impl crate::win32::Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, _path: &[u8], command_line: &[u8], _directory: &[u8], _options: crate::win32::LaunchOptions) -> Result<u32, String> {
        STARTED.with(|s| s.borrow_mut().push(String::from_utf8_lossy(command_line).into_owned()));
        Ok(0x7A8)
    }
}

/// Drive D: with the probe's work folder and its programs, and a document
/// of each kind; the probe's classes for the program's user.
fn program(x64: bool) -> (ApiContext, Sparse, [crt::TestDir; 2]) {
    let c = crt::TestDir::drive(&format!("assoc2440-c-{x64}"));
    let d = crt::TestDir::new(&format!("assoc2440-d-{x64}"));
    crt::TEST_DRIVES.with(|drives| *drives.borrow_mut() = vec![(b'D', d.to_path_buf(), None)]);
    let work = d.join(fixture::WORK[3..].replace('\\', "/"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(c.join("WINDOWS")).unwrap();
    for file in ["a40app.exe", "a45app.exe"].map(String::from).into_iter().chain((40..=48).map(|n| format!("some.a{n}"))) {
        std::fs::write(work.join(file), b"MZ").unwrap();
    }
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(Recorder)));
    }
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    fixture::register(&hkcu);
    prompt::attach_host();
    (ctx, Sparse::new(if x64 { 8 } else { 4 }), [c, d])
}

fn shell_execute(ctx: &ApiContext, memory: &mut Sparse, function: &str, verb: Option<&str>, file: &str) -> u32 {
    let verb = verb.map_or(0, |verb| {
        memory.write_bytes(0x1000, &guest_string(function, verb)).unwrap();
        0x1000
    });
    memory.write_bytes(0x2000, &guest_string(function, file)).unwrap();
    let args = [0, verb, 0x2000, 0, 0, 1];
    let args = if ctx.shared.borrow().x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(&args) };
    SystemCalls::call(ctx, memory, "SHELL32.dll", &ImportName::ByName(function.into()), &args, 0).expect("handled").value
}

/// Each extension, scheme and file asked about without a flag: ShellExecute
/// starts the program of the command Windows gave, with its arguments
/// (`a40link` the registered application's, `.a43` the one only its
/// OpenWithProgids names); where Windows named OpenWith.exe or nothing,
/// the picker is asked for.
#[test]
fn shell_execute_starts_the_command_windows_answers() {
    for x64 in [false, true] {
        let (ctx, mut memory, _drives) = program(x64);
        let (mut started, mut asked) = (Vec::new(), Vec::new());
        for line in fixture::LINES.lines().filter(|line| line.starts_with("query COMMAND ") && line.contains(" flags 0 room -1 ")) {
            let parts: Vec<&str> = line.split(" | ").collect();
            let kind = fixture::quoted(parts[0])[0].clone();
            let verb = parts[0].split(" verb ").nth(1).unwrap().split(' ').next().filter(|&verb| verb != "(null)");
            let file = match &kind {
                path if path.contains('\\') => path.clone(),
                ext if ext.starts_with('.') => format!("{}\\some{}", fixture::WORK, ext.to_ascii_lowercase()),
                scheme if scheme.ends_with("link") => format!("{scheme}:x"),
                // (A class is no kind to open.)
                _ => continue,
            };
            // `W HRESULT SIZE "COMMAND"`
            let answer = parts[2].splitn(4, ' ').nth(3).and_then(|text| text.strip_prefix('"')?.strip_suffix('"')).unwrap().replace("<W>", fixture::WORK);
            for function in ["ShellExecuteA", "ShellExecuteW"] {
                let value = shell_execute(&ctx, &mut memory, function, verb, &file);
                let did = STARTED.with(|s| std::mem::take(&mut *s.borrow_mut()));
                let request = explorer::take_next();
                let said = format!("{function}, 64-bit {x64}: {line}");
                if answer.contains("a42gone.exe") {
                    assert_eq!((value, did.len(), request), (5, 0, None), "the program is gone: {said}");
                } else if verb == Some("print") {
                    assert_eq!((value, did.len(), request), (31, 0, None), "no such verb: {said}");
                } else if answer.is_empty() || answer.contains("OpenWith.exe") || kind == "a42link" {
                    // (`a42link` has no `URL Protocol`: AssocQueryString
                    // gives its command, ShellExecute does not count it,
                    // measured in run2413.c's `r13plain`.)
                    assert_eq!((value, did.len()), (42, 0), "{said}");
                    // (`a43link` has no key, but an application registered
                    // for it: the picker with it, #593.)
                    let picker = if kind == "a43link" { Request::OpenUrl(file.clone()) } else { Request::OpenWith { file: file.clone(), exec: true } };
                    assert_eq!(request, Some(picker), "{said}");
                    asked.push(kind.clone());
                } else {
                    let (program, template) = assoc::split_command(&answer);
                    assert_eq!((value, request), (42, None), "{said}");
                    assert_eq!(did, [format!("\"{program}\" {}", assoc::arguments(&template, &file, ""))], "{said}");
                    started.push(kind.clone());
                }
            }
        }
        started.dedup();
        asked.dedup();
        let path = format!("{}\\some.a40", fixture::WORK);
        assert_eq!(started, [".a40", ".a43", ".a45", ".a46", "a40link", path.as_str(), ".a40", ".A40", ".a48"]);
        assert_eq!(asked, [".a41", ".a44", ".a47", "a41link", "a42link", "a43link"]);
        crt::TEST_DRIVES.with(|drives| drives.borrow_mut().clear());
    }
}
