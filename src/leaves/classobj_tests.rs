//! The system DLLs' DllGetClassObject, DllCanUnloadNow,
//! DllRegisterServer and DllUnregisterServer and the class objects they
//! hand out (`win32::nt6::classobj`, #2488) against what Windows answered
//! (`scripts/windows-oracle/fact2488.c`), for a 32-bit and a 64-bit
//! program. Here because only this crate has every DLL family registered,
//! and with it every class.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::com::guid;
use crate::win32::nt6::classobj;
use crate::win32::nt6::testing::{x64, x86, Calls};
use crate::win32::{kernel32, module, system_exports, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../crates/otw-win32-core/src/win32/nt6/testdata/fact2488-windows.txt");

const CLSID: u64 = 0x1_0000;
const IID: u64 = 0x1_0020;
const OUT: u64 = 0x1_0040;
/// An outer object in guest memory, its vtable at `OUTER_VTABLE`.
const OUTER: u64 = 0x1_0080;
const OUTER_VTABLE: u64 = 0x1_00A0;
/// What the out pointer holds before a call.
const KEPT: u64 = 0x5A5A_5A5A;
const ENTRIES: [(char, &str); 4] =
    [('G', "DllGetClassObject"), ('C', "DllCanUnloadNow"), ('R', "DllRegisterServer"), ('U', "DllUnregisterServer")];
const IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const ICLASSFACTORY: &str = "00000001-0000-0000-C000-000000000046";
const IMARSHAL: &str = "00000003-0000-0000-C000-000000000046";
/// An interface nobody has, a class nobody has.
const NOBODY: &str = "24882488-2488-2488-2488-248824882489";
const NO_CLASS: &str = "24882488-2488-2488-2488-248824882488";
/// The thunks' addresses here.
const DYNAMIC: u32 = 0x6000_0000;
const THUNKS: u32 = 0x7000_0000;

/// A process, and the function behind each thunk's address.
struct Program {
    ctx: ApiContext,
    memory: Calls,
    thunks: Rc<HashMap<u32, (String, String)>>,
    builtin: Rc<HashMap<String, u32>>,
}

/// A 32-bit and a 64-bit one.
fn both() -> [Program; 2] {
    let entries: Vec<(String, String)> = crate::win32::entry_points().into_iter().filter(|(dll, _)| dll != "OTW_DYNAMIC").collect();
    let address = |index: usize| THUNKS + 16 * index as u32;
    let mut builtin: HashMap<String, u32> = entries.iter().enumerate().map(|(index, (_, name))| (name.clone(), address(index))).collect();
    builtin.insert("__dynamic_base".to_owned(), DYNAMIC);
    let builtin = Rc::new(builtin);
    let thunks = Rc::new(entries.into_iter().enumerate().map(|(index, entry)| (address(index), entry)).collect::<HashMap<_, _>>());
    [x86(), x64()].map(|(mut ctx, memory)| {
        ctx.builtin = builtin.clone();
        Program { ctx, memory: Calls::new(memory), thunks: thunks.clone(), builtin: builtin.clone() }
    })
}

impl Program {
    fn bits(&self) -> u32 {
        self.memory.ptr_size() * 8
    }

    /// Another process of the same width.
    fn another(&self) -> Program {
        let (mut ctx, memory) = if self.memory.ptr_size() == 8 { x64() } else { x86() };
        ctx.builtin = self.builtin.clone();
        Program { ctx, memory: Calls::new(memory), thunks: self.thunks.clone(), builtin: self.builtin.clone() }
    }

    /// The argument count of an import, as the CPU asks it.
    fn count(&self, dll: &str, name: &str) -> Option<usize> {
        let import = ImportName::ByName(name.into());
        if self.memory.ptr_size() == 8 {
            SystemCalls::arg_count64(&self.ctx, dll, &import)
        } else {
            SystemCalls::arg_count(&self.ctx, dll, &import)
        }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let bits = self.bits();
        let count = self.count(dll, name);
        // (WIC has one count for all its methods, in a 64-bit program where
        // it says only how many are read.)
        if !(bits == 64 && name.starts_with("WIC_")) {
            assert_eq!(count, Some(args.len()), "{dll}!{name}'s arguments ({bits}-bit)");
        }
        let mut args = args.to_vec();
        args.resize(count.unwrap_or(0), 0);
        let args = if self.memory.ptr_size() == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{dll}!{name} is not served ({bits}-bit)"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn pointer(&mut self, at: u64) -> u64 {
        let size = self.memory.ptr_size() as usize;
        self.memory.read_bytes_at(at, size).unwrap().iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte))
    }

    /// Method `index` of `object`, through its vtable.
    fn method(&mut self, object: u64, index: u64, args: &[u64]) -> u32 {
        let table = self.pointer(object);
        let address = self.pointer(table + index * u64::from(self.memory.ptr_size())) as u32;
        let (dll, name) = self.thunks.get(&address).cloned().unwrap_or_else(|| panic!("{address:#x} is no method"));
        self.call(&dll, &name, &[&[object], args].concat()) as u32
    }

    /// Put a guest `IUnknown` at `OUTER`; return `[qi, add_ref, release]`.
    fn set_outer(&mut self) -> [u64; 3] {
        let base = if self.memory.ptr_size() == 8 { 0x3_0000_1000 } else { 0x0040_1000 };
        let methods = [base, base + 0x10, base + 0x20];
        let _ = self.memory.write_ptr(OUTER as u32, OUTER_VTABLE);
        let size = self.memory.ptr_size();
        for (slot, &func) in methods.iter().enumerate() {
            let _ = self.memory.write_ptr(OUTER_VTABLE as u32 + size * slot as u32, func);
        }
        methods
    }

    fn asks(&mut self, clsid: &str, iid: &str) {
        let _ = self.memory.write_bytes_at(CLSID, &guid(clsid));
        let _ = self.memory.write_bytes_at(IID, &guid(iid));
        let _ = self.memory.write_bytes_at(OUT, &KEPT.to_le_bytes());
    }

    /// The answer as the kept file writes it, and the object.
    fn answer(&mut self, hr: u32) -> (String, u64) {
        let out = self.pointer(OUT);
        let shown = match out {
            KEPT => "kept",
            0 => "null",
            _ => "set",
        };
        (format!("{hr:08x}:{shown}"), out)
    }

    /// `dll`'s DllGetClassObject.
    fn class_object(&mut self, dll: &str, clsid: &str, iid: &str) -> (String, u64) {
        self.asks(clsid, iid);
        let hr = self.call(dll, "DllGetClassObject", &[CLSID, IID, OUT]) as u32;
        self.answer(hr)
    }

    /// CoGetClassObject(clsid, CLSCTX_INPROC_SERVER, NULL, iid, &out).
    fn co_class_object(&mut self, clsid: &str, iid: &str) -> (String, u64) {
        self.asks(clsid, iid);
        let hr = self.call("OLE32.dll", "CoGetClassObject", &[CLSID, 1, 0, IID, OUT]) as u32;
        self.answer(hr)
    }

    /// The class object's CreateInstance.
    fn create(&mut self, factory: u64, outer: u64, iid: &str) -> (String, u64) {
        self.asks(NO_CLASS, iid);
        let hr = self.method(factory, 3, &[outer, IID, OUT]);
        self.answer(hr)
    }

    /// `dll`'s DllCanUnloadNow, as the kept file writes it.
    fn unload(&mut self, dll: &str) -> String {
        self.call(dll, "DllCanUnloadNow", &[]).to_string()
    }
}

