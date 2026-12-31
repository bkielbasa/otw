//! C++ exceptions of a 32-bit program (#2585), in the order Windows runs
//! its functions (eh2551.cpp, x86): three functions, `inner` that throws
//! with an object to destroy, `middle` with the catches and `outer`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::layout::{STACK_BASE, STACK_END, TIB_BASE};
use crate::kernel::memory::Registers;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::SystemCalls;
use std::rc::Rc;

const UCRT: &str = "ucrtbase.dll";
const MSVCRT: &str = "MSVCRT.dll";

/// The functions' handler thunks, 16 bytes each.
const HANDLERS: u32 = 0x40_1000;
/// The first stack pointer.
const STACK_TOP: u32 = STACK_END - 0x100;
const INNER: u32 = STACK_TOP - 0x7000;
const MIDDLE: u32 = STACK_TOP - 0x5000;
const OUTER: u32 = STACK_TOP - 0x3000;

const TYPES: u32 = 0x40_4000;
const INT: u32 = TYPES;
const BASE: u32 = TYPES + 0x40;
const DERIVED: u32 = TYPES + 0x80;
const POINTER: u32 = TYPES + 0xC0;
const DOTDOT: u32 = 0;
/// ThrowInfos.
const THROW_INT: u32 = 0x40_5000;
const THROW_DERIVED: u32 = 0x40_5100;
const THROW_POINTER: u32 = 0x40_5200;
const OBJECT: u32 = 0x40_6000;
const INT_OBJECT: u32 = 0x40_6100;
const POINTER_OBJECT: u32 = 0x40_6200;

const COPY: u32 = 0x40_2000;
const DESTROY: u32 = 0x40_2010;
const LOCAL: u32 = 0x40_2020;
const IN_CATCH: u32 = 0x40_2030;
const TERMINATE: u32 = 0x40_2040;
const CATCH: u32 = 0x40_2100;
const OUTER_CATCH: u32 = 0x40_2200;
const DEEP_CATCH: u32 = 0x40_2300;
const ON: u32 = 0x40_3000;

const REFERENCE: u32 = 8;

