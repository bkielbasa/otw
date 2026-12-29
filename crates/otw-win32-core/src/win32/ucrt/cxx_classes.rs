//! The C++ classes MSVCRT.DLL exports (#2327): `exception`, `bad_cast`,
//! `bad_typeid`, `__non_rtti_object` and `type_info`, with their vtables
//! and run-time type information, and the run-time's `__RTtypeid`,
//! `__RTDynamicCast` and `__RTCastToVoid` (MSVCRT's and the UCRT's). A
//! program built with Visual C++ 6 imports them from MSVCRT.DLL; without
//! them it did not load, or ended at its first `throw` of a standard
//! exception, `typeid` or `dynamic_cast`.
//!
//! As Windows answered `cxx2327.c` (testdata/cxx2327-windows.txt, the
//! `classes`, `typeinfo` and `runtime` lines):
//!
//! - An `exception` is { vtable, `const char *` name, `int` whether the
//!   name is its own }: 12 bytes in a 32-bit program, 24 in a 64-bit one.
//!   `exception()` has no name and `what()` says "Unknown exception";
//!   `exception(const char *const &)` copies the text (a NULL one leaves
//!   no name); `exception(const char *const &, int)` keeps the pointer
//!   given; a copy or an assignment copies the text when the source owns
//!   its, else takes the pointer. The destructor leaves the fields and
//!   sets `exception`'s vtable. The vtable is { deleting destructor,
//!   `what` }; the deleting destructor with 2 in its flags takes an array
//!   (its count before it) and returns the block.
//! - `bad_cast`, `bad_typeid` (from `exception`) and `__non_rtti_object`
//!   (from `bad_typeid`) add nothing but their vtable; their constructors
//!   from a `const char *` copy it; the default constructor closures say
//!   "bad cast" and "bad typeid".
//! - Each vtable has its complete object locator before it: the type
//!   descriptor (`.?AVbad_cast@@`), the class hierarchy and its base
//!   classes (each { type, bases it contains, 0, -1, 0, 0x40 }); in a
//!   64-bit program these are 32-bit offsets and the locator's signature
//!   is 1. MSVCRT.DLL does not export `type_info`'s vtable.
//! - A `type_info` is { vtable, the readable name once asked, the
//!   decorated name }. `name()` reads the decorated name after its dot as
//!   `__unDName` does with 0x2800 and no spaces at its end, and keeps
//!   it; `raw_name()` is the decorated name; `==`, `!=` and `before`
//!   compare the decorated names after their first character.
//! - `__RTtypeid(NULL)` throws `bad_typeid` ("Attempted a typeid of NULL
//!   pointer!"), an object with no run-time type information
//!   `__non_rtti_object` ("Access violation - no RTTI data!").
//!   `__RTDynamicCast` gives the object when the target is a class that
//!   has the source as a base, else NULL, or `bad_cast` ("Bad
//!   dynamic_cast!") for a reference. `__RTCastToVoid(NULL)` is NULL.
//! - `set_terminate`, `set_unexpected`, `_set_new_handler`,
//!   `_set_se_translator` give the handler before (NULL at first in
//!   MSVCRT; the UCRT's first two answer a handler of its own, #2391);
//!   `_set_new_mode` the mode before, -1 for a mode that is neither 0
//!   nor 1.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::read_cstr_at;
use crate::win32::GuestMemoryAt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Exception,
    BadCast,
    BadTypeid,
    NonRtti,
    TypeInfo,
}

const CLASSES: [Class; 5] = [Class::Exception, Class::BadCast, Class::BadTypeid, Class::NonRtti, Class::TypeInfo];

impl Class {
    fn name(self) -> &'static str {
        match self {
            Class::Exception => "exception",
            Class::BadCast => "bad_cast",
            Class::BadTypeid => "bad_typeid",
            Class::NonRtti => "__non_rtti_object",
            Class::TypeInfo => "type_info",
        }
    }

    fn named(name: &str) -> Option<Self> {
        CLASSES.into_iter().find(|c| c.name() == name)
    }

    /// The class and its bases, the class first.
    fn bases(self) -> &'static [Class] {
        match self {
            Class::Exception => &[Class::Exception],
            Class::BadCast => &[Class::BadCast, Class::Exception],
            Class::BadTypeid => &[Class::BadTypeid, Class::Exception],
            Class::NonRtti => &[Class::NonRtti, Class::BadTypeid, Class::Exception],
            Class::TypeInfo => &[Class::TypeInfo],
        }
    }
}

