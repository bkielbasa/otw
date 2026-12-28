//! The system DLLs' COM entry points, `DllGetClassObject`,
//! `DllCanUnloadNow`, `DllRegisterServer` and `DllUnregisterServer`, and
//! the class objects of the classes OTW makes itself (#2488), as measured
//! on Windows (`scripts/windows-oracle/fact2488.c`,
//! `testdata/fact2488-windows.txt`).
//!
//! Which DLL a class is in is said once: by each leaf for its classes
//! (`Dll::classes`), by [`own_classes`] for the core's. [`of`] reads it
//! for `CoGetClassObject`, for a DLL's `DllGetClassObject`, and before a
//! leaf makes an object (`dlls::registry::create_instance`), so a class
//! that is not in the record is not made at all.
//!
//! Which DLL has which of the four functions is Windows' export lists'
//! word (`system_exports`), for a 32-bit and a 64-bit program apart.
//!
//! A class has one class object in a process; it stays where it is when
//! its last reference goes, as most of Windows' (they are static).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use super::psreg::IID_IUNKNOWN;
use super::typeinfo::write_ptr;
use crate::win32::dlls::registry::{self as leaves, Answer};
use crate::win32::{system_exports, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_UNEXPECTED: u32 = 0x8000_FFFF;
const E_ACCESSDENIED: u32 = 0x8007_0005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_INVALIDARG: u32 = 0x8007_0057;
/// HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND).
const FILE_NOT_FOUND: u32 = 0x8007_0002;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;
const CLASS_E_CLASSNOTAVAILABLE: u32 = 0x8004_0111;
const REGDB_E_CLASSNOTREG: u32 = 0x8004_0154;

/// {00000001-0000-0000-C000-000000000046}
const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// A class OTW makes the objects of, and the DLL Windows has it in
/// (its `InprocServer32`, in lower case).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    pub clsid: [u8; 16],
    pub dll: &'static str,
    /// OTW has it for 64-bit programs alone.
    pub x64_only: bool,
}

impl Class {
    pub const fn new(clsid: [u8; 16], dll: &'static str) -> Class {
        Class { clsid, dll, x64_only: false }
    }
}

/// The classes the core makes: the monikers, the global interface table
/// and the shell's drag image helper.
fn own_classes() -> Vec<Class> {
    use super::moniker::{
        CLSID_ANTI_MONIKER, CLSID_CLASS_MONIKER, CLSID_COMPOSITE_MONIKER, CLSID_FILE_MONIKER, CLSID_ITEM_MONIKER, CLSID_NEW_MONIKER, CLSID_POINTER_MONIKER,
    };
    [
        CLSID_FILE_MONIKER,
        CLSID_ITEM_MONIKER,
        CLSID_ANTI_MONIKER,
        CLSID_POINTER_MONIKER,
        CLSID_COMPOSITE_MONIKER,
        CLSID_CLASS_MONIKER,
        // (In no key of the registry: COM's own.)
        super::git::CLSID_STD_GLOBAL_INTERFACE_TABLE,
    ]
    .into_iter()
    .map(|clsid| Class::new(clsid, "combase.dll"))
    .chain([Class::new(CLSID_NEW_MONIKER, "comsvcs.dll"), Class::new(crate::win32::dragdrop::CLSID_DRAG_DROP_HELPER, "shell32.dll")])
    .collect()
}

/// Every class OTW makes objects of.
pub fn classes() -> Vec<Class> {
    let mut all = own_classes();
    all.extend(leaves::classes());
    all
}

/// The record of the class `clsid`, if OTW makes its objects for a
/// program such as `ctx`'s.
pub fn of(ctx: &ApiContext, clsid: &[u8]) -> Option<Class> {
    let x64 = ctx.shared.borrow().x64;
    classes().into_iter().find(|class| class.clsid == clsid && (x64 || !class.x64_only))
}

/// The class objects' methods (OLE32's thunks).
pub const METHODS: &[&str] =
    &["ClassObject_QueryInterface", "ClassObject_AddRef", "ClassObject_Release", "ClassObject_CreateInstance", "ClassObject_LockServer"];

#[derive(Debug)]
struct ClassObject {
    class: Class,
    refs: u32,
}

/// A process's class objects.
#[derive(Debug, Default)]
pub struct State {
    /// By their address.
    objects: BTreeMap<u64, ClassObject>,
    /// LockServer's count of each DLL.
    locks: BTreeMap<&'static str, i32>,
    /// The DLLs that gave a class object.
    asked: BTreeSet<&'static str>,
}

