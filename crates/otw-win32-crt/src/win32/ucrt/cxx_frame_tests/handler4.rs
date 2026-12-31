//! `__CxxFrameHandler4` (#2551) on the program of the tests beside it:
//! its functions, or some of them, compiled as Visual Studio 2019 and
//! later do. What C++ asks of a throw, a catch, a rethrow and `noexcept`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// How an exception leaves a catch block (#2585).
mod leaving;

/// What `std::current_exception` would find: the exception's code and object.
pub(super) fn current(ctx: &ApiContext, p: &mut Program) -> String {
    let mut word = |name: &str| {
        let at = msvcrt64::call(ctx, p, name, &[]).unwrap().wide.unwrap();
        p.read_u64_at(at).unwrap()
    };
    let (record, context) = (word("__current_exception"), word("__current_exception_context"));
    if record == 0 {
        return " no exception".into();
    }
    assert_ne!(context, 0);
    format!(" current={:x} {:#x}", p.read_u32_at(record).unwrap(), p.read_u64_at(record + 0x28).unwrap())
}

/// An unwind map's entry: the parent state and what to do.
#[derive(Clone, Copy)]
enum Do {
    Nothing,
    /// (destructor, offset in the frame)
    Object(u32, u32),
    Pointed(u32, u32),
    Funclet(u32),
}

