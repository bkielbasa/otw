//! The COM runtime: creating objects from their class IDs.
//!
//! `CoCreateInstance` and `CoGetClassObject` find a class the way OLE32
//! does: first among the class objects the program registered with
//! `CoRegisterClassObject`, then in the registry, where
//! `HKEY_CLASSES_ROOT\CLSID\{clsid}\InprocServer32` names the DLL that
//! serves it. The DLL is loaded and its `DllGetClassObject` asked for the
//! class factory, whose `CreateInstance` makes the object.
//!
//! With CLSCTX_LOCAL_SERVER, a class with no server in the process is
//! had from another process (`nt6::localsrv`, #1793): a class object
//! registered there for CLSCTX_LOCAL_SERVER, or the class's
//! `LocalServer32` started for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{
        module,
        nt6::classobj,
        nt6::typeinfo::{call_method, read_ptr, write_ptr},
        registry, shell, ApiContext, ApiOutcome, GuestMemory,
    },
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_INVALIDARG: u32 = 0x8007_0057;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;
const REGDB_E_CLASSNOTREG: u32 = 0x8004_0154;
const CO_E_DLLNOTFOUND: u32 = 0x8004_01F8;
const CO_E_ERRORINDLL: u32 = 0x8004_01F9;

/// IID_IClassFactory {00000001-0000-0000-C000-000000000046}.
const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// A class object registered with `CoRegisterClassObject`: the program's
/// object at its whole address (a 64-bit one may be above 4 GiB, #1648).
#[derive(Clone, Debug)]
pub struct ClassObject {
    pub clsid: [u8; 16],
    pub object: u64,
    pub cookie: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CoResumeClassObjects" | "CoSuspendClassObjects" | "CoAddRefServerProcess" | "CoReleaseServerProcess" => 0,
        "CoRevokeClassObject" | "CoGetState" | "CoSetState" | "PropVariantClear" | "OleRun" => 1,
        "CoTaskMemRealloc" | "PropVariantCopy" | "FreePropVariantArray"
        | "StringFromCLSID" | "StringFromIID" => 2,
        "ProgIDFromCLSID" => 2,
        "CoCreateInstance" | "CoGetClassObject" | "CoRegisterClassObject" => 5,
        _ => return None,
    })
}

/// The class a ProgID names (`HKCR\ProgID\CLSID`), or one of the leaves'
/// built-in classes, registered or not (MSXML's documents):
/// `CLSIDFromProgID`'s and `CLSIDFromString`'s (`nt6::guidstr`).
pub fn class_of_progid(progid: &str) -> Option<[u8; 16]> {
    let key = format!("HKEY_CLASSES_ROOT\\{progid}\\CLSID");
    registry::query(&key, "")
        .and_then(|(_, text)| shell::parse_guid(String::from_utf8_lossy(&text).trim_end_matches('\0')))
        .or_else(|| crate::win32::dlls::registry::class_of_progid(progid))
}

/// E_ACCESSDENIED.
const E_ACCESSDENIED: u32 = 0x8007_0005;
/// CLSCTX_INPROC_SERVER | CLSCTX_INPROC_HANDLER.
const CLSCTX_INPROC: u32 = 0x3;
/// CLSCTX_LOCAL_SERVER | CLSCTX_REMOTE_SERVER.
const CLSCTX_OUT_OF_PROCESS: u32 = 0x14;

/// Whether an activation with `clsctx` goes out of the process, as COM
/// picks the server: only out-of-process servers asked for, or the class
/// has no in-process server (`InprocServer32`) but a local one
/// (`LocalServer32`) and that may be used.
fn out_of_process(clsctx: u32, inproc_registered: bool, local_registered: bool) -> bool {
    let inproc = clsctx & CLSCTX_INPROC != 0;
    let out = clsctx & CLSCTX_OUT_OF_PROCESS != 0;
    out && (!inproc || (!inproc_registered && local_registered))
}

/// Whether `ctx`'s process is refused activating `clsid` with `clsctx`:
/// a less privileged AppContainer without the `lpacCom` capability does
/// not reach COM's activation service (RPCSS), so it makes no object out
/// of its process (E_ACCESSDENIED); in-process servers it loads itself
/// (#421): neither a local server nor a class's in-process stand-in that
/// OTW gives in its place.
fn refused(ctx: &ApiContext, clsid: &[u8; 16], clsctx: u32) -> bool {
    let token = ctx.shared.borrow().token.clone();
    if !token.limits.app_container.as_ref().is_some_and(|ac| ac.lpac) || crate::win32::security::object_acl::has_capability(&token, "lpacCom") {
        return false;
    }
    let key = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{}", shell::guid_text(clsid));
    let refuse = out_of_process(clsctx, registry::key_exists(&format!("{key}\\InprocServer32")), registry::key_exists(&format!("{key}\\LocalServer32")));
    if refuse && std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        eprintln!("[access] sandbox (no lpacCom) denies activating {} out of process ({clsctx:#x})", shell::guid_text(clsid));
    }
    refuse
}

