//! Tests of C++ exceptions of a 64-bit program on the system's MSVCRT
//! (#2030): a program whose functions name `__CxxFrameHandler3` as their
//! language handler throws through `_CxxThrowException`, both reached by
//! their MSVCRT names (`msvcrt64::call`), and catches by type, by `...`,
//! rethrows, runs destructors while unwinding and tries inside a catch.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use crate::kernel::{context64, layout::SENTINEL_BASE, memory::FullRegisters};
use crate::win32::seh64::*;
use crate::win32::seh64::test_support::*;
use crate::win32::{msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

// The same with `__CxxFrameHandler4` (#2551).
mod handler4;

/// The program's `jmp [__imp___CxxFrameHandler3]`: its functions' language handler.
const FH3: u64 = BASE + 0x8000;
/// And its `jmp [__imp___CxxFrameHandler4]`.
const FH4: u64 = BASE + 0x8010;
const THUNKS: u32 = 0x7F00_0000;
/// The thrown objects.
const OBJECT: u64 = 0x50_0000;
const INT_OBJECT: u64 = 0x50_1000;
/// `inner`'s frame (it threw), `middle`'s and `outer`'s above it.
const SP_INNER: u64 = 0x80_0000;
const SP_MIDDLE: u64 = SP_INNER + 0x30;
const SP_OUTER: u64 = SP_MIDDLE + 0x30;

/// What a function of the program does when called.
#[derive(Clone, Copy)]
enum Act {
    /// A destructor: noted, with what `__uncaught_exception` says in it.
    Note(&'static str),
    /// A copy constructor: noted with (this, source).
    Copy(&'static str),
    /// A catch funclet: noted with the frame given it; if `throws`
    /// (object, ThrowInfo, RVA), it calls `_CxxThrowException` from that
    /// address in it (0, 0: `throw;`). Returns where to go on (an RVA).
    Catch { name: &'static str, continuation: u32, throws: Option<(u64, u64, u32)> },
    /// The same of code for `__CxxFrameHandler4`: noted with what
    /// `__current_exception` is in it too, it returns `answer`.
    Catch4 { name: &'static str, answer: u64, throws: Option<(u64, u64, u32)> },
}

/// A 64-bit program's stack as the CPU runner keeps it for calls into
/// guest code (each call a level, the callee entered with the sentinel as
/// its return address, a resume applied in the level its stack pointer is
/// in), its functions doing what `acts` says.
#[derive(Default)]
struct Program {
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: FullRegisters,
    resumed: Option<FullRegisters>,
    levels: Vec<u64>,
    acts: std::collections::BTreeMap<u64, Act>,
    log: Vec<String>,
    /// Each catch funclet's own frame.
    funclet_frames: Vec<u64>,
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
        8
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.regs = registers.clone();
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
    fn stopping(&self) -> bool {
        self.exit.is_some()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let saved = self.regs.clone();
        let level = self.regs.gpr[4] as u32;
        self.levels.push(u64::from(level));
        let entry = (level - 0x200) & !0xF;
        self.write_u64(entry, SENTINEL_BASE as u64).unwrap();
        self.regs.gpr[4] = entry as u64;
        let ctx = SHARED_TEST_CTX.with(|c| c.borrow().clone().unwrap());
        let result = if func == FH3 {
            msvcrt64::call(&ctx, self, "__CxxFrameHandler3", args).and_then(|o| o.wide).unwrap_or(1)
        } else if func == FH4 {
            let outcome = msvcrt64::call(&ctx, self, "__CxxFrameHandler4", args).unwrap();
            self.exit = self.exit.or(outcome.exit_code);
            outcome.wide.unwrap()
        } else if (u64::from(THUNKS)..u64::from(THUNKS) + 0x1000).contains(&func) {
            let name = ctx.shared.borrow().dynamic_imports[((func - u64::from(THUNKS)) / u64::from(crate::kernel::iat::THUNK_STRIDE)) as usize].1.clone();
            call(&ctx, self, &name, args).and_then(|o| o.wide).unwrap_or(0)
        } else {
            match self.acts.get(&func).copied() {
                Some(Act::Note(name)) => {
                    let uncaught = msvcrt64::call(&ctx, self, "__uncaught_exception", &[]).unwrap().wide.unwrap();
                    self.log.push(format!("{name} uncaught={uncaught}"));
                    0
                }
                Some(Act::Copy(name)) => {
                    self.log.push(format!("{name} {:#x} <- {:#x}", args[0], args[1]));
                    args[0]
                }
                Some(act @ (Act::Catch { name, throws, .. } | Act::Catch4 { name, throws, .. })) => {
                    let answer = match act {
                        Act::Catch { continuation, .. } => BASE + u64::from(continuation),
                        Act::Catch4 { answer, .. } => answer,
                        _ => unreachable!(),
                    };
                    let current = if let Act::Catch4 { .. } = act { handler4::current(&ctx, self) } else { String::new() };
                    // (A destructor and a terminate handler have none.)
                    let function = args.get(1).copied().unwrap_or(0);
                    self.log.push(format!("{name} frame={function:#x}{current}"));
                    // Its prolog: `sub rsp, 0x28`, the function's frame (RDX)
                    // kept in its home slot, at its frame + 0x38.
                    let frame = entry - 0x28;
                    self.funclet_frames.push(frame as u64);
                    self.write_u64(frame + 0x38, function).unwrap();
                    if let Some((object, info, at)) = throws {
                        self.write_u64(frame - 8, BASE + u64::from(at)).unwrap();
                        self.regs.gpr[4] = (frame - 8) as u64;
                        let outcome = msvcrt64::call(&ctx, self, "_CxxThrowException", &[object, info]).unwrap();
                        self.exit = self.exit.or(outcome.exit_code);
                    }
                    answer
                }
                None => {
                    self.log.push(format!("call {func:#x}"));
                    0
                }
            }
        };
        self.levels.pop();
        self.regs = saved;
        // A resume into this call's own frames: it goes on there.
        if let Some(resumed) = self.resumed.clone().filter(|r| r.gpr[4] < u64::from(level)) {
            self.resumed = None;
            self.log.push(format!("on at {:#x} sp {:#x}", resumed.rip - BASE, resumed.gpr[4]));
            return Some(result);
        }
        if self.resumed.is_some() || self.exit.is_some() {
            return None;
        }
        Some(result)
    }
}

impl Program {
    fn w32(&mut self, rva: u32, value: u32) {
        self.write_u32(BASE as u32 + rva, value).unwrap();
    }
}

/// A catch handler: (adjectives, TypeDescriptor RVA or 0, the variable's
/// offset in the frame or 0, the funclet's RVA). The funclet keeps the
/// function's frame at its own + 0x38.
type Catch = (u32, u32, u32, u32);
const REFERENCE: u32 = 8;

/// A FuncInfo (magic 0x19930522) at `at`: its unwind map (parent state,
/// destructor RVA), try blocks (low, high, catch high, catches, innermost
/// first) and IP-to-state map, laid out after it.
fn func_info(p: &mut Program, at: u32, unwind: &[(i32, u32)], tries: &[(i32, i32, i32, &[Catch])], ip: &[(u32, i32)]) {
    let (map, try_map, ips) = (at + 0x40, at + 0x100, at + 0x400);
    for (i, value) in [0x1993_0522, unwind.len() as u32, map, tries.len() as u32, try_map, ip.len() as u32, ips, 0, 0, 0].into_iter().enumerate() {
        p.w32(at + 4 * i as u32, value);
    }
    for (i, &(to, action)) in unwind.iter().enumerate() {
        p.w32(map + 8 * i as u32, to as u32);
        p.w32(map + 8 * i as u32 + 4, action);
    }
    for (i, &(low, high, catch_high, catches)) in tries.iter().enumerate() {
        let (entry, handlers) = (try_map + 20 * i as u32, at + 0x200 + 0x80 * i as u32);
        for (k, value) in [low as u32, high as u32, catch_high as u32, catches.len() as u32, handlers].into_iter().enumerate() {
            p.w32(entry + 4 * k as u32, value);
        }
        for (j, &(adjectives, type_rva, variable, funclet)) in catches.iter().enumerate() {
            for (k, value) in [adjectives, type_rva, variable, funclet, 0x38].into_iter().enumerate() {
                p.w32(handlers + 20 * j as u32 + 4 * k as u32, value);
            }
        }
    }
    for (i, &(rva, state)) in ip.iter().enumerate() {
        p.w32(ips + 8 * i as u32, rva);
        p.w32(ips + 8 * i as u32 + 4, state as u32);
    }
}

const BASE_TYPE: u32 = 0x9140;
const INT_TYPE: u32 = 0x9300;
const DERIVED_THROW: u64 = BASE + 0x9000;
const INT_THROW: u64 = BASE + 0x9200;

/// An x64 image at BASE whose functions ((begin, end, FuncInfo RVA)) each
/// have `sub rsp, 0x28` as their prolog and `__CxxFrameHandler3` as their
/// handler; with the ThrowInfos of `Derived` (a `Base` at offset 8, copied
/// by constructors, destroyed by `~Derived`) and of `int`.
fn image(p: &mut Program, functions: &[(u32, u32, u32)]) {
    let base = BASE as u32;
    p.write_bytes(base, b"MZ").unwrap();
    p.write_u32(base + 0x3C, 0x80).unwrap();
    p.write_bytes(base + 0x80, b"PE\0\0").unwrap();
    p.write_bytes(base + 0x84, &0x8664u16.to_le_bytes()).unwrap();
    let opt = base + 0x80 + 24;
    p.write_bytes(opt, &0x020Bu16.to_le_bytes()).unwrap();
    p.write_u64(opt + 24, BASE).unwrap();
    p.write_u32(opt + 56, 0x1_0000).unwrap();
    p.write_u32(opt + 108, 16).unwrap();
    p.write_u32(opt + 112 + 3 * 8, 0x5000).unwrap();
    p.write_u32(opt + 112 + 3 * 8 + 4, functions.len() as u32 * 12).unwrap();
    for (i, &(begin, end, info)) in functions.iter().enumerate() {
        let unwind = 0x6000 + i as u32 * 0x20;
        for (k, value) in [begin, end, unwind].into_iter().enumerate() {
            p.w32(0x5000 + i as u32 * 12 + 4 * k as u32, value);
        }
        // Version 1, UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER, a 4-byte
        // prolog, UWOP_ALLOC_SMALL 0x28; the handler, its data (FuncInfo).
        p.write_bytes(base + unwind, &[1 | (3 << 3), 4, 1, 0, 4, 0x42, 0, 0]).unwrap();
        p.w32(unwind + 8, (FH3 - BASE) as u32);
        p.w32(unwind + 12, info);
    }
    for (rva, name) in [(0x9100u32, &b".?AVDerived@@"[..]), (BASE_TYPE, b".?AVBase@@"), (INT_TYPE, b".H")] {
        p.write_bytes(base + rva + 16, name).unwrap();
    }
    // ThrowInfo: attributes, destructor, forward compatibility, catchable types.
    for (rva, values) in [
        (0x9000u32, &[0, 0x8800, 0, 0x9010][..]),
        (0x9010, &[2, 0x9020, 0x9040]),
        // CatchableType: properties, type, mdisp, pdisp, vdisp, size, copy constructor.
        (0x9020, &[0, 0x9100, 0, u32::MAX, 0, 0x18, 0x8A00]),
        (0x9040, &[0, BASE_TYPE, 8, u32::MAX, 0, 0x10, 0x8A40]),
        (0x9200, &[0, 0, 0, 0x9210]),
        (0x9210, &[1, 0x9220]),
        (0x9220, &[1, INT_TYPE, 0, u32::MAX, 0, 4, 0]),
    ] {
        for (k, &value) in values.iter().enumerate() {
            p.w32(rva + 4 * k as u32, value);
        }
    }
    p.acts.insert(BASE + 0x8800, Act::Note("~Derived"));
    p.acts.insert(BASE + 0x8A00, Act::Copy("Derived(const Derived&)"));
    p.acts.insert(BASE + 0x8A40, Act::Copy("Base(const Base&)"));
    p.write_u64(INT_OBJECT as u32, 42).unwrap();
}

/// `inner` (0x2000) has a local with a destructor (`~local`, 0x8900) in
/// state 0 around its call at 0x2010; `middle` (0x1000) called it from
/// its try (state 0) at 0x1010, `outer` (0x3000) called `middle` from its
/// try at 0x3010. `inner` is in `_CxxThrowException`, called at 0x2010.
fn program(p: &mut Program, functions: &[(u32, u32, u32)]) -> ApiContext {
    let mut all = vec![(0x2000, 0x2100, 0xA000)];
    all.extend_from_slice(functions);
    // (An image's function table is sorted.)
    all.sort();
    image(p, &all);
    func_info(p, 0xA000, &[(-1, 0x8900)], &[], &[(0x2000, -1), (0x2010, 0), (0x2020, -1)]);
    p.acts.insert(BASE + 0x8900, Act::Note("~local"));
    p.write_u64(SP_INNER as u32 + 0x28, BASE + 0x1015).unwrap();
    p.write_u64(SP_MIDDLE as u32 + 0x28, BASE + 0x3015).unwrap();
    p.write_u64(SP_OUTER as u32 + 0x28, 0).unwrap();
    p.write_u64(SP_INNER as u32 - 8, BASE + 0x2015).unwrap();
    p.regs.gpr[4] = SP_INNER - 8;
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    ctx.builtin = Rc::new(HashMap::from([("__dynamic_base".to_string(), THUNKS)]));
    ctx
}

/// `middle`'s FuncInfo (at 0xA800): one try (state 0, its catch state 1)
/// with `catches`, the program's functions with it.
fn middle_with(p: &mut Program, catches: &[Catch]) -> Vec<(u32, u32, u32)> {
    func_info(
        p,
        0xA800,
        &[(-1, 0), (-1, 0)],
        &[(0, 0, 1, catches)],
        &[(0x1000, -1), (0x1010, 0), (0x1020, -1), (0x1100, 1), (0x1200, -1)],
    );
    vec![(0x1000, 0x1100, 0xA800), (0x1100, 0x1180, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000)]
}

/// `outer` with no try block.
fn plain_outer(p: &mut Program) {
    func_info(p, 0xB000, &[], &[], &[]);
}

/// Throw `object` (ThrowInfo `info`) from `inner`.
fn throw(p: &mut Program, ctx: &ApiContext, object: u64, info: u64) -> Option<u32> {
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = msvcrt64::call(ctx, p, "_CxxThrowException", &[object, info]).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    outcome.exit_code.or(p.exit)
}

fn settled(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    shared.seh.cxx.catches.is_empty() && shared.seh.cxx.unwinding.is_empty() && shared.seh.boundaries.is_empty() && shared.seh.collided.is_empty()
}

#[test]
fn a_throw_is_caught_by_a_base_class_the_frames_between_destroyed_and_the_object_after_the_catch() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(0, BASE_TYPE, 0x20, 0x1100)]);
    plain_outer(&mut p);
    let ctx = program(&mut p, &functions);
    p.acts.insert(BASE + 0x1100, Act::Catch { name: "catch (Base)", continuation: 0x1030, throws: None });
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    // The variable first (a copy of the object's Base, 8 into it), then the
    // unwind (`inner`'s local, the exception not caught yet), the catch,
    // and the object dies when it is done.
    let variable = SP_MIDDLE + 0x20;
    assert_eq!(
        p.log,
        vec![
            format!("Base(const Base&) {variable:#x} <- {:#x}", OBJECT + 8),
            "~local uncaught=1".to_string(),
            format!("catch (Base) frame={SP_MIDDLE:#x}"),
            "~Derived uncaught=0".to_string(),
        ]
    );
    let resumed = p.resumed.expect("on after the catch");
    assert_eq!((resumed.rip, resumed.gpr[4]), (BASE + 0x1030, SP_MIDDLE), "at the catch's continuation, in `middle`'s frame");
    assert!(settled(&ctx));
}

#[test]
fn a_catch_of_another_type_is_passed_over_and_a_simple_type_is_copied() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(REFERENCE, BASE_TYPE, 0x20, 0x1100), (0, INT_TYPE, 0x10, 0x1180)]);
    plain_outer(&mut p);
    let ctx = program(&mut p, &functions);
    p.acts.insert(BASE + 0x1100, Act::Catch { name: "catch (Base&)", continuation: 0x1030, throws: None });
    p.acts.insert(BASE + 0x1180, Act::Catch { name: "catch (int)", continuation: 0x1040, throws: None });
    assert_eq!(throw(&mut p, &ctx, INT_OBJECT, INT_THROW), None);
    assert_eq!(p.log, vec!["~local uncaught=1".to_string(), format!("catch (int) frame={SP_MIDDLE:#x}")]);
    assert_eq!(p.read_u32(SP_MIDDLE as u32 + 0x10), Some(42), "the int copied into the variable");
    assert_eq!(p.read_u64(SP_MIDDLE as u32 + 0x20), Some(0), "the Base& left alone");
    assert_eq!(p.resumed.map(|r| r.rip), Some(BASE + 0x1040));
    assert!(settled(&ctx));
}

