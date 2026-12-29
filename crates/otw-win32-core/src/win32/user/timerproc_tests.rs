//! An exception in a timer's procedure (#2625) in a 32-bit program, as
//! `timer2625.c` had it on Windows, and SetUserObjectInformation of
//! UOI_TIMERPROC_EXCEPTION_SUPPRESSION in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::timerproc_cases::*;
use super::*;
use crate::kernel::eh;
use crate::kernel::layout::{SENTINEL_BASE, STACK_BASE, STACK_END, TIB_BASE};
use crate::kernel::memory::{Registers, Resume};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const DISPATCHER: u32 = 0x7000_0000;
/// The probe's `__except` round DispatchMessage, the `__finally` of its
/// timer's procedure, the vectored handler and the top-level filter.
const OUTER: u32 = 0x40_1000;
const FINALLY: u32 = 0x40_2000;
const WATCHER: u32 = 0x40_3000;
const TOP: u32 = 0x40_4000;
/// The timers' procedures, and a window's.
const TIMER: u32 = 0x40_5000;
const INNER: u32 = 0x40_6000;
const WINDOW_PROC: u32 = 0x40_7000;
/// Where [`OUTER`]'s block is.
const BLOCK: u32 = 0x40_1080;
/// The registration record of the function that calls DispatchMessage.
const FRAME: u32 = STACK_END - 0x100;
const HWND: u32 = 0x200;
const WM_USER: u32 = 0x400;

/// The probe as a 32-bit thread: calls back into the program are levels
/// at the stack pointer of the call, as the runners keep them.
struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    what: &'static str,
    esp: u32,
    resume: Option<Resume>,
    exit: Option<u32>,
    raised: bool,
    trail: String,
    caught: u32,
}

impl Program<'_> {
    fn word(&mut self, at: u32) -> u32 {
        self.memory.read_u32(at).unwrap_or(0)
    }

    /// A registration record at `at`, now the head of the chain.
    fn register(&mut self, at: u32, handler: u32) {
        let head = self.word(TIB_BASE);
        for (at, value) in [(at, head), (at + 4, handler), (TIB_BASE, at)] {
            self.memory.write_u32(at, value).unwrap();
        }
    }

    /// Raise an exception and run the dispatcher for as long as the
    /// thread goes on there.
    fn raise(&mut self, code: u32, flags: u32) {
        eh::raise(self, code, flags, &[], 0);
        while let Some(resume) = self.resume.filter(|resume| resume.eip == DISPATCHER) {
            self.resume = None;
            self.esp = resume.esp;
            let (record, context) = (self.word(resume.esp + 4), self.word(resume.esp + 8));
            let handlers = crate::win32::nt::exception_handlers(self.ctx);
            let outcome = eh::dispatcher_with(self, record, context, &handlers);
            self.exit = self.exit.or(outcome.exit_code);
        }
    }

    fn dispatch(&mut self, hwnd: u32, message: u32, procedure: u32) -> u32 {
        let ctx = self.ctx;
        dispatch_message(ctx, self, GuestMessage { hwnd, message, wparam: 5, lparam: procedure })
    }

    fn timer(&mut self) {
        let frame = self.esp - 0x20;
        self.esp -= 0x40;
        self.register(frame, FINALLY);
        match self.what {
            "inner_timer" => {
                let ret = self.dispatch(HWND, WM_TIMER, INNER);
                if self.resume.is_some() || self.exit.is_some() {
                    return;
                }
                assert_eq!(self.word(TIB_BASE), frame, "the chain as before the inner timer's");
                self.trail.push_str(&format!(" inner={ret}"));
            }
            "sent" => {
                call_wndproc(self.ctx, self, WINDOW_PROC, HWND, WM_USER, 0, 0);
                return;
            }
            _ => {}
        }
        let (code, noncontinuable, _) = raises(self.what);
        self.raise(code, u32::from(noncontinuable));
    }

    fn handler(&mut self, func: u32, args: &[u32]) -> u32 {
        let (record, frame, context) = (args[0], args[1], args[2]);
        let (code, unwinding) = (self.word(record), self.word(record + 4) & eh::EH_UNWINDING != 0);
        if func == FINALLY && unwinding {
            self.trail.push_str(" f");
            if self.what == "in_finally" && !std::mem::replace(&mut self.raised, true) {
                self.raise(OWN2, 0);
            }
        } else if func == OUTER && !unwinding {
            self.trail.push_str(&format!(" o:{code:08x}"));
            eh::unwind(self, frame, record, context, &eh::Handlers::default());
            self.caught = code;
            self.resume = Some(Resume { eip: BLOCK, esp: frame - 0x20, ebp: frame, regs: None, eflags: None });
        }
        eh::CONTINUE_SEARCH
    }
}