/// What a member function does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// `C()`, and the default constructor closures.
    Default,
    /// `C(const char *const &)`, and `bad_cast`'s private one from a
    /// pointer to the pointer.
    FromReference,
    /// `C(const char *)`.
    FromText,
    /// `exception(const char *const &, int)`: the pointer kept.
    Keep,
    Copy,
    Destroy,
    Assign,
    What,
    /// The scalar and vector deleting destructors.
    Delete,
    Equal,
    NotEqual,
    Before,
    Name,
    RawName,
}

/// The member function a decorated name is, of which class, and how many
/// arguments it takes with `this`: the names Windows' MSVCRT.DLL exports
/// (32-bit `QAE`, 64-bit `QEAA`), and the deleting destructors the
/// vtables hold.
fn method(name: &str) -> Option<(Class, Op, usize)> {
    fn member<'a>(rest: &'a str, class: &str) -> Option<&'a str> {
        rest.strip_prefix(class)?.strip_prefix("@@")
    }
    if let Some(signature) = name.strip_prefix("?what@").and_then(|r| member(r, "exception")) {
        return matches!(signature, "UBEPBDXZ" | "UEBAPEBDXZ").then_some((Class::Exception, Op::What, 1));
    }
    for (prefix, op, signatures, count) in [
        ("??8", Op::Equal, ["QBEHABV0@@Z", "QEBAHAEBV0@@Z"], 2),
        ("??9", Op::NotEqual, ["QBEHABV0@@Z", "QEBAHAEBV0@@Z"], 2),
        ("?before@", Op::Before, ["QBEHABV1@@Z", "QEBAHAEBV1@@Z"], 2),
        ("?name@", Op::Name, ["QBEPBDXZ", "QEBAPEBDXZ"], 1),
        ("?name@", Op::Name, ["QBEPBDPAU__type_info_node@@@Z", "QEBAPEBDPEAU__type_info_node@@@Z"], 2),
        ("?raw_name@", Op::RawName, ["QBEPBDXZ", "QEBAPEBDXZ"], 1),
    ] {
        if let Some(signature) = name.strip_prefix(prefix).and_then(|r| member(r, "type_info")) {
            if signatures.contains(&signature) {
                return Some((Class::TypeInfo, op, count));
            }
        }
    }
    let (rest, kind) = [("??0", '0'), ("??1", '1'), ("??4", '4'), ("??_E", 'E'), ("??_G", 'G'), ("??_F", 'F')]
        .into_iter()
        .find_map(|(prefix, kind)| name.strip_prefix(prefix).map(|rest| (rest, kind)))?;
    let (class, signature) = rest.split_once("@@")?;
    let class = Class::named(class)?;
    let exception = class != Class::TypeInfo;
    Some(match (kind, signature) {
        ('0', "QAE@XZ" | "QEAA@XZ") if class == Class::Exception => (class, Op::Default, 1),
        ('0', "QAE@ABQBD@Z" | "QEAA@AEBQEBD@Z") if matches!(class, Class::Exception | Class::BadCast) => (class, Op::FromReference, 2),
        ('0', "AAE@PBQBD@Z" | "AEAA@PEBQEBD@Z") if class == Class::BadCast => (class, Op::FromReference, 2),
        ('0', "QAE@ABQBDH@Z" | "QEAA@AEBQEBDH@Z") if class == Class::Exception => (class, Op::Keep, 3),
        ('0', "QAE@ABV0@@Z" | "QEAA@AEBV0@@Z") if exception => (class, Op::Copy, 2),
        ('0', "QAE@PBD@Z" | "QEAA@PEBD@Z") if exception && class != Class::Exception => (class, Op::FromText, 2),
        ('1', "UAE@XZ" | "UEAA@XZ") => (class, Op::Destroy, 1),
        ('4', "QAEAAV0@ABV0@@Z" | "QEAAAEAV0@AEBV0@@Z") if exception => (class, Op::Assign, 2),
        ('E' | 'G', "UAEPAXI@Z" | "UEAAPEAXI@Z") => (class, Op::Delete, 2),
        ('F', "QAEXXZ" | "QEAAXXZ") if matches!(class, Class::BadCast | Class::BadTypeid) => (class, Op::Default, 1),
        _ => return None,
    })
}