#[test]
fn a_catch_all_takes_any_cxx_exception() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(0, INT_TYPE, 0x10, 0x1100), (0, 0, 0, 0x1180)]);
    plain_outer(&mut p);
    let ctx = program(&mut p, &functions);
    p.acts.insert(BASE + 0x1100, Act::Catch { name: "catch (int)", continuation: 0x1030, throws: None });
    p.acts.insert(BASE + 0x1180, Act::Catch { name: "catch (...)", continuation: 0x1040, throws: None });
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    assert_eq!(
        p.log,
        vec!["~local uncaught=1".to_string(), format!("catch (...) frame={SP_MIDDLE:#x}"), "~Derived uncaught=0".to_string()]
    );
    assert_eq!(p.resumed.map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x1040, SP_MIDDLE)));
    assert!(settled(&ctx));
}

#[test]
fn a_rethrow_from_a_catch_all_is_caught_further_out_and_its_object_dies_once() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(0, 0, 0, 0x1180)]);
    // `outer`: a try (state 0, catch state 1) catching Base&, its funclet at 0x3100.
    func_info(&mut p, 0xB000, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(REFERENCE, BASE_TYPE, 0x20, 0x3100)])], &[
        (0x3000, -1),
        (0x3010, 0),
        (0x3020, -1),
        (0x3100, 1),
        (0x3180, -1),
    ]);
    let mut functions = functions;
    functions.push((0x3100, 0x3180, 0xB000));
    let ctx = program(&mut p, &functions);
    p.acts.insert(BASE + 0x1180, Act::Catch { name: "middle: catch (...)", continuation: 0x1040, throws: Some((0, 0, 0x1190)) });
    p.acts.insert(BASE + 0x3100, Act::Catch { name: "outer: catch (Base&)", continuation: 0x3030, throws: None });
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    assert_eq!(
        p.log,
        vec![
            "~local uncaught=1".to_string(),
            format!("middle: catch (...) frame={SP_MIDDLE:#x}"),
            // `middle`'s own try does not take what its catch threw.
            format!("outer: catch (Base&) frame={SP_OUTER:#x}"),
            "~Derived uncaught=0".to_string(),
        ]
    );
    assert_eq!(p.read_u64(SP_OUTER as u32 + 0x20), Some(OBJECT + 8), "the reference: the object's Base");
    assert_eq!(p.resumed.map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x3030, SP_OUTER)));
    assert!(settled(&ctx));
}