impl GuestMemory for Program<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { esp: self.esp, ..Default::default() })
    }
    fn exception_dispatcher(&self) -> Option<u32> {
        Some(DISPATCHER)
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn resume_pending(&self) -> bool {
        self.resume.is_some()
    }
    fn stopping(&self) -> bool {
        self.exit.is_some()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let level = self.esp;
        self.esp = (level - 0x80 - 4 * (args.len() as u32 + 1)) & !0xF;
        self.write_u32(self.esp, SENTINEL_BASE).unwrap();
        let value = match func {
            WATCHER | TOP => {
                let record = self.word(args[0]);
                let (code, flags) = (self.word(record), self.word(record + 4));
                self.trail.push_str(&if func == TOP { format!(" u:{code:08x}") } else { format!(" v:{code:08x}/{flags:x}") });
                0
            }
            TIMER => {
                self.timer();
                0
            }
            INNER => {
                self.raise(OWN2, 0);
                0
            }
            WINDOW_PROC => {
                self.raise(OWN, 0);
                0
            }
            _ => self.handler(func, args),
        };
        self.esp = level;
        match self.resume {
            // On at the callback's return in this very level: it ends.
            Some(resume) if resume.eip == SENTINEL_BASE && resume.esp < level => {
                self.resume = None;
                Some(resume.regs.unwrap()[0])
            }
            Some(_) => None,
            None => self.exit.is_none().then_some(value),
        }
    }
}

fn run(case: &Case) -> Ran {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.nt.vectored = vec![(1, WATCHER.into())];
        shared.unhandled_filter = TOP.into();
        shared.seh.timerproc_exceptions_pass = case.off;
        shared.last_error = MARK;
        shared.gui.windows.push(GuestWindow { hwnd: HWND, thread: 1, wndproc: WINDOW_PROC, ..Default::default() });
    }
    let mut program = Program {
        ctx: &ctx,
        memory: Sparse::new(4),
        what: case.what,
        esp: FRAME - 0x100,
        resume: None,
        exit: None,
        raised: false,
        trail: String::new(),
        caught: 0,
    };
    for (at, value) in [(0, u32::MAX), (4, STACK_END), (8, STACK_BASE)] {
        program.write_u32(TIB_BASE + at, value).unwrap();
    }
    if !case.bare {
        program.register(FRAME, OUTER);
    }
    let head = program.word(TIB_BASE);
    let ret = match case.what {
        "window" => program.dispatch(HWND, WM_USER, 0),
        _ => program.dispatch(HWND, WM_TIMER, TIMER),
    };
    let caught = program.resume.take().map(|resume| assert_eq!((resume.eip, resume.esp), (BLOCK, FRAME - 0x20)));
    let kept = program.word(TIB_BASE) == head;
    let error = ctx.shared.borrow().last_error;
    (line(case.what, caught.is_none().then_some(ret), program.caught, kept, error, &program.trail), program.exit.unwrap_or(0))
}

#[test]
fn a_32_bit_timers_exceptions_end_at_dispatch_message_as_on_windows() {
    replay(X86, &mut run);
}

#[test]
fn the_suppression_is_set_by_the_process_own_handle_with_a_bool_alone() {
    for (text, width) in [(X86, 4), (X64, 8)] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(width);
        let mut api = |name: &str, args: &[u64]| crate::win32::sandbox::call(&ctx, &mut memory, "USER32.dll", name, args).unwrap().wide.unwrap();
        let (station, desktop) = (api("GetProcessWindowStation", &[]), api("GetThreadDesktop", &[1]));
        let lines: Vec<&str> = text.lines().skip_while(|&line| line != "== uoi").skip(1).collect();
        assert_eq!(lines.len(), 18);
        for line in lines {
            let Some(call) = line.strip_prefix("uoi ") else {
                // A timer's exception now: whether the __except got it.
                let passes = ctx.shared.borrow().seh.timerproc_exceptions_pass;
                assert_eq!(passes, line.contains(" o:"), "{width}: {line}");
                continue;
            };
            let (head, said) = call.split_once(": ").unwrap();
            let (verb, rest) = head.split_once(' ').unwrap();
            let object = match rest.split(" size ").next().unwrap().split(" value ").next().unwrap() {
                "process" => u64::MAX >> (64 - 8 * width),
                "station" => station,
                "desktop" => desktop,
                "no handle" => 0,
                other => panic!("{other}"),
            };
            let size: u64 = head.rsplit(' ').next().unwrap().parse().unwrap();
            ctx.shared.borrow_mut().last_error = MARK;
            let got = if verb == "get" {
                let mut memory = Sparse::new(width);
                memory.write_u32(0x5000, 0x5A5A_5A5A).unwrap();
                memory.write_u32(0x5100, 0x5A5A_5A5A).unwrap();
                let outcome = crate::win32::sandbox::call(&ctx, &mut memory, "USER32.dll", "GetUserObjectInformationW", &[object, 7, 0x5000, size, 0x5100]).unwrap();
                let (out, needed) = (memory.read_u32(0x5000).unwrap(), memory.read_u32(0x5100).unwrap());
                format!("ret {} err {} needed {needed:x} out {out:x}5a", outcome.wide.unwrap(), ctx.shared.borrow().last_error)
            } else {
                let value: u32 = rest.split(" value ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let mut memory = Sparse::new(width);
                memory.write_u32(0x5000, value).unwrap();
                let name = if verb == "setA" { "SetUserObjectInformationA" } else { "SetUserObjectInformationW" };
                let outcome = crate::win32::sandbox::call(&ctx, &mut memory, "USER32.dll", name, &[object, 7, 0x5000, size]).unwrap();
                format!("ret {} err {}", outcome.wide.unwrap(), ctx.shared.borrow().last_error)
            };
            assert_eq!(got, said, "{width}: {head}");
        }
    }
}
