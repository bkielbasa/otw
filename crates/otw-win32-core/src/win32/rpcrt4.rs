//! RPCRT4: what COM proxy/stub DLLs (such as IE's ACTXPRXY) and UUID users
//! call. OLE32's proxies are OTW's own (`nt6::proxy`): a proxy DLL's
//! factory is never made, but the `ProxyFileInfo` list it hands over says
//! how its interfaces' methods are called (`nt6::psmidl`, #1672).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const CLASS_E_CLASSNOTAVAILABLE: u32 = 0x8004_0111;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NdrDllCanUnloadNow" | "UuidCreate" | "UuidCreateSequential" | "RpcStringFreeA" | "RpcStringFreeW" => 1,
        "UuidToStringA" | "UuidToStringW" => 2,
        "NdrDllRegisterProxy" | "NdrDllUnregisterProxy" => 3,
        "NdrDllGetClassObject" => 6,
        // What a MIDL proxy/stub DLL's vtables point at (Firefox's
        // AccessibleMarshal.dll): never called, as nothing is marshalled.
        "CStdStubBuffer_AddRef" | "CStdStubBuffer_Disconnect" | "CStdStubBuffer_CountRefs" | "IUnknown_AddRef_Proxy"
        | "IUnknown_Release_Proxy" | "NdrOleAllocate" | "NdrOleFree" => 1,
        "CStdStubBuffer_Connect" | "CStdStubBuffer_IsIIDSupported" | "CStdStubBuffer_DebugServerQueryInterface"
        | "CStdStubBuffer_DebugServerRelease" | "NdrCStdStubBuffer_Release" => 2,
        "CStdStubBuffer_QueryInterface" | "CStdStubBuffer_Invoke" | "IUnknown_QueryInterface_Proxy" => 3,
        _ => return crate::win32::rpcrt4_uuid::arg_count(name),
    })
}

/// RPC_S_UUID_LOCAL_ONLY: the UUID is unique on this computer only.
const RPC_S_UUID_LOCAL_ONLY: u32 = 1824;

/// 100-nanosecond intervals from 1582-10-15 (a version 1 UUID's epoch) to
/// 1970-01-01.
const UUID_EPOCH_OFFSET: u64 = 0x01B2_1DD2_1381_4000;

/// The node and clock sequence this process's version 1 UUIDs carry, and
/// the last time one was made (each later one is later).
static SEQUENTIAL: std::sync::Mutex<Option<([u8; 8], u64)>> = std::sync::Mutex::new(None);

/// A version 1 UUID (in memory order) at `time`, 100 ns since 1582.
fn sequential_uuid(time: u64) -> [u8; 16] {
    let mut state = SEQUENTIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (tail, last) = state.get_or_insert_with(|| {
        let mut seed = time ^ 0x9E37_79B9_7F4A_7C15;
        let mut tail = [0u8; 8];
        for byte in &mut tail {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *byte = seed as u8;
        }
        tail[0] = (tail[0] & 0x3F) | 0x80; // the variant
        tail[2] |= 1; // a multicast node: no card's address
        (tail, 0)
    });
    let time = time.max(*last + 1);
    *last = time;
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(&(time as u32).to_le_bytes());
    bytes[4..6].copy_from_slice(&((time >> 32) as u16).to_le_bytes());
    bytes[6..8].copy_from_slice(&(((time >> 48) as u16 & 0x0FFF) | 0x1000).to_le_bytes());
    bytes[8..].copy_from_slice(tail);
    bytes
}

fn uuid_text(bytes: &[u8]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let tail: String = bytes[8..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{d1:08x}-{d2:04x}-{d3:04x}-{}-{}", &tail[..4], &tail[4..])
}

/// A GUID as the registry names it: `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
fn guid_key(bytes: &[u8]) -> String {
    format!("{{{}}}", uuid_text(bytes).to_ascii_uppercase())
}

/// What a proxy/stub DLL's `ProxyFileInfo` list says: the class that
/// makes the proxies, and each interface's IID, name and method count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyRegistration {
    pub clsid: String,
    pub interfaces: Vec<(String, String, u32)>,
}

