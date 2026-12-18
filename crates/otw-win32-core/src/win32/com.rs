//! The COM runtime: creating objects from their class IDs.
//!
//! `CoCreateInstance` and `CoGetClassObject` find a class the way OLE32
//! does: first among the class objects the program registered with
//! `CoRegisterClassObject`, then in the registry, where
//! `HKEY_CLASSES_ROOT\CLSID\{clsid}\InprocServer32` names the DLL that
//! serves it. The DLL is loaded and its `DllGetClassObject` asked for the
//! class factory, whose `CreateInstance` makes the object.
//!
//! Every object lives in the program's single apartment: there are no
//! local (out-of-process) servers and nothing is marshalled.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{module, registry, shell, ApiContext, ApiOutcome, GuestMemory},
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const REGDB_E_CLASSNOTREG: u32 = 0x8004_0154;
const CO_E_DLLNOTFOUND: u32 = 0x8004_01F8;
const CO_E_ERRORINDLL: u32 = 0x8004_01F9;
const CO_E_CLASSSTRING: u32 = 0x8004_01F3;

/// IID_IClassFactory {00000001-0000-0000-C000-000000000046}.
const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// A class object registered with `CoRegisterClassObject`.
#[derive(Clone, Debug)]
pub struct ClassObject {
    pub clsid: [u8; 16],
    pub object: u32,
    pub cookie: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DllRegisterServer" => 0,
        "DllGetClassObject" => 3,
        "CoRevokeClassObject" | "CoGetState" | "CoSetState" | "PropVariantClear" | "OleRun" => 1,
        "CoTaskMemRealloc" | "PropVariantCopy" | "FreePropVariantArray"
        | "StringFromCLSID" | "StringFromIID" => 2,
        "CLSIDFromProgID" | "ProgIDFromCLSID" | "OleGetAutoConvert" => 2,
        "CoCreateInstance" | "CoGetClassObject" | "CoRegisterClassObject" => 5,
        _ => return None,
    })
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
/// (#421). OTW runs no local servers: what such an activation would get
/// here is the class's in-process stand-in, which an LPAC without
/// `lpacCom` does not get either.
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

