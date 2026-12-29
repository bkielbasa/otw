//! The last FreeLibrary of a DLL (#2599, `unload`) against what Windows
//! printed (`testdata/unload2599-windows.txt`, the probe
//! `scripts/windows-oracle/unload2599.c`): the kept lines are the script,
//! run again through the calls the probe makes, in a 64-bit process and in
//! a 32-bit one. Then what must keep a DLL's memory, and the sequences of
//! plug-in hosts and updaters.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::cell::RefCell;
use ::std::collections::BTreeMap;

use super::Proc;
use crate::kernel::memory::{FullRegisters, GuestMemory, Registers};
use crate::kernel::pe::testing::pe;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("testdata/unload2599-windows.txt");

const NAME: u32 = 0x11_0000;
const ANSWER: u32 = 0x12_0000;
const BUFFER: u32 = 0x12_1000;
/// Another thread's TEB, and a stack.
const TEB: u32 = 0x20_0000;
const STACK: u32 = 0x21_0000;
const STACK_BASE: u32 = 0x21_1000;

/// Where each test DLL has its value, its DllMain and its TLS callback:
/// offsets into what [`dll`] adds.
const VALUE: u32 = 0x70;
pub(super) const MAIN: u32 = 0x80;
const TLS: u32 = 0x90;

/// What the program's DLLs do and what they were told.
#[derive(Default)]
struct World {
    ctx: Option<ApiContext>,
    wide: bool,
    case: String,
    lines: Vec<String>,
    /// Each DLL's last handle and an address in it.
    dlls: BTreeMap<String, (u64, u64)>,
}

::std::thread_local! {
    static WORLD: RefCell<World> = RefCell::default();
}

fn say(line: String) {
    WORLD.with(|w| w.borrow_mut().lines.push(line));
}

fn put32(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn get32(file: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(file[at..at + 4].try_into().unwrap())
}

/// A DLL with a DllMain, `value` at [`VALUE`], and if `tls` a TLS
/// directory with one callback; and where all that is in its image.
pub(super) fn dll(wide: bool, imports: &[(&str, &[&str])], exports: &[&str], tls: bool, value: u8) -> (Vec<u8>, u32) {
    let mut file = pe(wide, true, imports, exports);
    let optional = 0x58;
    let directories = optional + if wide { 112 } else { 96 };
    let section = optional + if wide { 0xF0 } else { 0xE0 };
    let (at, blob) = (file.len(), get32(&file, section + 12) + file.len() as u32 - get32(&file, section + 20));
    file.resize(at + 0x200, 0);
    let size = get32(&file, section + 16) + 0x200;
    put32(&mut file, section + 8, size);
    put32(&mut file, section + 16, size);
    let image = (get32(&file, section + 12) + size).next_multiple_of(0x1000);
    put32(&mut file, optional + 56, image);
    put32(&mut file, optional + 16, blob + MAIN);
    file[at + VALUE as usize] = value;
    if tls {
        let width = if wide { 8 } else { 4 };
        let base = get32(&file, optional + if wide { 24 } else { 28 });
        // The directory's four addresses and the callback's, each with a
        // relocation.
        let fields = [(0, VALUE), (width, VALUE + 1), (2 * width, 0x60), (3 * width, 0x40), (0x40, TLS)];
        for (index, &(field, target)) in fields.iter().enumerate() {
            put32(&mut file, at + field, base + blob + target);
            let kind = if wide { 10u16 } else { 3 };
            let entry = kind << 12 | ((blob as usize + field) & 0xFFF) as u16;
            file[at + 0x108 + index * 2..at + 0x10A + index * 2].copy_from_slice(&entry.to_le_bytes());
        }
        put32(&mut file, at + 0x100, blob & !0xFFF);
        put32(&mut file, at + 0x104, 8 + 6 * 2);
        put32(&mut file, directories + 5 * 8, blob + 0x100);
        put32(&mut file, directories + 5 * 8 + 4, 8 + 6 * 2);
        put32(&mut file, directories + 9 * 8, blob);
        put32(&mut file, directories + 9 * 8 + 4, 6 * width as u32);
    }
    (file, blob)
}

fn host(name: &str) -> ::std::path::PathBuf {
    crate::win32::crt::drive_root().join("w").join(name)
}

/// The probe's DLLs.
fn files(wide: bool) {
    ::std::fs::create_dir_all(host("")).unwrap();
    let dlls: [(&str, &[(&str, &[&str])], &[&str], bool); 7] = [
        ("top.dll", &[("low.dll", &["low_value"]), ("low2.dll", &["low2_value"])], &["top_value"], true),
        ("low.dll", &[], &["low_value"], false),
        ("low2.dll", &[], &["low2_value"], false),
        ("cyca.dll", &[("cycb.dll", &["cycb_value"])], &["cyca_value"], false),
        ("cycb.dll", &[("cyca.dll", &["cyca_value"])], &["cycb_value"], false),
        ("inner.dll", &[], &["inner_value"], false),
        ("fwd.dll", &[], &["low_value=low.low_value", "fwd_value"], false),
    ];
    for (name, imports, exports, tls) in dlls {
        ::std::fs::write(host(name), dll(wide, imports, exports, tls, 1).0).unwrap();
    }
}

/// A call of the program's: its value and the last error, 1234 before.
fn call(ctx: &ApiContext, m: &mut Views, wide: bool, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
    ctx.set_thread_error(m, wide, 1234);
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
    let error = ctx.shared.borrow().last_error;
    (outcome.wide.unwrap_or(u64::from(outcome.value)), error)
}

/// The probe's program and its DLLs' code, which run in the same process.
struct Program<'a> {
    ctx: ApiContext,
    m: &'a mut Views,
    wide: bool,
}

