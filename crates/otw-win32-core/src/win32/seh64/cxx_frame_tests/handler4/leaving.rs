//! How an exception leaves a catch block, as `eh2551.cpp` ran on Windows
//! (runs 52405451522 and 52407262914, x64), for `__CxxFrameHandler3` and
//! `__CxxFrameHandler4`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const IN_CATCH: u32 = 0x8910;
const FUNCLET: Kind = Kind { catch: true, noexcept: false };

/// The first word of each line of the log.
fn order(p: &Program) -> Vec<&str> {
    p.log.iter().map(|line| line.split(' ').next().unwrap()).collect()
}

/// `outer` with a catch of a Base by value, by either handler.
fn outer(p: &mut Program, new: bool) {
    if new {
        let states = [(-1, Do::Nothing), (-1, Do::Nothing)];
        func_info4(p, 0x3000, 0xD000, Kind::default(), &states, &[(0, 0, 1, &[(0, BASE_TYPE, 0x20, 0x3100, &[0x30])])], &[(0x10, 0), (0x20, -1)]);
        func_info4(p, 0x3100, 0xD800, FUNCLET, &[(-1, Do::Nothing)], &[], &[]);
        p.acts.insert(BASE + 0x3100, catch4("outer", 0, None));
    } else {
        func_info(p, 0xB000, &[(-1, 0), (-1, 0)], &[(0, 0, 1, &[(0, BASE_TYPE, 0x20, 0x3100)])], &[(0x3010, 0), (0x3020, -1), (0x3100, 1), (0x3180, -1)]);
        p.acts.insert(BASE + 0x3100, Act::Catch { name: "outer", continuation: 0x3030, throws: None });
    }
}

const FUNCTIONS: &[(u32, u32, u32)] = &[(0x1000, 0x1100, 0xA800), (0x1100, 0x1180, 0xA800), (0x1180, 0x1200, 0xA800), (0x3000, 0x3100, 0xB000), (0x3100, 0x3180, 0xB000)];

/// `middle`: `catch (...) { an object; throw what; }` (its funclet at
/// 0x1180).
fn middle(p: &mut Program, new: bool, what: (u64, u64)) {
    let throws = Some((what.0, what.1, 0x1190));
    p.acts.insert(BASE + u64::from(IN_CATCH), Act::Note("~in_catch"));
    if new {
        let states = [(-1, Do::Nothing), (-1, Do::Nothing)];
        func_info4(p, 0x1000, 0xC000, Kind::default(), &states, &[(0, 0, 1, &[(DOTDOT, 0, 0, 0x1180, &[])])], &[(0x10, 0), (0x20, -1)]);
        func_info4(p, 0x1180, 0xC800, FUNCLET, &[(-1, Do::Nothing), (0, Do::Object(IN_CATCH, 0x28))], &[], &[(0x8, 1)]);
        p.acts.insert(BASE + 0x1180, catch4("middle", 0, throws));
    } else {
        // (State 1, the catch block's.)
        p.w32(0xA800 + 0x40 + 8 + 4, IN_CATCH);
        p.acts.insert(BASE + 0x1180, Act::Catch { name: "middle", continuation: 0x1040, throws });
    }
}

/// `~D(31)`, then `C(1) copied as 101`: the block's objects are destroyed
/// before the catch further out fills its variable, and once.
#[test]
fn a_rethrow_leaves_its_block_before_anybody_else_is_asked() {
    for (new_middle, new_outer) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut p = Program::default();
        middle_with(&mut p, &[(DOTDOT, 0, 0, 0x1180)]);
        let ctx = program(&mut p, FUNCTIONS);
        outer(&mut p, new_outer);
        middle(&mut p, new_middle, (0, 0));
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        assert_eq!(order(&p), ["~local", "middle", "~in_catch", "Base(const", "outer", "~Derived"], "{new_middle} {new_outer}");
        assert_eq!((p.log[2].as_str(), p.log[5].as_str()), ("~in_catch uncaught=1", "~Derived uncaught=0"));
        assert_eq!(p.resumed.clone().map(|r| (r.rip, r.gpr[4])), Some((BASE + 0x3030, SP_OUTER)));
        assert!(settled(&ctx), "{new_middle} {new_outer}");
        assert_eq!(helpers_count(&ctx, &mut p), 0);
    }
}