/// The kept file's lines that start with `kind`, in words.
fn lines(kind: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    WINDOWS.lines().map(|line| line.split(' ').collect::<Vec<_>>()).filter(move |words| words[0] == kind)
}

/// OLE32 and combase give an object that makes nothing for any class on
/// Windows; OTW's have their own classes alone.
fn gives_any(dll: &str) -> bool {
    matches!(dll, "ole32.dll" | "combase.dll")
}

/// Which DLL has which of the four functions, and what each answers for a
/// class of another DLL, for one nobody has and for an interface nobody
/// has.
#[test]
fn each_dll_has_the_entry_points_of_windows_and_its_answers() {
    let provided: Vec<&str> = system_exports::dlls().collect();
    let mut asked = 0;
    for program in both() {
        let bits = program.bits();
        for words in lines("dll") {
            let (dll, has) = (words[1], words[2]);
            let mut p = program.another();
            for (letter, name) in ENTRIES {
                let there = has.contains(letter) && provided.contains(&dll);
                assert_eq!(p.count(dll, name), there.then_some(if letter == 'G' { 3 } else { 0 }), "{dll}!{name} ({bits}-bit)");
            }
            if !provided.contains(&dll) {
                continue;
            }
            if has.contains('C') && words[3] != "?" {
                assert_eq!(p.unload(dll), words[3], "{dll}'s DllCanUnloadNow at first ({bits}-bit)");
            }
            let [others, unknown, nobody] = words[4..] else { continue };
            if gives_any(dll) {
                continue;
            }
            assert_eq!(p.class_object(dll, NO_CLASS, ICLASSFACTORY).0, unknown, "{dll}, no class ({bits}-bit)");
            assert_eq!(p.class_object(dll, NO_CLASS, NOBODY).0, nobody, "{dll}, no class and interface ({bits}-bit)");
            for class in lines("class").filter(|class| class[3] != dll) {
                let answer = p.class_object(dll, class[2], ICLASSFACTORY).0;
                assert!(others.split('/').any(|other| other == answer), "{dll}, another's {}: {answer}, not {others} ({bits}-bit)", class[1]);
                asked += 1;
            }
            if has.contains('C') && words[3] != "?" {
                assert_eq!(p.unload(dll), words[3], "{dll}'s DllCanUnloadNow after refusals ({bits}-bit)");
            }
        }
    }
    assert!(asked > 2000, "{asked} classes of other DLLs asked for");
}