#[test]
fn a_try_inside_a_catch_block_catches_there_and_the_catch_goes_on() {
    let mut p = Program::default();
    // `middle`: state 0 its try, 1 its catch (0x1100), 2 a try inside that
    // catch (0x1110..0x1120), 3 that try's catch (0x1180).
    func_info(
        &mut p,
        0xA800,
        &[(-1, 0), (-1, 0), (1, 0), (1, 0)],
        &[(2, 2, 3, &[(0, INT_TYPE, 0x10, 0x1180)]), (0, 0, 3, &[(REFERENCE, BASE_TYPE, 0x20, 0x1100)])],
        &[(0x1000, -1), (0x1010, 0), (0x1020, -1), (0x1100, 1), (0x1110, 2), (0x1120, 1), (0x1180, 3), (0x1200, -1)],
    );
    plain_outer(&mut p);
    let ctx = program(&mut p, &[(0x1000, 0x1100, 0xA800), (0x1100, 0x1180, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000)]);
    p.acts.insert(BASE + 0x1100, Act::Catch { name: "catch (Base&)", continuation: 0x1040, throws: Some((INT_OBJECT, INT_THROW, 0x1115)) });
    p.acts.insert(BASE + 0x1180, Act::Catch { name: "catch (int)", continuation: 0x1130, throws: None });
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    let outer_catch = p.funclet_frames[0];
    assert_eq!(
        p.log,
        vec![
            "~local uncaught=1".to_string(),
            format!("catch (Base&) frame={SP_MIDDLE:#x}"),
            // Its funclet gets the function's frame, not the outer funclet's.
            format!("catch (int) frame={SP_MIDDLE:#x}"),
            // On in the outer catch block, in its frame; it ends, and so
            // does the object it caught.
            format!("on at 0x1130 sp {outer_catch:#x}"),
            "~Derived uncaught=0".to_string(),
        ]
    );
    assert_eq!(p.read_u32(SP_MIDDLE as u32 + 0x10), Some(42));
    assert_eq!(p.read_u64(SP_MIDDLE as u32 + 0x20), Some(OBJECT + 8));
    assert_eq!(p.resumed.map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x1040, SP_MIDDLE)));
    assert!(settled(&ctx));
}

