//! The C++ exception helpers (#2386) against Windows' answers to
//! `fp2385.c` (testdata/cxx2386-windows-x64.txt and -x86): the records,
//! ThrowInfos and catch types of the probe built in memory, every kept
//! line replayed in a 64-bit and a 32-bit program, through the UCRT and
//! through MSVCRT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Calls};
use crate::win32::{msvcrt, msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/cxx2386-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/cxx2386-windows-x86.txt");

/// The image, whose base a 64-bit program's tables are relative to.
const BASE: u64 = 0x40_0000;
const D_INT: u64 = BASE + 0x1000;
const D_INT_TWIN: u64 = BASE + 0x1040;
const D_OBJ: u64 = BASE + 0x1080;
const D_BASE: u64 = BASE + 0x10C0;
const D_OTHER: u64 = BASE + 0x1100;
const C_INT: u64 = BASE + 0x1200;
const C_OBJ: u64 = BASE + 0x1220;
const C_BASE: u64 = BASE + 0x1240;
const C_OBJ_COPIED: u64 = BASE + 0x1260;
const CA_INT: u64 = BASE + 0x1300;
const CA_OBJ: u64 = BASE + 0x1310;
const CA_OBJ_COPIED: u64 = BASE + 0x1320;
const T_INT: u64 = BASE + 0x1400;
const T_OBJ: u64 = BASE + 0x1410;
const T_OBJ_PLAIN: u64 = BASE + 0x1420;
const T_OBJ_CONST: u64 = BASE + 0x1430;
const T_OBJ_COPIED: u64 = BASE + 0x1440;
const DESTRUCTOR: u64 = BASE + 0x2000;
const COPIER: u64 = BASE + 0x2010;
/// The objects thrown (A's is also the int 0x22222222), the records, an
/// EXCEPTION_POINTERS for each, the storages and the catch variable.
const OBJECT: u64 = 0x3000;
const OBJECT_B: u64 = 0x3010;
const RECORD_A: u64 = 0x4000;
const RECORD_B: u64 = 0x4100;
const RECORD: u64 = 0x4200;
const POINTERS: u64 = 0x4400;
const STORAGE: u64 = 0x5000;
const STORAGE_B: u64 = 0x4F00;
const COPY: u64 = 0x6000;

const CXX: u32 = 0xE06D_7363;
const ACCESS_VIOLATION: u32 = 0xC000_0005;

/// A program with the probe's tables, and which runtime it calls.
struct Program {
    ctx: ApiContext,
    m: Calls,
    wide: bool,
    msvcrt: bool,
}

impl Program {
    fn new(wide: bool, msvcrt: bool) -> Program {
        let (ctx, sparse) = if wide { x64() } else { x86() };
        let mut p = Program { ctx, m: Calls::new(sparse), wide, msvcrt };
        for (descriptor, name) in [(D_INT, ".H"), (D_INT_TWIN, ".H"), (D_OBJ, ".?AUObj@@"), (D_BASE, ".?AUBase@@"), (D_OTHER, ".?AUOther@@")] {
            let at = descriptor + if wide { 16 } else { 8 };
            p.m.write_bytes_at(at, &[name.as_bytes(), &[0]].concat()).unwrap();
        }
        // CatchableType: properties, type, mdisp, pdisp, vdisp, size, copy.
        let catchables = [
            (C_INT, [1, p.reference(D_INT), 0, u32::MAX, 0, 4, 0]),
            (C_OBJ, [0, p.reference(D_OBJ), 0, u32::MAX, 0, 8, 0]),
            (C_BASE, [0, p.reference(D_BASE), 4, u32::MAX, 0, 4, 0]),
            (C_OBJ_COPIED, [0, p.reference(D_OBJ), 0, u32::MAX, 0, 8, p.reference(COPIER)]),
        ];
        for (at, fields) in catchables {
            p.dwords(at, &fields);
        }
        let arrays = [(CA_INT, vec![C_INT]), (CA_OBJ, vec![C_OBJ, C_BASE]), (CA_OBJ_COPIED, vec![C_OBJ_COPIED])];
        for (at, types) in arrays {
            let mut fields = vec![types.len() as u32];
            fields.extend(types.iter().map(|&t| p.reference(t)));
            p.dwords(at, &fields);
        }
        // ThrowInfo: attributes, destructor, forward compatibility, types.
        let infos = [
            (T_INT, [0, 0, 0, p.reference(CA_INT)]),
            (T_OBJ, [0, p.reference(DESTRUCTOR), 0, p.reference(CA_OBJ)]),
            (T_OBJ_PLAIN, [0, 0, 0, p.reference(CA_OBJ)]),
            (T_OBJ_CONST, [1, p.reference(DESTRUCTOR), 0, p.reference(CA_OBJ)]),
            (T_OBJ_COPIED, [0, p.reference(DESTRUCTOR), 0, p.reference(CA_OBJ_COPIED)]),
        ];
        for (at, fields) in infos {
            p.dwords(at, &fields);
        }
        p.dwords(OBJECT, &[0x2222_2222, 0x1111_1111]);
        p.dwords(OBJECT_B, &[0x4444_4444, 0x3333_3333]);
        p.m.write_bytes_at(COPY, &[0x5A; 8]).unwrap();
        p
    }

    /// A table's reference to another: its offset in the image for a
    /// 64-bit program, its address for a 32-bit one.
    fn reference(&self, at: u64) -> u32 {
        if self.wide { (at - BASE) as u32 } else { at as u32 }
    }

    fn dwords(&mut self, at: u64, values: &[u32]) {
        for (index, value) in values.iter().enumerate() {
            self.m.write_u32_at(at + 4 * index as u64, *value).unwrap();
        }
    }

    fn size(&self) -> u64 {
        if self.wide { 8 } else { 4 }
    }

    /// An exception record at `at` with `count` parameters (`None`: as
    /// many as a C++ exception has), and its EXCEPTION_POINTERS; theirs.
    fn record(&mut self, at: u64, code: u32, magic: u32, object: u64, info: u64, count: Option<u32>) -> u64 {
        let usual = if self.wide { 4 } else { 3 };
        let (count_at, parameters) = if self.wide { (0x18, 0x20) } else { (0x10, 0x14) };
        self.dwords(at, &[code, 1]);
        self.m.write_u32_at(at + count_at, count.unwrap_or(usual)).unwrap();
        let base = if info != 0 && self.wide { BASE } else { 0 };
        for (index, value) in [u64::from(magic), object, info, base].into_iter().take(usual as usize).enumerate() {
            self.m.write_ptr_at(at + parameters + index as u64 * self.size(), value).unwrap();
        }
        let pointers = POINTERS + (at - RECORD_A) / 4;
        self.m.write_ptr_at(pointers, at).unwrap();
        self.m.write_ptr_at(pointers + self.size(), 0).unwrap();
        pointers
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let outcome = match (self.msvcrt, self.wide) {
            (false, true) => super::call(&self.ctx, &mut self.m, name, args),
            (false, false) => super::x86::call(&self.ctx, &mut self.m, name, &narrow),
            (true, true) => msvcrt64::call(&self.ctx, &mut self.m, name, args),
            (true, false) => msvcrt::call(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), &narrow),
        };
        outcome.unwrap_or_else(|| panic!("no {name}")).value
    }

    /// One of the thread's words, through the function a program reads
    /// it with.
    fn thread_word(&mut self, name: &str) -> u64 {
        let at = super::call(&self.ctx, &mut self.m, name, &[]).unwrap().wide.unwrap();
        if name == "__processing_throw" { u64::from(self.m.read_u32_at(at).unwrap()) } else { self.m.read_ptr_at(at).unwrap() }
    }

    /// The calls of the destructor so far, with their `this`.
    fn destroyed(&self) -> Vec<u64> {
        self.members(DESTRUCTOR).into_iter().map(|(this, _)| this).collect()
    }

    /// The calls of a member function: (`this`, its other arguments).
    fn members(&self, function: u64) -> Vec<(u64, Vec<u64>)> {
        let calls = self.m.calls.iter().enumerate().filter(|(_, call)| call.0 == function);
        calls
            .map(|(index, (_, args))| {
                if self.wide {
                    (args[0], args[1..].to_vec())
                } else {
                    (u64::from(self.m.this.get(index).copied().flatten().expect("this in ECX")), args.clone())
                }
            })
            .collect()
    }

    /// A word as the probe names it.
    fn named(&self, word: u64) -> String {
        let all_ones = if self.wide { u64::MAX } else { 0xFFFF_FFFF };
        let untouched = if self.wide { 0x5A5A_5A5A_5A5A_5A5A } else { 0x5A5A_5A5A };
        match word {
            0 => "0".into(),
            OBJECT => "A's object".into(),
            OBJECT_B => "B's object".into(),
            STORAGE => "the first storage".into(),
            RECORD_A => "record A".into(),
            RECORD_B => "record B".into(),
            w if w == untouched => "untouched".into(),
            w if w == all_ones => format!("{w:x}"),
            other => format!("{other:#x}?"),
        }
    }

    /// A storage's four words as the probe prints them.
    fn storage(&mut self, at: u64) -> String {
        let mut text = String::new();
        for index in 0..4 {
            let word = self.m.read_ptr_at(at + index * self.size()).unwrap();
            text.push_str(&format!("[{}]", self.named(word)));
        }
        text
    }

    /// The thread's words as the lines have them after `answer`'s result.
    fn check_words(&mut self, line: &str, answer: &str) {
        for (key, name) in [("current=", "__current_exception"), ("context=", "__current_exception_context")] {
            if let Some(expected) = field(answer, key) {
                let word = self.thread_word(name);
                assert_eq!(self.named(word), expected, "{key} of {line}");
            }
        }
        if let Some(expected) = field(answer, "processing=") {
            assert_eq!((self.thread_word("__processing_throw") as u32 as i32).to_string(), expected, "processing of {line}");
        }
    }
}