impl Program<'_> {
    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        call(&self.ctx, self.m, self.wide, "kernel32.dll", name, args)
    }

    fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(NAME, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(NAME)
    }

    fn load(&mut self, name: &str) -> (u64, u32) {
        let path = self.text(&format!("C:\\w\\{name}.dll"));
        // LOAD_WITH_ALTERED_SEARCH_PATH: its imports are beside it.
        self.k32("LoadLibraryExA", &[path, 0, 8])
    }

    fn free(&mut self, handle: u64) -> (u64, u32) {
        self.k32("FreeLibrary", &[handle])
    }

    fn named(&mut self, name: &str) -> bool {
        let name = self.text(&format!("{name}.dll"));
        self.k32("GetModuleHandleA", &[name]).0 != 0
    }

    /// The last handle of `name`, or what the probe calls so.
    fn handle(&self, name: &str) -> u64 {
        match name {
            "null" => 0,
            "nonsense" => 0x1234_0000,
            "program" => u64::from(self.ctx.image_base),
            _ => dll_of(name).0,
        }
    }

    /// Whether DLL `name` is found by its name, its handle, its function
    /// and an address in it (each with the last error), whether it is
    /// listed, and what VirtualQuery says of its memory.
    fn seen(&mut self, name: &str) -> (bool, [(bool, u32); 3], bool, u32) {
        let (handle, address) = dll_of(name);
        let named = self.named(name);
        let path = self.k32("GetModuleFileNameA", &[handle, u64::from(BUFFER), 260]);
        let function = self.text(&format!("{name}_value"));
        let function = self.k32("GetProcAddress", &[handle, function]);
        let from = self.k32("GetModuleHandleExA", &[6, address, u64::from(ANSWER)]);
        let (listed, _) = self.k32("K32EnumProcessModules", &[u64::MAX, u64::from(BUFFER), 512, u64::from(ANSWER)]);
        assert_eq!(listed, 1);
        let width = if self.wide { 8 } else { 4 };
        let count = self.m.read_u32(ANSWER).unwrap() / width;
        let listed = (0..count).any(|i| self.m.read_ptr(BUFFER + i * width) == Some(handle));
        let size = if self.wide { 48 } else { 28 };
        assert_eq!(self.k32("VirtualQuery", &[handle, u64::from(BUFFER), size]).0, size);
        let state = self.m.read_u32(BUFFER + if self.wide { 32 } else { 16 }).unwrap();
        (named, [path, function, from].map(|(value, error)| (value != 0, if value != 0 { 0 } else { error })), listed, state)
    }

    /// The probe's line `NAME seen: ...`.
    fn seen_line(&mut self, name: &str) -> String {
        let (named, [path, function, from], listed, state) = self.seen(name);
        let one = |(found, error): (bool, u32)| format!("{} ({error})", u32::from(found));
        format!(
            "  {name} seen: named {}, path {}, function {}, address {}, listed {}, state {state:x}",
            u32::from(named),
            one(path),
            one(function),
            one(from),
            u32::from(listed)
        )
    }

    /// The same as a DLL prints it while it is told.
    fn state_line(&mut self, name: &str) -> String {
        let (named, found, listed, state) = self.seen(name);
        let [path, function, from] = found.map(|(found, _)| u32::from(found));
        format!(
            "      {name}: named {}, path {path}, function {function}, address {from}, listed {}, mapped {}",
            u32::from(named),
            u32::from(listed),
            u32::from(state == 0x1000)
        )
    }
}