#[test]
fn a_throw_no_catch_takes_ends_the_process_after_its_destructors_run() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(0, INT_TYPE, 0x10, 0x1100)]);
    plain_outer(&mut p);
    let ctx = program(&mut p, &functions);
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), Some(0xE06D_7363));
    // The unwind before the process ends (as the thread start's handler's)
    // runs `inner`'s destructor.
    assert_eq!(p.log.len(), 1);
    assert!(p.log[0].starts_with("~local"), "{:?}", p.log);
}

/// The C++ exception records left below the stack: (flags, the four
/// parameters), deepest first.
fn cxx_records(p: &mut Program) -> Vec<(u32, Vec<u64>)> {
    let mut found = Vec::new();
    for va in (0x70_0000u32..SP_INNER as u32).step_by(16) {
        if p.read_u32(va) == Some(0xE06D_7363) && p.read_u32(va + 0x18) == Some(4) {
            let params = (0..4).map(|i| p.read_u64(va + 0x20 + i * 8).unwrap()).collect();
            found.push((p.read_u32(va + 4).unwrap(), params));
        }
    }
    found
}

#[test]
fn the_records_of_a_throw_and_a_rethrow_are_windows() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[(0, 0, 0, 0x1180)]);
    func_info(&mut p, 0xB000, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(0, 0, 0, 0x3100)])], &[(0x3010, 0), (0x3020, -1), (0x3100, 1)]);
    let mut functions = functions;
    functions.push((0x3100, 0x3180, 0xB000));
    let ctx = program(&mut p, &functions);
    p.acts.insert(BASE + 0x1180, Act::Catch { name: "middle", continuation: 0x1040, throws: Some((0, 0, 0x1190)) });
    p.acts.insert(BASE + 0x3100, Act::Catch { name: "outer", continuation: 0x3030, throws: None });
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    // Noncontinuable, raised (EXCEPTION_SOFTWARE_ORIGINATE): the magic,
    // the object, its ThrowInfo and that one's image base; a rethrow's
    // object and ThrowInfo 0.
    let flags = EH_NONCONTINUABLE | EH_SOFTWARE_ORIGINATE;
    assert_eq!(
        cxx_records(&mut p),
        vec![(flags, vec![0x1993_0520, 0, 0, 0]), (flags, vec![0x1993_0520, OBJECT, DERIVED_THROW, BASE])]
    );
    assert_eq!(p.log.last().map(String::as_str), Some("~Derived uncaught=0"));
    assert!(settled(&ctx));
}