/// What follows `key` in an answer, up to the next field.
fn field<'a>(answer: &'a str, key: &str) -> Option<&'a str> {
    let rest = &answer[answer.find(key)? + key.len()..];
    let ends = [" current=", " context=", " processing=", " destructor calls=", " copy constructor calls=", " fault=", " copy="];
    let end = ends.iter().filter_map(|end| rest.find(end)).min().unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Windows' lines of a section, the 32-bit build's where it differs:
/// (what was done, the answer).
fn section(wide: bool, name: &str) -> Vec<(&'static str, &'static str)> {
    let parse = |text: &'static str| -> Vec<(&'static str, &'static str)> {
        let lines = text.lines().filter(|line| line.starts_with(&format!("{name} ucrtbase.dll ")));
        lines.map(|line| line[name.len() + " ucrtbase.dll ".len()..].rsplit_once(": ").unwrap()).collect()
    };
    let narrow = parse(X86);
    parse(X64).into_iter().map(|(what, answer)| if wide { (what, answer) } else { narrow.iter().copied().find(|n| n.0 == what).unwrap_or((what, answer)) }).collect()
}

fn answer(wide: bool, name: &str, what: &str) -> &'static str {
    section(wide, name).into_iter().find(|line| line.0 == what).unwrap_or_else(|| panic!("no line {what}")).1
}

