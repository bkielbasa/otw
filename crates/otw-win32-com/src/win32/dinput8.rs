//! DINPUT8.DLL (#2928): `DirectInput8Create` and `IDirectInput8`, wide and
//! narrow, on a machine without a game controller. Games and emulators make
//! one at their start to list the controllers (PPSSPP ended there).
//!
//! As measured on Windows (`scripts/windows-oracle/dinput2928.c`, Server
//! 2025 and 2022, x64 and x86 alike): which versions, interfaces and modules
//! are taken, that a class without a device lists nothing and is no error,
//! which classes and flags are refused, and that a device that is not there
//! is REGDB_E_CLASSNOTREG.
//!
//! What Windows has and this has not: the system mouse and keyboard as
//! devices (they are neither listed nor made, so a program falls back on
//! window messages), IDirectInputJoyConfig8 and the control panel; reading
//! controllers is #29's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::kernel::pe::ImportName;
use crate::win32::{dlls::Answer, winrt::guid_bytes, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const FILE: &str = "dinput8.dll";

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const CLASS_E_NOAGGREGATION: u64 = 0x8004_0110;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const E_INVALIDARG: u64 = 0x8007_0057;
/// DIERR_NOTINITIALIZED, DIERR_OLDDIRECTINPUTVERSION and
/// DIERR_BETADIRECTINPUTVERSION.
const NOT_INITIALIZED: u64 = 0x8007_0015;
const OLD_DIRECTINPUT: u64 = 0x8007_047E;
const BETA_DIRECTINPUT: u64 = 0x8007_0481;

const VERSION: u32 = 0x0800;

const IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IDIRECTINPUT8A: &str = "BF798030-483A-4DA2-AA99-5D64ED369700";
const IDIRECTINPUT8W: &str = "BF798031-483A-4DA2-AA99-5D64ED369700";

/// DIEDFL_ATTACHEDONLY, FORCEFEEDBACK, INCLUDEALIASES, INCLUDEPHANTOMS and
/// INCLUDEHIDDEN.
const ENUM_FLAGS: u32 = 0x1 | 0x100 | 0x1_0000 | 0x2_0000 | 0x4_0000;

/// IDirectInput8's methods in their order, each with how many arguments it
/// takes after `this`.
const METHODS: &[(&str, usize)] = &[
    ("QueryInterface", 2),
    ("AddRef", 0),
    ("Release", 0),
    ("CreateDevice", 3),
    ("EnumDevices", 4),
    ("GetDeviceStatus", 1),
    ("RunControlPanel", 2),
    ("Initialize", 2),
    ("FindDevice", 3),
    ("EnumDevicesBySemantics", 5),
    ("ConfigureDevices", 4),
];

fn entry_name(method: &str) -> String {
    format!("DI8_{method}")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    METHODS.iter().map(|(method, _)| entry_name(method)).collect()
}

/// The arguments of `name`, a method's `this` first: as many stack slots in
/// a 32-bit program.
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match name {
        "DirectInput8Create" => dll.eq_ignore_ascii_case(FILE).then_some(5),
        _ => {
            let method = name.strip_prefix("DI8_")?;
            METHODS.iter().find(|(m, _)| *m == method).map(|(_, count)| 1 + count)
        }
    }
}

#[derive(Default, Debug)]
pub struct State {
    vtable: u32,
    /// The objects handed out, with their reference counts. An object is
    /// two pointers to the methods: its IDirectInput8W, then its
    /// IDirectInput8A.
    objects: HashMap<u32, u32>,
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let table = ctx.shared.borrow().ext.get::<State>().vtable;
    if table != 0 {
        return table;
    }
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * METHODS.len() as u32).unwrap_or(0);
    for (index, (method, _)) in METHODS.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(&entry_name(method))));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtable = table;
    table
}

/// Where in an object the interface `iid` is, in pointers.
fn face(iid: &[u8]) -> Option<u32> {
    if iid == guid_bytes(IUNKNOWN) || iid == guid_bytes(IDIRECTINPUT8W) {
        Some(0)
    } else {
        (iid == guid_bytes(IDIRECTINPUT8A)).then_some(1)
    }
}

/// What a version and a module are worth: Initialize's answer, and why
/// DirectInput8Create makes nothing.
fn initialized(memory: &mut dyn GuestMemory, module: u64, version: u32) -> u64 {
    match version {
        0 => NOT_INITIALIZED,
        v if v < VERSION => BETA_DIRECTINPUT,
        v if v > VERSION => OLD_DIRECTINPUT,
        _ if module != 0 && memory.read_bytes_at(module, 2).is_some_and(|mz| mz == b"MZ") => S_OK,
        _ => E_INVALIDARG,
    }
}