/// How many arguments a member function of the classes takes, `this`
/// among them; `None` for another name.
pub(crate) fn member_arg_count(name: &str) -> Option<usize> {
    method(name).map(|(.., count)| count)
}

/// The code a 32-bit program's import of a member function runs as: its
/// `this` (in ECX) put on the stack as the first argument, then the
/// function, which removes its arguments (`__thiscall`).
pub(crate) const THISCALL: &[u8] = &[
    0x58, // pop eax (the return address)
    0x51, // push ecx
    0x50, // push eax
    0xE9, 0, 0, 0, 0, // jmp the function
];

/// The vtable MSVCRT.DLL exports under `name`.
pub(crate) fn exported_vtable(name: &str) -> Option<Class> {
    let class = Class::named(name.strip_prefix("??_7")?.strip_suffix("@@6B@")?)?;
    (class != Class::TypeInfo).then_some(class)
}

fn pointer(memory: &dyn GuestMemory) -> u64 {
    u64::from(memory.ptr_size())
}

/// The address of MSVCRT's function `name`, as GetProcAddress gives it.
pub(super) fn function(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> u64 {
    crate::win32::sysaddr::of(ctx, memory, "MSVCRT.dll", name).map_or(0, u64::from)
}

/// The decorated name of a member function of `class` in this program:
/// `prefix`, the class, and the 32-bit or the 64-bit signature.
fn decorated(memory: &dyn GuestMemory, prefix: &str, class: Class, x86: &str, x64: &str) -> String {
    format!("{prefix}{}@@{}", class.name(), if memory.ptr_size() == 8 { x64 } else { x86 })
}

fn key(what: &str, class: Class) -> String {
    format!("cxx {what} {}", class.name())
}

/// The classes' data, made once per process: type descriptors, base
/// class descriptors, hierarchies, locators, vtables, and what a `throw`
/// of each needs.
fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if state(ctx, |s| s.statics.contains_key("cxx built")) {
        return;
    }
    let p = memory.ptr_size();
    let wide = p == 8;
    static_block(ctx, memory, "cxx built", 4);
    // The blocks first: they refer to each other.
    for class in CLASSES {
        let slots = if class == Class::TypeInfo { 1 } else { 2 };
        static_block(ctx, memory, &key("type", class), 2 * p + class.name().len() as u32 + 8);
        static_block(ctx, memory, &key("base", class), 28);
        static_block(ctx, memory, &key("bases", class), 4 * class.bases().len() as u32);
        static_block(ctx, memory, &key("hierarchy", class), 16);
        static_block(ctx, memory, &key("locator", class), 24);
        static_block(ctx, memory, &key("table", class), p * (1 + slots));
        static_block(ctx, memory, &key("catchable", class), 28);
        static_block(ctx, memory, &key("catchables", class), 4 + 4 * class.bases().len() as u32);
        static_block(ctx, memory, &key("throw", class), 16);
    }
    let at = |ctx: &ApiContext, memory: &mut dyn GuestMemory, what: &str, class: Class| static_block(ctx, memory, &key(what, class), 0);
    let type_info_table = at(ctx, memory, "table", Class::TypeInfo) + p;
    for class in CLASSES {
        let bases = class.bases();
        let descriptor = at(ctx, memory, "type", class);
        let _ = memory.write_ptr(descriptor, u64::from(type_info_table));
        let name = format!(".?AV{}@@\0", class.name());
        let _ = memory.write_bytes(descriptor + 2 * p, name.as_bytes());
        let hierarchy = at(ctx, memory, "hierarchy", class);
        let list = at(ctx, memory, "bases", class);
        let base = at(ctx, memory, "base", class);
        for (field, value) in [descriptor, bases.len() as u32 - 1, 0, u32::MAX, 0, 0x40, hierarchy].into_iter().enumerate() {
            let _ = memory.write_u32(base + 4 * field as u32, value);
        }
        for (index, &parent) in bases.iter().enumerate() {
            let parent = at(ctx, memory, "base", parent);
            let _ = memory.write_u32(list + 4 * index as u32, parent);
        }
        for (field, value) in [0, 0, bases.len() as u32, list].into_iter().enumerate() {
            let _ = memory.write_u32(hierarchy + 4 * field as u32, value);
        }
        // (A 64-bit program's are offsets from where the locator says
        // its module begins: from 0 here.)
        let locator = at(ctx, memory, "locator", class);
        for (field, value) in [u32::from(wide), 0, 0, descriptor, hierarchy, if wide { locator } else { 0 }].into_iter().enumerate() {
            let _ = memory.write_u32(locator + 4 * field as u32, value);
        }
        let table = at(ctx, memory, "table", class);
        let _ = memory.write_ptr(table, u64::from(locator));
        let name = decorated(memory, "??_E", class, "UAEPAXI@Z", "UEAAPEAXI@Z");
        let deleting = function(ctx, memory, &name);
        let _ = memory.write_ptr(table + p, deleting);
        if class != Class::TypeInfo {
            let name = decorated(memory, "?what@", Class::Exception, "UBEPBDXZ", "UEBAPEBDXZ");
            let what = function(ctx, memory, &name);
            let _ = memory.write_ptr(table + 2 * p, what);
            // What a `throw` of one carries: its destructor and the
            // types a handler may catch it as, each with its copy
            // constructor.
            let name = decorated(memory, "??0", class, "QAE@ABV0@@Z", "QEAA@AEBV0@@Z");
            let copy = function(ctx, memory, &name);
            let catchable = at(ctx, memory, "catchable", class);
            for (field, value) in [0, descriptor, 0, u32::MAX, 0, 3 * p, copy as u32].into_iter().enumerate() {
                let _ = memory.write_u32(catchable + 4 * field as u32, value);
            }
            let catchables = at(ctx, memory, "catchables", class);
            let _ = memory.write_u32(catchables, bases.len() as u32);
            for (index, &parent) in bases.iter().enumerate() {
                let parent = at(ctx, memory, "catchable", parent);
                let _ = memory.write_u32(catchables + 4 + 4 * index as u32, parent);
            }
            let name = decorated(memory, "??1", class, "UAE@XZ", "UEAA@XZ");
            let destructor = function(ctx, memory, &name);
            let info = at(ctx, memory, "throw", class);
            for (field, value) in [0, destructor as u32, 0, catchables].into_iter().enumerate() {
                let _ = memory.write_u32(info + 4 * field as u32, value);
            }
        }
    }
}