/// The last handle of DLL `name` and an address in it.
fn dll_of(name: &str) -> (u64, u64) {
    WORLD.with(|w| w.borrow().dlls.get(name).copied()).unwrap_or_else(|| panic!("{name} was not loaded"))
}

/// The DLLs' own code: DllMain and the TLS callback, which say what they
/// are told and do what the case has them do.
fn guest(m: &mut Views, func: u64, args: &[u64]) -> u64 {
    let (ctx, wide, case) = WORLD.with(|w| {
        let world = w.borrow();
        (world.ctx.clone().unwrap(), world.wide, world.case.clone())
    });
    let (name, main) = {
        let modules = ctx.modules.borrow();
        let module = modules.iter().find(|module| module.contains(func as u32)).expect("called in no module");
        // (A window procedure: TRUE to WM_NCCREATE.)
        if u64::from(module.entry) != func && !module.tls_callbacks.contains(&(func as u32)) {
            return 1;
        }
        assert_eq!(u64::from(module.image_base), args[0]);
        (module.name.trim_end_matches(".dll").to_owned(), u64::from(module.entry) == func)
    };
    let attach = args[1] == 1;
    say(format!(
        "    {name} {} {}, reserved {}, first thread",
        if main { "main" } else { "tls" },
        match args[1] {
            0 => "detach",
            1 => "attach",
            _ => "thread",
        },
        args[2]
    ));
    if !main {
        return 1;
    }
    let mut p = Program { ctx, m, wide };
    if attach {
        WORLD.with(|w| w.borrow_mut().dlls.insert(name.clone(), (args[0], func)));
    }
    match (case.as_str(), name.as_str(), attach) {
        ("inner" | "refuses-inner", "inner", true) => {
            let loaded = p.load("low").0 != 0;
            say(format!("    inner loaded low in its attach: {}", u32::from(loaded)));
            return u64::from(case == "inner");
        }
        ("inner" | "refuses-inner", "inner", false) => {
            let freed = p.free(dll_of("low").0).0;
            say(format!("    inner freed low in its detach: {freed}"));
        }
        ("refuses", "top", true) => return 0,
        ("detach-loads", "low", false) => {
            let (handle, error) = p.load("low");
            assert_eq!(handle, 0);
            say(format!("    low loaded itself in its detach: none, error {error}"));
        }
        ("detach-frees", "low", false) => {
            let (freed, _) = p.free(args[0]);
            say(format!("    low freed itself in its detach: {freed}"));
        }
        // (DllMain's answer to a detach counts for nothing.)
        ("plain", _, false) => {
            for dll in ["top", "low", "low2"] {
                let line = p.state_line(dll);
                say(line);
            }
            return 0;
        }
        _ => {}
    }
    1
}

