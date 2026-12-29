//! FreeLibrary and LoadLibrary while a process ends (#2879) against what
//! Windows printed (`testdata/detach2879-windows.txt`, the probe
//! `scripts/windows-oracle/detach2879.c`): the kept lines are the script,
//! run again through the calls the probe makes, in a 64-bit process and in
//! a 32-bit one. The DLLs' code here does what the probe's and its C
//! run-time's does: DllMain, then the DLL's own table of atexit functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::cell::RefCell;
use ::std::collections::BTreeMap;

use super::unloaded::{dll, MAIN};
use super::Proc;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{ApiContext, LoadedModule};

const WINDOWS: &str = include_str!("testdata/detach2879-windows.txt");

const NAME: u32 = 0x11_0000;
const BUFFER: u32 = 0x12_1000;
/// Each DLL's table of atexit functions, 0x40 apart by its name's letter.
const TABLES: u32 = 0x13_0000;
/// A DLL's atexit function, from its DllMain.
const AT_EXIT: u32 = 0x20;
/// The program's atexit functions.
const PROGRAM_AT_EXIT: u32 = 0x40_1000;
const FREES_A: u32 = 0x40_2000;
/// The DLLs the program imports, `s` and `t`.
const STATIC: [(&str, u32); 2] = [("s", 0x5000_0000), ("t", 0x5100_0000)];

/// What the program's DLLs do and what they were told.
#[derive(Default)]
struct World {
    ctx: Option<ApiContext>,
    wide: bool,
    case: String,
    lines: Vec<String>,
    /// Each DLL's last handle.
    dlls: BTreeMap<String, u64>,
    /// Who keeps which DLL, and its handle.
    kept: Option<(String, String, u64)>,
    /// What the process ended with.
    code: Option<u32>,
}

::std::thread_local! {
    static WORLD: RefCell<World> = RefCell::default();
}

fn say(line: String) {
    WORLD.with(|w| w.borrow_mut().lines.push(line));
}

fn dll_of(name: &str) -> u64 {
    WORLD.with(|w| w.borrow().dlls.get(name).copied()).unwrap_or_else(|| panic!("{name} was not loaded"))
}

/// The probe's program and its DLLs' code, which run in the same process.
struct Program<'a> {
    ctx: ApiContext,
    m: &'a mut Views,
    wide: bool,
}

impl Program<'_> {
    /// A call: its value and the last error, which the call before left.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        let outcome = SystemCalls::call(&self.ctx, self.m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        if let Some(code) = outcome.exit_code {
            WORLD.with(|w| {
                w.borrow_mut().code.get_or_insert(code);
            });
        }
        let error = self.ctx.shared.borrow().last_error;
        (outcome.wide.unwrap_or(u64::from(outcome.value)), error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    fn crt(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("ucrtbase.dll", name, args).0
    }

    fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(NAME, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(NAME)
    }

    /// SetLastError(1234).
    fn untouched(&mut self) {
        self.ctx.set_thread_error(self.m, self.wide, 1234);
    }

    fn load(&mut self, name: &str) -> (u64, u32) {
        let path = self.text(&format!("C:\\w\\{name}.dll"));
        self.untouched();
        // LOAD_WITH_ALTERED_SEARCH_PATH: its imports are beside it.
        self.k32("LoadLibraryExA", &[path, 0, 8])
    }

    /// RtlDllShutdownInProgress.
    fn ending(&mut self) -> u64 {
        self.call("ntdll.dll", "RtlDllShutdownInProgress", &[]).0 & 0xFF
    }

    /// The probe's `there`: whether the pages at `handle` are an image's,
    /// whether DLL `name` is found, whether the process is ending.
    fn there(&mut self, who: &str, name: &str, handle: u64) {
        let size = if self.wide { 48 } else { 28 };
        let (state, kind) = if self.k32("VirtualQuery", &[handle, u64::from(BUFFER), size]).0 == size {
            let (state, kind) = if self.wide { (32, 40) } else { (16, 24) };
            (self.m.read_u32(BUFFER + state).unwrap(), self.m.read_u32(BUFFER + kind).unwrap())
        } else {
            (0, 0)
        };
        // MEM_COMMIT, MEM_IMAGE.
        let mapped = state == 0x1000 && kind == 0x100_0000;
        let file = self.text(&format!("{name}.dll"));
        let found = self.k32("GetModuleHandleA", &[file]).0 != 0;
        let ending = self.ending();
        say(format!("    {who}: {name} mapped {}, found {}, ending {ending}", u32::from(mapped), u32::from(found)));
    }

    /// The probe's `release`: FreeLibrary, and what is left.
    fn release(&mut self, who: &str, name: &str, handle: u64) {
        self.untouched();
        let (freed, error) = self.k32("FreeLibrary", &[handle]);
        say(format!("    {who}: frees {name}: {freed}, error {error}"));
        self.there(who, name, handle);
    }
}