/// The programs: the UCRT's in both widths, MSVCRT's 32-bit one.
fn programs() -> Vec<Program> {
    vec![Program::new(true, false), Program::new(false, false), Program::new(false, true)]
}

#[test]
fn destruct_exception_object_calls_the_destructor_windows_calls() {
    // (A 64-bit MSVCRT exports this one of them.)
    for (wide, msvcrt) in [(true, false), (false, false), (false, true), (true, true)] {
        let lines = section(wide, "destruct");
        assert_eq!(lines.len(), 16);
        for (what, answer) in lines {
            let mut p = Program::new(wide, msvcrt);
            let inner = &what[what.find('(').unwrap() + 1..what.rfind(',').unwrap()];
            let flag: u64 = what[what.rfind(',').unwrap() + 2..what.len() - 1].parse().unwrap();
            let usual = if wide { 4 } else { 3 };
            let (code, magic, object, info, count) = match inner {
                "a C++ exception with a destructor" => (CXX, 0x1993_0520, OBJECT, T_OBJ, None),
                "a C++ exception without a destructor" => (CXX, 0x1993_0520, OBJECT, T_OBJ_PLAIN, None),
                "a C++ exception that is an int" => (CXX, 0x1993_0520, OBJECT, T_INT, None),
                "a C++ exception with no throw information" => (CXX, 0x1993_0520, OBJECT, 0, None),
                "a C++ exception with no object" => (CXX, 0x1993_0520, 0, T_OBJ, None),
                "an access violation with the same parameters" => (ACCESS_VIOLATION, 0x1993_0520, OBJECT, T_OBJ, None),
                "one parameter fewer" => (CXX, 0x1993_0520, OBJECT, T_OBJ, Some(usual - 1)),
                "one parameter more" => (CXX, 0x1993_0520, OBJECT, T_OBJ, Some(usual + 1)),
                "no parameters" => (CXX, 0x1993_0520, OBJECT, T_OBJ, Some(0)),
                "NULL" => (0, 0, 0, 0, None),
                magic => (CXX, u32::from_str_radix(magic.strip_prefix("magic ").unwrap(), 16).unwrap(), OBJECT, T_OBJ, None),
            };
            let record = if inner == "NULL" {
                0
            } else {
                p.record(RECORD_A, code, magic, object, info, count);
                RECORD_A
            };
            p.call("__DestructExceptionObject", &[record, flag]);
            let calls = p.destroyed();
            let this = match calls.first() {
                Some(&OBJECT) => "the object",
                _ => "NULL",
            };
            assert_eq!(format!("destructor calls={} this={this} fault=0", calls.len()), answer, "{what}, wide {wide}, MSVCRT {msvcrt}");
        }
    }
}

