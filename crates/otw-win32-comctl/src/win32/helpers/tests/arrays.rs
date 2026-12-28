//! DPA_*, DSA_* and the arrays in a stream, as cc2263.c runs them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::helpers::dpa::grown;

/// The places the probe tries in an array of three.
const PLACES: [i64; 7] = [0, 1, 3, 9, -1, 0x7FFF_FFFE, 0x7FFF_FFFF];

fn filled(p: &mut Program, items: &[u64]) -> u64 {
    let array = p.call(328, &[4]);
    for &item in items {
        p.call(334, &[array, END, item]);
    }
    array
}

/// The array as a program sees it through the documented macros.
fn show(p: &mut Program, array: u64) {
    if array == 0 {
        say!(p, " (no array)\n");
        return;
    }
    let (count, items) = (p.int_at(array), p.pointer_at(array + p.size()));
    let items: Vec<String> = (0..count as u64).map(|i| p.pointer_at(items + i * p.size()).to_string()).collect();
    say!(p, " [{}]\n", items.join(" "));
}

fn room(p: &mut Program, array: u64) -> u64 {
    let items = p.pointer_at(array + p.size());
    u64::from(p.block_size(items)) / p.size()
}

fn dpa(p: &mut Program) {
    let (compare, merge, each) = (p.base + COMPARE, p.base + MERGE, p.base + ENUM);
    for grow in [0, 1, 8, 100, -1i64] {
        let array = p.call(328, &[grow as u64]);
        let (count, items) = (p.int_at(array), p.pointer_at(array + p.size()));
        assert_eq!(items, 0);
        let inserted = p.int(334, &[array, 0, 11]);
        let room = room(p, array);
        let destroyed = p.int(329, &[array]);
        say!(p, "DPA_Create {grow}: an array count {count} items NULL insert {inserted} room {room} DPA_Destroy {destroyed}\n");
    }
    let array = p.call(340, &[4, NULL]);
    say!(p, "DPA_CreateEx NULL heap: {}\n", if array == 0 { "NULL" } else { "an array" });
    let destroyed = p.int(329, &[NULL]);
    say!(p, "DPA_Destroy NULL: {destroyed}\n");
    for place in PLACES {
        for (name, ordinal) in [("InsertPtr", 334), ("SetPtr", 335), ("DeletePtr", 336)] {
            // (Not the room for 2 Gi pointers, which Windows refuses.)
            let array = filled(p, &[11, 21, 31]);
            let args = [array, place as u64, 77];
            let answer = p.int(ordinal, &args[..if ordinal == 336 { 2 } else { 3 }]);
            say!(p, "DPA_{name} {place} of 3: {answer}");
            show(p, array);
            if ordinal == 336 {
                let answer = p.int(332, &[array, place as u64]);
                say!(p, "DPA_GetPtr {place} of 2 or 3: {answer}\n");
            }
        }
    }
    let array = filled(p, &[11, 21, 21, 31]);
    let (first, none) = (p.int(333, &[array, 21]), p.int(333, &[array, 99]));
    say!(p, "DPA_GetPtrIndex 21: {first} 99: {none}\n");
    for wanted in [50, 1] {
        let grew = p.int(330, &[array, wanted]);
        let room = room(p, array);
        say!(p, "DPA_Grow {wanted}: {grew} room {room}");
        show(p, array);
    }
    let copy = p.call(331, &[array, NULL]);
    say!(p, "DPA_Clone to a new one: an array");
    show(p, copy);
    let other = filled(p, &[1, 2, 3, 4, 5, 6]);
    let copy = p.call(331, &[array, other]);
    say!(p, "DPA_Clone over six: the same {}", u8::from(copy == other));
    show(p, other);
    let deleted = p.int(337, &[array]);
    let items = p.pointer_at(array + p.size());
    say!(p, "DPA_DeleteAllPtrs: {deleted} items {}", if items == 0 { "NULL" } else { "a block" });
    show(p, array);
    let inserted = p.int(334, &[array, 0, 5]);
    say!(p, "insert after it: {inserted}");
    show(p, array);
    for (ordinal, args, answer) in [(330, &[0, 5][..], 0), (332, &[0, 0], 0), (333, &[0, 5], -1), (334, &[0, 0, 5], -1), (335, &[0, 0, 5], 0), (336, &[0, 0], 0), (337, &[0], 0)] {
        assert_eq!(p.int(ordinal, args), answer, "{ordinal} of no array");
    }
    p.call(385, &[NULL, each, 7]);
    p.call(386, &[NULL, each, 7]);

    let array = filled(p, &[11, 21, 31, 41]);
    p.stop = 31;
    say!(p, "DPA_EnumCallback stopped at 31:");
    p.call(385, &[array, each, 7]);
    show(p, array);
    p.stop = 0;
    say!(p, "DPA_EnumCallback:");
    p.call(385, &[array, each, 7]);
    p.stop = 21;
    say!(p, "\nDPA_DestroyCallback stopped at 21:");
    p.call(386, &[array, each, 7]);
    say!(p, "\n");
    assert!(p.ctx.shared.borrow().heap.size_of(array as u32).is_none());

    for (case, items) in [("", &[31, 11, 21, 32, 12, 22, 33, 13, 5][..]), (" of one", &[5]), (" of none", &[])] {
        let array = filled(p, items);
        let sorted = p.int(338, &[array, compare, 0]);
        say!(p, "DPA_Sort{case}: {sorted}");
        show(p, array);
    }
    let array = filled(p, &[11, 21, 22, 23, 24, 51, 61]);
    for key in [5, 10, 25, 20, 30, 50, 95] {
        for options in [0, 1, 3, 5, 7, 2, 4] {
            for start in [0, 3, -1i64] {
                let found = p.int(339, &[array, key, start as u64, compare, 0, options]);
                say!(p, "DPA_Search key {key} from {start} options {options}: {found}\n");
            }
        }
    }
    say!(p, "DPA_Search asks:");
    p.call(339, &[array, 20, 0, compare, 99, 0]);
    say!(p, "\nDPA_Search sorted asks:");
    p.call(339, &[array, 20, 0, compare, 99, 1]);
    say!(p, "\n");
    let array = filled(p, &[]);
    for (case, options) in [("", 0), (" sorted", 1), (" before", 3), (" after", 5)] {
        let found = p.int(339, &[array, 20, 0, compare, 0, options]);
        say!(p, "DPA_Search of none{case}: {found}\n");
    }

    for flags in [0, 1, 2, 3, 4, 5, 8, 9, 6] {
        for null in 0..4 {
            if null != 0 && ![1, 3, 5, 9].contains(&flags) {
                continue;
            }
            let (into, from) = (filled(p, &[31, 11, 21, 71]), filled(p, &[52, 22, 12, 82]));
            p.null = null;
            say!(p, "DPA_Merge flags {flags} null for {null}:");
            let whole = p.int(11, &[into, from, flags, compare, merge, 5]);
            say!(p, " -> {whole}");
            show(p, into);
            say!(p, "  source");
            show(p, from);
        }
    }
    p.null = 0;
    for (i, flags) in [1, 3, 5, 9, 1, 3, 5, 9].into_iter().enumerate() {
        let equal: &[(&str, &[u64], &[u64])] = &[("equal ones", &[11, 21, 22, 31], &[23, 24, 41])];
        let empty: &[(&str, &[u64], &[u64])] = &[("nothing in", &[11, 21], &[]), ("into nothing", &[], &[11, 21])];
        for &(case, into, from) in if i < 4 { equal } else { empty } {
            let (into, from) = (filled(p, into), filled(p, from));
            say!(p, "DPA_Merge {case} flags {flags}:");
            let whole = p.int(11, &[into, from, flags, compare, merge, 5]);
            say!(p, " -> {whole}");
            show(p, into);
        }
    }
    let array = filled(p, &[11, 21]);
    for args in [[NULL, array, 1, compare, merge, 5], [array, NULL, 1, compare, merge, 5], [array, array, 1, NULL, merge, 5], [array, array, 1, compare, NULL, 5]] {
        assert_eq!(p.int(11, &args), 0);
    }
}