/// The program's atexit functions and the DLLs' code: DllMain, which says
/// what it is told and does what the case has it do, then what the C
/// run-time does around it, and the DLL's atexit function.
fn guest(m: &mut Views, func: u64, args: &[u64]) -> u64 {
    let (ctx, wide, case) = WORLD.with(|w| {
        let world = w.borrow();
        (world.ctx.clone().unwrap(), world.wide, world.case.clone())
    });
    let found = ctx.modules.borrow().iter().find(|module| module.contains(func as u32)).map(|module| (module.name.trim_end_matches(".dll").to_owned(), u64::from(module.entry)));
    let mut p = Program { ctx, m, wide };
    let Some((name, entry)) = found else {
        match func as u32 {
            PROGRAM_AT_EXIT => {
                let ending = p.ending();
                say(format!("    program: its atexit function, ending {ending}"));
            }
            FREES_A => {
                say("    program: its second atexit function".into());
                p.release("program", "a", dll_of("a"));
                p.there("program", "c", dll_of("c"));
                p.there("program", "b", dll_of("b"));
            }
            _ => panic!("called at {func:x}"),
        }
        return 0;
    };
    if func == entry + u64::from(AT_EXIT) {
        let ending = p.ending();
        say(format!("    {name}: its atexit function, ending {ending}"));
        return 0;
    }
    assert_eq!(func, entry, "{name}");
    let attach = args[1] == 1;
    say(format!("    {name}: {}, reserved {}", if attach { "attach" } else { "detach" }, u32::from(args[2] != 0)));
    let table = u64::from(TABLES + u32::from(name.as_bytes()[0] - b'a') * 0x40);
    if attach {
        WORLD.with(|w| w.borrow_mut().dlls.insert(name.clone(), args[0]));
        p.crt("_initialize_onexit_table", &[table]);
        p.crt("_register_onexit_function", &[table, entry + u64::from(AT_EXIT)]);
        if case == format!("in-attach-{name}") {
            let (c, _) = p.load("c");
            WORLD.with(|w| w.borrow_mut().kept = Some((name.clone(), "c".into(), c)));
            say(format!("    {name}: loaded c in its attach: {}", u32::from(c != 0)));
        }
        return 1;
    }
    let kept = WORLD.with(|w| w.borrow().kept.clone()).filter(|(keeper, _, _)| *keeper == name);
    match (case.as_str(), name.as_str()) {
        ("self", "a") => {
            p.release("a", "a", args[0]);
            let b = dll_of("b");
            p.release("a", "b", b);
            p.release("a", "b", b);
        }
        ("load", "a") => {
            let (d, error) = p.load("d");
            say(format!("    a: loads d: {}, error {error}", u32::from(d != 0)));
            p.there("a", "d", d);
            p.release("a", "d", d);
        }
        _ => {
            if let Some((_, kept, handle)) = kept {
                p.release(&name, &kept, handle);
                p.release(&name, &kept, handle);
            }
        }
    }
    // (The C run-time's part of the DLL's entry point, after its DllMain.)
    p.crt("_execute_onexit_table", &[table]);
    1
}

fn host(name: &str) -> ::std::path::PathBuf {
    crate::win32::crt::drive_root().join("w").join(name)
}

/// A process of the probe's with its DLLs, on a drive of its own; `s` and
/// `t`, which the program of the `in-attach-s` and `in-attach-t` cases
/// imports, are there and told so as the process starts.
fn process(wide: bool, case: &str, test: impl FnOnce(&mut Program)) {
    let _drive = crate::win32::crt::TestDir::drive(&format!("detach2879-{case}-{}", if wide { 64 } else { 32 }));
    ::std::fs::create_dir_all(host("")).unwrap();
    let dlls: [(&str, &[(&str, &[&str])], &[&str]); 4] =
        [("a.dll", &[("b.dll", &["b_value"])], &["a_value"]), ("b.dll", &[], &["b_value"]), ("c.dll", &[], &["c_value"]), ("d.dll", &[], &["d_value"])];
    for (name, imports, exports) in dlls {
        ::std::fs::write(host(name), dll(wide, imports, exports, false, 1).0).unwrap();
    }
    let mut process = Proc::new(wide);
    process.m.guest = Some(guest);
    process.ctx.image_base = 0x40_0000;
    process.ctx.shared.borrow_mut().program_path = b"C:\\w\\detach2879.exe".to_vec();
    WORLD.with(|w| *w.borrow_mut() = World { ctx: Some(process.ctx.clone()), wide, case: case.into(), ..World::default() });
    let mut program = Program { ctx: process.ctx.clone(), m: &mut process.m, wide };
    if case == "in-attach-s" || case == "in-attach-t" {
        for (name, base) in STATIC {
            let module = LoadedModule { name: format!("{name}.dll"), image_base: base, size: 0x1000, entry: base + MAIN, ..Default::default() };
            program.ctx.modules.borrow_mut().push(module);
        }
        // (As the loader does: DllMain with the first thread's context,
        // then the DLL is initialised.)
        for (_, base) in STATIC {
            assert_eq!(program.m.call_guest_wide(base + MAIN, &[u64::from(base), 1, 1]), Some(1));
            SystemCalls::dll_initialised(&program.ctx, base);
        }
    }
    program.crt("_crt_atexit", &[u64::from(PROGRAM_AT_EXIT)]);
    test(&mut program);
    process.end();
    WORLD.with(|w| *w.borrow_mut() = World::default());
}