/// A process of the probe's with its DLLs, on a drive of its own.
fn process(wide: bool, case: &str, test: impl FnOnce(&mut Program)) {
    let _drive = crate::win32::crt::TestDir::drive(&format!("unload2599-{case}-{}", if wide { 64 } else { 32 }));
    files(wide);
    let mut process = Proc::new(wide);
    process.m.guest = Some(guest);
    // (The program is beside its DLLs, where GetProcAddress looks for the
    // DLL a function is forwarded to.)
    process.ctx.image_base = 0x40_0000;
    process.ctx.shared.borrow_mut().program_path = b"C:\\w\\unload2599.exe".to_vec();
    WORLD.with(|w| *w.borrow_mut() = World { ctx: Some(process.ctx.clone()), wide, case: case.into(), ..World::default() });
    test(&mut Program { ctx: process.ctx.clone(), m: &mut process.m, wide });
    process.end();
    WORLD.with(|w| *w.borrow_mut() = World::default());
}

/// The kept lines of `case`, without the last error of a call that
/// succeeded (the C run-time library's).
fn kept(case: &str) -> Vec<String> {
    WINDOWS
        .lines()
        .skip_while(|line| *line != case)
        .skip(1)
        .take_while(|line| line.starts_with(' '))
        .map(|line| match line.split_once(", error ") {
            Some((start, _)) if start.ends_with(": ok") || start.ends_with(": 1") => start.to_owned(),
            _ => line.to_owned(),
        })
        .collect()
}

/// What the program does at line `line` of its case.
fn step(p: &mut Program, case: &str, line: &str) {
    let Some(line) = line.strip_prefix("  ").filter(|line| !line.starts_with(' ')) else { return };
    let words: Vec<&str> = line.split(' ').collect();
    match words[..] {
        ["load", name] if !name.ends_with(':') => {
            say(format!("  load {name}"));
            let (handle, error) = p.load(name);
            say(if handle != 0 { format!("  load {name}: ok") } else { format!("  load {name}: failed, error {error}") });
            if case == "pinned" {
                let text = p.text(&format!("{name}.dll"));
                assert_eq!(p.k32("GetModuleHandleExA", &[1, text, u64::from(ANSWER)]).0, 1);
            }
        }
        ["free", name] if !name.ends_with(':') => {
            say(format!("  free {name}"));
            let handle = p.handle(name);
            let (freed, error) = p.free(handle);
            say(if freed != 0 { format!("  free {name}: {freed}") } else { format!("  free {name}: 0, error {error}") });
        }
        [name, "seen:", ..] => {
            let line = p.seen_line(name);
            say(line);
        }
        [name, "named", _] => {
            let named = p.named(name);
            say(format!("  {name} named {}", u32::from(named)));
        }
        // GetProcAddress of what fwd forwards to low.
        ["function", _] => {
            let function = p.text("low_value");
            let found = p.k32("GetProcAddress", &[dll_of("fwd").0, function]).0;
            say(format!("  function {}", u32::from(found != 0)));
        }
        ["LdrUnloadDll", which, _] => {
            let handle = if which == "freed:" {
                // (The probe's DllMain lines around it are left out.)
                let (handle, _) = p.load("low");
                p.free(handle);
                WORLD.with(|w| w.borrow_mut().lines.retain(|line| !line.starts_with("    ")));
                handle
            } else {
                p.handle("nonsense")
            };
            let status = call(&p.ctx, p.m, p.wide, "ntdll.dll", "LdrUnloadDll", &[handle]).0 as u32;
            say(format!("  LdrUnloadDll {which} {status:x}"));
        }
        _ => {}
    }
}

fn lines() -> Vec<String> {
    WORLD.with(|w| w.borrow().lines.clone())
}