/// A handler: (adjectives, TypeDescriptor RVA or 0, the variable's offset
/// or 0, the funclet's RVA, where to go on, from the function's start).
type Catch4 = (u32, u32, u32, u32, &'static [u32]);
type Try4 = (u32, u32, u32, &'static [Catch4]);

/// What a FuncInfo4 says besides its maps.
#[derive(Clone, Copy, Default)]
struct Kind {
    /// A catch funclet (its frame keeps the function's at + 0x38).
    catch: bool,
    noexcept: bool,
}

fn number(out: &mut Vec<u8>, value: u32) {
    let size = if value < 1 << 7 { 1 } else if value < 1 << 14 { 2 } else { 3 };
    let coded = value << size | ((1 << (size - 1)) - 1);
    out.extend_from_slice(&coded.to_le_bytes()[..size as usize]);
}

/// The FuncInfo4 at `at`, its maps laid out after it, and the function at
/// `begin` made one of `__CxxFrameHandler4`'s. The states of `ip` are at
/// distances from `begin`.
fn func_info4(p: &mut Program, begin: u32, at: u32, kind: Kind, unwind: &[(i32, Do)], tries: &[Try4], ip: &[(u32, i32)]) {
    let (map, try_map, ips) = (at + 0x40, at + 0x100, at + 0x400);
    let base = BASE as u32;
    let mut info = vec![u8::from(kind.catch) | 0x28 | if tries.is_empty() { 0 } else { 0x10 } | if kind.noexcept { 0x40 } else { 0 }];
    info.extend_from_slice(&map.to_le_bytes());
    if !tries.is_empty() {
        info.extend_from_slice(&try_map.to_le_bytes());
    }
    info.extend_from_slice(&ips.to_le_bytes());
    if kind.catch {
        number(&mut info, 0x38);
    }
    p.write_bytes(base + at, &info).unwrap();

    let mut bytes = Vec::new();
    number(&mut bytes, unwind.len() as u32);
    let mut starts = Vec::new();
    for &(parent, action) in unwind {
        let start = bytes.len() as u32;
        let back = if parent < 0 { start } else { start - starts[parent as usize] };
        starts.push(start);
        let (what, rva, offset) = match action {
            Do::Nothing => (0, None, None),
            Do::Object(rva, offset) => (1, Some(rva), Some(offset)),
            Do::Pointed(rva, offset) => (2, Some(rva), Some(offset)),
            Do::Funclet(rva) => (3, Some(rva), None),
        };
        number(&mut bytes, back << 2 | what);
        bytes.extend(rva.iter().flat_map(|rva| rva.to_le_bytes()));
        if let Some(offset) = offset {
            number(&mut bytes, offset);
        }
    }
    p.write_bytes(base + map, &bytes).unwrap();

    let mut bytes = Vec::new();
    number(&mut bytes, tries.len() as u32);
    for (i, &(low, high, catch_high, catches)) in tries.iter().enumerate() {
        let list = at + 0x200 + 0x80 * i as u32;
        for state in [low, high, catch_high] {
            number(&mut bytes, state);
        }
        bytes.extend_from_slice(&list.to_le_bytes());
        let mut handlers = Vec::new();
        number(&mut handlers, catches.len() as u32);
        for &(adjectives, type_rva, variable, funclet, continuations) in catches {
            handlers.push(u8::from(adjectives != 0) | u8::from(type_rva != 0) << 1 | u8::from(variable != 0) << 2 | (continuations.len() as u8) << 4);
            if adjectives != 0 {
                number(&mut handlers, adjectives);
            }
            if type_rva != 0 {
                handlers.extend_from_slice(&type_rva.to_le_bytes());
            }
            if variable != 0 {
                number(&mut handlers, variable);
            }
            handlers.extend_from_slice(&funclet.to_le_bytes());
            for &at in continuations {
                number(&mut handlers, at);
            }
        }
        p.write_bytes(base + list, &handlers).unwrap();
    }
    p.write_bytes(base + try_map, &bytes).unwrap();

    let mut bytes = Vec::new();
    number(&mut bytes, ip.len() as u32);
    let mut last = 0;
    for &(distance, state) in ip {
        number(&mut bytes, distance - last);
        number(&mut bytes, (state + 1) as u32);
        last = distance;
    }
    p.write_bytes(base + ips, &bytes).unwrap();

    // The function's entry in the image's table, its handler and data.
    let entry = (0..64).map(|i| 0x5000 + i * 12).find(|&entry| p.read_u32(base + entry) == Some(begin)).expect("a function there");
    let unwind = p.read_u32(base + entry + 8).unwrap();
    p.w32(unwind + 8, (FH4 - BASE) as u32);
    p.w32(unwind + 12, at);
}

const LOCAL: u32 = 0x8900;
const DOTDOT: u32 = 0x40;

/// `inner`, `middle` and `outer` (`program`) all `__CxxFrameHandler4`'s:
/// `middle` with `catches` round its call, their funclets at 0x1100 and
/// 0x1180 with nothing of their own to unwind.
fn program4(p: &mut Program, kind: Kind, catches: &'static [Catch4]) -> ApiContext {
    let ctx = program(p, &[(0x1000, 0x1100, 0xA800), (0x1100, 0x1180, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000)]);
    func_info4(p, 0x2000, 0xA000, Kind::default(), &[(-1, Do::Object(LOCAL, 0x20))], &[], &[(0x10, 0), (0x20, -1)]);
    let tries: [Try4; 1] = [(0, 0, 1, catches)];
    let tries: &[Try4] = if catches.is_empty() { &[] } else { &tries };
    func_info4(p, 0x1000, 0xA800, kind, &[(-1, Do::Nothing), (-1, Do::Nothing)], tries, &[(0x10, 0), (0x20, -1)]);
    let funclet = Kind { catch: true, ..kind };
    for (begin, at) in [(0x1100, 0xC000), (0x1180, 0xC800)] {
        func_info4(p, begin, at, funclet, &[(-1, Do::Nothing)], &[], &[]);
    }
    func_info4(p, 0x3000, 0xB000, Kind::default(), &[], &[], &[]);
    ctx
}

fn catch4(name: &'static str, answer: u64, throws: Option<(u64, u64, u32)>) -> Act {
    Act::Catch4 { name, answer, throws }
}

#[test]
fn a_throw_is_caught_by_value_and_the_function_goes_on_where_the_catch_says() {
    // (The funclet answers which of its ways out it took.)
    for (answer, on) in [(0, 0x30), (1, 0x48)] {
        let mut p = Program::default();
        let ctx = program4(&mut p, Kind::default(), &[(0, BASE_TYPE, 0x20, 0x1100, &[0x30, 0x48])]);
        p.acts.insert(BASE + 0x1100, catch4("catch (Base)", answer, None));
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        let variable = SP_MIDDLE + 0x20;
        assert_eq!(
            p.log,
            vec![
                format!("Base(const Base&) {variable:#x} <- {:#x}", OBJECT + 8),
                "~local uncaught=1".to_string(),
                format!("catch (Base) frame={SP_MIDDLE:#x} current=e06d7363 {OBJECT:#x}"),
                "~Derived uncaught=0".to_string(),
            ]
        );
        assert_eq!(p.resumed.clone().map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x1000 + on, SP_MIDDLE)));
        assert!(settled(&ctx));
        assert_eq!(current(&ctx, &mut p), " no exception", "the catch is over");
    }
}