/// The kept lines of `case`.
fn kept(case: &str) -> Vec<String> {
    WINDOWS.lines().skip_while(|line| *line != case).skip(1).take_while(|line| line.starts_with(' ')).map(str::to_owned).collect()
}

/// What the program does at line `line` of its case.
fn step(p: &mut Program, case: &str, line: &str) {
    let Some(line) = line.strip_prefix("  ").filter(|line| !line.starts_with(' ')) else { return };
    let words: Vec<&str> = line.split(' ').collect();
    let ended = |p: &mut Program| {
        let code = WORLD.with(|w| w.borrow().code).expect("the process ended");
        assert_eq!(p.ending(), 1);
        say(format!("  exit code {code:x}"));
    };
    match words[..] {
        ["load", name] => {
            say(format!("  load {name}"));
            assert_ne!(p.load(name).0, 0);
        }
        ["a", "keeps", name] => {
            say(format!("  a keeps {name}"));
            let (handle, _) = p.load(name);
            WORLD.with(|w| w.borrow_mut().kept = Some(("a".into(), name.into(), handle)));
            say(format!("  a keeps {name}: {}", u32::from(handle != 0)));
        }
        ["program", "frees", "c:", _] => {
            let (freed, _) = p.k32("FreeLibrary", &[dll_of("c")]);
            say(format!("  program frees c: {freed}"));
        }
        ["return"] => {
            say("  return".into());
            if case == "atexit" {
                p.crt("_crt_atexit", &[u64::from(FREES_A)]);
            }
            p.crt("exit", &[5]);
            ended(p);
        }
        ["ExitProcess"] => {
            say("  ExitProcess".into());
            p.k32("ExitProcess", &[7]);
            ended(p);
        }
        _ => {}
    }
}

fn replay(case: &str) {
    let want = kept(case);
    assert!(!want.is_empty());
    for wide in [true, false] {
        process(wide, case, |p| {
            for line in &want {
                step(p, case, line);
            }
            let got = WORLD.with(|w| w.borrow().lines.clone());
            for (index, line) in want.iter().enumerate() {
                assert_eq!(got.get(index), Some(line), "{case}, line {index}, wide {wide}:\n{}", got.join("\n"));
            }
            assert_eq!(got.len(), want.len(), "{case}, wide {wide}:\n{}", got.join("\n"));
        });
    }
}

#[test]
fn a_dll_freed_as_the_process_ends_stays_though_it_was_told() {
    replay("late");
}

/// Shotcut's end (#2879): a DLL freed by another's destructors before its
/// own turn was unloaded, and then called where its memory had been.
#[test]
fn a_dll_freed_as_the_process_ends_is_told_in_its_turn() {
    replay("early");
    replay("early-exitprocess");
}

/// (This harness has the one thread: the case's own line apart, Windows
/// prints what it prints without the thread.)
#[test]
fn a_thread_in_the_freed_dll_changes_nothing() {
    let with: Vec<String> = kept("thread").into_iter().filter(|line| line != "  a thread is in c: 1").collect();
    assert_eq!(with, kept("early"));
}

#[test]
fn a_dll_freed_by_an_atexit_function_of_the_program_is_unloaded() {
    replay("atexit");
}

#[test]
fn a_dll_frees_itself_and_what_it_imports_as_the_process_ends() {
    replay("self");
}

#[test]
fn a_dll_loaded_as_the_process_ends_is_not_told_and_stays_when_freed() {
    replay("load");
}

#[test]
fn a_dll_loaded_in_an_attach_is_told_of_the_end_before_its_loader() {
    replay("in-attach-a");
}

#[test]
fn a_dll_loaded_in_the_attach_of_one_the_program_imports_comes_after_it() {
    replay("in-attach-s");
    replay("in-attach-t");
}