/// The block the loader left for the vtable a program imports by name
/// (`at` its first function, room for the pointer before it) becomes
/// `class`'s (#2328).
pub(crate) fn adopt(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: Class, at: u32) {
    if state(ctx, |s| s.statics.contains_key("cxx built")) {
        return;
    }
    state(ctx, |s| s.statics.insert(key("table", class), at - memory.ptr_size()));
}

/// The address of `class`'s vtable (its first function).
pub(crate) fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: Class) -> u64 {
    build(ctx, memory);
    u64::from(static_block(ctx, memory, &key("table", class), 0) + memory.ptr_size())
}

fn text_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u8]) -> u64 {
    let at = u64::from(alloc(ctx, text.len() as u64 + 1));
    if at != 0 {
        let _ = memory.write_bytes_at(at, &[text, &[0]].concat());
    }
    at
}

/// The object at `this` becomes a `class` with `name`, copied when
/// `own`.
fn construct(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, class: Class, name: u64, own: bool) {
    let p = pointer(memory);
    let table = vtable(ctx, memory, class);
    let (name, own) = if own && name != 0 {
        let text = read_cstr_at(memory, name);
        (text_copy(ctx, memory, &text), true)
    } else {
        (name, false)
    };
    let _ = memory.write_ptr_at(this, table);
    let _ = memory.write_ptr_at(this + p, name);
    let _ = memory.write_u32_at(this + 2 * p, u32::from(own));
}