#[test]
fn the_exception_filter_takes_what_a_catch_takes_and_fills_its_variable() {
    for mut p in programs() {
        let wide = p.wide;
        let lines = section(wide, "cxxfilter");
        assert_eq!(lines.len(), 22);
        for (what, answer) in lines {
            p.m.calls.clear();
            p.m.this.clear();
            p.m.write_bytes_at(COPY, &[0x5A; 8]).unwrap();
            let processing = super::call(&p.ctx, &mut p.m, "__processing_throw", &[]).unwrap().wide.unwrap();
            p.m.write_u32_at(processing, 0).unwrap();
            let (thrown, catch) = what["__CxxExceptionFilter(".len()..what.len() - 1].split_once(", catch ").unwrap();
            let pointers = match thrown {
                "NULL" => 0,
                "an access violation" => p.record(RECORD, ACCESS_VIOLATION, 0x1993_0520, OBJECT, T_OBJ, None),
                "an Obj" => p.record(RECORD, CXX, 0x1993_0520, OBJECT, T_OBJ, None),
                "an Obj with a copy constructor" => p.record(RECORD, CXX, 0x1993_0520, OBJECT, T_OBJ_COPIED, None),
                "a const Obj" => p.record(RECORD, CXX, 0x1993_0520, OBJECT, T_OBJ_CONST, None),
                "an int" => p.record(RECORD, CXX, 0x1993_0520, OBJECT, T_INT, None),
                "a rethrow with nothing being handled" => p.record(RECORD, CXX, 0x1993_0520, 0, 0, None),
                other => panic!("{other}"),
            };
            let (type_, flags) = match catch {
                "(...)" => (0, 0),
                "(...) flagged 0x40" => (0, 0x40),
                "(Obj)" => (D_OBJ, 0),
                "(Obj &)" => (D_OBJ, 8),
                "(const Obj &)" => (D_OBJ, 9),
                "(Base)" => (D_BASE, 0),
                "(Base &)" => (D_BASE, 8),
                "(Other)" => (D_OTHER, 0),
                "(int)" => (D_INT, 0),
                "(int) of another descriptor with the name" => (D_INT_TWIN, 0),
                "(int &)" => (D_INT, 8),
                other => panic!("{other}"),
            };
            let result = p.call("__CxxExceptionFilter", &[pointers, type_, flags, COPY]);
            assert_eq!(result.to_string(), answer.split(' ').next().unwrap(), "{what}");
            let copies = p.members(COPIER);
            let expected_copies: usize = field(answer, "copy constructor calls=").unwrap().split(' ').next().unwrap().parse().unwrap();
            assert_eq!(copies.len(), expected_copies, "{what}");
            let bytes = p.m.read_bytes_at(COPY, 8).unwrap();
            let address = p.m.read_ptr_at(COPY).unwrap();
            match field(answer, "copy=").unwrap() {
                "untouched" => assert_eq!(bytes, [0x5A; 8], "{what}"),
                "the object's address" => assert_eq!(address, OBJECT, "{what}"),
                "the object's address + 4" => assert_eq!(address, OBJECT + 4, "{what}"),
                // The copy constructor's work: called on the variable,
                // from the object.
                _ if expected_copies == 1 => assert_eq!(copies, [(COPY, vec![OBJECT])], "{what}"),
                hex => assert_eq!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(), hex, "{what}"),
            }
            p.check_words(what, answer);
            assert!(p.destroyed().is_empty(), "{what}");
        }
    }
}