fn structs(p: &mut Program, items: &[i32]) -> u64 {
    let array = p.call(320, &[4, 2]);
    for &item in items {
        let item = p.put_int(item);
        p.call(324, &[array, END, item]);
    }
    array
}

fn show_structs(p: &mut Program, array: u64) {
    let count = p.int_at(array);
    let items: Vec<String> = (0..count as u64)
        .map(|i| {
            let at = p.call(323, &[array, i]);
            p.int_at(at).to_string()
        })
        .collect();
    say!(p, " [{}]\n", items.join(" "));
}

fn dsa(p: &mut Program) {
    for (size, grow) in [(4, 2), (0, 2), (4, 0), (-1, 2), (4, -1), (3, 2i64)] {
        let array = p.call(320, &[size as i64 as u64, grow as u64]);
        say!(p, "DSA_Create {size} {grow}: ");
        if array == 0 {
            say!(p, "NULL\n");
            continue;
        }
        let (count, item) = (p.int_at(array), p.put_int(0x0102_0304));
        let (first, second) = (p.int(324, &[array, 0, item]), p.int(324, &[array, 1, item]));
        let (one, two) = (p.call(323, &[array, 0]), p.call(323, &[array, 1]));
        let items = p.pointer_at(array + p.size());
        let destroyed = p.int(321, &[array]);
        say!(p, "an array count {count} insert {first} and {second} apart {} second field the items {} DSA_Destroy {destroyed}\n", two - one, u8::from(items == one));
    }
    let destroyed = p.int(321, &[NULL]);
    say!(p, "DSA_Destroy NULL: {destroyed}\n");
    for place in PLACES {
        let item = p.put_int(77);
        for (name, ordinal) in [("InsertItem", 324), ("SetItem", 325)] {
            let array = structs(p, &[1, 2, 3]);
            let answer = p.int(ordinal, &[array, place as u64, item]);
            say!(p, "DSA_{name} {place} of 3: {answer}");
            show_structs(p, array);
        }
        let (array, item) = (structs(p, &[1, 2, 3]), p.put_int(55));
        let answer = p.int(322, &[array, place as u64, item]);
        let given = p.int_at(item);
        say!(p, "DSA_GetItem {place} of 3: {answer} gives {given}\n");
        let at = p.call(323, &[array, place as u64]);
        say!(p, "DSA_GetItemPtr {place} of 3: {}\n", if at == 0 { "NULL" } else { "a pointer" });
        let answer = p.int(326, &[array, place as u64]);
        say!(p, "DSA_DeleteItem {place} of 3: {answer}");
        show_structs(p, array);
    }
    let (array, item) = (structs(p, &[1, 2, 3]), p.put_int(5));
    let deleted = p.int(327, &[array]);
    say!(p, "DSA_DeleteAllItems: {deleted}");
    show_structs(p, array);
    let inserted = p.int(324, &[array, 0, item]);
    say!(p, "insert after it: {inserted}");
    show_structs(p, array);
    let (array, each) = (structs(p, &[1, 2, 3]), p.base + ENUM_ITEM);
    p.stop = 2;
    say!(p, "DSA_EnumCallback stopped at 2:");
    p.call(387, &[array, each, 7]);
    show_structs(p, array);
    say!(p, "DSA_DestroyCallback stopped at 2:");
    p.call(388, &[array, each, 7]);
    say!(p, "\n");
    assert!(p.ctx.shared.borrow().heap.size_of(array as u32).is_none());
    p.call(387, &[NULL, each, 7]);
    p.call(388, &[NULL, each, 7]);
    if !p.found("DSA_Clone") {
        return;
    }
    let array = structs(p, &[1, 2, 3]);
    let copy = p.named("DSA_Clone", &[array]);
    say!(p, "DSA_Clone:");
    show_structs(p, copy);
    let array = structs(p, &[31, 11, 32, 12, 5]);
    let sorted = p.named("DSA_Sort", &[array, p.base + COMPARE_ITEM, 0]);
    say!(p, "DSA_Sort: {sorted}");
    show_structs(p, array);
}