#[test]
fn is_exception_typeof_and_destruct_exception_object_read_the_thrown_types() {
    let mut p = Program::default();
    let functions = middle_with(&mut p, &[]);
    plain_outer(&mut p);
    let ctx = program(&mut p, &functions);
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let record = 0x60_0000u32;
    let bytes = context64::record(0xE06D_7363, 1, 0, &[0x1993_0520, OBJECT, DERIVED_THROW, BASE]);
    p.write_bytes(record, &bytes).unwrap();
    let pointers = 0x60_1000u32;
    p.write_u64(pointers, u64::from(record)).unwrap();
    let typeof_ = |p: &mut Program, rva: u32| {
        msvcrt64::call(&ctx, p, cxx_frame::IS_EXCEPTION_TYPEOF, &[BASE + u64::from(rva), u64::from(pointers)]).unwrap().wide
    };
    assert_eq!(typeof_(&mut p, BASE_TYPE), Some(1), "a Derived is a Base");
    assert_eq!(typeof_(&mut p, INT_TYPE), Some(0));
    // Another module's type_info of the same name is the same type.
    p.write_bytes(0x61_0010, b".?AVBase@@").unwrap();
    assert_eq!(msvcrt64::call(&ctx, &mut p, cxx_frame::IS_EXCEPTION_TYPEOF, &[0x61_0000, u64::from(pointers)]).unwrap().wide, Some(1));
    msvcrt64::call(&ctx, &mut p, "__DestructExceptionObject", &[u64::from(record)]).unwrap();
    assert_eq!(p.log, vec!["~Derived uncaught=0".to_string()]);
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
}

#[test]
fn msvcrts_cxx_names_are_its_x64_exports() {
    let exports = include_str!("../../../../../scripts/api-inventory/exports/x64/msvcrt.dll.txt");
    let names: Vec<&str> = exports.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().nth(1)).collect();
    for name in [
        "_CxxThrowException",
        "__CxxFrameHandler",
        "__CxxFrameHandler2",
        "__CxxFrameHandler3",
        "__CxxFrameHandler4",
        "__uncaught_exception",
        "__DestructExceptionObject",
        cxx_frame::IS_EXCEPTION_TYPEOF,
        "??1type_info@@UEAA@XZ",
        "?terminate@@YAXXZ",
    ] {
        assert!(names.contains(&name), "{name} is not x64 MSVCRT's");
        assert!(msvcrt64::arg_count(name).is_some(), "{name} is not served");
    }
}