fn helpers_count(ctx: &ApiContext, p: &mut Program) -> i32 {
    crate::win32::ucrt::cxx_helpers::processing(ctx, p)
}

/// Another exception is no rethrow: the catch further out is found first.
#[test]
fn another_exception_leaves_the_block_when_its_catch_is_found() {
    for new in [true, false] {
        let mut p = Program::default();
        middle_with(&mut p, &[(DOTDOT, 0, 0, 0x1180)]);
        let ctx = program(&mut p, FUNCTIONS);
        outer(&mut p, false);
        middle(&mut p, new, (OBJECT + 0x100, DERIVED_THROW));
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        assert_eq!(order(&p), ["~local", "middle", "Base(const", "~in_catch", "~Derived", "outer", "~Derived"], "{new}");
        assert!(settled(&ctx), "{new}");
    }
}

/// `catch (Base&) { try { throw; } catch (...) {} }`: the object is the
/// outer block's still, and dies with it alone.
#[test]
fn what_is_rethrown_and_caught_inside_its_block_lives_on() {
    for new in [true, false] {
        let mut p = Program::default();
        let ctx = if new {
            let ctx = program4(&mut p, Kind::default(), &[(REFERENCE, BASE_TYPE, 0x20, 0x1100, &[0x40])]);
            let states = [(-1, Do::Nothing), (0, Do::Nothing), (0, Do::Nothing)];
            func_info4(&mut p, 0x1100, 0xC000, FUNCLET, &states, &[(1, 1, 2, &[(DOTDOT, 0, 0, 0x1180, &[0x30])])], &[(0x10, 1), (0x20, 0)]);
            p.acts.insert(BASE + 0x1100, catch4("catch", 0, Some((0, 0, 0x1115))));
            p.acts.insert(BASE + 0x1180, catch4("inside", 0, None));
            ctx
        } else {
            func_info(
                &mut p,
                0xA800,
                &[(-1, 0), (-1, 0), (1, 0), (1, 0)],
                &[(2, 2, 3, &[(DOTDOT, 0, 0, 0x1180)]), (0, 0, 3, &[(REFERENCE, BASE_TYPE, 0x20, 0x1100)])],
                &[(0x1000, -1), (0x1010, 0), (0x1020, -1), (0x1100, 1), (0x1110, 2), (0x1120, 1), (0x1180, 3), (0x1200, -1)],
            );
            plain_outer(&mut p);
            p.acts.insert(BASE + 0x1100, Act::Catch { name: "catch", continuation: 0x1040, throws: Some((0, 0, 0x1115)) });
            p.acts.insert(BASE + 0x1180, Act::Catch { name: "inside", continuation: 0x1130, throws: None });
            program(&mut p, &FUNCTIONS[..4])
        };
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        assert_eq!(order(&p), ["~local", "catch", "inside", "on", "~Derived"], "{new}");
        assert!(settled(&ctx), "{new}");
    }
}

/// A catch block with nothing to unwind has no handler of its own: the
/// object it caught dies all the same (`sehthrough`'s `~C(1)`).
#[test]
fn an_exception_out_of_a_block_without_a_handler_ends_the_one_caught_there() {
    for new in [true, false] {
        let mut p = Program::default();
        middle_with(&mut p, &[(DOTDOT, 0, 0, 0x1180)]);
        let ctx = program(&mut p, FUNCTIONS);
        outer(&mut p, false);
        middle(&mut p, new, (OBJECT + 0x100, DERIVED_THROW));
        let entry = (0..64).map(|i| BASE as u32 + 0x5000 + i * 12).find(|&entry| p.read_u32(entry) == Some(0x1180)).unwrap();
        let unwind = p.read_u32(entry + 8).unwrap();
        p.write_bytes(BASE as u32 + unwind, &[1]).unwrap();
        assert_eq!(throw(&mut p, &ctx, OBJECT, DERIVED_THROW), None);
        assert_eq!(order(&p), ["~local", "middle", "Base(const", "~Derived", "outer", "~Derived"], "{new}");
        assert!(settled(&ctx), "{new}");
    }
}