fn tracing() -> bool {
    std::env::var_os("OTW_TRACE_COM").is_some()
}

/// A GUID at a whole address.
fn read_guid(memory: &mut dyn GuestMemory, va: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(va, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// A GUID in its usual text form (`{...}` or bare), as its 16 bytes in
/// memory (the first three fields little-endian).
pub fn guid(text: &str) -> [u8; 16] {
    let hex: Vec<u8> = text
        .bytes()
        .filter(u8::is_ascii_hexdigit)
        .map(|c| (c as char).to_digit(16).unwrap_or(0) as u8)
        .collect();
    let byte = |i: usize| hex.get(2 * i).copied().unwrap_or(0) << 4 | hex.get(2 * i + 1).copied().unwrap_or(0);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for (i, slot) in out.iter_mut().enumerate().skip(8) {
        *slot = byte(i);
    }
    out
}

/// Call method `index` of a COM object's vtable, whose entries are
/// pointers of the process's size: read as 32-bit ones in a 64-bit process,
/// AddRef (entry 1) was the upper half of QueryInterface's address, 0, and
/// LibreOffice's CoRegisterClassObject jumped there on bare metal (#482).
/// The object, its vtable and the method at their whole addresses: a
/// 64-bit program's objects may be above 4 GiB (#1648). (A method of 0 is
/// called: an access violation the program sees, as on Windows, #543.)
fn method(memory: &mut dyn GuestMemory, object: u64, index: u32, args: &[u64]) -> Option<u32> {
    call_method(memory, object, index, args).map(|value| value as u32)
}

/// A guest copy of a GUID (freed by the caller).
fn temp_guid(ctx: &ApiContext, memory: &mut dyn GuestMemory, guid: &[u8; 16]) -> u32 {
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, guid);
    va
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// The DLL registered for a class, as a process of the kind `x86` (a
/// 32-bit program under WOW64) finds it: in the 32-bit view of the
/// classes (`Classes\WOW6432Node\CLSID`), then (a class registered
/// before the views were apart) the shared one (#483).
pub fn server_of(clsid: &[u8; 16], x86: bool) -> Option<String> {
    let key = format!("HKEY_CLASSES_ROOT\\CLSID\\{}\\InprocServer32", shell::guid_text(clsid));
    let (_, path) = registry::query_view(&key, "", x86)?;
    let path = String::from_utf8_lossy(&path).trim().trim_matches('"').to_owned();
    (!path.is_empty()).then_some(path)
}

/// `CoGetClassObject` for an in-process class: `iid` and `out` are guest
/// addresses, whole.
pub fn get_class_object(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    clsid: &[u8; 16],
    iid: u64,
    out: u64,
) -> u32 {
    class_object(ctx, memory, clsid, iid, out, true)
}

/// [`get_class_object`]; without `own`, the classes OTW makes the objects
/// of (`classobj`) are left out, as [`create_instance`] is asked for those
/// only where [`own_instance`] made none.
fn class_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], iid: u64, out: u64, own: bool) -> u32 {
    write_ptr(memory, out, 0);
    // The class it is treated as (CoTreatAsClass, #1624).
    let treated = crate::win32::nt6::olereg::treat_as(clsid);
    let clsid = treated.as_ref().unwrap_or(clsid);
    // (One the process registered for its own activations, #1793.)
    let registered = crate::win32::nt6::localsrv::own(ctx, clsid, crate::win32::nt6::localsrv::CLSCTX_INPROC_SERVER).map(|(_, object)| object);
    if let Some(object) = registered {
        return method(memory, object, 0, &[iid, out]).unwrap_or(E_NOINTERFACE);
    }
    let server = server_of(clsid, crate::win32::wow64(ctx));
    // A class of OTW's own (#2488), unless a program installed a DLL with
    // it.
    if own && server.as_deref().is_none_or(module::subsystem_only) {
        if let Some(class) = classobj::of(ctx, clsid) {
            return classobj::give(ctx, memory, class, iid, out);
        }
    }
    let Some(server) = server else {
        if tracing() {
            eprintln!("[com] {} is not registered", shell::guid_text(clsid));
        }
        return REGDB_E_CLASSNOTREG;
    };
    // Classes served by the subsystem's own DLLs (OLE32's proxy
    // factories) have no genuine server to ask.
    if module::subsystem_only(&server) {
        if tracing() {
            eprintln!("[com] {} is served by {server}, which the subsystem replaces", shell::guid_text(clsid));
        }
        return 0x8004_0111; // CLASS_E_CLASSNOTAVAILABLE
    }
    // As Windows' COM does, with LOAD_WITH_ALTERED_SEARCH_PATH: the
    // DLLs the server needs are found in its own folder (VLC's axvlc.dll
    // needs libvlc.dll next to it, wherever the program is).
    let module = match module::load_library(ctx, memory, &server, module::WITH_ALTERED_SEARCH_PATH) {
        Ok(handle) => handle,
        Err(error) => {
            if tracing() {
                eprintln!("[com] {}: {server} did not load ({error})", shell::guid_text(clsid));
            }
            // Not there (or what it needs is not): CO_E_DLLNOTFOUND; there
            // but refused: CO_E_ERRORINDLL.
            return if matches!(error, 2 | 3 | 126) { CO_E_DLLNOTFOUND } else { CO_E_ERRORINDLL };
        }
    };
    let entry = module::proc_address(ctx, memory, module, &ImportName::ByName("DllGetClassObject".into()), 0);
    let Some(entry) = entry else {
        return CO_E_ERRORINDLL;
    };
    let clsid_va = temp_guid(ctx, memory, clsid);
    let result = memory.call_guest_wide(entry, &[u64::from(clsid_va), iid, out]).map_or(CO_E_ERRORINDLL, |hr| hr as u32);
    free(ctx, clsid_va);
    if tracing() {
        eprintln!("[com] {} from {server}: {result:#010x}", shell::guid_text(clsid));
    }
    result
}

