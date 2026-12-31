//! The C++ classes and run-time functions of #2327 against Windows'
//! answers to `cxx2327.c` (testdata/cxx2327-windows-x86.txt; -x64 has the
//! lines a 64-bit build printed otherwise).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::cxx_classes::{self, Class};
use crate::kernel::memory::read_cstr_at;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/cxx2327-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/cxx2327-windows-x86.txt");

const CLASSES: [(&str, Class); 5] = [
    ("exception", Class::Exception),
    ("bad_cast", Class::BadCast),
    ("bad_typeid", Class::BadTypeid),
    ("__non_rtti_object", Class::NonRtti),
    ("type_info", Class::TypeInfo),
];

/// Where the tests put their own objects and texts.
const SCRATCH: u64 = 0x2000;

struct Env {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
    next: u64,
}

fn both() -> [Env; 2] {
    let ((mut ctx32, m32), (mut ctx64, m64)) = (x86(), x64());
    // Where the functions the vtables name get their addresses.
    for ctx in [&mut ctx32, &mut ctx64] {
        ctx.builtin = ::std::rc::Rc::new(::std::collections::HashMap::from([("__dynamic_base".to_string(), 0x7000_0000)]));
    }
    [Env { ctx: ctx32, m: m32, wide: false, next: SCRATCH }, Env { ctx: ctx64, m: m64, wide: true, next: SCRATCH }]
}

impl Env {
    fn p(&self) -> u64 {
        if self.wide { 8 } else { 4 }
    }

    /// What Windows printed after `key: ` (a 64-bit build's own line when
    /// it differed).
    fn answer(&self, key: &str) -> &'static str {
        let prefix = format!("{key}: ");
        let find = |text: &'static str| text.lines().find_map(|l| l.strip_prefix(prefix.as_str()));
        (if self.wide { find(X64) } else { None }).or_else(|| find(X86)).unwrap_or_else(|| panic!("no line {key}"))
    }

    fn bits(&self) -> &'static str {
        if self.wide { "64-bit" } else { "32-bit" }
    }

    /// Zeroed room of `size` bytes.
    fn room(&mut self, size: u64) -> u64 {
        let at = self.next;
        self.next += (size + 15) & !15;
        self.m.write_bytes_at(at, &vec![0; size as usize]).unwrap();
        at
    }

    fn text(&mut self, text: &str) -> u64 {
        let at = self.room(text.len() as u64 + 1);
        self.m.write_bytes_at(at, text.as_bytes()).unwrap();
        at
    }

    fn pointer_to(&mut self, value: u64) -> u64 {
        let at = self.room(8);
        self.m.write_ptr_at(at, value).unwrap();
        at
    }

    fn string(&mut self, at: u64) -> String {
        String::from_utf8_lossy(&read_cstr_at(&mut self.m, at)).into_owned()
    }

    /// A member function's name in this build.
    fn name(&self, prefix: &str, class: &str, x86: &str, x64: &str) -> String {
        format!("{prefix}{class}@@{}", if self.wide { x64 } else { x86 })
    }

    /// MSVCRT's function `name` as the program's import calls it; a
    /// 32-bit member function has to remove its arguments and `this`.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        if self.wide {
            return crate::win32::msvcrt64::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap();
        }
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let import = ImportName::ByName(name.into());
        assert_eq!(crate::win32::msvcrt::arg_count(name), Some(args.len()), "{name}'s arguments");
        let outcome = crate::win32::msvcrt::call(&self.ctx, &mut self.m, &import, &narrow).unwrap_or_else(|| panic!("{name}"));
        let member = cxx_classes::member_arg_count(name).is_some();
        assert_eq!(outcome.arg_count, if member { args.len() } else { 0 }, "{name}: what it removes from the stack");
        u64::from(outcome.value)
    }

    fn ucrt(&mut self, name: &str, args: &[u64]) -> u64 {
        let value = crate::win32::ucrt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap();
        if self.wide { value } else { value & 0xFFFF_FFFF }
    }

    fn table(&mut self, class: Class) -> u64 {
        cxx_classes::vtable(&self.ctx, &mut self.m, class)
    }

    fn ptr(&mut self, at: u64) -> u64 {
        self.m.read_ptr_at(at).unwrap()
    }

    fn u32(&mut self, at: u64) -> u32 {
        self.m.read_u32_at(at).unwrap()
    }

    /// `vt=CLASS name="TEXT" (its own) free=N` of the exception at `object`.
    fn describe(&mut self, object: u64, given: u64) -> String {
        let p = self.p();
        let table = self.ptr(object);
        let class = CLASSES.into_iter().find(|&(_, class)| self.table(class) == table).map_or("other", |(name, _)| name);
        let name = self.ptr(object + p);
        let free = self.u32(object + 2 * p);
        let name = match name {
            0 => String::from("name=NULL"),
            at => format!("name=\"{}\" ({})", self.string(at), if at == given { "the one given" } else { "its own" }),
        };
        format!("vt={class} {name} free={free}")
    }

    fn this(&self, value: u64, object: u64) -> &'static str {
        let _ = self;
        if value == object { "this" } else { "other" }
    }

    /// The locator, hierarchy and base class lines of `table`'s run-time
    /// type information.
    fn rtti(&mut self, table: u64) -> (String, String, Vec<String>) {
        let p = self.p();
        let type_info = self.table(Class::TypeInfo);
        let locator = self.ptr(table - p);
        let fields: Vec<u64> = (0..6).map(|i| u64::from(self.u32(locator + 4 * i))).collect();
        let (descriptor, hierarchy) = (fields[3], fields[4]);
        let type_line = |e: &mut Self, descriptor: u64| e.string(descriptor + 2 * p);
        let mut line = format!(
            "signature={} offset={} cdoffset={} type={} vt={} spare={}",
            fields[0],
            fields[1],
            fields[2],
            type_line(self, descriptor),
            if self.ptr(descriptor) == type_info { "type_info" } else { "other" },
            if self.ptr(descriptor + p) == 0 { "NULL" } else { "set" },
        );
        if self.wide {
            line.push_str(if fields[5] == locator { " self=the locator" } else { " self=other" });
        }
        let count = u64::from(self.u32(hierarchy + 8));
        let list = u64::from(self.u32(hierarchy + 12));
        let hierarchy_line = format!("signature={} attributes={} bases={count}", self.u32(hierarchy), self.u32(hierarchy + 4));
        let bases = (0..count)
            .map(|index| {
                let base = u64::from(self.u32(list + 4 * index));
                let descriptor = u64::from(self.u32(base));
                format!(
                    "type={} contained={} mdisp={} pdisp={} vdisp={} attributes={:#x} hierarchy={}",
                    type_line(self, descriptor),
                    self.u32(base + 4),
                    self.u32(base + 8),
                    self.u32(base + 12) as i32,
                    self.u32(base + 16),
                    self.u32(base + 20),
                    if u64::from(self.u32(base + 24)) == hierarchy { "the same" } else { "another" },
                )
            })
            .collect();
        (line, hierarchy_line, bases)
    }

    fn check_rtti(&mut self, section: &str, class: &str, table: u64) {
        let (locator, hierarchy, bases) = self.rtti(table);
        let bits = self.bits();
        assert_eq!(locator, self.answer(&format!("{section} msvcrt.dll rtti {class}")), "{bits}");
        assert_eq!(hierarchy, self.answer(&format!("{section} msvcrt.dll rtti {class} hierarchy")), "{bits}");
        for (index, base) in bases.iter().enumerate() {
            assert_eq!(base, self.answer(&format!("{section} msvcrt.dll rtti {class} base {index}")), "{bits}");
        }
    }

    /// What the last exception thrown from the run-time was:
    /// `threw 0xe06d7363 .?AVbad_cast@@ "TEXT"`, and forgotten.
    fn thrown(&mut self) -> String {
        let p = self.p();
        let block = u64::from(super::static_block(&self.ctx, &mut self.m, cxx_classes::THROWN, 16));
        let (object, info) = (self.m.read_u64_at(block).unwrap(), self.m.read_u64_at(block + 8).unwrap());
        self.m.write_bytes_at(block, &[0; 16]).unwrap();
        if object == 0 {
            return String::from("nothing thrown");
        }
        // The first type a handler may catch it as: its own.
        let catchables = u64::from(self.u32(info + 12));
        let catchable = u64::from(self.u32(catchables + 4));
        let descriptor = u64::from(self.u32(catchable + 4));
        let what = self.ptr(object + p);
        format!("threw 0xe06d7363 {} \"{}\"", self.string(descriptor + 2 * p), self.string(what))
    }
}