/// (module, version, &IID, &out, outer).
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (module, version, out) = (a[0], a[1] as u32, a[3]);
    if out == 0 {
        return E_POINTER;
    }
    let _ = memory.write_ptr_at(out, 0);
    if a[4] != 0 {
        return CLASS_E_NOAGGREGATION;
    }
    let iid = memory.read_bytes_at(a[2], 16).unwrap_or_default();
    let Some(face) = face(&iid) else { return E_NOINTERFACE };
    let answer = initialized(memory, module, version);
    if answer != S_OK {
        return answer;
    }
    let table = vtable(ctx, memory);
    let size = memory.ptr_size();
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return E_OUTOFMEMORY };
    let _ = memory.write_ptr(object, table.into());
    let _ = memory.write_ptr(object + size, table.into());
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(object, 1);
    let _ = memory.write_ptr_at(out, (object + face * size).into());
    S_OK
}

/// (class or type, callback, its data, flags): no device is listed.
fn enum_devices(kind: u32, callback: u64, flags: u32) -> u64 {
    // DI8DEVCLASS_ALL to GAMECTRL, DI8DEVTYPE_DEVICE to SUPPLEMENTAL.
    let known = matches!(kind, 0..=4 | 0x11..=0x1C);
    if callback == 0 || !known || flags & !ENUM_FLAGS != 0 {
        return E_INVALIDARG;
    }
    S_OK
}

/// A function or a method called (a method's `this` first), the arguments
/// whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(FILE, name)?;
    let mut a = args.to_vec();
    a.resize(count, 0);
    let method = match name {
        "DirectInput8Create" => return Some(ApiOutcome::wide(create(ctx, memory, &a), count)),
        _ => name.strip_prefix("DI8_")?,
    };
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[dinput8] IDirectInput8.{method}");
    }
    let size = memory.ptr_size();
    let this = a[0] as u32;
    let found = {
        let shared = ctx.shared.borrow();
        let objects = &shared.ext.get::<State>().objects;
        [this, this.wrapping_sub(size)].into_iter().find_map(|at| objects.get(&at).map(|&refs| (at, refs)))
    };
    // (One let go by its last Release.)
    let Some((object, refs)) = found else { return Some(ApiOutcome::wide(E_INVALIDARG, count)) };
    let set_refs = |refs: u32| {
        let mut shared = ctx.shared.borrow_mut();
        let objects = &mut shared.ext.get_mut::<State>().objects;
        // (The object's memory stays: a program calling it after its last
        // Release reads its methods still there.)
        if refs == 0 {
            objects.remove(&object);
        } else {
            objects.insert(object, refs);
        }
        u64::from(refs)
    };
    let value = match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
            match face(&iid) {
                _ if a[2] == 0 => E_POINTER,
                Some(face) => {
                    let _ = memory.write_ptr_at(a[2], (object + face * size).into());
                    set_refs(refs + 1);
                    S_OK
                }
                None => {
                    let _ = memory.write_ptr_at(a[2], 0);
                    E_NOINTERFACE
                }
            }
        }
        "AddRef" => set_refs(refs + 1),
        "Release" => set_refs(refs - 1),
        // (&GUID, &device, outer)
        "CreateDevice" => {
            if a[2] != 0 {
                let _ = memory.write_ptr_at(a[2], 0);
            }
            if a[1] == 0 || a[2] == 0 { E_POINTER } else { REGDB_E_CLASSNOTREG }
        }
        "EnumDevices" => enum_devices(a[1] as u32, a[2], a[4] as u32),
        // (&GUID)
        "GetDeviceStatus" => if a[1] == 0 { E_POINTER } else { REGDB_E_CLASSNOTREG },
        // (window, flags): there is no such panel.
        "RunControlPanel" => if a[2] as u32 != 0 { E_INVALIDARG } else { E_NOTIMPL },
        "Initialize" => initialized(memory, a[1], a[2] as u32),
        // (&class, name, &GUID): the GUID stays as it was.
        "FindDevice" => REGDB_E_CLASSNOTREG,
        // EnumDevicesBySemantics, ConfigureDevices: action maps.
        _ => E_NOTIMPL,
    };
    Some(ApiOutcome::wide(value, count))
}

/// The DLL, registered with the core.
pub struct DInput8;

/// What `leaves` registers.
pub static DLL: DInput8 = DInput8;

impl crate::win32::dlls::Dll for DInput8 {
    fn name(&self) -> &'static str {
        "dinput8"
    }

    fn order(&self) -> u8 {
        122
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(entry_names().into_iter().map(|name| (FILE.to_owned(), name)));
    }

    fn late32_arg_count(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        arg_count(dll, name.as_str()?).map(Some)
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> Answer<ApiOutcome> {
        let args: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        self.call64(ctx, memory, dll, name, &args)
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        self.late32_arg_count(dll, name)
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
        let name = name.as_str()?;
        arg_count(dll, name)?;
        Some(call(ctx, memory, name, args))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<State>();
    }
}

#[cfg(test)]
#[path = "dinput8_tests.rs"]
mod tests;