/// What the classes of `server` answer for an outer object and another
/// interface than IUnknown: QUARTZ has a code of its own (measured by
/// `scripts/windows-oracle/graph2756.cpp`, #2756).
fn outer_nobody(server: &str) -> &'static str {
    if server == "quartz.dll" {
        "80004002:null"
    } else {
        "80040110:null"
    }
}

/// Every class OTW makes: the DLL Windows has it in, the class object
/// CoGetClassObject and that DLL give (one and the same), what it answers.
#[test]
fn each_class_comes_from_the_dll_windows_has_it_in() {
    let provided: Vec<&str> = system_exports::dlls().collect();
    let mut kept = Vec::new();
    for mut p in both() {
        let bits = p.bits();
        for words in lines("class") {
            let (name, clsid, server, factory, nobody) = (words[1], words[2], words[3], words[4], words[5]);
            kept.push(guid(clsid));
            if bits == 32 && server == "windowscodecs.dll" {
                // OTW has WIC for 64-bit programs alone.
                assert_eq!(p.co_class_object(clsid, ICLASSFACTORY).0, "80040154:null");
                assert_eq!(p.class_object(server, clsid, ICLASSFACTORY).0, "80040111:null");
                continue;
            }
            let class = classobj::of(&p.ctx, &guid(clsid)).unwrap_or_else(|| panic!("{name} is in no record"));
            // Windows has MSXML 4 no more; COM's own table is no key's.
            match name {
                "DOMDocument40" => assert_eq!(class.dll, "msxml4.dll"),
                "GlobalInterfaceTable" => assert_eq!(class.dll, "combase.dll"),
                _ => assert_eq!(class.dll, server, "{name}"),
            }
            let (answer, object) = p.co_class_object(clsid, ICLASSFACTORY);
            if name == "DOMDocument40" {
                assert_eq!(answer, "00000000:set", "{name} ({bits}-bit)");
            } else {
                assert_eq!(answer, factory, "{name} ({bits}-bit)");
                assert_eq!(p.co_class_object(clsid, NOBODY).0, nobody, "{name} ({bits}-bit)");
            }
            let servers: &[&str] = if class.dll == "combase.dll" { &["combase.dll", "ole32.dll", "OLE32.dll"] } else { &[class.dll] };
            for dll in servers.iter().filter(|dll| provided.contains(&dll.to_ascii_lowercase().as_str())) {
                for iid in [ICLASSFACTORY, IUNKNOWN] {
                    assert_eq!(p.class_object(dll, clsid, iid), ("00000000:set".to_owned(), object), "{name} from {dll} ({bits}-bit)");
                }
                assert_eq!(p.class_object(dll, clsid, NOBODY).0, nobody, "{name} from {dll} ({bits}-bit)");
            }
            // The class object's own interfaces (each class's on Windows).
            for (iid, wanted) in [(IUNKNOWN, object), (ICLASSFACTORY, object), (IMARSHAL, 0), (NOBODY, 0)] {
                p.asks(clsid, iid);
                let hr = p.method(object, 0, &[IID, OUT]);
                assert_eq!((hr, p.pointer(OUT)), (if wanted != 0 { 0 } else { 0x8000_4002 }, wanted), "{name} as {iid} ({bits}-bit)");
            }
            assert_eq!(p.create(object, 0, IUNKNOWN).0, "00000000:set", "{name}'s object ({bits}-bit)");
            assert_eq!(p.create(object, 0, NOBODY).0, "80004002:null", "{name}'s object as nobody ({bits}-bit)");
            let outer = words.get(6).copied().unwrap_or("80040110:null");
            let (said, inner) = p.create(object, OUTER, IUNKNOWN);
            assert_eq!(said, outer, "{name}'s object with an outer one ({bits}-bit)");
            if inner != 0 {
                p.method(inner, 2, &[]);
            }
            assert_eq!(p.create(object, OUTER, NOBODY).0, outer_nobody(server), "{name}'s object with an outer one as nobody ({bits}-bit)");
        }
    }
    // The record has no class the measurement has not.
    for class in classobj::classes() {
        assert!(kept.contains(&class.clsid), "{:02x?} of {} is not measured", class.clsid, class.dll);
    }
}