#[test]
fn the_exception_classes_are_laid_out_and_behave_as_on_windows() {
    for mut e in both() {
        let p = e.p();
        let bits = e.bits();
        let key = |what: &str| format!("classes msvcrt.dll {what}");
        let hello = e.text("hello");
        let reference = e.pointer_to(hello);
        let null = e.pointer_to(0);
        let ctor = |e: &Env, class: &str, x86: &str, x64: &str| e.name("??0", class, x86, x64);
        let what = e.name("?what@", "exception", "UBEPBDXZ", "UEBAPEBDXZ");
        let exception_table = e.table(Class::Exception);

        // exception(): no name.
        let plain = e.room(3 * p);
        let name = ctor(&e, "exception", "QAE@XZ", "QEAA@XZ");
        let returned = e.call(&name, &[plain]);
        assert_eq!(e.describe(plain, hello), e.answer(&key("exception()")), "{bits}");
        assert_eq!(e.this(returned, plain), e.answer(&key("exception() returns")));
        let text = e.call(&what, &[plain]);
        assert_eq!(format!("\"{}\"", e.string(text)), e.answer(&key("exception().what")));

        // exception(const char *const &): its own copy, at the offsets
        // Windows has the fields at.
        let named = e.room(3 * p);
        let from_reference = ctor(&e, "exception", "QAE@ABQBD@Z", "QEAA@AEBQEBD@Z");
        let returned = e.call(&from_reference, &[named, reference]);
        assert_eq!(e.describe(named, hello), e.answer(&key("exception(&text)")), "{bits}");
        assert_eq!(e.this(returned, named), e.answer(&key("exception(&text) returns")));
        assert_eq!(format!("{} {}", 3 * p, 2 * p), e.answer(&key("exception sizes")), "{bits}: the flag follows the name");
        let text = e.call(&what, &[named]);
        let its_name = if text == e.ptr(named + p) { " its name" } else { "" };
        assert_eq!(format!("\"{}\"{its_name}", e.string(text)), e.answer(&key("exception(&text).what")));

        // A copy, the destructor, an assignment.
        let copy = e.room(3 * p);
        let copy_ctor = ctor(&e, "exception", "QAE@ABV0@@Z", "QEAA@AEBV0@@Z");
        let returned = e.call(&copy_ctor, &[copy, named]);
        assert_eq!(e.describe(copy, hello), e.answer(&key("copy of exception(&text)")), "{bits}");
        assert_ne!(e.ptr(copy + p), e.ptr(named + p), "a copy of its own");
        assert_eq!(e.this(returned, copy), e.answer(&key("copy returns")));
        let before = e.ptr(copy + p);
        let destructor = e.name("??1", "exception", "UAE@XZ", "UEAA@XZ");
        e.call(&destructor, &[copy]);
        let kept = if e.ptr(copy + p) == before { "name kept" } else { "name changed" };
        let table = if e.ptr(copy) == exception_table { "exception" } else { "other" };
        assert_eq!(format!("vt={table} {kept} free={}", e.u32(copy + 2 * p)), e.answer(&key("destructor")), "{bits}");
        let assign = e.name("??4", "exception", "QAEAAV0@ABV0@@Z", "QEAAAEAV0@AEBV0@@Z");
        let returned = e.call(&assign, &[plain, named]);
        assert_eq!(e.describe(plain, hello), e.answer(&key("assigned exception(&text)")), "{bits}");
        assert_eq!(e.this(returned, plain), e.answer(&key("assignment returns")));
        e.call(&assign, &[plain, plain]);
        assert_eq!(e.describe(plain, hello), e.answer(&key("assigned itself")), "{bits}");

        // A NULL text; the constructor that keeps the pointer.
        let empty = e.room(3 * p);
        e.call(&from_reference, &[empty, null]);
        assert_eq!(e.describe(empty, hello), e.answer(&key("exception(&NULL)")));
        let text = e.call(&what, &[empty]);
        assert_eq!(format!("\"{}\"", e.string(text)), e.answer(&key("exception(&NULL).what")));
        let keep = ctor(&e, "exception", "QAE@ABQBDH@Z", "QEAA@AEBQEBDH@Z");
        for flag in [1, 0] {
            let kept = e.room(3 * p);
            e.call(&keep, &[kept, reference, flag]);
            assert_eq!(e.describe(kept, hello), e.answer(&key(&format!("exception(&text, {flag})"))), "{bits}");
            if flag == 0 {
                let copy = e.room(3 * p);
                e.call(&copy_ctor, &[copy, kept]);
                assert_eq!(e.describe(copy, hello), e.answer(&key("copy of exception(&text, 0)")), "{bits}");
                let target = e.room(3 * p);
                e.call(&ctor(&e, "exception", "QAE@XZ", "QEAA@XZ"), &[target]);
                e.call(&assign, &[target, kept]);
                assert_eq!(e.describe(target, hello), e.answer(&key("assigned exception(&text, 0)")), "{bits}");
            }
        }

        // The vtable: the deleting destructor and `what`.
        let deleting = e.name("??_E", "exception", "UAEPAXI@Z", "UEAAPEAXI@Z");
        let (first, second) = (e.ptr(exception_table), e.ptr(exception_table + p));
        let (deleting_at, what_at) = (cxx_classes::function(&e.ctx, &mut e.m, &deleting), cxx_classes::function(&e.ctx, &mut e.m, &what));
        assert!(first != 0 && second != 0 && first != second, "{bits}: the vtable's two functions");
        assert_eq!((first, second), (deleting_at, what_at), "{bits}");
        if !e.wide {
            // (A 64-bit MSVCRT does not export its deleting destructors.)
            assert_eq!(e.answer(&key("exception vtable")), "[0]=vector deleting [1]=what");
            assert_eq!(e.answer(&key("exception deleting destructors")), "scalar exported vector exported");
            assert!(crate::win32::msvcrt::thiscall_native("msvcrt.dll", "??_Gexception@@UAEPAXI@Z").is_some());
        }
        let returned = e.call(&deleting, &[empty, 0]);
        let table = if e.ptr(empty) == exception_table { "exception" } else { "other" };
        assert_eq!(format!("{} vt={table}", e.this(returned, empty)), e.answer(&key("vt[0](0)")));
        let heap = e.ucrt("malloc", &[3 * p]);
        e.call(&from_reference, &[heap, reference]);
        let returned = e.call(&deleting, &[heap, 1]);
        assert_eq!(e.this(returned, heap), e.answer(&key("vt[0](1)")));
        for flags in [2, 3] {
            // Two of them, their count before them.
            let block = e.ucrt("malloc", &[p + 6 * p]);
            e.m.write_ptr_at(block, 2).unwrap();
            for index in 0..2 {
                e.call(&from_reference, &[block + p + index * 3 * p, reference]);
            }
            let returned = e.call(&deleting, &[block + p, flags]);
            let which = if returned == block { "the block" } else { "other" };
            assert_eq!(which, e.answer(&key(&format!("vt[0]({flags}) of two"))), "{bits}");
            assert_eq!(e.ptr(block + p + 3 * p), exception_table, "both destroyed");
        }
        e.check_rtti("classes", "exception", exception_table);

        // The classes derived from it.
        for (class, kind) in &CLASSES[1..4] {
            let table = e.table(*kind);
            assert!(table != exception_table);
            let slot = if e.ptr(table + p) == e.ptr(exception_table + p) { "[1]=exception's what" } else { "[1]=other" };
            assert_eq!(slot, e.answer(&key(&format!("{class} vtable"))));
            e.check_rtti("classes", class, table);
            let object = e.room(3 * p);
            let from_text = ctor(&e, class, "QAE@PBD@Z", "QEAA@PEBD@Z");
            let returned = e.call(&from_text, &[object, hello]);
            assert_eq!(e.describe(object, hello), e.answer(&key(&format!("{class}(text)"))), "{bits}");
            assert_eq!(e.this(returned, object), e.answer(&key(&format!("{class}(text) returns"))));
            let text = e.call(&what, &[object]);
            assert_eq!(format!("\"{}\"", e.string(text)), e.answer(&key(&format!("{class}(text).what"))));
            let copy = e.room(3 * p);
            e.call(&ctor(&e, class, "QAE@ABV0@@Z", "QEAA@AEBV0@@Z"), &[copy, object]);
            assert_eq!(e.describe(copy, hello), e.answer(&key(&format!("copy of {class}(text)"))), "{bits}");
            let before = e.ptr(copy + p);
            e.call(&e.name("??1", class, "UAE@XZ", "UEAA@XZ"), &[copy]);
            let kept = if e.ptr(copy + p) == before { "name kept" } else { "name changed" };
            let after = if e.ptr(copy) == exception_table { "exception" } else { "other" };
            assert_eq!(format!("vt={after} {kept} free={}", e.u32(copy + 2 * p)), e.answer(&key(&format!("{class} destructor"))));
            let other = e.text("other");
            let target = e.room(3 * p);
            e.call(&from_text, &[target, other]);
            let returned = e.call(&e.name("??4", class, "QAEAAV0@ABV0@@Z", "QEAAAEAV0@AEBV0@@Z"), &[target, object]);
            assert_eq!(e.describe(target, hello), e.answer(&key(&format!("assigned {class}(text)"))), "{bits}");
            assert_eq!(e.this(returned, target), e.answer(&key(&format!("{class} assignment returns"))));
            if *kind != Class::NonRtti {
                // The default constructor closure.
                let object = e.room(3 * p);
                e.call(&e.name("??_F", class, "QAEXXZ", "QEAAXXZ"), &[object]);
                assert_eq!(e.describe(object, hello), e.answer(&key(&format!("{class} default"))), "{bits}");
            }
        }
        let object = e.room(3 * p);
        e.call(&ctor(&e, "bad_cast", "QAE@ABQBD@Z", "QEAA@AEBQEBD@Z"), &[object, reference]);
        assert_eq!(e.describe(object, hello), e.answer(&key("bad_cast(&text)")), "{bits}");
    }
}