fn replay(case: &str) {
    let want = kept(case);
    assert!(!want.is_empty());
    for wide in [true, false] {
        process(wide, case, |p| {
            for line in &want {
                step(p, case, line);
            }
            let got = lines();
            for (index, line) in want.iter().enumerate() {
                assert_eq!(got.get(index), Some(line), "{case}, line {index}, wide {wide}:\n{}", got.join("\n"));
            }
            assert_eq!(got.len(), want.len());
        });
    }
}

#[test]
fn the_last_free_tells_the_dll_and_what_only_it_needed() {
    replay("plain");
}

#[test]
fn each_load_takes_a_free() {
    replay("counts");
}

#[test]
fn a_dll_others_need_or_hold_stays() {
    replay("shared");
}

#[test]
fn dlls_that_import_each_other_go_together() {
    replay("cycle");
}

#[test]
fn a_dll_loads_and_frees_another_as_it_comes_and_goes() {
    replay("inner");
}

#[test]
fn a_dll_that_refuses_to_be_loaded_is_told_it_goes() {
    replay("refuses");
    replay("refuses-inner");
}

#[test]
fn a_dll_neither_comes_back_nor_goes_twice_as_it_goes() {
    replay("detach-loads");
    replay("detach-frees");
}

#[test]
fn a_pinned_dll_stays_with_what_it_needs() {
    replay("pinned");
}

#[test]
fn a_handle_of_no_module_is_not_freed() {
    replay("handles");
}

#[test]
fn what_a_dll_forwards_to_goes_with_it() {
    replay("forward");
}

/// Whether the image at `handle` is mapped.
fn mapped(p: &Program, handle: u64) -> bool {
    p.m.mapped.contains_key(&(handle as u32))
}

/// An updater's DLL: freed, its file replaced, loaded again. And a plug-in
/// host's, which loads and frees its plug-ins over and over.
#[test]
fn a_replaced_file_is_loaded_anew_and_nothing_is_left_behind() {
    for wide in [true, false] {
        process(wide, "replaced", |p| {
            let (_, blob) = dll(wide, &[], &["low_value"], false, 1);
            let mut first = 0;
            for value in 1..40 {
                ::std::fs::write(host("low.dll"), dll(wide, &[], &["low_value"], false, value).0).unwrap();
                let (low, _) = p.load("low");
                assert_eq!(p.m.read_bytes(low as u32 + blob + VALUE, 1), Some(vec![value]));
                let (top, _) = p.load("top");
                assert!(top != 0);
                // (Its loader entry is made when asked for.)
                let found = call(&p.ctx, p.m, wide, "ntdll.dll", "LdrFindEntryForAddress", &[top, u64::from(ANSWER)]).0;
                assert_eq!(found as u32, 0);
                assert_eq!((p.free(low).0, p.free(top).0), (1, 1));
                let found = call(&p.ctx, p.m, wide, "ntdll.dll", "LdrFindEntryForAddress", &[top, u64::from(ANSWER)]).0;
                assert_eq!(found as u32, 0xC000_0135);
                if first == 0 {
                    first = low;
                }
                assert_eq!(low, first, "the room of the one before");
                assert!(p.m.mapped.is_empty() && p.ctx.modules.borrow().is_empty());
            }
        });
    }
}