/// Whether `name` is one of the four functions.
pub fn is_entry(name: &str) -> bool {
    matches!(name, "DllGetClassObject" | "DllCanUnloadNow" | "DllRegisterServer" | "DllUnregisterServer")
}

/// The argument count of `dll!name`, for a 32-bit (`pe32`) or a 64-bit
/// program: one of the four functions where the DLL of that width has it
/// on Windows, or a class object's method.
pub fn arg_count(dll: &str, name: &str, pe32: bool) -> Answer<usize> {
    if is_entry(name) {
        return Some(system_exports::has(&file(dll), name, pe32).then_some(if name == "DllGetClassObject" { 3 } else { 0 }));
    }
    let method = name.strip_prefix("ClassObject_")?;
    Some(match method {
        "AddRef" | "Release" => Some(1),
        "LockServer" => Some(2),
        "QueryInterface" => Some(3),
        "CreateInstance" => Some(4),
        _ => None,
    })
}

/// A call of one of them, its arguments whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, a: &[u64]) -> Answer<ApiOutcome> {
    let count = match arg_count(dll, name, memory.ptr_size() == 4)? {
        Some(count) => count,
        None => return Some(None),
    };
    let dll = file(dll);
    let dll = dll.as_str();
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "DllGetClassObject" => {
            let hr = get_class_object(ctx, memory, dll, arg(0), arg(1), arg(2));
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                let clsid = guid_at(memory, arg(0));
                eprintln!("[com] {dll}!DllGetClassObject {}: {hr:#010x}", crate::win32::shell::guid_text(&clsid));
            }
            hr
        }
        "DllCanUnloadNow" => u32::from(held(ctx, dll)) * S_FALSE,
        "DllRegisterServer" => register_server(dll),
        // (Not measured: it would take the runner's own keys away.)
        "DllUnregisterServer" => S_OK,
        _ => method(ctx, memory, name, &arg),
    };
    Some(Some(ApiOutcome::wide(u64::from(value), count)))
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// `dll` as an import names it (`DSOUND`), as the tables here do.
fn file(dll: &str) -> String {
    let mut file = dll.to_ascii_lowercase();
    if !file.contains('.') {
        file.push_str(".dll");
    }
    file
}

/// The DLL whose classes `dll` hands out: OLE32's are combase's.
fn server(dll: &str) -> &str {
    if dll == "ole32.dll" {
        "combase.dll"
    } else {
        dll
    }
}

/// What a class object of the class's DLL is not given for: an interface
/// other than IUnknown and IClassFactory. The shell's DLLs look for class
/// and interface together.
fn no_interface(dll: &str) -> u32 {
    match dll {
        "comdlg32.dll" | "explorerframe.dll" | "ieframe.dll" | "mmdevapi.dll" | "shell32.dll" | "sud.dll" | "windows.storage.dll" => CLASS_E_CLASSNOTAVAILABLE,
        _ => E_NOINTERFACE,
    }
}

/// What `dll` answers for a class it has not, and whether it clears the
/// out pointer. `factory`: IUnknown or IClassFactory is asked for;
/// `known`: the class is another DLL's of the system.
/// (OLE32 and combase give an object for any class on Windows, which
/// makes nothing but an IUnknown: not here.)
fn no_class(dll: &str, factory: bool, known: bool) -> (u32, bool) {
    match dll {
        "avifil32.dll" => (E_UNEXPECTED, true),
        "ddraw.dll" => (E_FAIL, true),
        "hlink.dll" => (E_NOINTERFACE, true),
        "evr.dll" | "msi.dll" if !factory => (E_NOINTERFACE, true),
        "shdocvw.dll" => (FILE_NOT_FOUND, true),
        "ieframe.dll" if factory => (FILE_NOT_FOUND, true),
        // (It looks for the class's .NET assembly in the registry.)
        "mscoree.dll" => (if known { REGDB_E_CLASSNOTREG } else { FILE_NOT_FOUND }, false),
        "winhttp.dll" => (CLASS_E_CLASSNOTAVAILABLE, false),
        _ => (CLASS_E_CLASSNOTAVAILABLE, true),
    }
}

/// `dll`'s DllGetClassObject(&clsid, &iid, &out).
fn get_class_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, clsid: u64, iid: u64, out: u64) -> u32 {
    if out == 0 {
        // (Many of Windows' fault.)
        return if matches!(dll, "dsound.dll" | "ole32.dll") { E_INVALIDARG } else { E_POINTER };
    }
    let clsid = guid_at(memory, clsid);
    let class = of(ctx, &clsid);
    let server = server(dll);
    if let Some(class) = class.filter(|class| class.dll == server) {
        return give(ctx, memory, class, iid, out);
    }
    let iid = guid_at(memory, iid);
    let (hr, clears) = no_class(server, iid == IID_IUNKNOWN || iid == IID_ICLASSFACTORY, class.is_some());
    if clears {
        write_ptr(memory, out, 0);
    }
    hr
}