/// One of the program's functions: named in the log, throwing an
/// (object, ThrowInfo) if given one, and answering a value.
type Act = (&'static str, Option<(u32, u32)>, u32);

struct Program {
    dll: &'static str,
    ctx: Rc<ApiContext>,
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: Registers,
    acts: std::collections::BTreeMap<u32, Act>,
    log: Vec<String>,
    resumed: Option<Resume>,
    exit: Option<u32>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va.wrapping_add(i as u32), b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(self.regs)
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resumed = Some(resume);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
    fn stopping(&self) -> bool {
        self.exit.is_some()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        let saved = self.regs;
        self.regs.esp -= 0x400;
        let answer = if (HANDLERS..HANDLERS + 0x30).contains(&func) {
            self.regs.eax = funcinfo((func - HANDLERS) / 16);
            let outcome = self.crt("__CxxFrameHandler3", args);
            self.exit = self.exit.or(outcome.exit_code);
            outcome.value
        } else {
            let (name, throws, answer) = *self.acts.get(&func).unwrap_or_else(|| panic!("a call to {func:#x}"));
            let uncaught = self.uncaught();
            let place = match (ebp, ecx) {
                (Some(ebp), _) => format!(" ebp={}", ["inner", "middle", "outer"][frame_of(ebp)]),
                (_, Some(this)) => format!(" {this:#x}"),
                _ => String::new(),
            };
            let source = args.first().map_or(String::new(), |at| format!(" <- {at:#x}"));
            self.log.push(format!("{name}{place}{source} uncaught={uncaught}"));
            if let Some((object, info)) = throws {
                self.throw(object, info);
            }
            answer
        };
        self.regs = saved;
        Some(answer)
    }
}

fn frame_of(ebp: u32) -> usize {
    [INNER, MIDDLE, OUTER].iter().position(|&frame| frame + 12 == ebp).unwrap()
}

fn funcinfo(function: u32) -> u32 {
    0x40_7000 + function * 0x1000
}

/// (flags, type, the variable's offset, block)
type Catch = (u32, u32, i32, u32);
/// (low, high, catch-high, catches)
type Try = (i32, i32, i32, &'static [Catch]);

impl Program {
    fn new(dll: &'static str) -> Self {
        let mut p = Program {
            dll,
            ctx: Rc::new(ApiContext::default()),
            bytes: Default::default(),
            regs: Registers { esp: STACK_TOP - 0x8000, ..Registers::default() },
            acts: Default::default(),
            log: Vec::new(),
            resumed: None,
            exit: None,
        };
        for (at, name) in [(INT, ".H\0"), (BASE, ".?AUBase@@\0"), (DERIVED, ".?AUDerived@@\0"), (POINTER, ".PAUBase@@\0")] {
            p.write_bytes(at + 8, name.as_bytes()).unwrap();
        }
        // An int; a Derived whose Base is 4 in; a pointer to a Derived,
        // caught as one to its Base.
        p.throw_info(THROW_INT, 0, &[(1, INT, 0, 4, 0)]);
        p.throw_info(THROW_DERIVED, DESTROY, &[(0, DERIVED, 0, 12, COPY), (0, BASE, 4, 4, COPY)]);
        p.throw_info(THROW_POINTER, 0, &[(1, POINTER, 4, 4, 0)]);
        p.write_u32(INT_OBJECT, 42).unwrap();
        p.write_u32(POINTER_OBJECT, OBJECT).unwrap();
        for (i, frame, next) in [(0, INNER, MIDDLE), (1, MIDDLE, OUTER), (2, OUTER, u32::MAX)] {
            p.write_u32(frame, next).unwrap();
            p.write_u32(frame + 4, HANDLERS + i * 16).unwrap();
            p.write_u32(frame - 4, frame - 0x100).unwrap();
            p.write_u32(frame + 8, 0).unwrap();
        }
        // (The dispatch takes registrations inside the thread's stack alone.)
        p.words(TIB_BASE, &[INNER, STACK_END, STACK_BASE]);
        // `inner` and `outer` as they mostly are.
        p.function(0, &[(-1, LOCAL)], &[], 1);
        p.function(2, &[(-1, 0)], &[], 1);
        for (at, name) in [(COPY, "copy"), (DESTROY, "~object"), (LOCAL, "~local"), (IN_CATCH, "~in_catch"), (TERMINATE, "terminate")] {
            p.acts.insert(at, (name, None, 0));
        }
        p.acts.insert(CATCH, ("catch", None, ON));
        p.acts.insert(DEEP_CATCH, ("deep catch", None, ON + 0x20));
        p.acts.insert(OUTER_CATCH, ("outer catch", None, ON + 0x10));
        p
    }

    /// (properties, type, mdisp, size, copy constructor)
    fn throw_info(&mut self, at: u32, destructor: u32, types: &[(u32, u32, u32, u32, u32)]) {
        self.words(at, &[0, destructor, 0, at + 0x10, types.len() as u32]);
        for (i, &(properties, type_, mdisp, size, copy)) in types.iter().enumerate() {
            let catchable = at + 0x40 + 0x20 * i as u32;
            self.write_u32(at + 0x14 + 4 * i as u32, catchable).unwrap();
            self.words(catchable, &[properties, type_, mdisp, u32::MAX, 0, size, copy]);
        }
    }

    fn words(&mut self, at: u32, words: &[u32]) {
        for (i, &word) in words.iter().enumerate() {
            self.write_u32(at + 4 * i as u32, word).unwrap();
        }
    }

    /// Function `index`'s FuncInfo: its states' (parent, destructor), its
    /// try blocks and its flags.
    fn function(&mut self, index: u32, states: &[(i32, u32)], tries: &[Try], flags: u32) {
        let at = funcinfo(index);
        self.words(at, &[0x1993_0522, states.len() as u32, at + 0x100, tries.len() as u32, at + 0x200, 0, 0, 0, flags]);
        for (i, &(parent, action)) in states.iter().enumerate() {
            self.words(at + 0x100 + 8 * i as u32, &[parent as u32, action]);
        }
        for (i, &(low, high, catch_high, catches)) in tries.iter().enumerate() {
            let list = at + 0x400 + 0x100 * i as u32;
            self.words(at + 0x200 + 20 * i as u32, &[low as u32, high as u32, catch_high as u32, catches.len() as u32, list]);
            for (k, &(flags, type_, offset, handler)) in catches.iter().enumerate() {
                self.words(list + 16 * k as u32, &[flags, type_, offset as u32, handler]);
            }
        }
    }

    /// `middle` with one try block whose catches these are; its block's
    /// object is `~in_catch`.
    fn middle(&mut self, catches: &'static [Catch], flags: u32) {
        self.function(1, &[(-1, 0), (-1, IN_CATCH)], &[(0, 0, 1, catches)], flags);
    }

    /// The runtime's `name`, called as the program's import of it.
    fn crt(&mut self, name: &str, args: &[u32]) -> ApiOutcome {
        let ctx = self.ctx.clone();
        let import = ImportName::ByName(name.into());
        if self.dll == UCRT {
            ucrt::x86::call(&ctx, self, name, args).unwrap()
        } else {
            crate::win32::msvcrt::call(&ctx, self, &import, args).unwrap()
        }
    }

    fn uncaught(&mut self) -> u32 {
        let name = if self.dll == UCRT { "__uncaught_exceptions" } else { "__uncaught_exception" };
        self.crt(name, &[]).value
    }

    fn set_terminate(&mut self) {
        let ctx = self.ctx.clone();
        ucrt::call(&ctx, self, "set_terminate", &[TERMINATE.into()]).unwrap();
    }

    fn throw(&mut self, object: u32, info: u32) {
        self.raise(CXX_EXCEPTION, &[CXX_MAGIC_MIN, object, info]);
    }

    /// An exception raised here and dispatched.
    fn raise(&mut self, code: u32, parameters: &[u32]) {
        let saved = self.regs;
        self.regs.esp -= 0x400;
        let (record, context) = (self.regs.esp, self.regs.esp + 0x80);
        self.words(record, &[code, EH_NONCONTINUABLE, 0, 0, parameters.len() as u32]);
        self.words(record + 20, parameters);
        let outcome = eh::dispatcher(self, record, context);
        if self.resumed.is_none() {
            self.exit = self.exit.or(outcome.exit_code);
        }
        self.regs = saved;
    }

    /// Where the program goes on, and in which function.
    fn on_at(&self) -> Option<(u32, usize)> {
        self.resumed.as_ref().map(|r| {
            assert_eq!(r.esp, r.ebp - 12 - 0x100, "the stack pointer the function keeps under its registration");
            (r.eip, frame_of(r.ebp))
        })
    }

    fn settled(&self) -> bool {
        let shared = self.ctx.shared.borrow();
        let cxx = &shared.ext.get::<CrtProcessState>().cxx32;
        cxx.catches.is_empty() && cxx.guards.is_empty()
    }
}

#[test]
fn a_class_caught_by_value_is_copied_then_the_frames_unwound_then_the_block_run() {
    for dll in [UCRT, MSVCRT] {
        let mut p = Program::new(dll);
        p.middle(&[(0, INT, 0, 0), (0, BASE, -0x20, CATCH)], 1);
        p.throw(OBJECT, THROW_DERIVED);
        let variable = MIDDLE + 12 - 0x20;
        assert_eq!(
            p.log,
            [
                format!("copy {variable:#x} <- {:#x} uncaught=0", OBJECT + 4),
                "~local ebp=inner uncaught=1".into(),
                "catch ebp=middle uncaught=0".into(),
                format!("~object {OBJECT:#x} uncaught=0"),
            ],
            "{dll}"
        );
        assert_eq!(p.on_at(), Some((ON, 1)), "{dll}");
        assert_eq!(p.read_u32(MIDDLE + 8), Some(1), "outside the try");
        assert_eq!(p.read_u32(TIB_BASE), Some(MIDDLE));
        assert!(p.settled(), "{dll}");
        assert_eq!(p.uncaught(), 0);
    }
}

#[test]
fn a_reference_a_simple_type_and_a_pointer_to_a_base_fill_the_variable() {
    let variable = MIDDLE + 12 - 0x20;
    let run = |catches, object, info| {
        let mut p = Program::new(UCRT);
        p.middle(catches, 1);
        p.throw(object, info);
        assert_eq!(p.on_at(), Some((ON, 1)));
        p.read_u32(variable).unwrap()
    };
    assert_eq!(run(&[(REFERENCE, BASE, -0x20, CATCH)], OBJECT, THROW_DERIVED), OBJECT + 4);
    assert_eq!(run(&[(0, INT, -0x20, CATCH)], INT_OBJECT, THROW_INT), 42);
    // (`catch (B *b)` of a C *: eh2551.cpp's "B* 8".)
    assert_eq!(run(&[(0, POINTER, -0x20, CATCH)], POINTER_OBJECT, THROW_POINTER), OBJECT + 4);
}

#[test]
fn a_rethrow_goes_on_with_the_object_and_another_exception_ends_it() {
    for dll in [UCRT, MSVCRT] {
        // throw;
        let mut p = Program::new(dll);
        p.middle(&[(HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
        p.function(2, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(REFERENCE, DERIVED, -0x20, OUTER_CATCH)])], 1);
        p.acts.insert(CATCH, ("catch", Some((0, 0)), 0));
        p.throw(OBJECT, THROW_DERIVED);
        assert_eq!(
            p.log,
            [
                "~local ebp=inner uncaught=1".to_string(),
                "catch ebp=middle uncaught=0".into(),
                "~in_catch ebp=middle uncaught=1".into(),
                "outer catch ebp=outer uncaught=0".into(),
                format!("~object {OBJECT:#x} uncaught=0"),
            ],
            "{dll}"
        );
        assert_eq!(p.read_u32(OUTER + 12 - 0x20), Some(OBJECT));
        assert_eq!(p.on_at(), Some((ON + 0x10, 2)));
        assert!(p.settled());
        // Another: the first one's object dies before the block's own.
        let mut p = Program::new(dll);
        p.middle(&[(REFERENCE, DERIVED, -0x20, CATCH)], 1);
        p.function(2, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(0, INT, -0x20, OUTER_CATCH)])], 1);
        p.acts.insert(CATCH, ("catch", Some((INT_OBJECT, THROW_INT)), 0));
        p.throw(OBJECT, THROW_DERIVED);
        assert_eq!(
            p.log,
            [
                "~local ebp=inner uncaught=1".to_string(),
                "catch ebp=middle uncaught=0".into(),
                format!("~object {OBJECT:#x} uncaught=0"),
                "~in_catch ebp=middle uncaught=1".into(),
                "outer catch ebp=outer uncaught=0".into(),
            ],
            "{dll}"
        );
        assert_eq!(p.read_u32(OUTER + 12 - 0x20), Some(42));
        assert!(p.settled());
    }
}