/// A `type_info` (or the UCRT's type data, which has no vtable) for
/// `decorated`.
fn type_object(e: &mut Env, decorated: &str, with_table: bool) -> u64 {
    let p = e.p();
    let head = if with_table { 2 * p } else { p };
    let object = e.room(head + decorated.len() as u64 + 1);
    if with_table {
        let table = e.table(Class::TypeInfo);
        e.m.write_ptr_at(object, table).unwrap();
    }
    e.m.write_bytes_at(object + head, decorated.as_bytes()).unwrap();
    object
}

/// The `KIND "DECORATED" -> "TEXT"` lines under `prefix`.
fn name_lines(prefix: &str) -> Vec<(&'static str, &'static str)> {
    X86.lines()
        .filter_map(|line| line.strip_prefix(prefix)?.strip_prefix('"')?.strip_suffix('"')?.split_once("\" -> \""))
        .collect()
}

#[test]
fn a_type_info_names_and_compares_as_on_windows() {
    for mut e in both() {
        let p = e.p();
        let bits = e.bits();
        let key = |what: &str| format!("typeinfo msvcrt.dll {what}");
        let name = e.name("?name@", "type_info", "QBEPBDXZ", "QEBAPEBDXZ");
        let raw_name = e.name("?raw_name@", "type_info", "QBEPBDXZ", "QEBAPEBDXZ");
        let destructor = e.name("??1", "type_info", "UAE@XZ", "UEAA@XZ");
        let table = e.table(Class::TypeInfo);
        e.check_rtti("typeinfo", "type_info", table);

        let object = type_object(&mut e, ".?AVtest1@@", true);
        let text = e.call(&name, &[object]);
        let kept = if e.ptr(object + p) == text { "in the object" } else { "elsewhere" };
        assert_eq!(format!("\"{}\" kept={kept}", e.string(text)), e.answer(&key("name")), "{bits}");
        let again = e.call(&name, &[object]);
        assert_eq!(if again == text { "the same string" } else { "another" }, e.answer(&key("name again")));
        let raw = e.call(&raw_name, &[object]);
        assert_eq!(format!("name at {p}, mangled at {}", raw - object), e.answer(&key("type_info sizes")), "{bits}");
        assert_eq!(e.string(raw), ".?AVtest1@@");
        for line in ["destructor", "destructor again"] {
            e.m.write_ptr_at(object, 0).unwrap();
            e.call(&destructor, &[object]);
            let kept = if e.ptr(object + p) == text { "name kept" } else { "name changed" };
            let table = if e.ptr(object) == table { "vt=type_info " } else { "vt=other " };
            assert_eq!(format!("{}{kept}", if line == "destructor" { table } else { "" }), e.answer(&key(line)), "{bits}");
        }
        if !e.wide {
            let deleting = e.call("??_Gtype_info@@UAEPAXI@Z", &[object, 0]);
            let kept = if e.ptr(object + p) == text { "name kept" } else { "name changed" };
            assert_eq!(format!("{} {kept}", e.this(deleting, object)), e.answer(&key("vt[0](0)")));
        }

        let equal = e.name("??8", "type_info", "QBEHABV0@@Z", "QEBAHAEBV0@@Z");
        let differ = e.name("??9", "type_info", "QBEHABV0@@Z", "QEBAHAEBV0@@Z");
        let before = e.name("?before@", "type_info", "QBEHABV1@@Z", "QEBAHAEBV1@@Z");
        let mut compared = 0;
        for line in X86.lines().filter_map(|line| line.strip_prefix("typeinfo msvcrt.dll compare \"")) {
            let (names, result) = line.split_once("\": ").unwrap();
            let (left, right) = names.split_once("\" \"").unwrap();
            let (a, b) = (type_object(&mut e, left, true), type_object(&mut e, right, true));
            let line = format!("== {} != {} before {}", e.call(&equal, &[a, b]), e.call(&differ, &[a, b]), e.call(&before, &[a, b]));
            assert_eq!(line, result, "{bits}: {left} {right}");
            assert_eq!((e.call(&equal, &[a, a]), e.call(&before, &[a, a])), (1, 0), "{bits}: with itself");
            compared += 1;
        }
        assert_eq!(compared, 7, "the measured comparisons");

        let names = name_lines("typeinfo msvcrt.dll name ");
        assert!(names.len() > 65, "the measured names: {}", names.len());
        for (decorated, readable) in names {
            let object = type_object(&mut e, decorated, true);
            let text = e.call(&name, &[object]);
            assert_eq!(e.string(text), readable, "{bits}: {decorated}");
            // The UCRT's `__std_type_info_name` reads the same.
            let data = type_object(&mut e, decorated, false);
            let list = e.room(16);
            let text = e.ucrt("__std_type_info_name", &[data, list]);
            assert_eq!(e.string(text), readable, "{bits}: {decorated} (__std_type_info_name)");
        }
    }
}

