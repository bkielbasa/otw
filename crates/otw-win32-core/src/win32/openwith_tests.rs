//! `OpenWith.exe` (#2463): it is on every drive, CreateProcess of the
//! command AssocQueryString names starts it, it asks the shell for the
//! picker and exits with the answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::{ImportName, PeImage}, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::{prompt, spawn};

/// A program started: its path and its command line.
type Started = (Vec<u8>, String);

thread_local! {
    static STARTED: std::cell::RefCell<Vec<Started>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recorder;

impl crate::win32::Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, path: &[u8], command_line: &[u8], _directory: &[u8], _options: crate::win32::LaunchOptions) -> Result<u32, String> {
        STARTED.with(|s| s.borrow_mut().push((path.to_vec(), String::from_utf8_lossy(command_line).into_owned())));
        Ok(0x7A8)
    }
}

/// A drive as OTW prepares it, with documents nothing opens.
fn prepared(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(&format!("openwith-{tag}"));
    crate::win32::crt::prepare_drive();
    std::fs::create_dir_all(drive.join("Docs")).unwrap();
    std::fs::write(drive.join("Docs/plan b.a41"), b"x").unwrap();
    drive
}

/// A program for Windows NT whose current folder is `C:\Docs`.
fn process(x64: bool) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.current_dir = b"C:\\Docs".to_vec();
        shared.launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(Recorder)));
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> crate::win32::ApiOutcome {
    let args = if ctx.shared.borrow().x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled"))
}

/// The file is there for programs that look, in System32 and SysWOW64, and
/// CreateProcess of the command AssocQueryString gives starts OTW's own
/// program, as wide as the caller, with the command line whole.
#[test]
fn create_process_starts_the_open_with_program_of_the_callers_width() {
    let drive = prepared("start");
    assert!(drive.join("WINDOWS/SYSTEM/OpenWith.exe").is_file() && drive.join("WINDOWS/SysWOW64/OpenWith.exe").is_file());
    let line = "C:\\Windows\\system32\\OpenWith.exe \"C:\\Docs\\plan b.a41\"";
    for (x64, name) in [(false, "CreateProcessA"), (false, "CreateProcessW"), (true, "CreateProcessA"), (true, "CreateProcessW")] {
        let (ctx, mut memory) = process(x64);
        memory.write_bytes(0x2_0000, &guest_string("W", "C:\\Windows\\System32\\OpenWith.exe")).unwrap();
        assert_ne!(call(&ctx, &mut memory, "GetFileAttributesW", &[0x2_0000]).value, u32::MAX, "there (64-bit {x64})");
        memory.write_bytes(0x1000, &guest_string(name, line)).unwrap();
        memory.write_bytes(0x2000, &[0; 104]).unwrap();
        memory.write_u32(0x2000, if x64 { 104 } else { 68 }).unwrap();
        assert_eq!(call(&ctx, &mut memory, name, &[0, 0x1000, 0, 0, 0, 0, 0, 0, 0x2000, 0x3000]).value, 1, "{name}, 64-bit {x64}");
        let started = STARTED.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let [(path, command)] = started.as_slice() else { panic!("{started:?}") };
        assert_eq!(command, line);
        assert_eq!(spawn::in_syswow64(path), !x64, "{}", String::from_utf8_lossy(path));
        let image = PeImage::parse(spawn::builtin_program_for(path, line.as_bytes(), b"C:\\Docs", true).expect("built in")).unwrap();
        assert_eq!((image.is64, image.subsystem()), (x64, 2));
        assert_eq!((image.imports[0].dll.as_str(), image.imports[0].names[0].as_str()), ("KERNEL32.dll", Some("OTW_OpenWith")));
    }
}

/// The shell is asked for the picker for the file or link named, in full;
/// the program waits while it is up, and exits with 0 only when a program
/// was chosen.
#[test]
fn the_shell_is_asked_and_the_exit_code_is_its_answer() {
    let _drive = prepared("ask");
    prompt::attach_host();
    let plan = "C:\\Docs\\plan b.a41";
    for (rest, asked) in [
        ("\"C:\\Docs\\plan b.a41\"", plan),
        ("C:\\Docs\\plan b.a41", plan),
        ("\"plan b.a41\"", plan),
        ("  \"C:\\Docs\\plan b.a41\" more", plan),
        ("mailto:ann@example.com", "mailto:ann@example.com"),
        ("\"https://example.com/a b\"", "https://example.com/a b"),
    ] {
        for (chosen, code) in [(true, CHOSEN), (false, NOT_CHOSEN)] {
            let (ctx, _) = process(false);
            let mut picker = None;
            let mut waits = 0;
            let ended = run(&ctx, &format!("\"C:\\WINDOWS\\system32\\OpenWith.exe\" {rest}"), || {
                waits += 1;
                match waits {
                    // The shell takes the request and shows its picker.
                    1 => {
                        let Some(Request::OpenWithFor { file, asker }) = explorer::take_next() else { panic!("{rest}: the picker is asked for") };
                        assert_eq!((file.as_str(), explorer::take_next()), (asked, None), "{rest}");
                        picker = Some(asker);
                    }
                    2 => {}
                    // The user answers, and the picker is gone.
                    3 => {
                        let asker = picker.take().unwrap();
                        if chosen {
                            asker.chosen();
                        }
                    }
                    _ => panic!("{rest}: answered"),
                }
                true
            });
            assert_eq!((ended, waits), (code, 3), "{rest}");
        }
    }
    // The program ended meanwhile (Task Manager): it waits no longer.
    let (ctx, _) = process(false);
    assert_eq!(run(&ctx, &format!("OpenWith.exe \"{plan}\""), || false), NOT_CHOSEN);
}

/// Nothing named, or no such file: nobody is asked.
#[test]
fn without_a_file_to_open_it_ends_at_once() {
    let _drive = prepared("nothing");
    prompt::attach_host();
    let (ctx, _) = process(false);
    for line in ["", "OpenWith.exe", "\"C:\\WINDOWS\\system32\\OpenWith.exe\"", "OpenWith.exe  ", "OpenWith.exe \"\"", "OpenWith.exe C:\\Docs\\gone.a41", "OpenWith.exe C:\\Docs", "OpenWith.exe /x", "OpenWith.exe Q:\\plan.a41"] {
        assert_eq!(run(&ctx, line, || panic!("{line}: it waits for nobody")), NOT_CHOSEN, "{line}");
        assert_eq!(explorer::take_next(), None, "{line}");
    }
}

/// The program's entry with no shell there: 1 at once, nothing started.
#[test]
fn without_a_shell_the_program_exits_with_a_failure() {
    let _drive = prepared("headless");
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64);
        ctx.shared.borrow_mut().command_line = "OpenWith.exe \"C:\\Docs\\plan b.a41\"".into();
        assert_eq!(crate::win32::arg_count("KERNEL32.dll", &ImportName::ByName("OTW_OpenWith".into())), Some(0));
        assert_eq!(call(&ctx, &mut memory, "OTW_OpenWith", &[]).exit_code, Some(NOT_CHOSEN), "64-bit {x64}");
        assert_eq!(explorer::take_next(), None);
        assert!(STARTED.with(|s| s.borrow().is_empty()));
    }
}