/// The block's object dies before a catch further out copies the
/// exception's (eh2551.cpp `rethrow`: `~D(31)`, `C(1) copied as 101`).
#[test]
fn a_rethrow_leaves_its_block_before_anybody_else_is_asked() {
    for dll in [UCRT, MSVCRT] {
        let mut p = Program::new(dll);
        p.middle(&[(HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
        p.function(2, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(0, DERIVED, -0x20, OUTER_CATCH)])], 1);
        p.acts.insert(CATCH, ("catch", Some((0, 0)), 0));
        p.throw(OBJECT, THROW_DERIVED);
        let names: Vec<&str> = p.log.iter().map(|line| line.split(' ').next().unwrap()).collect();
        assert_eq!(names, ["~local", "catch", "~in_catch", "copy", "outer", "~object"], "{dll}");
        assert_eq!(p.log[2], "~in_catch ebp=middle uncaught=1", "{dll}");
        assert!(p.settled(), "{dll}");
    }
}

/// catch (Derived&) { try { throw; } catch (...) {} }: the object is the
/// outer block's still (eh2551.cpp `currents`).
#[test]
fn what_is_rethrown_and_caught_inside_its_block_lives_on() {
    for dll in [UCRT, MSVCRT] {
        let mut p = Program::new(dll);
        p.function(
            1,
            &[(-1, 0), (-1, 0), (1, 0), (1, 0)],
            &[(2, 2, 3, &[(HT_STD_DOTDOT, DOTDOT, 0, DEEP_CATCH)]), (0, 0, 3, &[(REFERENCE, DERIVED, -0x20, CATCH)])],
            1,
        );
        p.middle_catch_enters_its_try();
        p.acts.insert(CATCH, ("catch", Some((0, 0)), 0));
        p.throw(OBJECT, THROW_DERIVED);
        assert_eq!(p.log, ["~local ebp=inner uncaught=1", "catch ebp=middle uncaught=0", "deep catch ebp=middle uncaught=0"], "{dll}");
        assert_eq!(p.on_at(), Some((ON + 0x20, 1)), "{dll}");
    }
}

