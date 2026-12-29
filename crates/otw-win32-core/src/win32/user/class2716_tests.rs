//! Window classes by module, replayed against what Windows answered
//! (`scripts/windows-oracle/class2716.c`, run 52463883560, #2716): a DLL
//! that registers "Window" beside a program that has one gets its own
//! class, not the program's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASSEX};
use crate::win32::{ApiContext, GuestMemory};

const MEASURED: &str = include_str!("../testdata/class2716-windows.txt");
const PROGRAM: u32 = 0x0040_0000;
const DLL: u64 = 0x1000_0000;
/// The class procedures a, b and c.
const PROCS: [u32; 3] = [0x0040_1000, 0x0040_2000, 0x0040_3000];
const CLASS: u32 = 0x2_0000;
const NAME: u32 = 0x2_1000;
const GCLP_HBRBACKGROUND: u64 = -10i64 as u64;
const GCLP_HMODULE: u64 = -16i64 as u64;
const GWLP_HINSTANCE: u64 = -6i64 as u64;

/// A process whose class procedures note WM_NCCREATE.
struct Process {
    memory: Sparse,
    x64: bool,
    called: char,
}

impl Process {
    fn procedure(&mut self, func: u32, message: u64) -> u64 {
        const WM_NCCREATE: u64 = 0x81;
        if message != WM_NCCREATE {
            return 0;
        }
        self.called = tag_of(func);
        1
    }
}

impl GuestMemory for Process {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        Some(self.procedure(func, u64::from(args[1])) as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        Some(self.procedure(func, args[1]))
    }
}

fn tag_of(procedure: u32) -> char {
    PROCS.iter().position(|&p| p == procedure).map_or('-', |at| ['a', 'b', 'c'][at])
}

fn instance(who: char) -> u64 {
    match who {
        'E' => u64::from(PROGRAM),
        'D' => DLL,
        'N' => 0,
        'B' => 0x1234_0000,
        'U' => 0x7FF0_0000,
        other => panic!("{other}"),
    }
}

fn who_is(handle: u64) -> char {
    "EDNBU".chars().find(|&who| instance(who) == handle).unwrap_or('?')
}

struct Run {
    ctx: ApiContext,
    process: Process,
}