#[test]
fn a_funclet_with_more_ways_out_answers_the_address() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind::default(), &[(0, INT_TYPE, 0x10, 0x1100, &[])]);
    p.acts.insert(BASE + 0x1100, catch4("catch (int)", BASE + 0x1060, None));
    assert_eq!(throw(&mut p, &ctx, INT_OBJECT, INT_THROW), None);
    assert_eq!(p.read_u32(SP_MIDDLE as u32 + 0x10), Some(42));
    assert_eq!(p.resumed.map(|r| r.rip), Some(BASE + 0x1060));
}

#[test]
fn a_reference_a_base_class_and_a_catch_all_are_chosen_in_order() {
    const CATCHES: &[Catch4] = &[(REFERENCE, BASE_TYPE, 0x20, 0x1100, &[0x30]), (DOTDOT, 0, 0, 0x1180, &[0x40])];
    let run = |object, info| {
        let mut p = Program::default();
        let ctx = program4(&mut p, Kind::default(), CATCHES);
        p.acts.insert(BASE + 0x1100, catch4("catch (Base&)", 0, None));
        p.acts.insert(BASE + 0x1180, catch4("catch (...)", 0, None));
        assert_eq!(throw(&mut p, &ctx, object, info), None);
        assert!(settled(&ctx));
        (p.log[1].split(' ').take(2).collect::<Vec<_>>().join(" "), p.read_u64(SP_MIDDLE as u32 + 0x20), p.resumed.map(|r| r.rip))
    };
    assert_eq!(run(OBJECT, DERIVED_THROW), ("catch (Base&)".into(), Some(OBJECT + 8), Some(BASE + 0x1030)));
    assert_eq!(run(INT_OBJECT, INT_THROW), ("catch (...)".into(), Some(0), Some(BASE + 0x1040)));
}

/// The destructors of one frame in order, each found another way.
#[test]
fn a_frame_destroys_its_objects_from_the_last_made() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind::default(), &[(DOTDOT, 0, 0, 0x1100, &[0x30])]);
    let unwind = [(-1, Do::Object(LOCAL, 0x18)), (0, Do::Nothing), (1, Do::Pointed(0x8910, 0x20)), (0, Do::Object(0x8930, 0x10)), (2, Do::Funclet(0x8920))];
    func_info4(&mut p, 0x2000, 0xA000, Kind::default(), &unwind, &[], &[(0x10, 4), (0x20, -1)]);
    p.write_u64(SP_INNER as u32 + 0x20, 0x61_0000).unwrap();
    // (Copy notes its two arguments: the object, or the funclet's frame.)
    p.acts.insert(BASE + 0x8910, Act::Note("~pointed"));
    p.acts.insert(BASE + 0x8920, Act::Copy("funclet"));
    p.acts.insert(BASE + 0x8930, Act::Note("another block's"));
    p.acts.insert(BASE + 0x1100, catch4("catch", 0, None));
    assert_eq!(throw(&mut p, &ctx, INT_OBJECT, INT_THROW), None);
    assert_eq!(p.log[..3], [format!("funclet 0x0 <- {SP_INNER:#x}"), "~pointed uncaught=1".into(), "~local uncaught=1".into()]);
    assert!(p.log[3].starts_with("catch"), "{:?}", p.log);
}

