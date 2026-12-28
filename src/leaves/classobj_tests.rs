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
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{kernel32, module, system_exports, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../crates/otw-win32-core/src/win32/nt6/testdata/fact2488-windows.txt");

const CLSID: u64 = 0x1_0000;
const IID: u64 = 0x1_0020;
const OUT: u64 = 0x1_0040;
/// An outer object whose methods nobody calls here.
const OUTER: u64 = 0x1_0080;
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
    memory: Sparse,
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
        Program { ctx, memory, thunks: thunks.clone(), builtin: builtin.clone() }
    })
}

impl Program {
    fn bits(&self) -> u32 {
        self.memory.1 * 8
    }

    /// Another process of the same width.
    fn another(&self) -> Program {
        let (mut ctx, memory) = if self.memory.1 == 8 { x64() } else { x86() };
        ctx.builtin = self.builtin.clone();
        Program { ctx, memory, thunks: self.thunks.clone(), builtin: self.builtin.clone() }
    }

    /// The argument count of an import, as the CPU asks it.
    fn count(&self, dll: &str, name: &str) -> Option<usize> {
        let import = ImportName::ByName(name.into());
        if self.memory.1 == 8 {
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
        let args = if self.memory.1 == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{dll}!{name} is not served ({bits}-bit)"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn pointer(&mut self, at: u64) -> u64 {
        let size = self.memory.1 as usize;
        self.memory.read_bytes_at(at, size).unwrap().iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte))
    }

    /// Method `index` of `object`, through its vtable.
    fn method(&mut self, object: u64, index: u64, args: &[u64]) -> u32 {
        let table = self.pointer(object);
        let address = self.pointer(table + index * u64::from(self.memory.1)) as u32;
        let (dll, name) = self.thunks.get(&address).cloned().unwrap_or_else(|| panic!("{address:#x} is no method"));
        self.call(&dll, &name, &[&[object], args].concat()) as u32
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
            // (The WebBrowser control, the category manager, the network
            // list manager and WIC take an outer object on Windows; no
            // class does in OTW.)
            let outer = match words.get(6) {
                Some(&"00000000:set") | None => "80040110:null",
                Some(outer) => outer,
            };
            if name != "GlobalInterfaceTable" {
                assert_eq!(p.create(object, OUTER, IUNKNOWN).0, outer, "{name}'s object with an outer one ({bits}-bit)");
            }
        }
    }
    // The record has no class the measurement has not.
    for class in classobj::classes() {
        assert!(kept.contains(&class.clsid), "{:02x?} of {} is not measured", class.clsid, class.dll);
    }
}

/// CoCreateInstance does not go through the class objects: what it
/// answered before there were any it answers still (with an outer object
/// REGDB_E_CLASSNOTREG, where Windows says CLASS_E_NOAGGREGATION).
#[test]
fn co_create_instance_keeps_its_answers() {
    for mut p in both() {
        let bits = p.bits();
        for name in ["TaskScheduler", "DOMDocument60", "MMDeviceEnumerator", "ShellLink"] {
            let clsid = lines("class").find(|words| words[1] == name).unwrap()[2];
            for (outer, iid, wanted) in [(0, IUNKNOWN, "00000000:set"), (0, NOBODY, "80004002:null"), (OUTER, IUNKNOWN, "80040154:null")] {
                p.asks(clsid, iid);
                let hr = p.call("OLE32.dll", "CoCreateInstance", &[CLSID, outer, 1, IID, OUT]) as u32;
                assert_eq!(p.answer(hr).0, wanted, "{name}, outer {outer:#x}, {iid} ({bits}-bit)");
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
    assert_eq!(measured, 11 + 13, "classes of DLLs OTW has, 32-bit and 64-bit");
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