/// How much memory an array has, version 6's alone.
fn sizes(p: &mut Program) {
    let width = p.size();
    let array = filled(p, &[1, 2, 3]);
    let three = p.named("DPA_GetSize", &[array]);
    p.call(330, &[array, 50]);
    let (grown, none) = (p.named("DPA_GetSize", &[array]), filled(p, &[]));
    let (none, null) = (p.named("DPA_GetSize", &[none]), p.named("DPA_GetSize", &[NULL]));
    say!(p, "DPA_GetSize of 3: {three} grown to 50: {grown} of none: {none} NULL: {null}; pointer size {width}\n");
    let (array, none) = (structs(p, &[1, 2, 3]), structs(p, &[]));
    let (three, none, null) = (p.named("DSA_GetSize", &[array]), p.named("DSA_GetSize", &[none]), p.named("DSA_GetSize", &[NULL]));
    say!(p, "DSA_GetSize of 3 of 4 bytes: {three} of none {none} NULL {null}; pointer size {width}\n");
}

fn show_stream(p: &mut Program) {
    let bytes: Vec<String> = p.stream.iter().map(|byte| format!("{byte:02x}")).collect();
    say!(p, "  at {} bytes {}\n", p.position, bytes.join(" "));
}

fn stream(p: &mut Program) {
    let (stream, save, load) = (p.base + STREAM, p.base + SAVE, p.base + LOAD);
    let codes = [0, 1, 0x8000_4005, 2];
    let fresh = |p: &mut Program, bytes: &[u8], position: usize| (p.stream, p.position) = (bytes.to_vec(), position);
    for code in codes {
        (p.stop, p.code) = (21, code);
        let array = filled(p, &[11, 21, 31]);
        fresh(p, &[], 0);
        say!(p, "DPA_SaveStream with {code:08x} at the second:");
        let status = p.call(10, &[array, save, stream, 6]) as u32;
        say!(p, " -> {status:08x}\n");
        show_stream(p);
    }
    p.stop = 0;
    for (case, items, before) in [("of none", &[][..], &b""[..]), ("after six bytes", &[11, 21, 31], b"prefix")] {
        let array = filled(p, items);
        fresh(p, before, before.len());
        say!(p, "DPA_SaveStream {case}:");
        let status = p.call(10, &[array, save, stream, 6]) as u32;
        say!(p, " -> {status:08x}\n");
        show_stream(p);
    }
    let out = p.put(&[1; 8]);
    let bytes = |fields: &[u32]| fields.iter().flat_map(|field| field.to_le_bytes()).collect::<Vec<u8>>();
    let mut run = |p: &mut Program, what: String, bytes: &[u8]| {
        fresh(p, bytes, 0);
        say!(p, "{what}:");
        let status = p.call(9, &[out, load, stream, 6]) as u32;
        let (position, array) = (p.position, p.pointer_at(out));
        say!(p, " -> {status:08x} at {position}");
        show(p, array);
    };
    for code in codes {
        (p.stop, p.code) = (21, code);
        run(p, format!("DPA_LoadStream with {code:08x} at the second"), &bytes(&[24, 1, 3, 11, 21, 31]));
    }
    p.stop = 0;
    for (size, version, count, length) in [(24, 1, 3, 24), (12, 1, 3, 24), (24, 2, 3, 24), (12, 1, 0, 12), (24, 1, 3, 8), (24, 1, 3, 0), (100, 1, 3, 24)] {
        run(p, format!("DPA_LoadStream header {size} {version} {count}, {length} bytes"), &bytes(&[size, version, count, 11, 21, 31])[..length]);
    }
    let array = filled(p, &[11]);
    p.memory.write_ptr_at(out, 1).unwrap();
    for (ordinal, args) in [(9, [NULL, load, stream, 6]), (9, [out, NULL, stream, 6]), (9, [out, load, NULL, 6]), (10, [NULL, save, stream, 6]), (10, [array, NULL, stream, 6]), (10, [array, save, NULL, 6])] {
        assert_eq!(p.call(ordinal, &args) as u32, 0x8007_0057);
    }
    assert_eq!(p.pointer_at(out), 1, "untouched");
}

#[test]
fn pointer_arrays_answer_as_on_windows() {
    replay("dpa", dpa);
}

#[test]
fn structure_arrays_answer_as_on_windows() {
    replay("dsa", dsa);
}

#[test]
fn arrays_have_the_size_windows_gives() {
    replay("sizes", sizes);
}

#[test]
fn an_array_in_a_stream_is_written_and_read_as_on_windows() {
    replay("stream", stream);
}

/// cc2263.c "more": `room`s an array had by the pointers in it, as
/// `count:room` where it changed.
#[test]
fn a_pointer_array_grows_as_on_windows() {
    let mut lines = 0;
    for line in MEASURED.lines().filter_map(|line| line.strip_prefix("DPA room with grow ")) {
        let (grow, steps) = line.split_once(": ").unwrap();
        let mut room = 0;
        for step in steps.split_once(" down").unwrap().0.split(' ') {
            let (count, wanted) = step.split_once(':').unwrap();
            room = grown(room, grow.parse().unwrap(), count.parse().unwrap());
            assert_eq!(room, wanted.parse::<u64>().unwrap(), "grow {grow}, {count}");
        }
        lines += 1;
    }
    assert_eq!(lines, 5);
}