/// `middle` rethrows (`throw;`) and `outer`, built with the older
/// handler, catches; or the other way round.
#[test]
fn a_rethrow_crosses_frames_of_the_older_handler_and_the_object_dies_once() {
    for new_middle in [true, false] {
        let mut p = Program::default();
        let functions = [(0x1000, 0x1100, 0xA800), (0x1100, 0x1180, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000), (0x3100, 0x3180, 0xB000)];
        middle_with(&mut p, &[(DOTDOT, 0, 0, 0x1180)]);
        func_info(&mut p, 0xB000, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(REFERENCE, BASE_TYPE, 0x20, 0x3100)])], &[(0x3010, 0), (0x3020, -1), (0x3100, 1), (0x3180, -1)]);
        let ctx = program(&mut p, &functions);
        let states = [(-1, Do::Nothing), (-1, Do::Nothing)];
        let funclet = Kind { catch: true, ..Kind::default() };
        if new_middle {
            func_info4(&mut p, 0x1000, 0xC000, Kind::default(), &states, &[(0, 0, 1, &[(DOTDOT, 0, 0, 0x1180, &[])])], &[(0x10, 0), (0x20, -1)]);
            // The funclet has a local of its own, destroyed as the exception leaves.
            func_info4(&mut p, 0x1180, 0xC800, funclet, &[(-1, Do::Nothing), (0, Do::Object(0x8910, 0x28))], &[], &[(0x8, 1)]);
            p.acts.insert(BASE + 0x8910, Act::Note("~in_catch"));
            p.acts.insert(BASE + 0x1180, catch4("middle", 0, Some((0, 0, 0x1190))));
            p.acts.insert(BASE + 0x3100, Act::Catch { name: "outer", continuation: 0x3030, throws: None });
        } else {
            func_info4(&mut p, 0x3000, 0xC000, Kind::default(), &states, &[(0, 0, 1, &[(REFERENCE, BASE_TYPE, 0x20, 0x3100, &[0x30])])], &[(0x10, 0), (0x20, -1)]);
            func_info4(&mut p, 0x3100, 0xC800, funclet, &[(-1, Do::Nothing)], &[], &[]);
            p.acts.insert(BASE + 0x1180, Act::Catch { name: "middle", continuation: 0x1040, throws: Some((0, 0, 0x1190)) });
            p.acts.insert(BASE + 0x3100, catch4("outer", 0, None));
        }
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        let current = format!(" current=e06d7363 {OBJECT:#x}");
        let expected = if new_middle {
            vec!["~local uncaught=1".into(), format!("middle frame={SP_MIDDLE:#x}{current}"), "~in_catch uncaught=1".into(), format!("outer frame={SP_OUTER:#x}"), "~Derived uncaught=0".into()]
        } else {
            vec!["~local uncaught=1".into(), format!("middle frame={SP_MIDDLE:#x}"), format!("outer frame={SP_OUTER:#x}{current}"), "~Derived uncaught=0".into()]
        };
        assert_eq!(p.log, expected, "new middle: {new_middle}");
        assert_eq!(p.read_u64(SP_OUTER as u32 + 0x20), Some(OBJECT + 8), "the reference: the object's Base");
        assert_eq!(p.resumed.clone().map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x3030, SP_OUTER)));
        assert!(settled(&ctx));
        assert_eq!(self::current(&ctx, &mut p), " no exception");
    }
}