/// The class object of `class` written at `out`: what its DLL's
/// DllGetClassObject gives, and so CoGetClassObject.
pub fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: Class, iid: u64, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    let iid = guid_at(memory, iid);
    if iid != IID_IUNKNOWN && iid != IID_ICLASSFACTORY {
        return no_interface(class.dll);
    }
    let existing = ctx.shared.borrow().ext.find::<State>().and_then(|state| state.objects.iter().find(|(_, o)| o.class == class).map(|(&at, _)| at));
    let object = match existing {
        Some(object) => object,
        None => {
            let Some(at) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size().max(8)) else { return E_OUTOFMEMORY };
            crate::win32::set_vtable(ctx, memory, at, METHODS);
            ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(u64::from(at), ClassObject { class, refs: 0 });
            u64::from(at)
        }
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        state.asked.insert(class.dll);
        if let Some(given) = state.objects.get_mut(&object) {
            given.refs += 1;
        }
    }
    write_ptr(memory, out, object);
    S_OK
}

/// A class object's method, `arg(0)` the object.
fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, arg: &dyn Fn(usize) -> u64) -> u32 {
    let this = arg(0);
    let Some(class) = ctx.shared.borrow().ext.find::<State>().and_then(|state| state.objects.get(&this).map(|o| o.class)) else {
        return E_FAIL;
    };
    let count = |change: i32| {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<State>().objects.get_mut(&this).map_or(0, |object| {
            object.refs = object.refs.saturating_add_signed(change);
            object.refs
        })
    };
    match name {
        "ClassObject_AddRef" => count(1),
        "ClassObject_Release" => count(-1),
        "ClassObject_QueryInterface" => {
            if arg(2) == 0 {
                return E_POINTER;
            }
            let iid = guid_at(memory, arg(1));
            let known = iid == IID_IUNKNOWN || iid == IID_ICLASSFACTORY;
            write_ptr(memory, arg(2), if known { this } else { 0 });
            if !known {
                return E_NOINTERFACE;
            }
            count(1);
            S_OK
        }
        "ClassObject_LockServer" => {
            let mut shared = ctx.shared.borrow_mut();
            let locks = shared.ext.get_mut::<State>().locks.entry(class.dll).or_default();
            *locks = (*locks + if arg(1) as u32 != 0 { 1 } else { -1 }).max(0); // guard: values (a BOOL)
            S_OK
        }
        // CreateInstance(outer, &iid, &out).
        _ => {
            let (outer, iid, out) = (arg(1), arg(2), arg(3));
            if out == 0 {
                return E_POINTER;
            }
            write_ptr(memory, out, 0);
            // (None of a class that is there: it takes no outer object.)
            crate::win32::com::own_instance(ctx, memory, &class.clsid, outer, iid, out).unwrap_or(CLASS_E_NOAGGREGATION)
        }
    }
}

/// Whether `dll`'s DllCanUnloadNow says no (S_FALSE): one of its class
/// objects, locks or objects is there; or it says so whatever happens, or
/// from its first class object on.
fn held(ctx: &ApiContext, dll: &str) -> bool {
    if matches!(dll, "clbcatq.dll" | "oleaut32.dll" | "shell32.dll" | "windows.storage.dll" | "winhttp.dll") {
        return true;
    }
    let counted = ctx.shared.borrow().ext.find::<State>().is_some_and(|state| {
        state.objects.values().any(|object| object.refs != 0 && object.class.dll == dll)
            || state.locks.get(dll).is_some_and(|&count| count != 0)
            || (matches!(dll, "comsvcs.dll" | "windowscodecs.dll") && state.asked.contains(dll))
    });
    counted || leaves::has_objects(ctx, dll)
}

/// `dll`'s DllRegisterServer.
fn register_server(dll: &str) -> u32 {
    match dll {
        "ole32.dll" => crate::win32::com::register_server(),
        // (Measured as an administrator.)
        "oleaut32.dll" => E_ACCESSDENIED,
        // (Of the others SHELL32, URLMON, WINTRUST and RSAENH measured.)
        _ => S_OK,
    }
}

#[cfg(test)]
#[path = "classobj_tests.rs"]
mod tests;