/// `low` loaded, then freed while `busy` has something still to run in it
/// (its handle, an address after a call instruction): it is gone in every
/// way, and its memory follows when `done`.
fn waits(case: &str, busy: impl Fn(&mut Program, u32, u32), done: impl Fn(&mut Program)) {
    for wide in [true, false] {
        process(wide, case, |p| {
            let (low, _) = p.load("low");
            let at = low as u32 + 0x1010;
            p.m.write_bytes(at - 5, &[0xE8, 0, 0, 0, 0]).unwrap();
            busy(p, low as u32, at);
            assert_eq!(p.free(low).0, 1);
            assert_eq!(lines().last().unwrap(), "    low main detach, reserved 0, first thread", "{case}");
            assert_eq!(p.seen("low"), (false, [(false, 126); 3], false, 0x1000), "{case}, wide {wide}");
            assert_eq!(p.free(low), (0, 126));
            assert!(mapped(p, low), "{case}, wide {wide}");
            // Loaded meanwhile, it is another.
            let (again, _) = p.load("low");
            assert!(again != 0 && again != low);
            assert_eq!(p.free(again).0, 1);
            assert!(mapped(p, low));
            // (A thread nobody can look at may be in that one too.)
            assert_eq!(mapped(p, again), case == "unseen", "{case}, wide {wide}");
            done(p);
            p.free(0);
            assert!(p.m.mapped.is_empty() && p.ctx.modules.borrow().is_empty(), "{case}, wide {wide}");
        });
    }
}

fn no_threads(p: &mut Program) {
    p.m.others.clear();
    p.ctx.shared.borrow_mut().sync.tebs.clear();
}

/// Thread 2, stopped at `pc` with `on_stack` on its stack.
fn thread(p: &mut Program, pc: u64, on_stack: u64) {
    let width = if p.wide { 8 } else { 4 };
    let sp = STACK_BASE - 16 * width;
    p.m.write_ptr(TEB + width, u64::from(STACK_BASE)).unwrap();
    p.m.write_ptr(TEB + 2 * width, u64::from(STACK)).unwrap();
    p.m.write_ptr(sp + 3 * width, on_stack).unwrap();
    let mut registers = FullRegisters { rip: pc, ..Default::default() };
    registers.gpr[4] = u64::from(sp);
    p.m.others.insert(2, (u64::from(TEB), Some(registers)));
    p.ctx.shared.borrow_mut().sync.tebs.insert(2, TEB);
}

#[test]
fn a_thread_in_the_dll_keeps_its_memory() {
    waits("pc", |p, low, _| thread(p, u64::from(low) + 0x1100, 0), no_threads);
    waits("returns", |p, _, at| thread(p, 0x40_1000, u64::from(at)), no_threads);
    // On a CPU of its own: it may be anywhere.
    waits(
        "unseen",
        |p, _, _| {
            p.m.others.insert(2, (u64::from(TEB), None));
            p.ctx.shared.borrow_mut().sync.tebs.insert(2, TEB);
        },
        no_threads,
    );
    // Made to start in it, and not started.
    waits(
        "starts",
        |p, _, at| {
            p.ctx.shared.borrow_mut().sync.starts.insert(3, (at, 0));
        },
        |p| p.ctx.shared.borrow_mut().sync.starts.clear(),
    );
}

#[test]
fn a_timer_procedure_in_the_dll_keeps_its_memory() {
    waits(
        "timer",
        |p, _, at| assert_ne!(call(&p.ctx, p.m, p.wide, "user32.dll", "SetTimer", &[0, 0, 1000, u64::from(at)]).0, 0),
        |p| p.ctx.shared.borrow_mut().gui.timers.clear(),
    );
}