/// Another exception thrown in a catch block: the first one's object dies.
#[test]
fn a_catch_that_throws_another_exception_ends_the_first() {
    let mut p = Program::default();
    let ctx = program(&mut p, &[(0x1000, 0x1100, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000), (0x3100, 0x3180, 0xB000)]);
    let states = [(-1, Do::Nothing), (-1, Do::Nothing)];
    let funclet = Kind { catch: true, ..Kind::default() };
    const MIDDLE: &[Catch4] = &[(DOTDOT, 0, 0, 0x1180, &[])];
    const OUTER: &[Catch4] = &[(0, INT_TYPE, 0x10, 0x3100, &[0x30])];
    for (function, catch, at, catches) in [(0x1000, 0x1180, 0xC000, MIDDLE), (0x3000, 0x3100, 0xD000, OUTER)] {
        func_info4(&mut p, function, at, Kind::default(), &states, &[(0, 0, 1, catches)], &[(0x10, 0), (0x20, -1)]);
        func_info4(&mut p, catch, at + 0x800, funclet, &[(-1, Do::Nothing)], &[], &[]);
    }
    p.acts.insert(BASE + 0x1180, catch4("middle", 0, Some((INT_OBJECT, INT_THROW, 0x1190))));
    p.acts.insert(BASE + 0x3100, catch4("outer", 0, None));
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    assert_eq!(
        p.log,
        vec![
            "~local uncaught=1".to_string(),
            format!("middle frame={SP_MIDDLE:#x} current=e06d7363 {OBJECT:#x}"),
            "~Derived uncaught=1".to_string(),
            format!("outer frame={SP_OUTER:#x} current=e06d7363 {INT_OBJECT:#x}"),
        ]
    );
    assert_eq!(p.resumed.clone().map(|r| r.rip), Some(BASE + 0x3030));
    assert!(settled(&ctx));
}

/// The try inside a catch block is in the funclet's own tables.
#[test]
fn a_try_inside_a_catch_block_catches_there() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind::default(), &[(REFERENCE, BASE_TYPE, 0x20, 0x1100, &[0x40])]);
    let funclet = Kind { catch: true, ..Kind::default() };
    func_info4(
        &mut p,
        0x1100,
        0xC000,
        funclet,
        &[(-1, Do::Nothing), (0, Do::Nothing), (0, Do::Nothing)],
        &[(1, 1, 2, &[(0, INT_TYPE, 0x10, 0x1180, &[0x30])])],
        &[(0x10, 1), (0x20, 0)],
    );
    p.acts.insert(BASE + 0x1100, catch4("catch (Base&)", 0, Some((INT_OBJECT, INT_THROW, 0x1115))));
    p.acts.insert(BASE + 0x1180, catch4("catch (int)", 0, None));
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
    let outer_catch = p.funclet_frames[0];
    assert_eq!(
        p.log,
        vec![
            "~local uncaught=1".to_string(),
            format!("catch (Base&) frame={SP_MIDDLE:#x} current=e06d7363 {OBJECT:#x}"),
            // The inner one gets the function's frame too.
            format!("catch (int) frame={SP_MIDDLE:#x} current=e06d7363 {INT_OBJECT:#x}"),
            format!("on at 0x1130 sp {outer_catch:#x}"),
            "~Derived uncaught=0".to_string(),
        ]
    );
    assert_eq!(p.read_u32(SP_MIDDLE as u32 + 0x10), Some(42));
    assert_eq!(p.resumed.clone().map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x1040, SP_MIDDLE)));
    assert!(settled(&ctx));
    assert_eq!(current(&ctx, &mut p), " no exception");
}

/// An exception that would leave a `noexcept` function: `terminate`,
/// before anything is destroyed, in its catch block's code as well.
#[test]
fn an_exception_out_of_a_noexcept_function_terminates() {
    let noexcept = Kind { noexcept: true, ..Kind::default() };
    let run = |catches: &'static [Catch4], throws| {
        let mut p = Program::default();
        let ctx = program4(&mut p, noexcept, catches);
        p.acts.insert(BASE + 0x1100, catch4("catch", 0, throws));
        p.acts.insert(BASE + 0x8B00, Act::Note("terminate handler"));
        msvcrt64::call(&ctx, &mut p, "?set_terminate@@YAP6AXXZP6AXXZ@Z", &[BASE + 0x8B00]).unwrap();
        let exit = throw(&mut p, &ctx, OBJECT, DERIVED_THROW);
        (exit, p.log.iter().map(|line| line.split(' ').next().unwrap().to_string()).collect::<Vec<_>>())
    };
    // No catch takes it (the only one is of an int).
    assert_eq!(run(&[(0, INT_TYPE, 0x10, 0x1100, &[0x30])], None), (Some(3), vec!["terminate".to_string()]));
    // One that does, and rethrows.
    let rethrown: &[Catch4] = &[(DOTDOT, 0, 0, 0x1100, &[])];
    assert_eq!(run(rethrown, Some((0, 0, 0x1110))), (Some(3), vec!["~local".into(), "catch".into(), "terminate".into()]));
    // One that does and ends: nothing leaves the function.
    let (exit, log) = run(&[(DOTDOT, 0, 0, 0x1100, &[0x30])], None);
    assert_eq!((exit, log), (None, vec!["~local".into(), "catch".into(), "~Derived".into()]));
}