#[test]
fn a_rethrow_with_nothing_caught_is_caught_by_nobody() {
    let mut p = Program::new(UCRT);
    p.middle(&[(HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
    p.throw(0, 0);
    assert_eq!((p.log.as_slice(), p.on_at(), p.exit), ([].as_slice(), None, Some(CXX_EXCEPTION)));
}

/// catch (Derived&) { try { throw 42; } catch (int) {} }
#[test]
fn a_try_inside_a_catch_block_catches_there_and_the_outer_object_lives() {
    let mut p = Program::new(UCRT);
    p.function(
        1,
        &[(-1, 0), (-1, 0), (1, 0), (1, 0)],
        &[(2, 2, 3, &[(0, INT, -0x30, DEEP_CATCH)]), (0, 0, 3, &[(REFERENCE, DERIVED, -0x20, CATCH)])],
        1,
    );
    p.middle_catch_enters_its_try();
    p.throw(OBJECT, THROW_DERIVED);
    assert_eq!(p.log, ["~local ebp=inner uncaught=1", "catch ebp=middle uncaught=0", "deep catch ebp=middle uncaught=0"]);
    assert_eq!(p.on_at(), Some((ON + 0x20, 1)), "after the inner catch, in the outer one");
    assert_eq!(p.read_u32(MIDDLE + 12 - 0x30), Some(42));
}

impl Program {
    /// The catch block, entered at state 1, is in its own try (2) where it
    /// throws: `inner`'s frame does that for it, as a call from there.
    fn middle_catch_enters_its_try(&mut self) {
        self.acts.insert(CATCH, ("catch", Some((INT_OBJECT, THROW_INT)), 0));
        let at = funcinfo(1) + 0x200;
        // (The state a compiler would write first: here the try's range
        // takes in the state the block begins with.)
        self.words(at, &[1, 2]);
    }
}

#[test]
fn a_noexcept_function_ends_the_program_before_anything_is_unwound() {
    for (dll, code) in [(UCRT, 0xC000_0409), (MSVCRT, 3)] {
        for handler in [false, true] {
            let mut p = Program::new(dll);
            p.middle(&[(0, INT, 0, CATCH)], FI_EHS | FI_NOEXCEPT);
            if handler {
                p.set_terminate();
            }
            p.throw(OBJECT, THROW_DERIVED);
            assert_eq!(p.exit, Some(code), "{dll}");
            assert_eq!(p.log, if handler { vec!["terminate uncaught=0"] } else { vec![] }, "{dll}");
        }
        // What its catch takes does not leave it.
        let mut p = Program::new(dll);
        p.middle(&[(0, INT, -0x20, CATCH)], FI_EHS | FI_NOEXCEPT);
        p.throw(INT_OBJECT, THROW_INT);
        assert_eq!((p.exit, p.on_at()), (None, Some((ON, 1))), "{dll}");
        // A structured exception goes on past it.
        let mut p = Program::new(dll);
        p.middle(&[(0, INT, 0, CATCH)], FI_EHS | FI_NOEXCEPT);
        p.function(2, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(0, DOTDOT, 0, OUTER_CATCH)])], 0);
        p.raise(0xC000_0005, &[1, 8]);
        assert_eq!((p.exit, p.on_at()), (None, Some((ON + 0x10, 2))), "{dll}");
    }
}