/// `CoCreateInstance(clsid, outer, context, iid, out)`.
pub fn create_instance(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    clsid: &[u8; 16],
    outer: u64,
    iid: u64,
    out: u64,
) -> u32 {
    write_ptr(memory, out, 0);
    let factory_iid = temp_guid(ctx, memory, &IID_ICLASSFACTORY);
    let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    let _ = memory.write_ptr(slot, 0);
    let status = class_object(ctx, memory, clsid, u64::from(factory_iid), u64::from(slot), false);
    // The factory whole: a 64-bit program's may be above 4 GiB.
    let factory = read_ptr(memory, u64::from(slot));
    free(ctx, factory_iid);
    free(ctx, slot);
    if status != S_OK || factory == 0 {
        return status;
    }
    // IClassFactory::CreateInstance(outer, iid, out), then Release.
    let result = method(memory, factory, 3, &[outer, iid, out]).unwrap_or(E_NOINTERFACE);
    let _ = method(memory, factory, 2, &[]);
    if tracing() {
        let wanted = read_guid(memory, iid);
        eprintln!(
            "[com] CoCreateInstance {} as {}: {result:#010x}",
            shell::guid_text(clsid),
            shell::guid_text(&wanted)
        );
    }
    result
}

/// An object of a class OTW makes itself (`classobj::of`): what
/// CoCreateInstance gives and the class object's CreateInstance. None: not
/// such a class.
pub fn own_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], outer: u64, iid: u64, out: u64) -> Option<u32> {
    classobj::of(ctx, clsid)?;
    if *clsid == crate::win32::dragdrop::CLSID_DRAG_DROP_HELPER {
        // The shell's drag image helper (#666).
        return Some(crate::win32::dragdrop::create_helper(ctx, memory, outer, iid, out));
    }
    if *clsid == crate::win32::nt6::git::CLSID_STD_GLOBAL_INTERFACE_TABLE {
        // The global interface table (#1622).
        if out == 0 {
            return Some(E_INVALIDARG);
        }
        if outer != 0 {
            write_ptr(memory, out, 0);
            return Some(CLASS_E_NOAGGREGATION);
        }
        return Some(crate::win32::nt6::git::create(ctx, memory, iid, out) as u32);
    }
    // The system monikers' classes, for Load (#1623).
    if let Some(result) = crate::win32::nt6::moniker::create_instance(ctx, memory, clsid, outer, iid, out) {
        return Some(result as u32);
    }
    // The leaves' classes (the category manager, MSXML's documents, sound's
    // devices, the Task Scheduler, the shell's objects, ...).
    Some(crate::win32::dlls::registry::create_instance(ctx, memory, clsid, outer, iid, out).unwrap_or_else(|| {
        if out != 0 {
            write_ptr(memory, out, 0);
        }
        CLASS_E_NOAGGREGATION
    }))
}

/// OLE32's own registration (DCOM95's INF registers it): the system
/// classes served by DLLs next to it, such as the component categories
/// manager in COMCAT.DLL.
pub fn register_server() -> u32 {
    let system = crate::win32::crt::host_path(b"C:\\WINDOWS\\SYSTEM\\COMCAT.DLL");
    if system.is_some_and(|p| p.is_file()) {
        let key = "HKEY_CLASSES_ROOT\\CLSID\\{0002E005-0000-0000-C000-000000000046}";
        registry::set_string(key, "", b"Component Categories Manager");
        let server = format!("{key}\\InprocServer32");
        registry::set_string(&server, "", b"C:\\WINDOWS\\SYSTEM\\COMCAT.DLL");
        registry::set_string(&server, "ThreadingModel", b"Both");
    }
    S_OK
}