/// (name, whether it is the object's own) of the exception at `this`.
fn fields(memory: &mut dyn GuestMemory, this: u64) -> (u64, bool) {
    let p = pointer(memory);
    (memory.read_ptr_at(this + p).unwrap_or(0), memory.read_u32_at(this + 2 * p).unwrap_or(0) != 0)
}

fn destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) {
    let table = vtable(ctx, memory, Class::Exception);
    let _ = memory.write_ptr_at(this, table);
    let (name, own) = fields(memory, this);
    if own && name != 0 {
        let _ = super::call(ctx, memory, "free", &[name]);
    }
}

/// The block that holds the object and the throw information of the
/// last exception thrown from here.
pub(super) const THROWN: &str = "cxx thrown";

/// A `class` made on the heap with `text`, and thrown.
fn throw(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: Class, text: &str) -> Option<ApiOutcome> {
    let p = pointer(memory);
    let object = u64::from(alloc(ctx, 3 * p));
    let name = text_copy(ctx, memory, text.as_bytes());
    construct(ctx, memory, object, class, name, false);
    let _ = memory.write_u32_at(object + 2 * p, 1);
    let info = u64::from(static_block(ctx, memory, &key("throw", class), 0));
    // (The last one thrown from here, for whoever looks into a crash.)
    let last = static_block(ctx, memory, THROWN, 16);
    let _ = memory.write_u64(last, object);
    let _ = memory.write_u64(last + 8, info);
    if p == 8 {
        crate::win32::seh64::cxx_call(ctx, memory, "_CxxThrowException", &[object, info])
    } else {
        Some(crate::win32::cxx::throw(memory, object as u32, info as u32))
    }
}

/// A type descriptor's decorated name after its first character.
fn decorated_name(memory: &mut dyn GuestMemory, descriptor: u64) -> Vec<u8> {
    let p = pointer(memory);
    read_cstr_at(memory, descriptor + 2 * p + 1)
}

/// The complete object locator of the object at `object`: its address
/// and where its offsets count from; `None` for an object without one.
fn locator(memory: &mut dyn GuestMemory, object: u64) -> Option<(u64, u64)> {
    let p = pointer(memory);
    let table = memory.read_ptr_at(object).filter(|&t| t >= p)?;
    let locator = memory.read_ptr_at(table - p).filter(|&l| l != 0)?;
    let signature = memory.read_u32_at(locator)?;
    let base = if signature == 1 { locator.wrapping_sub(u64::from(memory.read_u32_at(locator + 20)?)) } else { 0 };
    Some((locator, base))
}

/// The 32-bit field `index` of the structure at `at`, as an address
/// counted from `base`.
fn reference(memory: &mut dyn GuestMemory, at: u64, index: u64, base: u64) -> Option<u64> {
    memory.read_u32_at(at + 4 * index).map(|value| base + u64::from(value))
}