/// CoCreateInstance answers as Windows' `cocreate` lines do (#2580):
/// S_OK for the four families and QUARTZ' classes, which take an outer
/// object (when asked for IUnknown), CLASS_E_NOAGGREGATION for every other
/// class OTW makes (and whenever another interface is asked for with an
/// outer object; not QUARTZ, see [`outer_nobody`]), and
/// REGDB_E_CLASSNOTREG for a class nobody has.
#[test]
fn co_create_instance_keeps_its_answers() {
    for mut p in both() {
        let bits = p.bits();
        for words in lines("class") {
            let (name, clsid, server) = (words[1], words[2], words[3]);
            if bits == 32 && server == "windowscodecs.dll" {
                for (outer, iid) in [(0, IUNKNOWN), (0, NOBODY), (OUTER, IUNKNOWN), (OUTER, NOBODY)] {
                    p.asks(clsid, iid);
                    let hr = p.call("OLE32.dll", "CoCreateInstance", &[CLSID, outer, 1, IID, OUT]) as u32;
                    assert_eq!(p.answer(hr).0, "80040154:null", "{name}, outer {outer:#x}, {iid} ({bits}-bit)");
                }
                continue;
            }
            let outer_unknown = words.get(6).copied().unwrap_or("80040110:null");
            for (outer, iid, wanted) in [
                (0, IUNKNOWN, "00000000:set"),
                (0, NOBODY, "80004002:null"),
                (OUTER, IUNKNOWN, outer_unknown),
                (OUTER, NOBODY, outer_nobody(server)),
            ] {
                p.asks(clsid, iid);
                let hr = p.call("OLE32.dll", "CoCreateInstance", &[CLSID, outer, 1, IID, OUT]) as u32;
                let (said, instance) = p.answer(hr);
                assert_eq!(said, wanted, "{name}, outer {outer:#x}, {iid} ({bits}-bit)");
                if instance != 0 {
                    p.method(instance, 2, &[]);
                }
            }
        }
        for (outer, iid) in [(OUTER, IUNKNOWN), (0, NOBODY)] {
            p.asks(NO_CLASS, iid);
            let hr = p.call("OLE32.dll", "CoCreateInstance", &[CLSID, outer, 1, IID, OUT]) as u32;
            assert_eq!(p.answer(hr).0, "80040154:null", "unknown class, outer {outer:#x} ({bits}-bit)");
        }
    }
}