/// `class`: the DLL's window and its class outlive it, and the window's
/// procedure is still there to be called.
#[test]
fn a_window_of_the_dll_keeps_its_memory_and_its_class_stays() {
    let class = |p: &mut Program| {
        let name = p.text("plugin2599");
        // (The handle it was registered with, of what is left there.)
        let low = u64::from(p.ctx.modules.borrow()[0].image_base);
        call(&p.ctx, p.m, p.wide, "user32.dll", "GetClassInfoA", &[low, name, u64::from(BUFFER)]).0
    };
    waits(
        "window",
        |p, low, at| {
            let width = if p.wide { 8 } else { 4 };
            let name = p.text("plugin2599");
            p.m.write_bytes(BUFFER, &[0; 80]).unwrap();
            // WNDCLASSA: its procedure, instance and name.
            let instance = if p.wide { 24 } else { 16 };
            p.m.write_ptr(BUFFER + width, u64::from(at)).unwrap();
            p.m.write_ptr(BUFFER + instance, u64::from(low)).unwrap();
            p.m.write_ptr(BUFFER + instance + 5 * width, name).unwrap();
            assert_ne!(call(&p.ctx, p.m, p.wide, "user32.dll", "RegisterClassA", &[u64::from(BUFFER)]).0, 0);
            let window = call(&p.ctx, p.m, p.wide, "user32.dll", "CreateWindowExA", &[0, name, 0, 0x8000_0000, 0, 0, 10, 10, 0, 0, u64::from(low), 0]).0;
            assert_ne!(window, 0);
        },
        |p| {
            assert_ne!(class(p), 0);
            let window = p.ctx.shared.borrow().gui.windows.iter().map(|w| w.hwnd).next().expect("a window");
            assert_eq!(call(&p.ctx, p.m, p.wide, "user32.dll", "DestroyWindow", &[u64::from(window)]).0, 1);
        },
    );
}

/// The program's own variables:the handle and a function it looked up.
#[test]
fn an_address_that_is_no_return_address_keeps_nothing() {
    for wide in [true, false] {
        process(wide, "variables", |p| {
            let (low, _) = p.load("low");
            thread(p, 0x40_1000, low);
            assert_eq!(p.free(low).0, 1);
            assert!(!mapped(p, low));
            let (low, _) = p.load("low");
            thread(p, 0x40_1000, low + 0x1000);
            assert_eq!(p.free(low).0, 1);
            assert!(!mapped(p, low));
        });
    }
}

/// A plug-in's own code frees it: FreeLibrary returns there;
/// FreeLibraryAndExitThread does not.
#[test]
fn a_dll_that_frees_itself_is_returned_to_unless_the_thread_ends() {
    for wide in [true, false] {
        process(wide, "itself", |p| {
            let width = if wide { 8 } else { 4 };
            let teb = p.m.current_tib();
            p.m.write_ptr(teb + width, u64::from(STACK_BASE)).unwrap();
            p.m.write_ptr(teb + 2 * width, u64::from(STACK)).unwrap();
            let sp = STACK_BASE - 8 * width;
            p.m.here = Some(Registers { esp: sp, ..Default::default() });
            for leaving in [false, true] {
                let (low, _) = p.load("low");
                p.m.write_bytes(low as u32 + 0x1010 - 5, &[0xE8, 0, 0, 0, 0]).unwrap();
                p.m.write_ptr(sp, low + 0x1010).unwrap();
                assert!(crate::win32::unload::free(&p.ctx, p.m, low as u32, leaving));
                assert_eq!(lines().last().unwrap(), "    low main detach, reserved 0, first thread");
                assert_eq!(mapped(p, low), !leaving);
                p.m.write_ptr(sp, 0).unwrap();
                p.free(0);
                assert!(!mapped(p, low));
            }
        });
    }
}

/// `hook-used`: a hook with its procedure in the DLL holds it.
#[test]
fn a_hook_holds_its_dll_until_it_is_removed() {
    for wide in [true, false] {
        process(wide, "hook", |p| {
            let (low, _) = p.load("low");
            // (WH_GETMESSAGE, this thread.)
            let hook = call(&p.ctx, p.m, wide, "user32.dll", "SetWindowsHookExA", &[3, low + 0x1000, low, 1]).0;
            assert_ne!(hook, 0);
            assert_eq!(p.free(low).0, 1);
            assert_eq!(p.seen("low"), (true, [(true, 0); 3], true, 0x1000));
            let told = lines().len();
            assert_eq!(call(&p.ctx, p.m, wide, "user32.dll", "UnhookWindowsHookEx", &[hook]).0, 1);
            assert_eq!(lines()[told..], ["    low main detach, reserved 0, first thread"]);
            assert_eq!(p.seen("low"), (false, [(false, 126); 3], false, 0x1_0000));
        });
    }
}