/// CoCreateInstance (`instance`) or CoGetClassObject with `clsctx`: in
/// the process first when that may be, then out of it (#1793), as Windows
/// picks: an in-process registration or server, else the process's own
/// CLSCTX_LOCAL_SERVER registration, else another process's.
#[allow(clippy::too_many_arguments)]
fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], clsctx: u32, outer: u64, iid: u64, out: u64, instance: bool) -> u32 {
    use crate::win32::nt6::localsrv::{self, Want, CLSCTX_LOCAL_SERVER};
    let local = clsctx & CLSCTX_LOCAL_SERVER != 0;
    if clsctx & CLSCTX_INPROC != 0 || !local {
        let hr = if instance { create_instance(ctx, memory, clsid, outer, iid, out) } else { get_class_object(ctx, memory, clsid, iid, out) };
        if hr != REGDB_E_CLASSNOTREG || !local {
            return hr;
        }
    }
    write_ptr(memory, out, 0);
    let wanted = read_guid(memory, iid);
    let want = if instance { Want::Instance(wanted) } else { Want::ClassObject(wanted) };
    // (0 when the thread came off the CPU: the call is made again.)
    let hr = localsrv::local(ctx, memory, clsid, outer, want, out).unwrap_or(0) as u32;
    if tracing() {
        eprintln!("[com] {} out of the process ({clsctx:#x}): {hr:#010x}", shell::guid_text(clsid));
    }
    hr
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // The pointers whole: a 64-bit program's objects, GUIDs and out
    // pointers may be above 4 GiB (#1648). (Its DWORDs are `args`'.)
    let mut a = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    a.resize(count, 0);
    let value = match name {
        "CoCreateInstance" if refused(ctx, &read_guid(memory, a[0]), args[2]) => {
            write_ptr(memory, a[4], 0);
            E_ACCESSDENIED
        }
        "CoGetClassObject" if refused(ctx, &read_guid(memory, a[0]), args[1]) => {
            write_ptr(memory, a[4], 0);
            E_ACCESSDENIED
        }
        "CoCreateInstance" => {
            let clsid = read_guid(memory, a[0]);
            match own_instance(ctx, memory, &clsid, a[1], a[3], a[4]) {
                Some(result) => result,
                None => activate(ctx, memory, &clsid, args[2], a[1], a[3], a[4], true),
            }
        }
        "CoGetClassObject" => {
            // (clsid, context, server info, iid, out)
            let clsid = read_guid(memory, a[0]);
            activate(ctx, memory, &clsid, args[1], 0, a[3], a[4], false)
        }
        "CoRegisterClassObject" => {
            // (clsid, object, context, flags, &cookie): the object kept
            // whole, held; one for CLSCTX_LOCAL_SERVER in the session's
            // table too (#1793).
            let clsid = read_guid(memory, a[0]);
            let _ = method(memory, a[1], 1, &[]);
            let cookie = ctx.shared.borrow_mut().alloc_handle();
            ctx.shared.borrow_mut().class_objects.push(ClassObject {
                clsid,
                object: a[1],
                cookie,
            });
            crate::win32::nt6::localsrv::registered(ctx, memory, cookie, &clsid, a[1], args[2], args[3]);
            let _ = memory.write_bytes_at(a[4], &cookie.to_le_bytes());
            S_OK
        }
        // (S_OK for a cookie revoked before or never handed out too, as
        // measured, #1793.)
        "CoRevokeClassObject" => {
            let removed = {
                let mut shared = ctx.shared.borrow_mut();
                let index = shared.class_objects.iter().position(|c| c.cookie == args[0]);
                index.map(|index| shared.class_objects.remove(index))
            };
            if let Some(class) = removed {
                crate::win32::nt6::localsrv::revoked(ctx, memory, class.cookie);
                let _ = method(memory, class.object, 2, &[]);
            }
            S_OK
        }
        "CoResumeClassObjects" => crate::win32::nt6::localsrv::resume(ctx, false) as u32,
        "CoSuspendClassObjects" => crate::win32::nt6::localsrv::resume(ctx, true) as u32,
        "CoAddRefServerProcess" => crate::win32::nt6::localsrv::server_process(ctx, true) as u32,
        "CoReleaseServerProcess" => crate::win32::nt6::localsrv::server_process(ctx, false) as u32,
        "OleRun" => {
            // IRunnableObject::Run(NULL) if the object has one; otherwise it
            // is already running.
            const IID_IRUNNABLEOBJECT: [u8; 16] = [0x26, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
            let iid = temp_guid(ctx, memory, &IID_IRUNNABLEOBJECT);
            let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let _ = memory.write_ptr(slot, 0);
            let result = if method(memory, a[0], 0, &[u64::from(iid), u64::from(slot)]) == Some(S_OK) {
                let runnable = read_ptr(memory, u64::from(slot));
                let result = method(memory, runnable, 4, &[0]).unwrap_or(S_OK);
                let _ = method(memory, runnable, 2, &[]);
                result
            } else {
                S_OK
            };
            free(ctx, iid);
            free(ctx, slot);
            result
        }
        "StringFromCLSID" | "StringFromIID" => {
            // A CoTaskMemAlloc'ed "{...}" string.
            let guid = read_guid(memory, a[0]);
            let text = shell::guid_text(&guid);
            let wide: Vec<u8> = text.bytes().flat_map(|b| [b, 0]).chain([0, 0]).collect();
            let block = ctx.shared.borrow_mut().heap.alloc(wide.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &wide);
            write_ptr(memory, a[1], u64::from(block));
            S_OK
        }
        "CoTaskMemRealloc" => {
            // (block, size): a new block holding the old contents. The
            // heap's blocks are all below 4 GiB: one above is none of them,
            // though its low half may be one, not to be freed (#2028).
            let old_size = ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0); // guard: values (below 4 GiB, checked)
            if a[0] > u64::from(u32::MAX) {
                0
            } else if args[1] == 0 {
                free(ctx, args[0]);
                0
            } else if args[0] != 0 && ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) {
                args[0]
            } else {
                let block = ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0);
                if block != 0 && args[0] != 0 {
                    if let Some(bytes) = memory.read_bytes(args[0], old_size.min(args[1]) as usize) { // guard: values (below 4 GiB, checked)
                        let _ = memory.write_bytes(block, &bytes);
                    }
                    free(ctx, args[0]);
                }
                block
            }
        }
        // PROPVARIANTs are 16 bytes; only simple (non-pointer) values occur.
        "PropVariantClear" => {
            let _ = memory.write_bytes_at(a[0], &[0; 16]);
            S_OK
        }
        "PropVariantCopy" => {
            let value = memory.read_bytes_at(a[1], 16).unwrap_or_else(|| vec![0; 16]);
            let _ = memory.write_bytes_at(a[0], &value);
            S_OK
        }
        "FreePropVariantArray" => {
            let _ = memory.write_bytes_at(a[1], &vec![0; args[0].min(4096) as usize * 16]);
            S_OK
        }
        "CoSetState" => {
            // Each thread's state object, held with a reference, kept
            // whole.
            let thread = memory.current_thread();
            if a[0] != 0 {
                let _ = method(memory, a[0], 1, &[]);
            }
            let old = if a[0] == 0 {
                ctx.shared.borrow_mut().com_state.remove(&thread)
            } else {
                ctx.shared.borrow_mut().com_state.insert(thread, a[0])
            };
            if let Some(old) = old.filter(|&o| o != 0) {
                let _ = method(memory, old, 2, &[]);
            }
            S_OK
        }
        "CoGetState" => {
            let thread = memory.current_thread();
            let state = ctx.shared.borrow().com_state.get(&thread).copied().unwrap_or(0);
            if state != 0 {
                let _ = method(memory, state, 1, &[]);
            }
            // (A pointer of the process's width: all of a 64-bit one.)
            write_ptr(memory, a[0], state);
            if state == 0 {
                S_FALSE
            } else {
                S_OK
            }
        }
        "ProgIDFromCLSID" => {
            let clsid = read_guid(memory, a[0]);
            let key = format!("HKEY_CLASSES_ROOT\\CLSID\\{}\\ProgID", shell::guid_text(&clsid));
            match registry::query_view(&key, "", crate::win32::wow64(ctx)) {
                Some((_, text)) => {
                    let wide: Vec<u8> = text.iter().flat_map(|&b| [b, 0]).chain([0, 0]).collect();
                    let block = ctx.shared.borrow_mut().heap.alloc(wide.len() as u32).unwrap_or(0);
                    let _ = memory.write_bytes(block, &wide);
                    write_ptr(memory, a[1], u64::from(block));
                    S_OK
                }
                None => {
                    // (The out pointer cleared, as on Windows: #1607.)
                    write_ptr(memory, a[1], 0);
                    REGDB_E_CLASSNOTREG
                }
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memory with room for nothing: a DLL load fails at mapping, after
    /// every file was found.
    struct Unmapped;
    impl GuestMemory for Unmapped {
        fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    #[test]
    fn an_in_process_server_finds_the_dlls_it_needs_in_its_own_folder() {
        // VLC's ActiveX control: axvlc.dll imports libvlc.dll, which is in
        // VLC's folder, not the hosting program's (#603). Windows' COM
        // loads the server with LOAD_WITH_ALTERED_SEARCH_PATH.
        use crate::kernel::pe::testing::pe;
        let root = crate::win32::crt::TestDir::drive("com-server-folder").kept();
        std::fs::create_dir_all(root.join("VLC")).unwrap();
        std::fs::create_dir_all(root.join("Host")).unwrap();
        std::fs::write(root.join("VLC/axthing.dll"), pe(true, true, &[("libthing.dll", &["thing_new"])], &["DllGetClassObject"])).unwrap();
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.program_path = b"C:\\Host\\host.exe".to_vec();
            shared.current_dir = b"C:\\Host".to_vec();
        }
        let clsid = [0x5C; 16];
        let key = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{}\\InprocServer32", shell::guid_text(&clsid));
        registry::set_string(&key, "", b"C:\\VLC\\axthing.dll");
        assert_eq!(get_class_object(&ctx, &mut Unmapped, &clsid, 0, 0), CO_E_DLLNOTFOUND, "libthing.dll is not there yet");
        std::fs::write(root.join("VLC/libthing.dll"), pe(true, true, &[], &["thing_new"])).unwrap();
        // Found next to the server: the load goes on to map it (and fails
        // there, in memory with no room: the server is there but refused).
        assert_eq!(get_class_object(&ctx, &mut Unmapped, &clsid, 0, 0), CO_E_ERRORINDLL);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn com_picks_an_out_of_process_server_as_windows_does() {
        // CLSCTX_LOCAL_SERVER (4) alone, REMOTE_SERVER (0x10) alone: out.
        assert!(out_of_process(4, true, true));
        assert!(out_of_process(0x10, false, false));
        // CLSCTX_ALL (0x17) or SERVER (0x15): in, when there is an
        // in-process server or no local one.
        assert!(!out_of_process(0x17, true, true));
        assert!(!out_of_process(0x15, false, false));
        assert!(out_of_process(0x17, false, true), "only a LocalServer32");
        assert!(!out_of_process(1, false, true), "in-process only asked for");
    }

    #[test]
    fn a_less_privileged_app_container_needs_lpac_com_to_go_out_of_process() {
        // #421: an LPAC without `lpacCom` is refused an out-of-process
        // activation (E_ACCESSDENIED, the out pointer cleared); with it,
        // or for an in-process one, COM goes on as for anyone.
        use crate::win32::security::{sid, token::AppContainer, Sid, Token};
        struct Flat(Vec<u8>);
        impl GuestMemory for Flat {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
        }
        let alice = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        let token = |capabilities: &[&str], lpac: bool| {
            alice.lowbox(AppContainer { package: sid::app_container("fx.sb.cdm.otw421com"), capabilities: capabilities.iter().map(|c| sid::capability(c).0).collect(), lpac })
        };
        let clsid = guid("F4C3BAB0-1D55-4C5E-8C8C-4E5FB17C4D21");
        let ctx = ApiContext::default();
        let mut memory = Flat(vec![0; 0x100]);
        memory.write_bytes(0x10, &clsid).unwrap();
        memory.write_u32(0x40, 0xDEAD_BEEF).unwrap();
        ctx.shared.borrow_mut().token = token(&[], true);
        assert!(refused(&ctx, &clsid, 4));
        assert!(!refused(&ctx, &clsid, 1), "in-process");
        // (clsid, outer, CLSCTX_LOCAL_SERVER, iid, &object)
        assert_eq!(dispatch(&ctx, &mut memory, "CoCreateInstance", &[0x10, 0, 4, 0x20, 0x40]).unwrap().value, E_ACCESSDENIED);
        assert_eq!(memory.read_u32(0x40), Some(0));
        // (clsid, CLSCTX_LOCAL_SERVER, server info, iid, &factory)
        assert_eq!(dispatch(&ctx, &mut memory, "CoGetClassObject", &[0x10, 4, 0, 0x20, 0x40]).unwrap().value, E_ACCESSDENIED);
        ctx.shared.borrow_mut().token = token(&["lpacCom"], true);
        assert!(!refused(&ctx, &clsid, 4));
        // An AppContainer that is not less privileged, and the user.
        ctx.shared.borrow_mut().token = token(&[], false);
        assert!(!refused(&ctx, &clsid, 4));
        ctx.shared.borrow_mut().token = alice.clone();
        assert!(!refused(&ctx, &clsid, 4));
    }

    #[test]
    fn a_64_bit_object_s_methods_are_its_vtable_s_pointers() {
        // #482: LibreOffice's CoRegisterClassObject(factory): AddRef is
        // the second 8-byte entry of its vtable, not the upper half of the
        // first.
        #[derive(Default)]
        struct X64 {
            bytes: Vec<u8>,
            called: Vec<(u64, Vec<u64>)>,
        }
        impl GuestMemory for X64 {
            fn ptr_size(&self) -> u32 {
                8
            }
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.bytes.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.bytes.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
                self.called.push((func, args.to_vec()));
                Some(1)
            }
        }
        let ctx = ApiContext::default();
        let mut memory = X64 { bytes: vec![0; 0x200], ..Default::default() };
        // The object at 0x100, its vtable at 0x180: QueryInterface, AddRef,
        // Release in a DLL above 4 GB.
        memory.write_ptr(0x100, 0x180).unwrap();
        for (i, function) in [0x1_8000_1000u64, 0x1_8000_2000, 0x1_8000_3000].into_iter().enumerate() {
            memory.write_ptr(0x180 + 8 * i as u32, function).unwrap();
        }
        // (clsid, object, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie;
        // a CLSCTX_LOCAL_SERVER one is marshalled too, `nt6::localsrv`)
        assert_eq!(dispatch(&ctx, &mut memory, "CoRegisterClassObject", &[0x10, 0x100, 1, 1, 0x40]).unwrap().value, S_OK);
        let cookie = memory.read_u32(0x40).unwrap();
        assert_eq!(memory.called, [(0x1_8000_2000, vec![0x100])], "AddRef");
        assert_eq!(dispatch(&ctx, &mut memory, "CoRevokeClassObject", &[cookie]).unwrap().value, S_OK);
        assert_eq!(memory.called[1], (0x1_8000_3000, vec![0x100]), "Release");
        // An object with no such method is called at 0 all the same, as
        // Windows does: the runner makes that an access violation the
        // program's handlers see (#543), not a call skipped.
        memory.write_ptr(0x188, 0).unwrap();
        assert_eq!(method(&mut memory, 0x100, 1, &[]), Some(1));
        assert_eq!(memory.called[2], (0, vec![0x100]));
    }

    /// A 64-bit program's call: `wide` its whole arguments, the subsystem
    /// given their low halves (as `x64::call` does).
    fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, wide: &[u64]) -> u32 {
        let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
        crate::win32::x64::with_whole(ctx, wide, || dispatch(ctx, memory, name, &narrow)).unwrap().value
    }

    // A 64-bit program's objects, vtables, methods, GUIDs and out pointers
    // on its own heap above 4 GiB, the low halves of their addresses
    // something else (#1648).
    const CLSID_AT: u64 = 0x2_0000_1000;
    const IID_AT: u64 = 0x2_0000_1010;
    const FACTORY: u64 = 0x2_0000_5000;
    const STATE: u64 = 0x2_0000_6000;
    const VTABLE: u64 = 0x2_0000_7000;
    const OUT: u64 = 0x2_0000_9000;
    const QUERY: u64 = 0x3_0000_0000;
    const ADD_REF: u64 = 0x3_0000_0010;
    const RELEASE: u64 = 0x3_0000_0020;
    const CREATE: u64 = 0x3_0000_0030;

    fn high_process() -> (ApiContext, crate::win32::nt6::testing::High) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = crate::win32::nt6::testing::High::new();
        // IClassFactory: QueryInterface, AddRef, Release, CreateInstance.
        for object in [FACTORY, STATE] {
            memory.object(object, VTABLE, &[QUERY, ADD_REF, RELEASE, CREATE]);
        }
        let _ = memory.write_bytes_at(CLSID_AT, &[0x48; 16]);
        let _ = memory.write_bytes_at(IID_AT, &IID_ICLASSFACTORY);
        (ctx, memory)
    }

    #[test]
    fn a_64_bit_class_object_above_4_gib_is_kept_and_called_whole() {
        let (ctx, mut memory) = high_process();
        // Its QueryInterface hands itself over.
        memory.answers.push((QUERY, 2, FACTORY));
        // (clsid, object, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie)
        assert_eq!(call64(&ctx, &mut memory, "CoRegisterClassObject", &[CLSID_AT, FACTORY, 1, 1, OUT]), S_OK);
        assert_eq!(memory.take_calls(), [(ADD_REF, vec![FACTORY])]);
        assert_eq!(ctx.shared.borrow().class_objects[0].object, FACTORY);
        let cookie = memory.read_bytes_at(OUT, 4).unwrap();
        let cookie = u32::from_le_bytes([cookie[0], cookie[1], cookie[2], cookie[3]]);
        assert_ne!(cookie, 0);
        assert_eq!(memory.read_u32(OUT as u32), Some(0), "nothing at the low half of the out pointer");

        // CoGetClassObject(clsid, context, server info, iid, &object):
        // its QueryInterface, with the program's IID and out pointer.
        let _ = memory.write_bytes_at(OUT, &[0xAA; 8]);
        assert_eq!(call64(&ctx, &mut memory, "CoGetClassObject", &[CLSID_AT, 1, 0, IID_AT, OUT]), S_OK);
        assert_eq!(memory.take_calls(), [(QUERY, vec![FACTORY, IID_AT, OUT])]);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(FACTORY.to_le_bytes().to_vec()));

        // CoCreateInstance(clsid, outer, context, iid, &object): the
        // factory asked for (into OTW's own slot), CreateInstance with the
        // program's whole pointers, then released.
        const OUTER: u64 = 0x2_0000_8000;
        assert_eq!(call64(&ctx, &mut memory, "CoCreateInstance", &[CLSID_AT, OUTER, 1, IID_AT, OUT]), S_OK);
        let calls = memory.take_calls();
        assert_eq!(calls.len(), 3, "{calls:x?}");
        assert_eq!(calls[0].0, QUERY);
        assert_eq!(calls[0].1[0], FACTORY);
        assert_eq!(calls[1..], [(CREATE, vec![FACTORY, OUTER, IID_AT, OUT]), (RELEASE, vec![FACTORY])]);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(vec![0; 8]), "cleared first, whole (the fake CreateInstance makes nothing)");

        // Revoked: let go of, whole.
        assert_eq!(call64(&ctx, &mut memory, "CoRevokeClassObject", &[u64::from(cookie)]), S_OK);
        assert_eq!(memory.take_calls(), [(RELEASE, vec![FACTORY])]);
        assert!(ctx.shared.borrow().class_objects.is_empty());
    }

    #[test]
    fn a_64_bit_thread_state_above_4_gib_is_kept_and_handed_back_whole() {
        let (ctx, mut memory) = high_process();
        assert_eq!(call64(&ctx, &mut memory, "CoSetState", &[STATE]), S_OK);
        assert_eq!(memory.take_calls(), [(ADD_REF, vec![STATE])]);
        // CoGetState(&state): all of the pointer, a reference of its own.
        let _ = memory.write_bytes_at(OUT, &[0xAA; 8]);
        assert_eq!(call64(&ctx, &mut memory, "CoGetState", &[OUT]), S_OK);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(STATE.to_le_bytes().to_vec()));
        assert_eq!(memory.take_calls(), [(ADD_REF, vec![STATE])]);
        // Cleared: the one held let go of; none then (S_FALSE, NULL).
        assert_eq!(call64(&ctx, &mut memory, "CoSetState", &[0]), S_OK);
        assert_eq!(memory.take_calls(), [(RELEASE, vec![STATE])]);
        assert_eq!(call64(&ctx, &mut memory, "CoGetState", &[OUT]), S_FALSE);
        assert_eq!(memory.read_bytes_at(OUT, 8), Some(vec![0; 8]));
    }

    #[test]
    fn a_32_bit_thread_state_is_a_4_byte_pointer_as_before() {
        use crate::win32::nt6::testing::{Calls, Sparse};
        let ctx = ApiContext::default();
        let mut memory = Calls::new(Sparse::new(4));
        // The object at 0x5000, its vtable at 0x5010: QI, AddRef, Release.
        let _ = memory.write_u32(0x5000, 0x5010);
        for (slot, method) in [0x9000u32, 0x9001, 0x9002].into_iter().enumerate() {
            let _ = memory.write_u32(0x5010 + 4 * slot as u32, method);
        }
        let _ = memory.write_u32(0x104, 0xBEEF);
        assert_eq!(dispatch(&ctx, &mut memory, "CoSetState", &[0x5000]).unwrap().value, S_OK);
        assert_eq!(dispatch(&ctx, &mut memory, "CoGetState", &[0x100]).unwrap().value, S_OK);
        assert_eq!((memory.read_u32(0x100), memory.read_u32(0x104)), (Some(0x5000), Some(0xBEEF)), "4 bytes written");
        assert_eq!(dispatch(&ctx, &mut memory, "CoSetState", &[0]).unwrap().value, S_OK);
        assert_eq!(memory.calls, [(0x9001, vec![0x5000]), (0x9001, vec![0x5000]), (0x9002, vec![0x5000])]);
    }

    #[test]
    fn a_64_bit_call_s_whole_arguments_are_taken_by_position() {
        let ctx = ApiContext::default();
        // A DWORD whose value is the low half of another argument stays
        // itself; a call of a count of its own (the subsystem's, nested)
        // gets only its own.
        let whole = [0x2_0000_0001u64, 1, 0x7];
        let got = crate::win32::x64::with_whole(&ctx, &whole, || crate::win32::x64::whole_args(&ctx, &[1, 1, 7]));
        assert_eq!(got, [0x2_0000_0001, 1, 7]);
        let nested = crate::win32::x64::with_whole(&ctx, &whole, || crate::win32::x64::whole_args(&ctx, &[1, 1]));
        assert_eq!(nested, [1, 1]);
        assert_eq!(crate::win32::x64::whole_args(&ctx, &[1, 2]), [1, 2], "a 32-bit program's");
    }

    #[test]
    fn guids_are_laid_out_as_windows_does() {
        // IUnknown, and IAudioClient.
        assert_eq!(guid("00000000-0000-0000-C000-000000000046"), [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
        assert_eq!(&guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2")[..4], &[0x4C, 0xAD, 0xB9, 0x1C]);
    }
}