/// The four families that take an outer object (both WebBrowser classes,
/// the category manager, the network list manager and WIC's two imaging
/// factories) hand back a non-delegating inner IUnknown whose own
/// IUnknown counts the inner object and whose other interfaces forward
/// QueryInterface, AddRef and Release to the outer unknown (#2580).
#[test]
fn the_four_aggregatable_families_delegate_to_their_outer_unknown() {
    const CASES: &[(&str, &str, &str)] = &[
        ("WebBrowser", "D30C1661-CDAF-11D0-8A3E-00C04FC9E26E", "00000112-0000-0000-C000-000000000046"),
        ("WebBrowserV1", "D30C1661-CDAF-11D0-8A3E-00C04FC9E26E", "00000112-0000-0000-C000-000000000046"),
        ("CategoryManager", "0002E013-0000-0000-C000-000000000046", "0002E012-0000-0000-C000-000000000046"),
        ("NetworkListManager", "DCB00000-570F-4A9B-8D69-199FDBA5723B", "DCB00008-570F-4A9B-8D69-199FDBA5723B"),
        ("ImagingFactory", "EC5EC8A9-C395-4314-9C77-54D7A935FF70", "412D0C3A-9650-44FA-AF5B-DD2A06C8E8FB"),
        ("ImagingFactory2", "EC5EC8A9-C395-4314-9C77-54D7A935FF70", "412D0C3A-9650-44FA-AF5B-DD2A06C8E8FB"),
    ];
    for program in both() {
        let bits = program.bits();
        for &(name, first_iid, second_iid) in CASES {
            if bits == 32 && name.starts_with("ImagingFactory") {
                continue;
            }
            let words = lines("class").find(|w| w[1] == name).unwrap();
            let (clsid, dll) = (words[2], words[3]);
            for via_factory in [false, true] {
                let mut p = program.another();
                let [outer_qi, outer_add, outer_rel] = p.set_outer();
                let make = |p: &mut Program, iid: &str| {
                    if via_factory {
                        let factory = p.co_class_object(clsid, ICLASSFACTORY).1;
                        let made = p.create(factory, OUTER, iid);
                        p.method(factory, 2, &[]);
                        made
                    } else {
                        p.asks(clsid, iid);
                        let hr = p.call("OLE32.dll", "CoCreateInstance", &[CLSID, OUTER, 1, IID, OUT]) as u32;
                        p.answer(hr)
                    }
                };
                // Aggregating with an interface other than IUnknown is refused.
                assert_eq!(make(&mut p, first_iid), ("80040110:null".to_owned(), 0), "{name}, factory={via_factory} ({bits}-bit)");
                assert!(p.memory.calls.is_empty());

                let (said, inner) = make(&mut p, IUNKNOWN);
                assert_eq!(said, "00000000:set", "{name}, factory={via_factory} ({bits}-bit)");
                assert!(p.memory.calls.is_empty(), "{name}: outer untouched on creation");

                // Non-delegating inner IUnknown: counts itself, refuses unknown IIDs.
                p.asks(clsid, IUNKNOWN);
                assert_eq!(p.method(inner, 0, &[IID, OUT]), 0);
                assert_eq!(p.pointer(OUT), inner);
                assert_eq!(p.method(inner, 1, &[]), 3, "{name}: inner AddRef");
                assert_eq!(p.method(inner, 2, &[]), 2, "{name}: inner Release");
                assert_eq!(p.method(inner, 2, &[]), 1, "{name}: inner Release");
                p.asks(clsid, NOBODY);
                assert_eq!(p.method(inner, 0, &[IID, OUT]), 0x8000_4002);
                assert_eq!(p.pointer(OUT), 0);
                assert!(p.memory.calls.is_empty(), "{name}: inner IUnknown never calls outer");

                // Secondary interfaces delegate IUnknown to `OUTER` and AddRef it when queried.
                for secondary_iid in [first_iid, second_iid] {
                    p.asks(clsid, secondary_iid);
                    assert_eq!(p.method(inner, 0, &[IID, OUT]), 0, "{name} -> {secondary_iid} ({bits}-bit)");
                    let face = p.pointer(OUT);
                    assert!(face != 0 && face != inner, "{name}: distinct delegating interface");
                    assert_eq!(std::mem::take(&mut p.memory.calls), [(outer_add, vec![OUTER])], "{name}: outer AddRef on inner QI");

                    p.memory.result = 7;
                    assert_eq!(p.method(face, 1, &[]), 7, "{name}: delegated AddRef");
                    p.memory.result = 6;
                    assert_eq!(p.method(face, 2, &[]), 6, "{name}: delegated Release");
                    p.memory.result = 0x8000_4002;
                    p.asks(clsid, NOBODY);
                    assert_eq!(p.method(face, 0, &[IID, OUT]), 0x8000_4002, "{name}: delegated QI");
                    assert_eq!(
                        std::mem::take(&mut p.memory.calls),
                        [(outer_add, vec![OUTER]), (outer_rel, vec![OUTER]), (outer_qi, vec![OUTER, IID, OUT])],
                        "{name} ({bits}-bit)"
                    );
                }

                if dll == "ieframe.dll" {
                    assert_eq!(p.unload(dll), "1", "{name}: alive while aggregated");
                }
                assert_eq!(p.method(inner, 2, &[]), 0, "{name}: inner destroyed at 0");
                assert!(p.memory.calls.is_empty(), "{name}: inner Release does not Release outer");
                if dll == "ieframe.dll" {
                    assert_eq!(p.unload(dll), "0", "{name}: unloaded after inner Release");
                }
            }
        }
    }
}

