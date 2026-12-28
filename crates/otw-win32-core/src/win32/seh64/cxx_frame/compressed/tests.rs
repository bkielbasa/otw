//! `__CxxFrameHandler4`'s tables as the compiler writes them (#2551): the
//! bytes of functions of scripts/windows-oracle/eh2551.cpp, from the
//! listing cl 19.52 made of them (GitHub Actions run 52383079120), with
//! places of the test's own for the RVAs in them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::seh64::test_support::{Recorded, BASE};

/// Where the functions, their destructors and catch blocks are (RVAs).
const START: u32 = 0x1000;
const D_DESTRUCTOR: u32 = 0x8900;
const INT: u32 = 0x9300;
const LONG: u32 = 0x9340;
const CLASS: u32 = 0x9380;
/// Its tables.
const INFO: u32 = 0xA000;
const UNWINDS: u32 = 0xA100;
const TRIES: u32 = 0xA200;
const IPS: u32 = 0xA300;
const HANDLERS: u32 = 0xA400;
const MORE_HANDLERS: u32 = 0xA500;

/// A part of a table: its bytes, or the RVA of something.
enum Part {
    B(&'static [u8]),
    R(u32),
}
use Part::{B, R};

fn put(memory: &mut Recorded, rva: u32, parts: &[Part]) {
    let bytes: Vec<u8> = parts
        .iter()
        .flat_map(|part| match part {
            B(bytes) => bytes.to_vec(),
            R(rva) => rva.to_le_bytes().to_vec(),
        })
        .collect();
    memory.write_bytes(BASE as u32 + rva, &bytes).unwrap();
}

/// The tables of the function at `START`, asked at `pc` past it.
fn tables(memory: &mut Recorded, pc: u32) -> Option<Tables> {
    read(memory, BASE, BASE + u64::from(INFO), START, START + pc)
}

fn states(memory: &mut Recorded, pcs: &[u32]) -> Vec<i32> {
    pcs.iter().map(|&pc| tables(memory, pc).unwrap().state).collect()
}

#[test]
fn a_number_has_its_size_in_its_low_bits() {
    let number = |bytes: &[u8]| {
        let mut memory = Recorded::default();
        memory.write_bytes(0x1000, bytes).unwrap();
        let mut r = Reader { at: 0x1000 };
        r.number(&mut memory).map(|value| (value, r.at - 0x1000))
    };
    // Offsets and code distances of `layout_sizes`: 25, 186, 669, 20528, 81946.
    assert_eq!(number(&[0x32]), Some((25, 1)));
    assert_eq!(number(&[0xFE]), Some((127, 1)));
    assert_eq!(number(&[0xE9, 0x02]), Some((186, 2)));
    assert_eq!(number(&[0x75, 0x0A]), Some((669, 2)));
    assert_eq!(number(&[0x83, 0x81, 0x02]), Some((20528, 3)));
    assert_eq!(number(&[0xD3, 0x00, 0x0A]), Some((81946, 3)));
    // A longer one, which the probe has no measured sample of.
    assert_eq!(number(&[0x07, 0x00, 0x00, 0x04]), None);
    assert_eq!(number(&[0x0F, 0x00, 0x00, 0x00, 0x04]), None);
}

/// `layout_three`: `a`, `b`, and `c` in a block of its own.
#[test]
fn an_unwind_map_and_the_states_of_three_objects() {
    let mut m = Recorded::default();
    put(&mut m, INFO, &[B(&[0x28]), R(UNWINDS), R(IPS)]);
    put(&mut m, UNWINDS, &[B(&[0x06, 0x0A]), R(D_DESTRUCTOR), B(&[0x80, 0x32]), R(D_DESTRUCTOR), B(&[0x70, 0x32]), R(D_DESTRUCTOR), B(&[0x60])]);
    put(&mut m, IPS, &[B(&[0x08, 0x32, 0x02, 0x34, 0x04, 0x34, 0x06, 0x2A, 0x04])]);
    let t = tables(&mut m, 0).unwrap();
    let object = |offset| Action::Object(D_DESTRUCTOR, offset);
    assert_eq!(t.unwinds, vec![(-1, object(64)), (0, object(56)), (1, object(48))]);
    assert!(t.info.ehs && t.info.tries.is_empty() && t.flags & (FUNC_CATCH | FUNC_NOEXCEPT) == 0);
    // `a` is made by the call before 25, then `b`, `c`; `c` ends at 98.
    assert_eq!(states(&mut m, &[0, 24, 25, 50, 51, 76, 77, 97, 98, 200]), vec![-1, -1, 0, 0, 1, 1, 2, 2, 1, 1]);
}

/// `layout_param2` (an object the caller made: a pointer to it in the
/// frame) and `layout_new` (the memory of a `new` whose constructor
/// throws: a funclet).
#[test]
fn an_object_by_its_pointer_and_a_funclet_of_the_compilers() {
    let mut m = Recorded::default();
    put(&mut m, INFO, &[B(&[0x28]), R(UNWINDS), R(IPS)]);
    put(&mut m, IPS, &[B(&[0x02, 0x2E, 0x02])]);
    put(&mut m, UNWINDS, &[B(&[0x02, 0x0C]), R(0x8A80), B(&[0x60])]);
    assert_eq!(tables(&mut m, 23).unwrap().unwinds, vec![(-1, Action::Pointed(0x8A80, 48))]);
    put(&mut m, UNWINDS, &[B(&[0x02, 0x0E]), R(0x8B00)]);
    assert_eq!(tables(&mut m, 23).unwrap().unwinds, vec![(-1, Action::Funclet(0x8B00))]);
}

/// `nested_run`: a try in a try, three objects, states that do nothing.
#[test]
fn nested_try_blocks_their_catches_and_where_they_go_on() {
    let mut m = Recorded::default();
    put(&mut m, INFO, &[B(&[0x38]), R(UNWINDS), R(TRIES), R(IPS)]);
    put(&mut m, UNWINDS, &[
        B(&[0x0E, 0x0A]), R(D_DESTRUCTOR), B(&[0xC0, 0x30, 0x0A]), R(D_DESTRUCTOR), B(&[0xD0, 0x30, 0x0A]), R(D_DESTRUCTOR), B(&[0xB0, 0xA8, 0xA8]),
    ]);
    put(&mut m, TRIES, &[B(&[0x04, 0x06, 0x08, 0x0A]), R(HANDLERS), B(&[0x02, 0x0A, 0x0C]), R(MORE_HANDLERS)]);
    put(&mut m, HANDLERS, &[B(&[0x02, 0x16]), R(INT), B(&[0x40]), R(0x1100), B(&[0x35, 0x02])]);
    put(&mut m, MORE_HANDLERS, &[B(&[0x04, 0x17, 0x10]), R(CLASS), B(&[0x60]), R(0x1180), B(&[0xA0, 0x16]), R(LONG), B(&[0x58]), R(0x1200), B(&[0xA0])]);
    put(&mut m, IPS, &[B(&[0x06, 0xE2, 0x0A, 0x22, 0x08, 0x2E, 0x06])]);
    let t = tables(&mut m, 0).unwrap();
    let object = |offset| Action::Object(D_DESTRUCTOR, offset);
    let nothing = Action::Nothing;
    assert_eq!(
        t.unwinds,
        vec![(-1, object(96)), (0, nothing), (1, object(104)), (2, nothing), (3, object(88)), (-1, nothing), (0, nothing)],
        "the catches' states (5, 6) have the parents of their try's"
    );
    let ranges: Vec<_> = t.info.tries.iter().map(|t| (t.low, t.high, t.catch_high)).collect();
    assert_eq!(ranges, vec![(3, 4, 5), (1, 5, 6)], "the inner first");
    let catches = |index: usize| -> Vec<_> {
        let list = t.info.tries[index].catches.iter();
        list.map(|h| (h.adjectives, h.type_desc, h.catch_obj, h.handler, h.continuations)).collect()
    };
    let at = |rva: u32| BASE + u64::from(rva);
    assert_eq!(catches(0), vec![(0, at(INT), 32, 0x1100, [at(START + 0x8D), 0])]);
    assert_eq!(
        catches(1),
        vec![(HT_REFERENCE, at(CLASS), 48, 0x1180, [at(START + 0x50), 0]), (0, at(LONG), 44, 0x1200, [at(START + 0x50), 0])]
    );
    assert_eq!(states(&mut m, &[0x70, 0x71, 0x82, 0x98, 0x99]), vec![-1, 4, 3, 3, 2]);
}

/// That function's `catch (int)`: tables of its own, and where its frame
/// has the function's.
#[test]
fn a_catch_funclet_has_tables_of_its_own() {
    let mut m = Recorded::default();
    put(&mut m, INFO, &[B(&[0x39]), R(UNWINDS), R(TRIES), R(IPS), B(&[0x70])]);
    put(&mut m, UNWINDS, &[B(&[0x0A, 0x08, 0x0A]), R(D_DESTRUCTOR), B(&[0xB0, 0x30, 0x0A]), R(D_DESTRUCTOR), B(&[0x48, 0x68])]);
    put(&mut m, TRIES, &[B(&[0x02, 0x04, 0x06, 0x08]), R(HANDLERS)]);
    put(&mut m, HANDLERS, &[B(&[0x02, 0x16]), R(LONG), B(&[0x50]), R(0x1300), B(&[0x6E])]);
    put(&mut m, IPS, &[B(&[0x02, 0x62, 0x08])]);
    let t = tables(&mut m, 0x31).unwrap();
    assert_eq!((t.flags & FUNC_CATCH, t.frame, t.state), (FUNC_CATCH, 56, 3));
    let object = |offset| Action::Object(D_DESTRUCTOR, offset);
    assert_eq!(t.unwinds, vec![(-1, Action::Nothing), (0, object(88)), (1, Action::Nothing), (2, object(36)), (1, Action::Nothing)]);
    assert_eq!(t.info.tries[0].catches[0].continuations, [BASE + u64::from(START) + 55, 0]);
}

/// `layout_catches`' last handler (here a list of its own) and those of
/// `layout_two`, `ways_run`, `no_throw_rethrows` and `split`: what a
/// handler's flags announce.
#[test]
fn a_handler_has_only_what_its_flags_announce() {
    let mut m = Recorded::default();
    let mut only = |parts: &[Part]| {
        put(&mut m, HANDLERS, parts);
        let found = handlers(&mut m, BASE, START, BASE + u64::from(HANDLERS));
        found.map(|list| list.iter().map(|h| (h.adjectives, h.type_desc, h.catch_obj, h.handler, h.continuations)).collect::<Vec<_>>())
    };
    let (int, start) = (BASE + u64::from(INT), BASE + u64::from(START));
    // `catch (...)`, going on at 17.
    assert_eq!(only(&[B(&[0x02, 0x11, 0x80]), R(0x1100), B(&[0x22])]), Some(vec![(HT_STD_DOTDOT, 0, 0, 0x1100, [start + 17, 0])]));
    // Two ways out: the end of the catch, `break`.
    assert_eq!(only(&[B(&[0x02, 0x26]), R(INT), B(&[0x40]), R(0x1100), B(&[0x58, 0x7C])]), Some(vec![(0, int, 32, 0x1100, [start + 44, start + 62])]));
    // Four: the funclet answers the address.
    assert_eq!(only(&[B(&[0x02, 0x06]), R(INT), B(&[0x40]), R(0x1100)]), Some(vec![(0, int, 32, 0x1100, [0, 0])]));
    // None (it always throws), and no variable.
    assert_eq!(only(&[B(&[0x02, 0x02]), R(INT), R(0x1100)]), Some(vec![(0, int, 0, 0x1100, [0, 0])]));
    // `split`'s, in pieces: the address is an RVA.
    assert_eq!(only(&[B(&[0x02, 0x1E]), R(INT), B(&[0x40]), R(0x1100), R(0x1099)]), Some(vec![(0, int, 32, 0x1100, [BASE + 0x1099, 0])]));
    // Flags the compiler was not seen to write.
    assert_eq!(only(&[B(&[0x02, 0x36]), R(INT), B(&[0x40]), R(0x1100), B(&[2, 4, 6])]), None);
}

/// `split`, built with a profile: the path never taken is a piece of its
/// own, and each piece has its states. (Its two IP-to-state maps, read
/// from the program; its try block is left out.)
#[test]
fn a_function_in_pieces_has_the_states_of_each() {
    const COLD: u32 = 0x2882E;
    let mut m = Recorded::default();
    put(&mut m, INFO, &[B(&[0x2A]), R(UNWINDS), R(IPS)]);
    put(&mut m, UNWINDS, &[B(&[0x02, 0x0A]), R(D_DESTRUCTOR), B(&[0xC0])]);
    put(&mut m, IPS, &[B(&[0x04]), R(START), R(HANDLERS), R(COLD), R(MORE_HANDLERS)]);
    put(&mut m, HANDLERS, &[B(&[0x04, 0x64, 0x02, 0x44, 0x08])]);
    put(&mut m, MORE_HANDLERS, &[B(&[0x06, 0x26, 0x04, 0x58, 0x06, 0x50, 0x04])]);
    assert_eq!(states(&mut m, &[0x31, 0x32, 0x53, 0x54, 0x70]), vec![-1, 0, 0, 3, 3]);
    let cold = COLD - START;
    assert_eq!(states(&mut m, &[cold, cold + 0x13, cold + 0x3E, cold + 0x3F, cold + 0x67]), vec![-1, 1, 1, 2, 1]);
}

/// The entry of a function's second part leads to the whole function's.
#[test]
fn a_chained_entry_is_of_the_function_it_leads_to() {
    let mut m = Recorded::default();
    let base = BASE as u32;
    // The part's entry, its unwind information (one code, UNW_FLAG_CHAININFO), the function's entry in it.
    for (at, value) in [(0x5000, 0x2882E), (0x5004, 0x288C3), (0x5008, 0x6000), (0x6008, START), (0x600C, 0x109F), (0x6010, 0x6100)] {
        m.write_u32(base + at, value).unwrap();
    }
    m.write_bytes(base + 0x6000, &[0x21, 4, 1, 0, 4, 0x42, 0, 0]).unwrap();
    m.write_bytes(base + 0x6100, &[0x19, 4, 1, 0]).unwrap();
    assert_eq!(function_start(&mut m, BASE, BASE + 0x5000), START);
    assert_eq!(function_start(&mut m, BASE, BASE + 0x6008), START);
}