#[test]
fn an_exception_out_of_a_destructor_of_an_unwind_terminates() {
    for (dll, code, uncaught) in [(UCRT, 0xC000_0409, 1), (MSVCRT, 3, 0)] {
        let mut p = Program::new(dll);
        p.middle(&[(0, INT, 0, CATCH), (HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
        p.acts.insert(LOCAL, ("~bad", Some((INT_OBJECT, THROW_INT)), 0));
        p.set_terminate();
        p.throw(OBJECT, THROW_DERIVED);
        assert_eq!(p.log, ["~bad ebp=inner uncaught=1".to_string(), format!("terminate uncaught={uncaught}")], "{dll}");
        assert_eq!(p.exit, Some(code), "{dll}");
    }
}

#[test]
fn an_exception_out_of_the_copy_constructor_of_a_catch_ends_the_program() {
    for (dll, code) in [(UCRT, 0xC000_0409), (MSVCRT, 3)] {
        let mut p = Program::new(dll);
        p.middle(&[(0, DERIVED, -0x20, CATCH), (HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
        p.acts.insert(COPY, ("copy", Some((INT_OBJECT, THROW_INT)), 0));
        p.set_terminate();
        p.throw(OBJECT, THROW_DERIVED);
        let names: Vec<&str> = p.log.iter().map(|line| line.split(' ').next().unwrap()).collect();
        // (ucrtbase.dll does not ask the handler.)
        assert_eq!(names, if dll == UCRT { vec!["copy"] } else { vec!["copy", "terminate"] });
        assert_eq!(p.exit, Some(code), "{dll}");
    }
}

#[test]
fn a_structured_exception_is_caught_by_ellipsis_of_eha_code_alone() {
    let run = |catches, flags| {
        let mut p = Program::new(UCRT);
        p.middle(catches, flags);
        p.raise(0xC000_0005, &[1, 8]);
        p.on_at()
    };
    assert_eq!(run(&[(0, DOTDOT, 0, CATCH)], 0), Some((ON, 1)));
    assert_eq!(run(&[(0, DOTDOT, 0, CATCH)], FI_EHS), None);
    assert_eq!(run(&[(HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 0), None);
    assert_eq!(run(&[(0, INT, 0, CATCH)], 0), None);
}

/// ... and what it unwinds of /EHs code runs no destructor (`sehthrough`).
#[test]
fn a_structured_exception_runs_the_destructors_of_eha_code_alone() {
    for (flags, log) in [(FI_EHS, vec!["catch ebp=middle uncaught=0"]), (0, vec!["~local ebp=inner uncaught=1", "catch ebp=middle uncaught=0"])] {
        let mut p = Program::new(UCRT);
        p.function(0, &[(-1, LOCAL)], &[], flags);
        p.middle(&[(0, DOTDOT, 0, CATCH)], 0);
        p.raise(0xC000_0005, &[1, 8]);
        assert_eq!((p.log.clone(), p.on_at()), (log.iter().map(|s| s.to_string()).collect(), Some((ON, 1))), "{flags}");
    }
}

/// Another thread's catch block is not this one's: its `throw;` finds
/// nothing, and its exceptions are not counted here.
#[test]
fn each_thread_has_its_own_exceptions() {
    let mut p = Program::new(UCRT);
    let thrown = Thrown { object: OBJECT.into(), info: THROW_DERIVED.into(), base: 0 };
    let thread = p.current_thread() + 1;
    let active = Active { thread, id: 1, frame: MIDDLE, high: 0, catch_high: 1, record: 0, thrown, left: false };
    p.ctx.shared.borrow_mut().ext.get_mut::<CrtProcessState>().cxx32.catches.push(active);
    p.middle(&[(HT_STD_DOTDOT, DOTDOT, 0, CATCH)], 1);
    p.throw(0, 0);
    assert_eq!((p.on_at(), p.exit), (None, Some(CXX_EXCEPTION)));
}

#[test]
fn the_runtimes_export_the_handlers_each_width_has() {
    let ctx = ApiContext::default();
    let count = |wide: bool, dll: &str, name: &str| {
        let import = ImportName::ByName(name.into());
        if wide { SystemCalls::arg_count64(&ctx, dll, &import) } else { SystemCalls::arg_count(&ctx, dll, &import) }
    };
    for dll in [UCRT, "api-ms-win-crt-private-l1-1-0.dll", MSVCRT] {
        for name in ["__CxxFrameHandler", "__CxxFrameHandler2", "__CxxFrameHandler3"] {
            assert_eq!((count(false, dll, name), count(true, dll, name)), (Some(4), Some(4)), "{dll}!{name}");
        }
        for name in ["_except_handler3", "_except_handler4_common"] {
            assert!(count(false, dll, name).is_some(), "{dll}!{name}");
            assert_eq!(count(true, dll, name), None, "{dll}!{name} is 32-bit alone");
        }
        for name in ["__CxxFrameHandler4", "__C_specific_handler"] {
            assert_eq!((count(false, dll, name), count(true, dll, name)), (None, Some(4)), "{dll}!{name}");
        }
        assert_eq!((count(false, dll, "__uncaught_exception"), count(true, dll, "__uncaught_exception")), (Some(0), Some(0)), "{dll}");
    }
    assert_eq!(count(false, UCRT, "__uncaught_exceptions"), Some(0));
    assert_eq!(count(true, UCRT, "__uncaught_exceptions"), Some(0));
    assert_eq!(count(false, MSVCRT, "__uncaught_exceptions"), None, "the UCRT's alone");
}