/// `__RTDynamicCast`: where in the object at `object` (seen as `source`)
/// its `target` is; `None` when it has none there.
fn dynamic_cast(memory: &mut dyn GuestMemory, object: u64, delta: u64, source: u64, target: u64, locator: u64, base: u64) -> Option<u64> {
    let complete = object.wrapping_sub(u64::from(memory.read_u32_at(locator + 4)?));
    let hierarchy = reference(memory, locator, 4, base)?;
    let attributes = memory.read_u32_at(hierarchy + 4)?;
    let count = u64::from(memory.read_u32_at(hierarchy + 8)?).min(4096);
    let list = reference(memory, hierarchy, 3, base)?;
    let (source_name, target_name) = (decorated_name(memory, source), decorated_name(memory, target));
    // (type name, bases it contains, where it lies in the object, hidden)
    let mut bases = Vec::new();
    for index in 0..count {
        let descriptor = reference(memory, list, index, base)?;
        let type_at = reference(memory, descriptor, 0, base)?;
        let name = decorated_name(memory, type_at);
        let contained = u64::from(memory.read_u32_at(descriptor + 4)?);
        let member = memory.read_u32_at(descriptor + 8)? as i32 as i64;
        let table = memory.read_u32_at(descriptor + 12)? as i32 as i64;
        let within = memory.read_u32_at(descriptor + 16)? as i32 as i64;
        let mut offset = member;
        if table != -1 {
            // Through the table of virtual bases.
            let displacements = memory.read_ptr_at(complete.wrapping_add(table as u64))?;
            offset += table + i64::from(memory.read_u32_at(displacements.wrapping_add(within as u64))? as i32);
        }
        let hidden = memory.read_u32_at(descriptor + 20)? & 1 != 0;
        bases.push((name, contained, offset, hidden));
    }
    let source_offset = object.wrapping_add(delta).wrapping_sub(complete) as i64;
    let single = attributes & 3 == 0;
    let targets: Vec<usize> = (0..bases.len()).filter(|&i| bases[i].0 == target_name).collect();
    // The target that has the source as a base (a cast down).
    for &index in &targets {
        let end = (index + 1 + bases[index].1 as usize).min(bases.len());
        let below = if single { index + 1..bases.len() } else { index + 1..end };
        if bases[below].iter().any(|b| b.0 == source_name && !b.3 && (single || b.2 == source_offset)) {
            return Some(complete.wrapping_add(bases[index].2 as u64));
        }
    }
    // Across a class with several bases: the one target there is.
    match targets.as_slice() {
        [index] if !single && !bases[*index].3 => Some(complete.wrapping_add(bases[*index].2 as u64)),
        _ => None,
    }
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_get_terminate" | "_get_unexpected" | "_query_new_handler" | "_query_new_mode" | "?_query_new_mode@@YAHXZ"
        | "?_query_new_handler@@YAP6AHI@ZXZ" | "?_query_new_handler@@YAP6AH_K@ZXZ" => 0,
        "__RTtypeid" | "__RTCastToVoid" | "set_terminate" | "set_unexpected" | "?set_terminate@@YAP6AXXZP6AXXZ@Z"
        | "?set_unexpected@@YAP6AXXZP6AXXZ@Z" | "?set_new_handler@@YAP6AXXZP6AXXZ@Z" | "?_set_new_mode@@YAHH@Z"
        | "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z" | "?_set_new_handler@@YAP6AH_K@ZP6AH0@Z@Z"
        | "?_set_se_translator@@YAP6AXIPAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z"
        | "?_set_se_translator@@YAP6AXIPEAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z" | "??2@YAPEAX_K@Z" | "??3@YAXPEAX@Z"
        | "??_U@YAPAXI@Z" | "??_U@YAPEAX_K@Z" | "??_V@YAXPAX@Z" | "??_V@YAXPEAX@Z" => 1,
        "__RTDynamicCast" => 5,
        _ => return None,
    })
}