#[test]
fn the_run_time_finds_types_casts_and_throws_as_on_windows() {
    for mut e in both() {
        let p = e.p();
        let bits = e.bits();
        let key = |what: &str| format!("runtime msvcrt.dll {what}");
        let x = e.text("x");
        let cast = e.room(3 * p);
        e.call(&e.name("??0", "bad_cast", "QAE@PBD@Z", "QEAA@PEBD@Z"), &[cast, x]);
        let plain = e.room(3 * p);
        e.call(&e.name("??0", "exception", "QAE@XZ", "QEAA@XZ"), &[plain]);
        let no_table = e.room(2 * p);
        let type_of = |e: &mut Env, class: Class| {
            let table = e.table(class);
            let locator = e.ptr(table - p);
            u64::from(e.u32(locator + 12))
        };
        let (exception_type, cast_type, typeid_type) =
            (type_of(&mut e, Class::Exception), type_of(&mut e, Class::BadCast), type_of(&mut e, Class::BadTypeid));
        assert_eq!(e.thrown(), "nothing thrown");

        let found = e.ucrt("__RTtypeid", &[cast]);
        let whose = if found == cast_type { "its descriptor" } else { "other" };
        assert_eq!(format!("{} {whose}", e.string(found + 2 * p)), e.answer(&key("__RTtypeid(bad_cast)")), "{bits}");
        let _ = crate::win32::ucrt::call(&e.ctx, &mut e.m, "__RTtypeid", &[0]);
        assert_eq!(e.thrown(), e.answer(&key("__RTtypeid(NULL)")), "{bits}");
        let _ = crate::win32::ucrt::call(&e.ctx, &mut e.m, "__RTtypeid", &[no_table]);
        assert_eq!(e.thrown(), e.answer(&key("__RTtypeid(no vtable)")), "{bits}");

        let which = |value: u64, object: u64| if value == 0 { "NULL" } else if value == object { "the object" } else { "other" };
        for (line, object, source, target) in [
            ("cast bad_cast to exception", cast, cast_type, exception_type),
            ("cast its exception to bad_cast", cast, exception_type, cast_type),
            ("cast an exception to bad_cast", plain, exception_type, cast_type),
            ("cast bad_cast to bad_typeid", cast, exception_type, typeid_type),
            ("cast NULL", 0, exception_type, cast_type),
        ] {
            let value = e.ucrt("__RTDynamicCast", &[object, 0, source, target, 0]);
            assert_eq!(which(value, object), e.answer(&key(line)), "{bits}: {line}");
            assert_eq!(e.thrown(), "nothing thrown", "{bits}: {line}");
        }
        let _ = crate::win32::ucrt::call(&e.ctx, &mut e.m, "__RTDynamicCast", &[plain, 0, exception_type, cast_type, 1]);
        assert_eq!(e.thrown(), e.answer(&key("cast a reference to an exception to bad_cast")), "{bits}");
        let _ = crate::win32::ucrt::call(&e.ctx, &mut e.m, "__RTDynamicCast", &[no_table, 0, exception_type, cast_type, 0]);
        assert_eq!(e.thrown(), e.answer(&key("cast no vtable")), "{bits}");

        let value = e.ucrt("__RTCastToVoid", &[cast]);
        assert_eq!(which(value, cast), e.answer(&key("__RTCastToVoid(bad_cast)")));
        let value = e.ucrt("__RTCastToVoid", &[0]);
        assert_eq!(format!("returned {}", which(value, 1)), e.answer(&key("__RTCastToVoid(NULL)")));
    }
}