/// Read the null-terminated list of `ProxyFileInfo` pointers at `list`:
/// each has its stub vtables (`CInterfaceStubVtbl`: the IID's address,
/// the server info, the dispatch table's size) and names, `TableSize` of
/// them (after five pointers). Without `clsid`, the class is the first
/// interface's IID, as on Windows.
pub fn read_proxy_files(memory: &mut dyn GuestMemory, list: u64, clsid: u64) -> ProxyRegistration {
    // (Every pointer whole: a 64-bit proxy DLL's image, where the list
    // and what it points at are, may be above 4 GiB, #2028.)
    let ptr = u64::from(memory.ptr_size());
    let mut out = ProxyRegistration::default();
    let mut file_at = list;
    for _ in 0..256 {
        let file = memory.read_ptr_at(file_at).unwrap_or(0);
        if file == 0 {
            break;
        }
        let stubs = memory.read_ptr_at(file + ptr).unwrap_or(0);
        let names = memory.read_ptr_at(file + 2 * ptr).unwrap_or(0);
        let size = memory.read_bytes_at(file + 5 * ptr, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        for i in 0..u64::from(size) {
            let stub = memory.read_ptr_at(stubs + i * ptr).unwrap_or(0);
            if stub == 0 {
                continue;
            }
            let iid_at = memory.read_ptr_at(stub).unwrap_or(0);
            let iid = memory.read_bytes_at(iid_at, 16).unwrap_or_else(|| vec![0; 16]);
            let methods = memory.read_u32_at(stub + 2 * ptr).unwrap_or(0);
            let name_at = if names == 0 { 0 } else { memory.read_ptr_at(names + i * ptr).unwrap_or(0) };
            let name = if name_at == 0 { String::new() } else { String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, name_at)).into_owned() };
            out.interfaces.push((guid_key(&iid), name, methods));
        }
        file_at += ptr;
    }
    out.clsid = if clsid != 0 {
        guid_key(&memory.read_bytes_at(clsid, 16).unwrap_or_else(|| vec![0; 16]))
    } else {
        out.interfaces.first().map(|(iid, _, _)| iid.clone()).unwrap_or_default()
    };
    out
}

/// Write a proxy DLL's registration: `Interface\{IID}` (its name,
/// `ProxyStubClsid32` and `NumMethods`) and `CLSID\{class}`
/// (`PSFactoryBuffer`, its `InprocServer32` the DLL, `Both` threads); a
/// 32-bit DLL's under WOW64 (`x86`) in the 32-bit view of the classes
/// (#483).
pub fn register_proxy(proxy: &ProxyRegistration, dll: &str, x86: bool) {
    use crate::win32::registry::set_string;
    let view = |key: String| if x86 { crate::win32::registry::wow64_key(&key) } else { key };
    for (iid, name, methods) in &proxy.interfaces {
        let key = view(format!("HKEY_CLASSES_ROOT\\Interface\\{iid}"));
        if !name.is_empty() {
            set_string(&key, "", name.as_bytes());
        }
        set_string(&format!("{key}\\ProxyStubClsid32"), "", proxy.clsid.as_bytes());
        set_string(&format!("{key}\\NumMethods"), "", methods.to_string().as_bytes());
    }
    if proxy.clsid.is_empty() {
        return;
    }
    let class = view(format!("HKEY_CLASSES_ROOT\\CLSID\\{}", proxy.clsid));
    set_string(&class, "", b"PSFactoryBuffer");
    set_string(&format!("{class}\\InprocServer32"), "", dll.as_bytes());
    set_string(&format!("{class}\\InprocServer32"), "ThreadingModel", b"Both");
}