impl Run {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let x64 = self.process.x64;
        // (A 32-bit user32 has no ...LongPtr functions.)
        let name = if x64 { name.to_string() } else { name.replace("LongPtr", "Long") };
        let args: Vec<u64> = args.iter().map(|&a| if x64 { a } else { a & 0xFFFF_FFFF }).collect();
        let outcome = SystemCalls::call(&self.ctx, &mut self.process, "USER32.dll", &ImportName::ByName(name.clone()), &Args::new(args, x64), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn named(&mut self, name: &str) -> u64 {
        self.process.write_bytes(NAME, &[name.as_bytes(), &[0]].concat()).unwrap();
        u64::from(NAME)
    }

    fn error(&self) -> String {
        format!("err={}", self.ctx.shared.borrow().last_error)
    }

    /// RegisterClassEx: the atom, 0 with an error.
    fn register(&mut self, name: &str, who: char, procedure: u32, style: u64) -> u64 {
        let name = self.named(name);
        let view = View::new(&self.process, &WNDCLASSEX, CLASS);
        let size = WNDCLASSEX.size(self.process.x64);
        for (field, value) in [(0, u64::from(size)), (1, style), (2, u64::from(procedure)), (3, 0), (4, 0), (5, instance(who)), (6, 0), (7, 0), (8, 0), (9, 0), (10, name), (11, 0)] {
            view.set_wide(&mut self.process, field, value);
        }
        self.call("RegisterClassExA", &[u64::from(CLASS)])
    }

    /// CreateWindowEx of a class name or atom, and what the probe prints
    /// of the window.
    fn make(&mut self, class: u64, who: char) -> (u64, String) {
        self.process.called = '-';
        let hwnd = self.call("CreateWindowExA", &[0, class, 0, 0x8000_0000, 0, 0, 10, 10, 0, 0, instance(who), 0]);
        if hwnd == 0 {
            return (0, self.error());
        }
        // (OTW's own classes have no module.)
        let module = match self.call("GetClassLongPtrA", &[hwnd, GCLP_HMODULE]) {
            0 => 'U',
            module => who_is(module),
        };
        let window = who_is(self.call("GetWindowLongPtrA", &[hwnd, GWLP_HINSTANCE]));
        (hwnd, format!("{} module={module} window={window}", self.process.called))
    }

    fn info(&mut self, name: &str, who: char) -> String {
        let name = self.named(name);
        let size = WNDCLASSEX.size(self.process.x64);
        self.process.write_u32(CLASS, size).unwrap();
        if self.call("GetClassInfoExA", &[instance(who), name, u64::from(CLASS)]) == 0 {
            return self.error();
        }
        let view = View::new(&self.process, &WNDCLASSEX, CLASS);
        let (procedure, module) = (view.get(&mut self.process, 2), view.get(&mut self.process, 5));
        format!("{} module={}", tag_of(procedure as u32), who_is(module))
    }
}

fn run(x64: bool) -> Run {
    const SCROLL_BAR: (u32, &str) = (0x7F00_0100, "OTW_ScrollBarProc");
    let ctx = ApiContext {
        image_base: PROGRAM,
        procs: std::rc::Rc::new([(SCROLL_BAR.0, SCROLL_BAR.1.to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([(SCROLL_BAR.1.to_string(), SCROLL_BAR.0)].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = x64;
    Run { ctx, process: Process { memory: Sparse::new(if x64 { 8 } else { 4 }), x64, called: '-' } }
}

/// Every line kept, in a 32-bit and a 64-bit program.
#[test]
fn a_class_is_the_modules_that_registered_it_as_on_windows() {
    for x64 in [false, true] {
        let mut run = run(x64);
        let (mut atoms, mut kept) = (Vec::new(), Vec::new());
        let mut lines = 0;
        for line in MEASURED.lines().filter(|l| !l.starts_with('#') && !l.starts_with("==")) {
            lines += 1;
            let (asked, windows) = line.split_once(" -> ").unwrap_or((line, ""));
            let words: Vec<&str> = asked.split_whitespace().collect();
            let who = words.get(2).and_then(|w| w.chars().next()).unwrap_or('N');
            let got = match words[0] {
                "reg" => {
                    let procedure = PROCS[words[3].as_bytes()[0] as usize - usize::from(b'a')];
                    let atom = run.register(words[1], who, procedure, if words.len() > 4 { 0x4000 } else { 0 });
                    if atom != 0 {
                        atoms.push(atom);
                        "ok".into()
                    } else {
                        run.error()
                    }
                }
                "same" => {
                    assert_eq!(atoms[atoms.len() - 1], atoms[atoms.len() - 2]);
                    continue;
                }
                // (The probe holds these two until it unregisters.)
                "make" if words[1] == "atom" => {
                    let (hwnd, got) = run.make(*atoms.last().unwrap(), who);
                    kept.push(hwnd);
                    got
                }
                "backgrounds" => {
                    run.call("SetClassLongPtrA", &[kept[0], GCLP_HBRBACKGROUND, 7]);
                    let got: Vec<u64> = kept.clone().into_iter().map(|w| run.call("GetClassLongPtrA", &[w, GCLP_HBRBACKGROUND])).collect();
                    assert_eq!(got, [7, 0], "two classes");
                    continue;
                }
                "make" => {
                    let name = run.named(words[1]);
                    let (hwnd, got) = run.make(name, who);
                    if hwnd != 0 {
                        run.call("DestroyWindow", &[hwnd]);
                    }
                    got
                }
                "info" => run.info(words[1], who),
                "unreg" => {
                    let name = run.named(words[1]);
                    let gone = run.call("UnregisterClassA", &[name, instance(who)]);
                    let got = if gone != 0 { "ok".into() } else { run.error() };
                    if got == "err=1412" {
                        // The DLL's window goes, the program's stays until
                        // its class is unregistered.
                        if let Some(hwnd) = kept.pop() {
                            run.call("DestroyWindow", &[hwnd]);
                        }
                    } else if got == "err=1411" && kept.len() == 1 && who == 'D' {
                        let hwnd = kept.pop().unwrap();
                        run.call("DestroyWindow", &[hwnd]);
                    }
                    got
                }
                other => panic!("{other}"),
            };
            assert_eq!(got, windows, "{asked} (x64 {x64})");
        }
        assert_eq!(lines, 113);
    }
}

/// PeaZip's drag and drop DLL (#2716): the procedure SetWindowLongPtr
/// answers for a window it made of its own "Window" is its own, which is
/// how the Lazarus code knows to call DefWindowProc. Given the program's,
/// it called that one as the process ended, after the program had cleaned
/// up.
#[test]
fn a_dll_that_subclasses_its_window_finds_its_own_procedure_under_it() {
    for x64 in [false, true] {
        let mut run = run(x64);
        assert_ne!(run.register("Window", 'E', PROCS[0], 0), 0);
        assert_ne!(run.register("Window", 'D', PROCS[1], 0), 0);
        let name = run.named("Window");
        let (hwnd, _) = run.make(name, 'D');
        const GWLP_WNDPROC: u64 = -4i64 as u64;
        assert_eq!(run.call("SetWindowLongPtrA", &[hwnd, GWLP_WNDPROC, u64::from(PROCS[1])]), u64::from(PROCS[1]));
    }
}