#[test]
fn a_cast_finds_a_base_at_its_offset_and_crosses_between_bases() {
    // An object of `class c : a, b` (a at 0, b at 8), built by hand as a
    // 32-bit compiler lays its run-time type information out.
    let mut e = both().into_iter().next().unwrap();
    let descriptor = |e: &mut Env, name: &str| {
        let at = e.room(8 + name.len() as u64 + 1);
        e.m.write_bytes_at(at + 8, name.as_bytes()).unwrap();
        at
    };
    let words = |e: &mut Env, values: &[u32]| {
        let at = e.room(4 * values.len() as u64);
        for (index, value) in values.iter().enumerate() {
            e.m.write_u32_at(at + 4 * index as u64, *value).unwrap();
        }
        at as u32
    };
    let (a, b, c) = (descriptor(&mut e, ".?AUa@@"), descriptor(&mut e, ".?AUb@@"), descriptor(&mut e, ".?AUc@@"));
    let bases = [
        words(&mut e, &[c as u32, 2, 0, u32::MAX, 0, 0x40]),
        words(&mut e, &[a as u32, 0, 0, u32::MAX, 0, 0x40]),
        words(&mut e, &[b as u32, 0, 8, u32::MAX, 0, 0x40]),
    ];
    let list = words(&mut e, &bases);
    // (Attributes 1: more than one base.)
    let hierarchy = words(&mut e, &[0, 1, 3, list]);
    let object = e.room(16);
    for offset in [0, 8] {
        let locator = words(&mut e, &[0, offset, 0, c as u32, hierarchy]);
        let table = words(&mut e, &[locator, 0]);
        e.m.write_u32_at(object + u64::from(offset), table + 4).unwrap();
    }
    // Down from each base, across from one to the other, and to `void *`.
    assert_eq!(e.ucrt("__RTDynamicCast", &[object, 0, a, c, 0]), object);
    assert_eq!(e.ucrt("__RTDynamicCast", &[object + 8, 0, b, c, 0]), object);
    assert_eq!(e.ucrt("__RTDynamicCast", &[object, 0, a, b, 0]), object + 8);
    assert_eq!(e.ucrt("__RTDynamicCast", &[object + 8, 0, b, a, 0]), object);
    assert_eq!(e.ucrt("__RTCastToVoid", &[object + 8]), object);
    assert_eq!(e.ucrt("__RTtypeid", &[object + 8]), c);
}