#[test]
fn exception_objects_are_registered_and_unregistered_as_windows_does() {
    for mut p in programs() {
        let wide = p.wide;
        let say = |what: &str| answer(wide, "cxx", what);
        let first = |answer: &str| answer.split(' ').next().unwrap().to_string();
        let size = p.call("__CxxQueryExceptionSize", &[]);
        assert_eq!(size.to_string(), say("__CxxQueryExceptionSize"));
        let a = p.record(RECORD_A, CXX, 0x1993_0520, OBJECT, T_OBJ, None);
        let b = p.record(RECORD_B, CXX, 0x1993_0520, OBJECT_B, T_OBJ, None);
        let plain = p.record(RECORD, ACCESS_VIOLATION, 0x1993_0520, OBJECT, T_OBJ, None);
        let rethrow = p.record(RECORD + 0x100, CXX, 0x1993_0520, 0, 0, None);

        for (what, pointers) in [("a C++ exception", a), ("a rethrow", rethrow), ("an access violation", plain), ("NULL", 0)] {
            let what = format!("__CxxDetectRethrow({what})");
            let answer = say(&what);
            assert_eq!(p.call("__CxxDetectRethrow", &[pointers]).to_string(), first(answer), "{what}");
            p.check_words(&what, answer);
        }

        let register = |p: &mut Program, what: &str, pointers: u64, storage: u64, key: &str| {
            let answer = say(what);
            p.m.write_bytes_at(storage, &[0x5A; 32]).unwrap();
            assert_eq!(p.call("__CxxRegisterExceptionObject", &[pointers, storage]).to_string(), first(answer), "{what}");
            let words = &answer[answer.find(key).unwrap() + key.len()..];
            assert_eq!(p.storage(storage), words[..words.find("] ").unwrap() + 1], "{what}");
            p.check_words(what, answer);
        };
        let unregister = |p: &mut Program, what: &str, storage: u64, rethrow: u64, destroyed: &[u64]| {
            let answer = say(what);
            let before = p.destroyed().len();
            p.call("__CxxUnregisterExceptionObject", &[storage, rethrow]);
            assert_eq!(p.destroyed()[before..], *destroyed, "{what}");
            p.check_words(what, answer);
        };
        register(&mut p, "__CxxRegisterExceptionObject(A, storage)", a, STORAGE, "storage=");
        register(&mut p, "__CxxRegisterExceptionObject(B, storage B) in a frame below the first's", b, STORAGE_B, "storage B=");
        unregister(&mut p, "__CxxUnregisterExceptionObject(storage B, 0)", STORAGE_B, 0, &[OBJECT_B]);
        unregister(&mut p, "__CxxUnregisterExceptionObject(storage, 0)", STORAGE, 0, &[OBJECT]);
        p.call("__CxxRegisterExceptionObject", &[a, STORAGE]);
        unregister(&mut p, "register A, __CxxUnregisterExceptionObject(storage, 1)", STORAGE, 1, &[]);

        // Another exception than a C++ one is registered without an
        // object (Windows' line of it prints the record's address).
        p.m.write_bytes_at(STORAGE, &[0x5A; 32]).unwrap();
        assert_eq!(p.call("__CxxRegisterExceptionObject", &[plain, STORAGE]), 1);
        assert_eq!(p.storage(STORAGE), "[0][0][0][0]");
        assert_eq!(p.thread_word("__current_exception"), RECORD);
        unregister(&mut p, "then __CxxUnregisterExceptionObject(storage, 0)", STORAGE, 0, &[]);

        register(&mut p, "__CxxRegisterExceptionObject(NULL, storage)", 0, STORAGE, "storage=");
        unregister(&mut p, "then __CxxUnregisterExceptionObject(storage, 0)", STORAGE, 0, &[]);
        assert_eq!(p.destroyed(), [OBJECT_B, OBJECT], "each object destroyed once");
    }
}