/// A `noexcept(false)` destructor that throws while an unwind runs it:
/// `terminate`, though the function has a catch for what it threw.
#[test]
fn an_exception_out_of_a_destructor_of_an_unwind_terminates() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind::default(), &[(0, INT_TYPE, 0x10, 0x1100, &[0x30]), (DOTDOT, 0, 0, 0x1180, &[0x30])]);
    func_info4(&mut p, 0x2000, 0xA000, Kind::default(), &[(-1, Do::Object(0x1200, 0x20))], &[], &[(0x10, 0), (0x20, -1)]);
    p.acts.insert(BASE + 0x1200, catch4("~BadFalse", 0, Some((INT_OBJECT, INT_THROW, 0x2050))));
    p.acts.insert(BASE + 0x1100, catch4("catch (int)", 0, None));
    p.acts.insert(BASE + 0x1180, catch4("catch (...)", 0, None));
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), Some(3));
    assert_eq!(p.log.iter().filter(|line| line.starts_with("~BadFalse")).count(), 1, "{:?}", p.log);
    assert!(!p.log.iter().any(|line| line.starts_with("catch")), "{:?}", p.log);
    assert!(ctx.shared.borrow().seh.cxx.destructors.is_empty());
}

/// `throw;` out of a `noexcept` function: the `terminate` handler finds
/// the exception being handled, not a record of no object.
#[test]
fn a_terminate_handler_sees_the_exception_rethrown() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind { noexcept: true, ..Kind::default() }, &[(DOTDOT, 0, 0, 0x1100, &[])]);
    p.acts.insert(BASE + 0x1100, catch4("catch", 0, Some((0, 0, 0x1110))));
    p.acts.insert(BASE + 0x8B00, catch4("terminate", 0, None));
    msvcrt64::call(&ctx, &mut p, "?set_terminate@@YAP6AXXZP6AXXZ@Z", &[BASE + 0x8B00]).unwrap();
    assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), Some(3));
    assert!(p.log.last().unwrap().ends_with(&format!("current=e06d7363 {OBJECT:#x}")), "{:?}", p.log);
}

/// A table OTW cannot read is passed over, not guessed at.
#[test]
fn a_frame_whose_tables_are_not_understood_is_passed_over() {
    let mut p = Program::default();
    let ctx = program4(&mut p, Kind::default(), &[(DOTDOT, 0, 0, 0x1100, &[0x30])]);
    // `inner`'s unwind map has a count of a size never seen.
    p.write_bytes(BASE as u32 + 0xA040, &[0x07, 0, 0, 0]).unwrap();
    p.acts.insert(BASE + 0x1100, catch4("catch", 0, None));
    assert_eq!(throw(&mut p, &ctx, INT_OBJECT, INT_THROW), None);
    assert_eq!(p.log, vec![format!("catch frame={SP_MIDDLE:#x} current=e06d7363 {INT_OBJECT:#x}")]);
}

#[test]
fn uncaught_exceptions_counts_the_threads_unwinds() {
    let mut p = Program::default();
    let ctx = ApiContext::default();
    let count = |p: &mut Program| msvcrt64::call(&ctx, p, "__uncaught_exceptions", &[]).unwrap().wide;
    assert_eq!(count(&mut p), Some(0));
    let thread = p.current_thread();
    ctx.shared.borrow_mut().seh.cxx.unwinding.extend([(thread, 1), (thread + 1, 2), (thread, 3)]);
    assert_eq!(count(&mut p), Some(2));
}