#[test]
fn the_handlers_and_the_new_mode_are_kept_as_on_windows() {
    for mut e in both() {
        let bits = e.bits();
        let key = |what: &str| format!("handlers msvcrt.dll {what}");
        let (a, b) = (0x7000_1000u64, 0x7000_2000u64);
        let which = move |value: u64| match value {
            0 => "NULL",
            v if v == a => "a",
            v if v == b => "b",
            _ => "other",
        };
        for (kind, set, get) in [
            ("terminate", "?set_terminate@@YAP6AXXZP6AXXZ@Z", "_get_terminate"),
            ("unexpected", "?set_unexpected@@YAP6AXXZP6AXXZ@Z", "_get_unexpected"),
        ] {
            assert_eq!(which(e.call(set, &[a])), e.answer(&key(&format!("set_{kind}(a)"))), "{bits}");
            assert_eq!(which(e.call(set, &[b])), e.answer(&key(&format!("set_{kind}(b)"))));
            assert_eq!(which(e.call(get, &[])), e.answer(&key(&format!("_get_{kind}"))));
            assert_eq!(which(e.call(set, &[0])), e.answer(&key(&format!("set_{kind}(NULL)"))));
            if kind == "terminate" {
                assert_eq!(which(e.call(set, &[0])), e.answer(&key("set_terminate(NULL) again")));
            }
        }
        let new = |value: u64| if value == a { "new" } else if value == 0 { "NULL" } else { "other" };
        let (query, set) = if e.wide {
            ("?_query_new_handler@@YAP6AH_K@ZXZ", "?_set_new_handler@@YAP6AH_K@ZP6AH0@Z@Z")
        } else {
            ("?_query_new_handler@@YAP6AHI@ZXZ", "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z")
        };
        assert_eq!(new(e.call(query, &[])), e.answer(&key("_query_new_handler at first")), "{bits}");
        assert_eq!(new(e.call(set, &[a])), e.answer(&key("_set_new_handler(new)")));
        assert_eq!(new(e.call(query, &[])), e.answer(&key("_query_new_handler")));
        assert_eq!(new(e.call(set, &[0])), e.answer(&key("_set_new_handler(NULL)")));
        // (The UCRT's own names keep the same handler and mode.)
        assert_eq!(e.ucrt("_set_new_handler", &[b]), 0);
        assert_eq!(e.ucrt("_query_new_handler", &[]), b);

        let (query, set) = ("?_query_new_mode@@YAHXZ", "?_set_new_mode@@YAHH@Z");
        let int = |value: u64| (value as u32 as i32).to_string();
        assert_eq!(int(e.call(query, &[])), e.answer(&key("_query_new_mode at first")), "{bits}");
        assert_eq!(int(e.call(set, &[1])), e.answer(&key("_set_new_mode(1)")));
        assert_eq!(int(e.call(query, &[])), e.answer(&key("_query_new_mode")));
        let errno = crate::win32::ucrt::errno_block(&e.ctx, &mut e.m);
        e.m.write_u32(errno, 0).unwrap();
        let refused = int(e.call(set, &[2]));
        assert_eq!(format!("{refused} errno {}", e.m.read_u32(errno).unwrap()), e.answer(&key("_set_new_mode(2)")));
        assert_eq!(int(e.ucrt("_set_new_mode", &[0])), e.answer(&key("_set_new_mode(0)")));

        let set = if e.wide {
            "?_set_se_translator@@YAP6AXIPEAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z"
        } else {
            "?_set_se_translator@@YAP6AXIPAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z"
        };
        assert_eq!(which(e.call(set, &[a])), e.answer(&key("_set_se_translator(a)")), "{bits}");
        assert_eq!(which(e.call(set, &[0])), e.answer(&key("_set_se_translator(NULL)")));
    }
}