/// A handler kept for the process under `slot`: the one before.
pub(super) fn exchange(ctx: &ApiContext, memory: &mut dyn GuestMemory, slot: &str, new: Option<u64>) -> u64 {
    let at = static_block(ctx, memory, slot, 8);
    let before = memory.read_ptr(at).unwrap_or(0);
    if let Some(new) = new {
        let _ = memory.write_ptr(at, new);
    }
    before
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "__RTtypeid" => {
            if arg(0) == 0 {
                return throw(ctx, memory, Class::BadTypeid, "Attempted a typeid of NULL pointer!");
            }
            let Some((locator, base)) = locator(memory, arg(0)) else {
                return throw(ctx, memory, Class::NonRtti, "Access violation - no RTTI data!");
            };
            reference(memory, locator, 3, base).unwrap_or(0)
        }
        "__RTCastToVoid" => {
            if arg(0) == 0 {
                0
            } else {
                let Some((locator, _)) = locator(memory, arg(0)) else {
                    return throw(ctx, memory, Class::NonRtti, "Access violation - no RTTI data!");
                };
                arg(0).wrapping_sub(u64::from(memory.read_u32_at(locator + 4).unwrap_or(0)))
            }
        }
        "__RTDynamicCast" => {
            if arg(0) == 0 {
                0
            } else {
                let Some((locator, base)) = locator(memory, arg(0)) else {
                    return throw(ctx, memory, Class::NonRtti, "Access violation - no RTTI data!");
                };
                let delta = arg(1) as u32 as i32 as i64 as u64;
                match dynamic_cast(memory, arg(0), delta, arg(2), arg(3), locator, base) {
                    Some(found) => found,
                    None if arg(4) as u32 != 0 => return throw(ctx, memory, Class::BadCast, "Bad dynamic_cast!"),
                    None => 0,
                }
            }
        }
        "set_terminate" | "?set_terminate@@YAP6AXXZP6AXXZ@Z" => {
            let before = exchange(ctx, memory, "cxx terminate", Some(arg(0)));
            or_default(ctx, memory, before, "abort")
        }
        "_get_terminate" => exchange(ctx, memory, "cxx terminate", None),
        "set_unexpected" | "?set_unexpected@@YAP6AXXZP6AXXZ@Z" => {
            let before = exchange(ctx, memory, "cxx unexpected", Some(arg(0)));
            or_default(ctx, memory, before, "terminate")
        }
        "_get_unexpected" => exchange(ctx, memory, "cxx unexpected", None),
        "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z" | "?_set_new_handler@@YAP6AH_K@ZP6AH0@Z@Z" => {
            exchange(ctx, memory, "cxx new handler", Some(arg(0)))
        }
        "_query_new_handler" | "?_query_new_handler@@YAP6AHI@ZXZ" | "?_query_new_handler@@YAP6AH_K@ZXZ" => {
            exchange(ctx, memory, "cxx new handler", None)
        }
        // (The standard one's handlers are not kept apart.)
        "?set_new_handler@@YAP6AXXZP6AXXZ@Z" => 0,
        "?_set_new_mode@@YAHH@Z" => new_mode(ctx, memory, Some(arg(0))),
        "_query_new_mode" | "?_query_new_mode@@YAHXZ" => new_mode(ctx, memory, None),
        "?_set_se_translator@@YAP6AXIPAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z"
        | "?_set_se_translator@@YAP6AXIPEAU_EXCEPTION_POINTERS@@@ZP6AXI0@Z@Z" => {
            super::call(ctx, memory, "_set_se_translator", &[arg(0)])?.wide.unwrap_or(0)
        }
        "??2@YAPEAX_K@Z" | "??_U@YAPAXI@Z" | "??_U@YAPEAX_K@Z" => super::call(ctx, memory, "malloc", &[arg(0)])?.wide.unwrap_or(0),
        "??3@YAXPEAX@Z" | "??_V@YAXPAX@Z" | "??_V@YAXPEAX@Z" => {
            let _ = super::call(ctx, memory, "free", &[arg(0)]);
            0
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// The UCRT answers a handler of its own where none is set (`cxx2327.c`):
/// here the function the C++ rules say a program ends with. MSVCRT
/// answers NULL.
fn or_default(ctx: &ApiContext, memory: &dyn GuestMemory, before: u64, function: &str) -> u64 {
    if before != 0 || super::invalid::is_msvcrt(ctx, memory) {
        return before;
    }
    crate::win32::kernel32::import_thunk(ctx, "ucrtbase.dll", function).map_or(0, u64::from)
}

/// `_set_new_mode(mode)` and `_query_new_mode()`: the mode before; -1
/// for a mode that is neither 0 nor 1.
pub(super) fn new_mode(ctx: &ApiContext, memory: &mut dyn GuestMemory, new: Option<u64>) -> u64 {
    let at = static_block(ctx, memory, "cxx new mode", 4);
    let before = u64::from(memory.read_u32(at).unwrap_or(0));
    match new.map(|mode| mode as u32) {
        None => before,
        Some(mode @ (0 | 1)) => {
            let _ = memory.write_u32(at, mode);
            before
        }
        // (errno stays as it was.)
        Some(_) => u64::MAX,
    }
}

/// `_set_new_handler(handler)`: the handler before.
pub(super) fn set_new_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, handler: u64) -> u64 {
    exchange(ctx, memory, "cxx new handler", Some(handler))
}

/// `type_info::name()`: read once, kept in the object.
fn type_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) -> u64 {
    let p = pointer(memory);
    let kept = memory.read_ptr_at(this + p).unwrap_or(0);
    if kept != 0 {
        return kept;
    }
    let decorated = read_cstr_at(memory, this + 2 * p);
    // (MSVCRT alone exports the class.)
    let text = super::typeinfo::readable(&decorated, crate::win32::dbghelp::undname::Dialect::Old);
    let name = text_copy(ctx, memory, text.as_bytes());
    let _ = memory.write_ptr_at(this + p, name);
    name
}