/// Take a proxy DLL's registration away again (a 32-bit DLL's from the
/// 32-bit view, or the shared one where it was made before the views
/// were apart).
pub fn unregister_proxy(proxy: &ProxyRegistration, x86: bool) {
    let delete = |key: String| {
        let view = if x86 { crate::win32::registry::wow64_key(&key) } else { key.clone() };
        if crate::win32::registry::key_exists(&view) {
            crate::win32::registry::delete_key(&view);
        } else {
            crate::win32::registry::delete_key(&key);
        }
    };
    for (iid, _, _) in &proxy.interfaces {
        delete(format!("HKEY_CLASSES_ROOT\\Interface\\{iid}"));
    }
    if !proxy.clsid.is_empty() {
        delete(format!("HKEY_CLASSES_ROOT\\CLSID\\{}", proxy.clsid));
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // A pointer argument whole: a 64-bit program's may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        // (module, &ProxyFileInfo list, &CLSID): what DllRegisterServer of
        // a MIDL proxy/stub DLL does (`regsvr32`): its interfaces and the
        // class that makes their proxies, in the registry.
        "NdrDllRegisterProxy" | "NdrDllUnregisterProxy" => {
            let path = crate::win32::module::module_path(ctx, args[0]).unwrap_or_default();
            let proxy = read_proxy_files(memory, arg(1), arg(2));
            if let Some(clsid) = crate::win32::shell::parse_guid(&proxy.clsid) {
                let whole = crate::win32::x64::whole_args(ctx, &args[..3]);
                crate::win32::nt6::psmidl::record(ctx, clsid, whole[1]);
            }
            let path = String::from_utf8_lossy(&path).into_owned();
            let x86 = crate::win32::wow64(ctx);
            if name == "NdrDllRegisterProxy" {
                register_proxy(&proxy, &path, x86);
            } else {
                unregister_proxy(&proxy, x86);
            }
            S_OK
        }
        // (clsid, riid, &factory, ProxyFileInfo list, &class, factory
        // buffer): what a proxy DLL's DllGetClassObject hands on. No
        // factory is made (OTW's proxies are its own), but the list is
        // kept: its format strings say how its interfaces' methods are
        // called (`psmidl`, #1672).
        "NdrDllGetClassObject" => {
            // (Kept by the class asked for: the one ProxyStubClsid32
            // names.)
            let whole = crate::win32::x64::whole_args(ctx, &args[..6]);
            if let Some(clsid) = memory.read_bytes_at(whole[0], 16).and_then(|b| <[u8; 16]>::try_from(b).ok()) {
                crate::win32::nt6::psmidl::record(ctx, clsid, whole[3]);
            }
            if whole[2] != 0 {
                crate::win32::nt6::typeinfo::write_ptr(memory, whole[2], 0);
            }
            CLASS_E_CLASSNOTAVAILABLE
        }
        "NdrDllCanUnloadNow" => S_FALSE,
        "NdrOleAllocate" => ctx.shared.borrow_mut().heap.alloc(args[0].max(1)).unwrap_or(0),
        // A pointer above 4 GiB is no block of OTW's heap (its low half
        // may be one, #2028).
        "NdrOleFree" => {
            if args[0] != 0 && arg(0) <= u64::from(u32::MAX) {
                ctx.shared.borrow_mut().heap.free(args[0]);
            }
            0
        }
        // (No proxies or stubs are made, so none of these is reached.)
        "CStdStubBuffer_QueryInterface" | "IUnknown_QueryInterface_Proxy" => {
            let _ = memory.write_ptr_at(arg(2), 0);
            0x8000_4002 // E_NOINTERFACE
        }
        "CStdStubBuffer_AddRef" | "CStdStubBuffer_CountRefs" | "IUnknown_AddRef_Proxy" | "IUnknown_Release_Proxy" | "NdrCStdStubBuffer_Release" => 1,
        "CStdStubBuffer_IsIIDSupported" | "CStdStubBuffer_DebugServerRelease" | "CStdStubBuffer_Disconnect" => 0,
        "CStdStubBuffer_DebugServerQueryInterface" => {
            let _ = memory.write_ptr_at(arg(1), 0);
            0x8000_4005 // E_FAIL
        }
        "CStdStubBuffer_Connect" | "CStdStubBuffer_Invoke" => 0x8000_4001, // E_NOTIMPL
        "UuidCreate" => {
            // Version 4 (random) UUIDs.
            let mut bytes = [0u8; 16];
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let mut state = seed as u64 ^ 0x9E37_79B9_7F4A_7C15 ^ args[0] as u64;
            for byte in &mut bytes {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                *byte = state as u8;
            }
            bytes[7] = (bytes[7] & 0x0F) | 0x40;
            bytes[8] = (bytes[8] & 0x3F) | 0x80;
            let _ = memory.write_bytes_at(arg(0), &bytes);
            S_OK
        }
        // (&uuid): a version 1 UUID, from the time. OTW names no network
        // card's address to it, so it answers as Windows on a machine with
        // none does: RPC_S_UUID_LOCAL_ONLY, a random node with the
        // multicast bit set (CPython's `uuid.getnode`, pip, #1913).
        "UuidCreateSequential" => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100);
            let _ = memory.write_bytes_at(arg(0), &sequential_uuid(now + UUID_EPOCH_OFFSET));
            RPC_S_UUID_LOCAL_ONLY
        }
        "UuidToStringA" | "UuidToStringW" => {
            let bytes = memory.read_bytes_at(arg(0), 16).unwrap_or_else(|| vec![0; 16]);
            let text = uuid_text(&bytes);
            let mut data: Vec<u8> = if name.ends_with('W') {
                text.bytes().flat_map(|b| [b, 0]).chain([0, 0]).collect()
            } else {
                text.bytes().chain([0]).collect()
            };
            data.truncate(data.len());
            let block = ctx.shared.borrow_mut().bump_alloc(data.len() as u32);
            let _ = memory.write_bytes(block, &data);
            // The string's pointer is a pointer's size: in a 64-bit
            // program its upper half was left as it was.
            let _ = memory.write_ptr_at(arg(1), u64::from(block));
            S_OK
        }
        _ if crate::win32::rpcrt4_uuid::arg_count(name).is_some() => return crate::win32::rpcrt4_uuid::dispatch(ctx, memory, name, args),
        _ => S_OK,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    const IID_A: [u8; 16] = [0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 0x90, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67];
    const IID_B: [u8; 16] = [0x01, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

    /// A MIDL proxy file list as a 32- or 64-bit DLL has it: one
    /// ProxyFileInfo with two interfaces, IAccessibleA (7 methods) and
    /// IB (5).
    fn proxy_files(m: &mut Sparse) -> u64 {
        let p = m.ptr_size();
        let _ = m.write_bytes(0x100, &IID_A);
        let _ = m.write_bytes(0x110, &IID_B);
        let _ = m.write_bytes(0x200, b"IAccessibleA\0");
        let _ = m.write_bytes(0x210, b"IB\0");
        // Stub vtables: &IID, server info, dispatch count.
        for (stub, iid, count) in [(0x300u32, 0x100u64, 7u32), (0x340, 0x110, 5)] {
            let _ = m.write_ptr(stub, iid);
            let _ = m.write_ptr(stub + p, 0);
            let _ = m.write_u32(stub + 2 * p, count);
        }
        // The stub vtable list and the names.
        let _ = m.write_ptr(0x400, 0x300);
        let _ = m.write_ptr(0x400 + p, 0x340);
        let _ = m.write_ptr(0x440, 0x200);
        let _ = m.write_ptr(0x440 + p, 0x210);
        // ProxyFileInfo: proxies, stubs, names, delegated, lookup, size.
        let _ = m.write_ptr(0x500 + p, 0x400);
        let _ = m.write_ptr(0x500 + 2 * p, 0x440);
        let _ = m.write_bytes(0x500 + 5 * p, &2u16.to_le_bytes());
        // The list: one file, then NULL.
        let _ = m.write_ptr(0x600, 0x500);
        let _ = m.write_ptr(0x600 + p, 0);
        0x600
    }

    #[test]
    fn a_proxy_file_list_names_its_interfaces() {
        for ptr in [4, 8] {
            let mut m = Sparse::new(ptr);
            let list = proxy_files(&mut m);
            let proxy = read_proxy_files(&mut m, list, 0);
            assert_eq!(
                proxy.interfaces,
                [
                    ("{12345678-1234-5678-90AB-CDEF01234567}".to_string(), "IAccessibleA".to_string(), 7),
                    ("{00000001-0000-0000-C000-000000000046}".to_string(), "IB".to_string(), 5)
                ],
                "{ptr}-byte pointers"
            );
            // Without a class, the first interface's IID is the class.
            assert_eq!(proxy.clsid, "{12345678-1234-5678-90AB-CDEF01234567}");
            let _ = m.write_bytes(0x700, &IID_B);
            assert_eq!(read_proxy_files(&mut m, list, 0x700).clsid, "{00000001-0000-0000-C000-000000000046}");
        }
    }

    /// UuidCreateSequential (CPython's `uuid.getnode`, #1913): version 1,
    /// the RFC 4122 variant, a multicast node (no card's address, so
    /// RPC_S_UUID_LOCAL_ONLY), the same node and clock sequence each
    /// time, and a later time each call even within one tick.
    #[test]
    fn sequential_uuids_are_version_1_and_later_each_time() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let mut uuids = Vec::new();
        for at in [0x100u32, 0x110] {
            assert_eq!(dispatch(&ctx, &mut m, "UuidCreateSequential", &[at]).map(|o| o.value), Some(RPC_S_UUID_LOCAL_ONLY));
            uuids.push(m.read_bytes(at, 16).unwrap());
        }
        let time = |u: &[u8]| {
            u64::from(u32::from_le_bytes(u[..4].try_into().unwrap()))
                | u64::from(u16::from_le_bytes([u[4], u[5]])) << 32
                | u64::from(u16::from_le_bytes([u[6], u[7]]) & 0x0FFF) << 48
        };
        for u in &uuids {
            assert_eq!(u[7] >> 4, 1, "version 1");
            assert_eq!(u[8] & 0xC0, 0x80, "the variant");
            assert_eq!(u[10] & 1, 1, "a multicast node");
            assert!(time(u) > UUID_EPOCH_OFFSET);
        }
        assert_eq!(uuids[0][8..], uuids[1][8..]);
        assert!(time(&uuids[1]) > time(&uuids[0]));
        // Asked for one at the same instant: still later.
        let a = sequential_uuid(UUID_EPOCH_OFFSET);
        let b = sequential_uuid(UUID_EPOCH_OFFSET);
        assert!(time(&b) > time(&a));
    }

    #[test]
    fn registering_a_proxy_dll_writes_its_interfaces_and_class() {
        let root = crate::win32::crt::TestDir::drive("rpcrt4").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        let mut m = Sparse::new(8);
        let list = proxy_files(&mut m);
        let proxy = read_proxy_files(&mut m, list, 0);
        register_proxy(&proxy, "C:\\Firefox\\AccessibleMarshal.dll", false);
        let value = |path: &str, name: &str| crate::win32::registry::query(path, name).map(|(_, d)| String::from_utf8_lossy(&d).into_owned());
        let iface = "HKEY_CLASSES_ROOT\\Interface\\{12345678-1234-5678-90AB-CDEF01234567}";
        assert_eq!(value(iface, "").as_deref(), Some("IAccessibleA"));
        assert_eq!(value(&format!("{iface}\\ProxyStubClsid32"), "").as_deref(), Some("{12345678-1234-5678-90AB-CDEF01234567}"));
        assert_eq!(value(&format!("{iface}\\NumMethods"), "").as_deref(), Some("7"));
        let class = "HKEY_CLASSES_ROOT\\CLSID\\{12345678-1234-5678-90AB-CDEF01234567}";
        assert_eq!(value(class, "").as_deref(), Some("PSFactoryBuffer"));
        assert_eq!(value(&format!("{class}\\InprocServer32"), "").as_deref(), Some("C:\\Firefox\\AccessibleMarshal.dll"));
        assert_eq!(value(&format!("{class}\\InprocServer32"), "ThreadingModel").as_deref(), Some("Both"));
        // (The machine's classes, where HKEY_CLASSES_ROOT writes go.)
        assert!(crate::win32::registry::key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{00000001-0000-0000-C000-000000000046}"));
        unregister_proxy(&proxy, false);
        assert!(!crate::win32::registry::key_exists(iface));
        assert!(!crate::win32::registry::key_exists(class));
        // A 32-bit proxy DLL under WOW64 registers in the 32-bit view of
        // the classes, next to a 64-bit one's registration (#483).
        register_proxy(&proxy, "C:\\Firefox\\AccessibleMarshal.dll", false);
        register_proxy(&proxy, "C:\\Firefox32\\AccessibleMarshal.dll", true);
        let class32 = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{12345678-1234-5678-90AB-CDEF01234567}";
        assert_eq!(value(&format!("{class}\\InprocServer32"), "").as_deref(), Some("C:\\Firefox\\AccessibleMarshal.dll"));
        assert_eq!(value(&format!("{class32}\\InprocServer32"), "").as_deref(), Some("C:\\Firefox32\\AccessibleMarshal.dll"));
        assert_eq!(value("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WOW6432Node\\Interface\\{12345678-1234-5678-90AB-CDEF01234567}\\NumMethods", "").as_deref(), Some("7"));
        unregister_proxy(&proxy, true);
        assert!(!crate::win32::registry::key_exists(class32));
        assert!(crate::win32::registry::key_exists(class), "the 64-bit one's stays");
        // One registered before the views were apart goes too.
        unregister_proxy(&proxy, true);
        assert!(!crate::win32::registry::key_exists(class));
        assert!(!crate::win32::registry::key_exists(iface));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
#[path = "rpcrt4_high_tests.rs"]
mod high_tests;