#[test]
fn undname_reads_symbols_and_types_into_the_buffer_as_on_windows() {
    for mut e in both() {
        let bits = e.bits();
        let buffer = e.room(1024);
        let read = |e: &mut Env, name: &str, flags: u64| {
            let name = e.text(name);
            assert_eq!(e.ucrt("__unDName", &[buffer, name, 1024, 0, 0, flags]), buffer);
            // (`__unDNameEx` has one more argument before the flags.)
            let text = e.string(buffer);
            assert_eq!(e.ucrt("__unDNameEx", &[buffer, name, 1024, 0, 0, 0, flags]), buffer);
            assert_eq!(e.string(buffer), text);
            text
        };
        let symbols = name_lines("undname msvcrt.dll symbol 000000 ");
        assert!(symbols.len() > 85, "the measured symbols: {}", symbols.len());
        for (name, text) in symbols {
            assert_eq!(read(&mut e, name, 0), text, "{bits}: {name}");
        }
        for flags in [0x2800u64, 0x2802] {
            let types = name_lines(&format!("undname ucrtbase.dll type {flags:#06x} "));
            assert!(types.len() >= 6, "the measured types with {flags:#x}: {}", types.len());
            for (name, text) in types {
                assert_eq!(read(&mut e, name, flags), text, "{bits}: {name} {flags:#x}");
            }
        }

        // A buffer too small takes what fits and a NUL.
        let name = e.text("?f@@YAHH@Z");
        let key = |what: &str| format!("undname msvcrt.dll {what}");
        assert!(e.answer(&key("buffer given")).starts_with("the buffer \"int __cdecl f(int)\""));
        for size in [1u64, 5, 18, 19] {
            e.m.write_bytes_at(buffer, &[0x5A; 22]).unwrap();
            let returned = e.ucrt("__unDName", &[buffer, name, size, 0, 0, 0]);
            let bytes: Vec<String> = e.m.read_bytes_at(buffer, 22).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            let whose = if returned == buffer { "the buffer" } else { "other" };
            assert_eq!(format!("{whose} bytes {}", bytes.join(" ")), e.answer(&key(&format!("buffer of {size}"))), "{bits}");
        }
        // Neither a buffer nor an allocator.
        let returned = e.ucrt("__unDName", &[0, name, 0, 0, 0, 0]);
        assert_eq!(if returned == 0 { "NULL" } else { "something" }, e.answer(&key("no allocator")));
    }
}