/// A member function of the classes, called with `this` first.
pub(crate) fn member_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (class, op, count) = method(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = pointer(memory);
    let this = arg(0);
    let value = match op {
        Op::Default => {
            let (text, own) = match class {
                Class::BadCast => (u64::from(static_cstr(ctx, memory, b"bad cast")), true),
                Class::BadTypeid => (u64::from(static_cstr(ctx, memory, b"bad typeid")), true),
                _ => (0, false),
            };
            construct(ctx, memory, this, class, text, own);
            this
        }
        Op::FromReference => {
            let text = memory.read_ptr_at(arg(1)).unwrap_or(0);
            construct(ctx, memory, this, class, text, true);
            this
        }
        Op::FromText => {
            construct(ctx, memory, this, class, arg(1), true);
            this
        }
        Op::Keep => {
            let text = memory.read_ptr_at(arg(1)).unwrap_or(0);
            construct(ctx, memory, this, class, text, false);
            this
        }
        Op::Copy => {
            let (text, own) = fields(memory, arg(1));
            construct(ctx, memory, this, class, text, own);
            this
        }
        Op::Assign => {
            if this != arg(1) {
                let table = memory.read_ptr_at(this).unwrap_or(0);
                destroy(ctx, memory, this);
                let (text, own) = fields(memory, arg(1));
                construct(ctx, memory, this, class, text, own);
                // (Its class stays what it was.)
                let _ = memory.write_ptr_at(this, table);
            }
            this
        }
        Op::Destroy if class == Class::TypeInfo => {
            let table = vtable(ctx, memory, Class::TypeInfo);
            let _ = memory.write_ptr_at(this, table);
            0
        }
        Op::Destroy => {
            destroy(ctx, memory, this);
            0
        }
        Op::What => match fields(memory, this).0 {
            0 => u64::from(static_cstr(ctx, memory, b"Unknown exception")),
            text => text,
        },
        Op::Delete => {
            let flags = arg(1);
            let size = if class == Class::TypeInfo { 2 * p } else { 3 * p };
            let (first, objects) = if flags & 2 != 0 {
                (this - p, memory.read_ptr_at(this - p).unwrap_or(0).min(0x10_0000))
            } else {
                (this, 1)
            };
            for index in (0..objects).rev() {
                if class == Class::TypeInfo {
                    let table = vtable(ctx, memory, Class::TypeInfo);
                    let _ = memory.write_ptr_at(this + index * size, table);
                } else {
                    destroy(ctx, memory, this + index * size);
                }
            }
            if flags & 1 != 0 {
                let _ = super::call(ctx, memory, "free", &[first]);
            }
            first
        }
        Op::Equal | Op::NotEqual | Op::Before => {
            let (left, right) = (read_cstr_at(memory, this + 2 * p + 1), read_cstr_at(memory, arg(1) + 2 * p + 1));
            u64::from(match op {
                Op::Equal => left == right,
                Op::NotEqual => left != right,
                _ => left < right,
            })
        }
        Op::Name => type_name(ctx, memory, this),
        Op::RawName => this + 2 * p,
    };
    Some(ApiOutcome::wide(value, count))
}