fn read_guid(memory: &mut dyn GuestMemory, va: u32) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes(va, 16) {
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
fn method(memory: &mut dyn GuestMemory, object: u32, index: u32, args: &[u32]) -> Option<u32> {
    let vtable = u32::try_from(memory.read_ptr(object)?).ok()?;
    // (A method of 0 is called: an access violation the program sees, as
    // on Windows, #543.)
    let function = memory.read_ptr(vtable + index * memory.ptr_size())?;
    let all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).map(u64::from).collect();
    memory.call_guest_at(function, &all).map(|value| value as u32)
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
/// addresses.
pub fn get_class_object(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    clsid: &[u8; 16],
    iid: u32,
    out: u32,
) -> u32 {
    let _ = memory.write_ptr(out, 0);
    let registered = ctx
        .shared
        .borrow()
        .class_objects
        .iter()
        .find(|c| &c.clsid == clsid)
        .map(|c| c.object);
    if let Some(object) = registered {
        return method(memory, object, 0, &[iid, out]).unwrap_or(E_NOINTERFACE);
    }
    let Some(server) = server_of(clsid, crate::win32::wow64(ctx)) else {
        if tracing() {
            eprintln!("[com] {} is not registered", shell::guid_text(clsid));
        }
        return REGDB_E_CLASSNOTREG;
    };
    // Classes served by the subsystem's own DLLs (OLE32's monikers, its
    // proxy factories) have no genuine server to ask.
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
    let result = memory.call_guest(entry, &[clsid_va, iid, out]).unwrap_or(CO_E_ERRORINDLL);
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
    outer: u32,
    iid: u32,
    out: u32,
) -> u32 {
    let _ = memory.write_ptr(out, 0);
    let factory_iid = temp_guid(ctx, memory, &IID_ICLASSFACTORY);
    let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    let _ = memory.write_ptr(slot, 0);
    let status = get_class_object(ctx, memory, clsid, factory_iid, slot);
    let factory = memory.read_ptr(slot).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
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

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let value = match name {
        // OLE32's own registration (DCOM95's INF registers it): the system
        // classes served by DLLs next to it, such as the component
        // categories manager in COMCAT.DLL.
        "DllRegisterServer" => {
            let system = crate::win32::crt::host_path(b"C:\\WINDOWS\\SYSTEM\\COMCAT.DLL");
            if system.is_some_and(|p| p.is_file()) {
                let key = "HKEY_CLASSES_ROOT\\CLSID\\{0002E005-0000-0000-C000-000000000046}";
                crate::win32::registry::set_string(key, "", b"Component Categories Manager");
                let server = format!("{key}\\InprocServer32");
                crate::win32::registry::set_string(&server, "", b"C:\\WINDOWS\\SYSTEM\\COMCAT.DLL");
                crate::win32::registry::set_string(&server, "ThreadingModel", b"Both");
            }
            0
        }
        // No class converts to another (no `AutoConvertTo` keys).
        "OleGetAutoConvert" => {
            let clsid = read_guid(memory, args[0]);
            let _ = memory.write_bytes(args[1], &clsid);
            0x8004_0152 // REGDB_E_KEYMISSING
        }
        // DLLs forwarding to OLE32 (COMCAT.DLL): no class factories here;
        // CoCreateInstance makes the classes OLE32 serves directly.
        "DllGetClassObject" => {
            let _ = memory.write_ptr(args[2], 0);
            0x8004_0111 // CLASS_E_CLASSNOTAVAILABLE
        }
        "CoCreateInstance" if refused(ctx, &read_guid(memory, args[0]), args[2]) => {
            let _ = memory.write_ptr(args[4], 0);
            E_ACCESSDENIED
        }
        "CoGetClassObject" if refused(ctx, &read_guid(memory, args[0]), args[1]) => {
            let _ = memory.write_ptr(args[4], 0);
            E_ACCESSDENIED
        }
        "CoCreateInstance" => {
            let clsid = read_guid(memory, args[0]);
            if clsid == crate::win32::dragdrop::CLSID_DRAG_DROP_HELPER {
                // The shell's drag image helper (#666).
                crate::win32::dragdrop::create_helper(ctx, memory, args[1], args[3], args[4])
            } else if let Some(result) = crate::win32::dlls::registry::create_instance(ctx, &mut *memory, &clsid, args[1], args[3], args[4]) {
                // The leaves' classes (the category manager, MSXML's
                // documents, sound's devices, the Task Scheduler, the
                // shell's objects, ...).
                result
            } else {
                create_instance(ctx, memory, &clsid, args[1], args[3], args[4])
            }
        }
        "CoGetClassObject" => {
            // (clsid, context, server info, iid, out)
            let clsid = read_guid(memory, args[0]);
            get_class_object(ctx, memory, &clsid, args[3], args[4])
        }
        "CoRegisterClassObject" => {
            // (clsid, object, context, flags, &cookie)
            let clsid = read_guid(memory, args[0]);
            let _ = method(memory, args[1], 1, &[]);
            let cookie = ctx.shared.borrow_mut().alloc_handle();
            ctx.shared.borrow_mut().class_objects.push(ClassObject {
                clsid,
                object: args[1],
                cookie,
            });
            let _ = memory.write_u32(args[4], cookie);
            S_OK
        }
        "CoRevokeClassObject" => {
            let removed = {
                let mut shared = ctx.shared.borrow_mut();
                let index = shared.class_objects.iter().position(|c| c.cookie == args[0]);
                index.map(|index| shared.class_objects.remove(index))
            };
            if let Some(class) = removed {
                let _ = method(memory, class.object, 2, &[]);
            }
            S_OK
        }
        "OleRun" => {
            // IRunnableObject::Run(NULL) if the object has one; otherwise it
            // is already running.
            const IID_IRUNNABLEOBJECT: [u8; 16] = [0x26, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
            let iid = temp_guid(ctx, memory, &IID_IRUNNABLEOBJECT);
            let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let _ = memory.write_ptr(slot, 0);
            let result = if method(memory, args[0], 0, &[iid, slot]) == Some(S_OK) {
                let runnable = memory.read_ptr(slot).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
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
            let guid = read_guid(memory, args[0]);
            let text = shell::guid_text(&guid);
            let wide: Vec<u8> = text.bytes().flat_map(|b| [b, 0]).chain([0, 0]).collect();
            let block = ctx.shared.borrow_mut().heap.alloc(wide.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &wide);
            let _ = memory.write_ptr(args[1], u64::from(block));
            S_OK
        }
        "CoTaskMemRealloc" => {
            // (block, size): a new block holding the old contents.
            let old_size = ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0);
            if args[1] == 0 {
                free(ctx, args[0]);
                0
            } else if args[0] != 0 && ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) {
                args[0]
            } else {
                let block = ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0);
                if block != 0 && args[0] != 0 {
                    if let Some(bytes) = memory.read_bytes(args[0], old_size.min(args[1]) as usize) {
                        let _ = memory.write_bytes(block, &bytes);
                    }
                    free(ctx, args[0]);
                }
                block
            }
        }
        // PROPVARIANTs are 16 bytes; only simple (non-pointer) values occur.
        "PropVariantClear" => {
            let _ = memory.write_bytes(args[0], &[0; 16]);
            S_OK
        }
        "PropVariantCopy" => {
            let value = memory.read_bytes(args[1], 16).unwrap_or_else(|| vec![0; 16]);
            let _ = memory.write_bytes(args[0], &value);
            S_OK
        }
        "FreePropVariantArray" => {
            let _ = memory.write_bytes(args[1], &vec![0; args[0].min(4096) as usize * 16]);
            S_OK
        }
        "CoSetState" => {
            // Each thread's state object, held with a reference.
            let thread = memory.current_thread();
            if args[0] != 0 {
                let _ = method(memory, args[0], 1, &[]);
            }
            let old = if args[0] == 0 {
                ctx.shared.borrow_mut().com_state.remove(&thread)
            } else {
                ctx.shared.borrow_mut().com_state.insert(thread, args[0])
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
            let _ = memory.write_u32(args[0], state);
            if state == 0 {
                S_FALSE
            } else {
                S_OK
            }
        }
        "CLSIDFromProgID" => {
            // (wide ProgID, &clsid): HKCR\ProgID\CLSID.
            let progid = crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr(memory, args[0]));
            let key = format!("HKEY_CLASSES_ROOT\\{}\\CLSID", String::from_utf8_lossy(&progid));
            // The leaves' classes (MSXML's documents) are built in,
            // registered or not.
            let builtin = crate::win32::dlls::registry::class_of_progid(&String::from_utf8_lossy(&progid));
            match registry::query(&key, "").and_then(|(_, text)| shell::parse_guid(&String::from_utf8_lossy(&text))).or(builtin) {
                Some(guid) => {
                    let _ = memory.write_bytes(args[1], &guid);
                    S_OK
                }
                None => CO_E_CLASSSTRING,
            }
        }
        "ProgIDFromCLSID" => {
            let clsid = read_guid(memory, args[0]);
            let key = format!("HKEY_CLASSES_ROOT\\CLSID\\{}\\ProgID", shell::guid_text(&clsid));
            match registry::query_view(&key, "", crate::win32::wow64(ctx)) {
                Some((_, text)) => {
                    let wide: Vec<u8> = text.iter().flat_map(|&b| [b, 0]).chain([0, 0]).collect();
                    let block = ctx.shared.borrow_mut().heap.alloc(wide.len() as u32).unwrap_or(0);
                    let _ = memory.write_bytes(block, &wide);
                    let _ = memory.write_ptr(args[1], u64::from(block));
                    S_OK
                }
                None => REGDB_E_CLASSNOTREG,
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
            shared.pid = 0x7FE3;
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
        // (clsid, object, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE, &cookie)
        assert_eq!(dispatch(&ctx, &mut memory, "CoRegisterClassObject", &[0x10, 0x100, 4, 1, 0x40]).unwrap().value, S_OK);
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

    #[test]
    fn guids_are_laid_out_as_windows_does() {
        // IUnknown, and IAudioClient.
        assert_eq!(guid("00000000-0000-0000-C000-000000000046"), [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
        assert_eq!(&guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2")[..4], &[0x4C, 0xAD, 0xB9, 0x1C]);
    }
}