#[test]
fn the_type_data_functions_name_compare_and_hash_as_on_windows() {
    for mut e in both() {
        let p = e.p();
        let bits = e.bits();
        let key = |what: &str| format!("stdtypeinfo ucrtbase.dll {what}");
        let list = e.room(16);
        // Whether the list has a node, and the first.
        let first = |e: &mut Env| if e.wide { e.m.read_u64_at(list + 8).unwrap() & !15 } else { u64::from(e.u32(list)) };
        let data = type_object(&mut e, ".?AVtest1@@", false);
        let text = e.ucrt("__std_type_info_name", &[data, list]);
        let kept = if e.ptr(data) == text { "in the data" } else { "elsewhere" };
        let node = first(&mut e);
        assert_eq!(format!("\"{}\" kept={kept} list={}", e.string(text), u8::from(node != 0)), e.answer(&key("name")), "{bits}");
        assert_eq!(format!("the string is {} bytes after it", text - node), e.answer(&key("name's node")), "{bits}");
        let again = e.ucrt("__std_type_info_name", &[data, list]);
        let same = if again == text { "the same string" } else { "another" };
        assert_eq!(format!("{same} list={}", u8::from(first(&mut e) == node)), e.answer(&key("name again")));
        let other = type_object(&mut e, ".?AUs@ns@@", false);
        let text = e.ucrt("__std_type_info_name", &[other, list]);
        let second = first(&mut e);
        assert_eq!(format!("\"{}\" list={}", e.string(text), u8::from(second != 0)), e.answer(&key("name of another")));
        assert_eq!((second != node, e.ptr(second)), (true, node), "{bits}: the new node comes first and links the one before");
        e.ucrt("__std_type_info_destroy_list", &[list]);
        assert_eq!(format!("list={}", u8::from(first(&mut e) != 0)), e.answer(&key("destroy_list")));

        let mut compared = 0;
        for line in X86.lines().filter_map(|line| line.strip_prefix("stdtypeinfo ucrtbase.dll compare \"")) {
            let (names, result) = line.split_once("\": ").unwrap();
            let (left, right) = names.split_once("\" \"").unwrap();
            let (a, b) = (type_object(&mut e, left, false), type_object(&mut e, right, false));
            assert_eq!((e.ucrt("__std_type_info_compare", &[a, b]) as u32 as i32).to_string(), result, "{bits}: {left} {right}");
            assert_eq!(e.ucrt("__std_type_info_compare", &[a, a]), 0);
            compared += 1;
        }
        assert_eq!(compared, 8);
        for decorated in [".H", ".?AVa@@", ".?AVtest1@@", ".?AVbad_cast@@", ".", ""] {
            let data = type_object(&mut e, decorated, false);
            let hash = crate::win32::ucrt::call(&e.ctx, &mut e.m, "__std_type_info_hash", &[data]).unwrap().wide.unwrap();
            assert_eq!(format!("{hash:#x}"), e.answer(&key(&format!("hash \"{decorated}\""))), "{bits}: {decorated}");
            assert_eq!(e.string(data + p), decorated);
        }
    }
}

#[test]
fn a_32_bit_import_of_a_member_function_passes_this_from_ecx() {
    // pop eax; push ecx; push eax; jmp the function: `this` becomes the
    // first stack argument, under the return address.
    let native = crate::win32::msvcrt::thiscall_native("MSVCRT.dll", "??0exception@@QAE@XZ").unwrap();
    assert_eq!(native.code, [0x58, 0x51, 0x50, 0xE9, 0, 0, 0, 0]);
    assert!(native.slow, "the jump is bound to the import's system call");
    assert!(crate::win32::msvcrt::thiscall_native("MSVCRT.dll", "malloc").is_none());
    assert!(crate::win32::msvcrt::thiscall_native("KERNEL32.dll", "??0exception@@QAE@XZ").is_none());
    // The vtables are data, found by name; `type_info`'s is not exported.
    let (ctx, mut m) = x86();
    for class in ["exception", "bad_cast", "bad_typeid", "__non_rtti_object"] {
        let name = format!("??_7{class}@@6B@");
        let found = crate::win32::msvcrt::variable(&ctx, &mut m, &name).unwrap_or_else(|| panic!("{name}"));
        let kind = CLASSES.into_iter().find(|(n, _)| *n == class).unwrap().1;
        assert_eq!(u64::from(found), cxx_classes::vtable(&ctx, &mut m, kind));
    }
    assert!(cxx_classes::exported_vtable("??_7type_info@@6B@").is_none());
}

/// `cxx2327.c`, run 51922742538, the `handlers ucrtbase.dll` lines:
/// `set_terminate(a)` and `set_unexpected(a)` answer "other" (not NULL,
/// not the program's) at first, the handler before after that, and a
/// handler of the runtime's again once NULL was set (#2391).
#[test]
fn the_ucrt_answers_a_handler_of_its_own_where_none_is_set() {
    for mut e in both() {
        let (a, b) = (0x40_1000u64, 0x40_2000u64);
        for set in ["set_terminate", "set_unexpected"] {
            let own = e.ucrt(set, &[a]);
            assert!(own != 0 && own != a && own != b, "{}: {set} {own:#x}", e.bits());
            assert_eq!(e.ucrt(set, &[b]), a);
            assert_eq!(e.ucrt(set, &[0]), b);
            assert_eq!(e.ucrt(set, &[0]), own);
            // (MSVCRT's, over the same handler, answers NULL.)
            assert_eq!(e.call(set, &[0]), 0);
        }
    }
}