#[test]
fn a_rethrow_stands_for_the_exception_being_handled() {
    for mut p in programs() {
        let wide = p.wide;
        let a = p.record(RECORD_A, CXX, 0x1993_0520, OBJECT, T_OBJ, None);
        let rethrow = p.record(RECORD + 0x100, CXX, 0x1993_0520, 0, 0, None);
        let lines = section(wide, "cxxnested");
        assert_eq!(lines.len(), 3);
        assert_eq!(p.call("__CxxRegisterExceptionObject", &[a, STORAGE]), 1);
        p.check_words(lines[0].0, lines[0].1);
        // catch (Obj &) of `throw;`: the object of A.
        assert_eq!(p.call("__CxxExceptionFilter", &[rethrow, D_OBJ, 8, COPY]), 1, "{}", lines[1].0);
        assert_eq!(p.m.read_ptr_at(COPY).unwrap(), OBJECT);
        p.check_words(lines[1].0, lines[1].1);
        assert_eq!(p.call("__CxxDetectRethrow", &[rethrow]), 1, "{}", lines[2].0);
        p.check_words(lines[2].0, lines[2].1);
    }
}

/// `__AdjustPointer` (#2551), which `std::exception_ptr` finds the base
/// class to copy with: mdisp alone, and through a virtual base table.
#[test]
fn an_object_is_found_as_its_base_class() {
    for (wide, msvcrt) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut p = Program::new(wide, msvcrt);
        assert_eq!(p.call("__AdjustPointer", &[OBJECT, C_BASE + 8]), OBJECT as u32 + 4);
        // The object's vbtable pointer is at 16; the table's entry at 4
        // says the base is 0x28 past that pointer.
        let (object, vbtable, displacement) = (0x3100, 0x3200, 0x3300);
        p.m.write_ptr_at(object + 16, vbtable).unwrap();
        p.dwords(vbtable, &[0, 0x28]);
        p.dwords(displacement, &[8, 16, 4]);
        assert_eq!(p.call("__AdjustPointer", &[object, displacement]), object as u32 + 8 + 16 + 0x28, "wide {wide}, msvcrt {msvcrt}");
    }
}

/// A 64-bit program's storage registered above the last is not linked to
/// it (the probe's second run ended in Windows' unregistering for that).
#[test]
fn a_64_bit_storage_above_the_last_one_is_not_linked() {
    let mut p = Program::new(true, false);
    let a = p.record(RECORD_A, CXX, 0x1993_0520, OBJECT, T_OBJ, None);
    let b = p.record(RECORD_B, CXX, 0x1993_0520, OBJECT_B, T_OBJ, None);
    p.call("__CxxRegisterExceptionObject", &[a, STORAGE_B]);
    p.call("__CxxRegisterExceptionObject", &[b, STORAGE]);
    assert_eq!(p.storage(STORAGE), "[B's object][0][record A][0]");
    let mut narrow = Program::new(false, false);
    let a = narrow.record(RECORD_A, CXX, 0x1993_0520, OBJECT, T_OBJ, None);
    let b = narrow.record(RECORD_B, CXX, 0x1993_0520, OBJECT_B, T_OBJ, None);
    narrow.call("__CxxRegisterExceptionObject", &[a, STORAGE]);
    narrow.call("__CxxRegisterExceptionObject", &[b, STORAGE_B]);
    assert_eq!(narrow.storage(STORAGE_B), "[B's object][the first storage][record A][0]");
}