/// DllCanUnloadNow says no while a class object, an instance or a lock of
/// the DLL is there, and as long as Windows' does.
#[test]
fn a_dll_can_be_unloaded_when_its_objects_are_gone() {
    let mut measured = 0;
    for program in both() {
        let bits = program.bits();
        for words in lines("class").filter(|words| words.len() == 11 && words[8] != "---") {
            let (name, clsid, dll) = (words[1], words[2], words[3]);
            let mut p = program.another();
            if p.count(dll, "DllCanUnloadNow").is_none() || classobj::of(&p.ctx, &guid(clsid)).is_none() {
                continue;
            }
            let factory = |p: &mut Program| p.class_object(dll, clsid, ICLASSFACTORY).1;
            let object = factory(&mut p);
            p.method(object, 2, &[]);
            let mut held = p.unload(dll);
            factory(&mut p);
            held += &p.unload(dll);
            assert_eq!(p.method(object, 1, &[]), 2, "{name}: AddRef");
            assert_eq!(p.method(object, 2, &[]), 1, "{name}: Release");
            p.method(object, 2, &[]);
            held += &p.unload(dll);
            assert_eq!(held, words[8], "{name}'s class object given back, held, given back ({bits}-bit)");
            // An instance alone.
            factory(&mut p);
            let instance = p.create(object, 0, IUNKNOWN).1;
            p.method(object, 2, &[]);
            let mut alive = p.unload(dll);
            p.method(instance, 2, &[]);
            alive += &p.unload(dll);
            assert_eq!(alive, words[9], "{name}'s instance ({bits}-bit)");
            // A lock alone.
            let mut locked = String::new();
            for lock in [1, 0] {
                factory(&mut p);
                assert_eq!(p.method(object, 4, &[lock]), 0);
                p.method(object, 2, &[]);
                locked += &p.unload(dll);
            }
            assert_eq!(locked, words[10], "{name}'s lock ({bits}-bit)");
            measured += 1;
        }
    }
    assert_eq!(measured, 12 + 14, "classes of DLLs OTW has, 32-bit and 64-bit");
}

/// DllRegisterServer's answers, those measured.
#[test]
fn registering_a_system_dll_answers_as_on_windows() {
    for mut p in both() {
        let bits = p.bits();
        for words in lines("register") {
            assert_eq!(format!("{:08x}", p.call(words[1], "DllRegisterServer", &[])), words[2], "{} ({bits}-bit)", words[1]);
        }
        assert_eq!(p.call("shell32.dll", "DllUnregisterServer", &[]), 0);
    }
}

/// A program that takes a class factory straight from a DLL: the module,
/// GetProcAddress, DllGetClassObject, CreateInstance.
#[test]
fn a_program_takes_a_class_factory_by_get_proc_address() {
    for mut p in both() {
        let bits = p.bits();
        let find = |p: &mut Program, dll: &str, name: &str| {
            let module = kernel32::process_module_handle(&p.ctx, dll).unwrap_or_else(|| panic!("{dll} has no handle"));
            module::proc_address(&p.ctx, &mut p.memory, module, &ImportName::ByName(name.into()), 0)
        };
        let ctx = p.ctx.clone();
        // combase has no DllRegisterServer, KERNEL32 none of them.
        assert_eq!(find(&mut p, "combase", "DllRegisterServer"), None, "{bits}-bit");
        assert_eq!(find(&mut p, "kernel32", "DllGetClassObject"), None, "{bits}-bit");
        for (dll, clsid) in [("windows.storage", "{00021401-0000-0000-C000-000000000046}"), ("combase", "{00000303-0000-0000-C000-000000000046}")] {
            let address = find(&mut p, dll, "DllGetClassObject").unwrap_or_else(|| panic!("{dll}'s DllGetClassObject ({bits}-bit)"));
            let slot = ctx.shared.borrow().dynamic_imports.iter().position(|(_, name)| name == "DllGetClassObject").unwrap();
            assert!(address >= DYNAMIC && address < THUNKS);
            p.asks(clsid, ICLASSFACTORY);
            // (Both DLLs' thunks: this one's is the last made.)
            let slot = ctx.shared.borrow().dynamic_imports.iter().rposition(|(_, name)| name == "DllGetClassObject").unwrap_or(slot);
            assert_eq!(p.call("OTW_DYNAMIC", &format!("slot{slot}"), &[CLSID, IID, OUT]), 0, "{dll} ({bits}-bit)");
            let factory = p.pointer(OUT);
            assert_eq!(p.create(factory, 0, IUNKNOWN).0, "00000000:set", "{dll} ({bits}-bit)");
        }
    }
}
