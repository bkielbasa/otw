//! The component categories manager (`CLSID_StdComponentCategoriesMgr`),
//! which OLE32 serves (DCOM95's COMCAT.DLL forwards to it): `ICatRegister`
//! records categories and the categories classes implement or require in
//! the registry, `ICatInformation` reads them back. Its enumerators
//! (`IEnumGUID`, `IEnumCATEGORYINFO`) are one object type holding a list
//! of fixed-size items.
//!
//! The registry layout is Windows': `HKCR\Component Categories\{catid}`
//! with descriptions named by hexadecimal locale, and
//! `HKCR\CLSID\{clsid}\Implemented Categories\{catid}` (or `Required`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{registry, shell, unicode, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;
const CAT_E_CATIDNOEXIST: u32 = 0x8004_0160;

/// {0002E005-0000-0000-C000-000000000046}
pub const CLSID_CATMGR: [u8; 16] = guid(0x0002_E005);
const IID_IUNKNOWN: [u8; 16] = guid(0);
const IID_ICATREGISTER: [u8; 16] = guid(0x0002_E012);
const IID_ICATINFORMATION: [u8; 16] = guid(0x0002_E013);
const IID_IENUMGUID: [u8; 16] = guid(0x0002_E000);
const IID_IENUMCATEGORYINFO: [u8; 16] = guid(0x0002_E011);

/// An OLE GUID `{xxxxxxxx-0000-0000-C000-000000000046}`.
const fn guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}

/// CATEGORYINFO: catid, lcid, WCHAR szDescription[128].
const CATEGORYINFO_SIZE: usize = 16 + 4 + 256;

const REGISTER_METHODS: &[&str] = &[
    "CatReg_QueryInterface",
    "CatReg_AddRef",
    "CatReg_Release",
    "CatReg_RegisterCategories",
    "CatReg_UnRegisterCategories",
    "CatReg_RegisterClassImplCategories",
    "CatReg_UnRegisterClassImplCategories",
    "CatReg_RegisterClassReqCategories",
    "CatReg_UnRegisterClassReqCategories",
];

const INFORMATION_METHODS: &[&str] = &[
    "CatInfo_QueryInterface",
    "CatInfo_AddRef",
    "CatInfo_Release",
    "CatInfo_EnumCategories",
    "CatInfo_GetCategoryDesc",
    "CatInfo_EnumClassesOfCategories",
    "CatInfo_IsClassOfCategories",
    "CatInfo_EnumImplCategoriesOfClass",
    "CatInfo_EnumReqCategoriesOfClass",
];

const UNKNOWN_METHODS: &[&str] = &[
    "CatUnk_QueryInterface",
    "CatUnk_AddRef",
    "CatUnk_Release",
];

const ENUM_METHODS: &[&str] = &[
    "CatEnum_QueryInterface",
    "CatEnum_AddRef",
    "CatEnum_Release",
    "CatEnum_Next",
    "CatEnum_Skip",
    "CatEnum_Reset",
    "CatEnum_Clone",
];

/// Every built-in method, for the OLE32 thunk table.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    REGISTER_METHODS.iter().chain(INFORMATION_METHODS).chain(UNKNOWN_METHODS).chain(ENUM_METHODS)
}

/// A manager object: two interface pointers (`ICatRegister` at the object,
/// `ICatInformation` a pointer on) and a non-delegating inner `IUnknown`
/// two pointers on when aggregated (#2580), one reference count.
#[derive(Clone, Debug, Default)]
pub struct CatManager {
    refs: u32,
    outer: u64,
}

/// An enumerator over fixed-size items.
#[derive(Clone, Debug, Default)]
pub struct CatEnum {
    refs: u32,
    iid: [u8; 16],
    items: Vec<Vec<u8>>,
    position: usize,
}

#[derive(Default, Debug)]
pub struct CatState {
    managers: std::collections::HashMap<u32, CatManager>,
    enums: std::collections::HashMap<u32, CatEnum>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    if !methods().any(|m| *m == name) {
        return None;
    }
    Some(match name.split_once('_')?.1 {
        "AddRef" | "Release" | "Reset" => 1,
        "Skip" | "Clone" => 2,
        "QueryInterface" | "RegisterCategories" | "UnRegisterCategories" | "EnumCategories"
        | "EnumImplCategoriesOfClass" | "EnumReqCategoriesOfClass" => 3,
        "Next" | "GetCategoryDesc" | "RegisterClassImplCategories" | "UnRegisterClassImplCategories"
        | "RegisterClassReqCategories" | "UnRegisterClassReqCategories" => 4,
        "EnumClassesOfCategories" | "IsClassOfCategories" => 6,
        _ => return None,
    })
}


/// A new manager, returned as the interface `iid` asks for (its
/// non-delegating inner `IUnknown` when aggregated, #2580).
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let _ = memory.write_ptr(out, 0);
    let ps = crate::win32::ptr_size(ctx);
    let interface = if outer != 0 {
        if iid != IID_IUNKNOWN {
            return CLASS_E_NOAGGREGATION;
        }
        2 * ps
    } else if iid == IID_IUNKNOWN || iid == IID_ICATREGISTER {
        0
    } else if iid == IID_ICATINFORMATION {
        ps
    } else {
        return E_NOINTERFACE;
    };
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(3 * ps) else {
        return E_OUTOFMEMORY;
    };
    crate::win32::set_vtable(ctx, memory, object, REGISTER_METHODS);
    crate::win32::set_vtable(ctx, memory, object + ps, INFORMATION_METHODS);
    crate::win32::set_vtable(ctx, memory, object + 2 * ps, UNKNOWN_METHODS);
    ctx.shared.borrow_mut().ext.get_mut::<CatState>().managers.insert(object, CatManager { refs: 1, outer });
    let _ = memory.write_ptr(out, u64::from(object + interface));
    S_OK
}

fn new_enum(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: [u8; 16], items: Vec<Vec<u8>>) -> u32 {
    let object = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    crate::win32::set_vtable(ctx, memory, object, ENUM_METHODS);
    ctx.shared.borrow_mut().ext.get_mut::<CatState>().enums.insert(object, CatEnum { refs: 1, iid, items, position: 0 });
    object
}

/// A GUID of the program's at its whole address (a 64-bit program's may
/// be above 4 GiB, #1667).
fn read_guid(memory: &mut dyn GuestMemory, va: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(va, 16).filter(|b| b.len() == 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

fn guids(memory: &mut dyn GuestMemory, count: u32, va: u64) -> Vec<[u8; 16]> {
    (0..u64::from(count.min(4096))).map(|i| read_guid(memory, va + i * 16)).collect()
}

/// A DWORD at the program's whole address.
fn u32_at(memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
    memory.read_bytes_at(va, 4).filter(|b| b.len() == 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A DWORD written at the program's whole address.
fn put32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

fn class_key(clsid: &[u8], kind: &str) -> String {
    format!("HKEY_CLASSES_ROOT\\CLSID\\{}\\{kind} Categories", shell::guid_text(clsid))
}

fn category_key(catid: &[u8]) -> String {
    format!("HKEY_CLASSES_ROOT\\Component Categories\\{}", shell::guid_text(catid))
}

/// The categories under a key, as GUIDs.
fn listed(key: &str) -> Vec<[u8; 16]> {
    registry::subkeys(key).iter().filter_map(|name| shell::parse_guid(name)).collect()
}

/// A category's description for a locale (or the first one there is).
fn description(catid: &[u8], lcid: u32) -> Option<String> {
    let values = registry::values(&category_key(catid));
    let wanted = format!("{lcid:x}");
    values
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(&wanted))
        .or_else(|| values.iter().find(|(name, _, _)| !name.is_empty()))
        .map(|(_, _, data)| String::from_utf8_lossy(data).into_owned())
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let (group, method) = name.split_once('_')?;
    let this = args[0];
    // The program's GUIDs, arrays and out pointers whole: a 64-bit
    // program's may be above 4 GiB (#1667).
    let mut w = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    w.resize(count, 0);
    let ps = crate::win32::ptr_size(ctx);
    let value = match group {
        "CatReg" | "CatInfo" | "CatUnk" => {
            let offset = match group {
                "CatReg" => 0,
                "CatInfo" => ps,
                _ => 2 * ps,
            };
            let object = this.wrapping_sub(offset);
            if !ctx.shared.borrow().ext.get::<CatState>().managers.contains_key(&object) {
                return Some(ApiOutcome::new(E_FAIL, count));
            }
            manager(ctx, memory, object, group == "CatUnk", method, args, &w)
        }
        _ => {
            if !ctx.shared.borrow().ext.get::<CatState>().enums.contains_key(&this) {
                return Some(ApiOutcome::new(E_FAIL, count));
            }
            enumerator(ctx, memory, this, method, args, &w)
        }
    };
    Some(ApiOutcome::new(value, count))
}

/// `args` the call's arguments as they are, `w` the same whole.
fn manager(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, inner_unknown: bool, method: &str, args: &[u32], w: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    let outer = ctx.shared.borrow().ext.get::<CatState>().managers[&object].outer;
    if !inner_unknown && outer != 0 && matches!(method, "QueryInterface" | "AddRef" | "Release") {
        return match method {
            "QueryInterface" => match crate::win32::clipboard::com_call_wide(memory, outer, 0, &[w[1], w[2]]) {
                Some(hr) => hr,
                None => {
                    if w[2] != 0 {
                        write_ptr(memory, w[2], 0);
                    }
                    E_NOINTERFACE
                }
            },
            "AddRef" => crate::win32::clipboard::com_call_wide(memory, outer, 1, &[]).unwrap_or(0),
            _ => crate::win32::clipboard::com_call_wide(memory, outer, 2, &[]).unwrap_or(0),
        };
    }
    match method {
        "QueryInterface" => {
            if w[2] == 0 {
                return E_POINTER;
            }
            let ps = crate::win32::ptr_size(ctx);
            let iid = read_guid(memory, w[1]);
            if inner_unknown && iid == IID_IUNKNOWN {
                ctx.shared.borrow_mut().ext.get_mut::<CatState>().managers.get_mut(&object).unwrap().refs += 1;
                write_ptr(memory, w[2], u64::from(object + 2 * ps));
                return S_OK;
            }
            let pointer = if iid == IID_IUNKNOWN || iid == IID_ICATREGISTER {
                object
            } else if iid == IID_ICATINFORMATION {
                object + ps
            } else {
                write_ptr(memory, w[2], 0);
                return E_NOINTERFACE;
            };
            write_ptr(memory, w[2], u64::from(pointer));
            if outer != 0 {
                let _ = crate::win32::clipboard::com_call_wide(memory, outer, 1, &[]);
            } else {
                ctx.shared.borrow_mut().ext.get_mut::<CatState>().managers.get_mut(&object).unwrap().refs += 1;
            }
            S_OK
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let manager = shared.ext.get_mut::<CatState>().managers.get_mut(&object).unwrap();
            manager.refs += 1;
            manager.refs
        }
        "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let manager = shared.ext.get_mut::<CatState>().managers.get_mut(&object).unwrap();
            manager.refs = manager.refs.saturating_sub(1);
            let refs = manager.refs;
            if refs == 0 {
                shared.ext.get_mut::<CatState>().managers.remove(&object);
                shared.heap.free(object);
            }
            refs
        }
        "RegisterCategories" => {
            for index in 0..u64::from(args[1].min(4096)) {
                let info = w[2] + index * CATEGORYINFO_SIZE as u64;
                let catid = read_guid(memory, info);
                let lcid = u32_at(memory, info + 16).unwrap_or(0x409);
                let units: Vec<u16> = match u32::try_from(info + 20) {
                    Ok(low) => unicode::read_wstr(memory, low),
                    Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, info + 20).encode_utf16().collect(),
                };
                let text = unicode::wide_to_ansi(&units);
                registry::set_string(&category_key(&catid), &format!("{lcid:x}"), &text);
            }
            S_OK
        }
        "UnRegisterCategories" => {
            for catid in guids(memory, args[1], w[2]) {
                registry::delete_key(&category_key(&catid));
            }
            S_OK
        }
        "RegisterClassImplCategories" | "RegisterClassReqCategories" | "UnRegisterClassImplCategories"
        | "UnRegisterClassReqCategories" => {
            let clsid = read_guid(memory, w[1]);
            let kind = if method.contains("Impl") { "Implemented" } else { "Required" };
            let key = class_key(&clsid, kind);
            for catid in guids(memory, args[2], w[3]) {
                let entry = format!("{key}\\{}", shell::guid_text(&catid));
                if method.starts_with("Un") {
                    registry::delete_key(&entry);
                } else {
                    registry::create_key(&entry);
                }
            }
            if method.starts_with("Un") && registry::subkeys(&key).is_empty() {
                registry::delete_key(&key);
            }
            S_OK
        }
        "EnumCategories" => {
            let lcid = args[1];
            let items = listed("HKEY_CLASSES_ROOT\\Component Categories")
                .into_iter()
                .map(|catid| {
                    let mut item = vec![0u8; CATEGORYINFO_SIZE];
                    item[..16].copy_from_slice(&catid);
                    item[16..20].copy_from_slice(&lcid.to_le_bytes());
                    let text = wide(&description(&catid, lcid).unwrap_or_default());
                    let length = text.len().min(254);
                    item[20..20 + length].copy_from_slice(&text[..length]);
                    item
                })
                .collect();
            let enumerator = new_enum(ctx, memory, IID_IENUMCATEGORYINFO, items);
            write_ptr(memory, w[2], u64::from(enumerator));
            S_OK
        }
        "GetCategoryDesc" => {
            // (catid, lcid, &LPWSTR): a pointer out.
            let catid = read_guid(memory, w[1]);
            write_ptr(memory, w[3], 0);
            match description(&catid, args[2]) {
                Some(text) => {
                    let text = wide(&text);
                    let copy = ctx.shared.borrow_mut().heap.alloc(text.len() as u32).unwrap_or(0);
                    let _ = memory.write_bytes(copy, &text);
                    write_ptr(memory, w[3], u64::from(copy));
                    S_OK
                }
                None => CAT_E_CATIDNOEXIST,
            }
        }
        "EnumClassesOfCategories" => {
            // (count implemented, implemented[], count required, required[], out)
            // A count of -1 means "any".
            let implemented = (args[1] != u32::MAX).then(|| guids(memory, args[1], w[2]));
            let required = (args[3] != u32::MAX).then(|| guids(memory, args[3], w[4]));
            let items = registry::subkeys("HKEY_CLASSES_ROOT\\CLSID")
                .iter()
                .filter_map(|name| shell::parse_guid(name))
                .filter(|clsid| matches_categories(clsid, implemented.as_deref(), required.as_deref()))
                .map(|clsid| clsid.to_vec())
                .collect();
            let enumerator = new_enum(ctx, memory, IID_IENUMGUID, items);
            // (An IEnumGUID pointer: 8 bytes in a 64-bit process.)
            write_ptr(memory, w[5], u64::from(enumerator));
            S_OK
        }
        "IsClassOfCategories" => {
            let clsid = read_guid(memory, w[1]);
            let implemented = (args[2] != u32::MAX).then(|| guids(memory, args[2], w[3]));
            let required = (args[4] != u32::MAX).then(|| guids(memory, args[4], w[5]));
            if matches_categories(&clsid, implemented.as_deref(), required.as_deref()) { S_OK } else { S_FALSE }
        }
        "EnumImplCategoriesOfClass" | "EnumReqCategoriesOfClass" => {
            let clsid = read_guid(memory, w[1]);
            let kind = if method.contains("Impl") { "Implemented" } else { "Required" };
            let items = listed(&class_key(&clsid, kind)).into_iter().map(|g| g.to_vec()).collect();
            let enumerator = new_enum(ctx, memory, IID_IENUMGUID, items);
            write_ptr(memory, w[2], u64::from(enumerator));
            S_OK
        }
        _ => E_FAIL,
    }
}

/// Whether a class implements one of `implemented` (when given) and
/// requires nothing outside `required` (when given).
fn matches_categories(clsid: &[u8; 16], implemented: Option<&[[u8; 16]]>, required: Option<&[[u8; 16]]>) -> bool {
    if let Some(implemented) = implemented {
        let has = listed(&class_key(clsid, "Implemented"));
        if !implemented.is_empty() && !implemented.iter().any(|c| has.contains(c)) {
            return false;
        }
        if implemented.is_empty() && has.is_empty() {
            return false;
        }
    }
    if let Some(required) = required {
        let needs = listed(&class_key(clsid, "Required"));
        if !needs.iter().all(|c| required.contains(c)) {
            return false;
        }
    }
    true
}

/// `args` the call's arguments as they are, `w` the same whole.
fn enumerator(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, args: &[u32], w: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    match method {
        "QueryInterface" => {
            let iid = read_guid(memory, w[1]);
            let own = ctx.shared.borrow().ext.get::<CatState>().enums[&this].iid;
            if iid == IID_IUNKNOWN || iid == own {
                ctx.shared.borrow_mut().ext.get_mut::<CatState>().enums.get_mut(&this).unwrap().refs += 1;
                write_ptr(memory, w[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, w[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.ext.get_mut::<CatState>().enums.get_mut(&this).unwrap();
            e.refs += 1;
            e.refs
        }
        "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.ext.get_mut::<CatState>().enums.get_mut(&this).unwrap();
            e.refs = e.refs.saturating_sub(1);
            let refs = e.refs;
            if refs == 0 {
                shared.ext.get_mut::<CatState>().enums.remove(&this);
                shared.heap.free(this);
            }
            refs
        }
        "Next" => {
            let wanted = args[1] as usize;
            let items: Vec<Vec<u8>> = {
                let mut shared = ctx.shared.borrow_mut();
                let e = shared.ext.get_mut::<CatState>().enums.get_mut(&this).unwrap();
                let end = (e.position + wanted).min(e.items.len());
                let items = e.items[e.position..end].to_vec();
                e.position = end;
                items
            };
            let mut at = w[2];
            for item in &items {
                let _ = memory.write_bytes_at(at, item);
                at += item.len() as u64;
            }
            if w[3] != 0 {
                put32(memory, w[3], items.len() as u32);
            }
            if items.len() == wanted { S_OK } else { S_FALSE }
        }
        "Skip" => {
            let mut shared = ctx.shared.borrow_mut();
            let e = shared.ext.get_mut::<CatState>().enums.get_mut(&this).unwrap();
            let end = e.position + args[1] as usize;
            e.position = end.min(e.items.len());
            if end <= e.items.len() { S_OK } else { S_FALSE }
        }
        "Reset" => {
            ctx.shared.borrow_mut().ext.get_mut::<CatState>().enums.get_mut(&this).unwrap().position = 0;
            S_OK
        }
        "Clone" => {
            let copy = ctx.shared.borrow().ext.get::<CatState>().enums[&this].clone();
            let clone = new_enum(ctx, memory, copy.iid, copy.items);
            ctx.shared.borrow_mut().ext.get_mut::<CatState>().enums.get_mut(&clone).unwrap().position = copy.position;
            write_ptr(memory, w[1], u64::from(clone));
            S_OK
        }
        _ => E_FAIL,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{read_wide, Sparse};

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        dispatch(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}")).value
    }

    /// Internet Explorer 5's DLLs register their classes' categories as
    /// they are registered at the restart (MSHTML's document is "safe for
    /// scripting"), and its browser asks which classes have one:
    /// ICatRegister writes Windows' registry layout and ICatInformation
    /// and its enumerators read it back.
    #[test]
    fn categories_and_the_classes_that_have_them_are_kept_in_the_registry_and_read_back() {
        let _drive = crate::win32::crt::TestDir::drive("catmgr");
        let (ctx, mut m) = (ApiContext::default(), Sparse::new(4));
        const OUT: u32 = 0x100;
        const IID: u32 = 0x200;
        const INFO: u32 = 0x1000;
        const CLSID: u32 = 0x2000;
        const SAFE: u32 = 0x2100;
        const OTHER: u32 = 0x2110;
        let clsid = shell::parse_guid("{25336920-03F9-11CF-8FD0-00AA00686F13}").unwrap();
        let safe = shell::parse_guid("{7DD95801-9882-11CF-9FA9-00AA006C42C4}").unwrap();
        let other = shell::parse_guid("{7DD95802-9882-11CF-9FA9-00AA006C42C4}").unwrap();
        let _ = m.write_bytes(CLSID, &clsid);
        let _ = m.write_bytes(SAFE, &safe);
        let _ = m.write_bytes(OTHER, &other);

        // One object, two interfaces: ICatInformation a pointer on.
        assert_eq!(create(&ctx, &mut m, 0, &IID_ICATREGISTER, OUT), S_OK);
        let register = m.read_u32(OUT).unwrap();
        assert_ne!(register, 0);
        let _ = m.write_bytes(IID, &IID_ICATINFORMATION);
        assert_eq!(call(&ctx, &mut m, "CatReg_QueryInterface", &[register, IID, OUT]), S_OK);
        let information = m.read_u32(OUT).unwrap();
        assert_eq!(information, register + 4);
        let _ = m.write_bytes(IID, &IID_IENUMGUID);
        assert_eq!(call(&ctx, &mut m, "CatInfo_QueryInterface", &[information, IID, OUT]), E_NOINTERFACE);
        assert_eq!(m.read_u32(OUT), Some(0));
        assert_eq!(create(&ctx, &mut m, 0, &IID_IENUMGUID, OUT), E_NOINTERFACE);

        // CATEGORYINFO { catid, lcid, szDescription[128] }.
        let _ = m.write_bytes(INFO, &safe);
        let _ = m.write_u32(INFO + 16, 0x409);
        let _ = m.write_bytes(INFO + 20, &wide("Safe for scripting"));
        assert_eq!(call(&ctx, &mut m, "CatReg_RegisterCategories", &[register, 1, INFO]), S_OK);
        let category = "HKEY_CLASSES_ROOT\\Component Categories\\{7DD95801-9882-11CF-9FA9-00AA006C42C4}";
        assert!(registry::query(category, "409").is_some());
        assert_eq!(call(&ctx, &mut m, "CatReg_RegisterClassImplCategories", &[register, CLSID, 1, SAFE]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CatReg_RegisterClassReqCategories", &[register, CLSID, 1, OTHER]), S_OK);
        let class = "HKEY_CLASSES_ROOT\\CLSID\\{25336920-03F9-11CF-8FD0-00AA00686F13}";
        assert!(registry::key_exists(&format!("{class}\\Implemented Categories\\{{7DD95801-9882-11CF-9FA9-00AA006C42C4}}")));
        assert!(registry::key_exists(&format!("{class}\\Required Categories\\{{7DD95802-9882-11CF-9FA9-00AA006C42C4}}")));

        // The description: the locale's, or the one there is; none for a
        // category nobody registered.
        for lcid in [0x409, 0x415] {
            assert_eq!(call(&ctx, &mut m, "CatInfo_GetCategoryDesc", &[information, SAFE, lcid, OUT]), S_OK);
            let text = m.read_u32(OUT).unwrap();
            assert_eq!(read_wide(&mut m, text), "Safe for scripting");
        }
        assert_eq!(call(&ctx, &mut m, "CatInfo_GetCategoryDesc", &[information, OTHER, 0x409, OUT]), CAT_E_CATIDNOEXIST);
        assert_eq!(m.read_u32(OUT), Some(0));

        // (class, implemented count and list, required count and list);
        // a count of -1 is "any".
        let any = u32::MAX;
        assert_eq!(call(&ctx, &mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, SAFE, any, 0]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, OTHER, any, 0]), S_FALSE);
        assert_eq!(call(&ctx, &mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, SAFE, 0, 0]), S_FALSE, "it requires one the caller lacks");
        assert_eq!(call(&ctx, &mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, SAFE, 1, OTHER]), S_OK);

        // The enumerators: Next, Skip, Reset, Clone.
        assert_eq!(call(&ctx, &mut m, "CatInfo_EnumImplCategoriesOfClass", &[information, CLSID, OUT]), S_OK);
        let categories = m.read_u32(OUT).unwrap();
        assert_eq!(call(&ctx, &mut m, "CatEnum_Next", &[categories, 2, 0x3000, 0x310]), S_FALSE);
        assert_eq!(m.read_u32(0x310), Some(1));
        assert_eq!(m.read_bytes(0x3000, 16).unwrap(), safe);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Reset", &[categories]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Clone", &[categories, OUT]), S_OK);
        let clone = m.read_u32(OUT).unwrap();
        assert_eq!(call(&ctx, &mut m, "CatEnum_Skip", &[categories, 1]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Skip", &[categories, 1]), S_FALSE);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Next", &[clone, 1, 0x3000, 0]), S_OK, "the clone is where the original was");
        assert_eq!(call(&ctx, &mut m, "CatEnum_Release", &[clone]), 0);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Next", &[clone, 1, 0x3000, 0]), E_FAIL);
        assert_eq!(call(&ctx, &mut m, "CatEnum_Release", &[categories]), 0);

        // (A drive's registry may have classes and categories of its own.)
        let all = |m: &mut Sparse, enumerator: u32, size: usize| {
            let mut items = Vec::new();
            while call(&ctx, m, "CatEnum_Next", &[enumerator, 1, 0x3000, 0x310]) == S_OK {
                assert_eq!(m.read_u32(0x310), Some(1));
                items.push(m.read_bytes(0x3000, size).unwrap());
            }
            assert_eq!(m.read_u32(0x310), Some(0));
            items
        };
        assert_eq!(call(&ctx, &mut m, "CatInfo_EnumClassesOfCategories", &[information, 1, SAFE, any, 0, OUT]), S_OK);
        let classes = m.read_u32(OUT).unwrap();
        assert!(all(&mut m, classes, 16).contains(&clsid.to_vec()));
        assert_eq!(call(&ctx, &mut m, "CatInfo_EnumClassesOfCategories", &[information, 1, OTHER, any, 0, OUT]), S_OK);
        let classes = m.read_u32(OUT).unwrap();
        assert!(!all(&mut m, classes, 16).contains(&clsid.to_vec()));

        assert_eq!(call(&ctx, &mut m, "CatInfo_EnumCategories", &[information, 0x409, OUT]), S_OK);
        let infos = m.read_u32(OUT).unwrap();
        let infos = all(&mut m, infos, CATEGORYINFO_SIZE);
        let info = infos.iter().find(|info| info[..16] == safe).expect("the category registered");
        assert_eq!(info[16..20], 0x409u32.to_le_bytes());
        let text: Vec<u16> = info[20..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        assert_eq!(String::from_utf16_lossy(&text), "Safe for scripting");

        // Taken away again: the class's list goes with its last category.
        assert_eq!(call(&ctx, &mut m, "CatReg_UnRegisterClassImplCategories", &[register, CLSID, 1, SAFE]), S_OK);
        assert!(!registry::key_exists(&format!("{class}\\Implemented Categories")));
        assert_eq!(call(&ctx, &mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, SAFE, any, 0]), S_FALSE);
        assert_eq!(call(&ctx, &mut m, "CatReg_UnRegisterCategories", &[register, 1, SAFE]), S_OK);
        assert!(!registry::key_exists(category));

        // One reference count for both interfaces.
        assert_eq!(call(&ctx, &mut m, "CatInfo_Release", &[information]), 1);
        assert_eq!(call(&ctx, &mut m, "CatReg_Release", &[register]), 0);
        assert_eq!(call(&ctx, &mut m, "CatReg_AddRef", &[register]), E_FAIL);
    }

    /// A 64-bit program's CATEGORYINFOs, GUIDs, buffers and out pointers
    /// on its heap above 4 GiB (#1667): read and written whole, the
    /// pointers out (the description, the enumerators) 8 bytes wide.
    #[test]
    fn a_64_bit_programs_guids_and_outs_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const INFO: u64 = 0x2_0000_1000;
        const CLSID: u64 = 0x2_0000_2000;
        const SAFE: u64 = 0x2_0000_2100;
        const BUFFER: u64 = 0x2_0000_3000;
        const OUT: u64 = 0x2_0000_4000;
        let _drive = crate::win32::crt::TestDir::drive("catmgr-high");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let clsid = shell::parse_guid("{25336920-03F9-11CF-8FD0-00AA00686F13}").unwrap();
        let safe = shell::parse_guid("{7DD95801-9882-11CF-9FA9-00AA006C42C4}").unwrap();
        let _ = m.write_bytes_at(CLSID, &clsid);
        let _ = m.write_bytes_at(SAFE, &safe);
        assert_eq!(create(&ctx, &mut m, 0, &IID_ICATREGISTER, 0x100), S_OK);
        let register = read_ptr(&mut m, 0x100);
        let information = register + 8;
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(INFO, &safe);
        let _ = m.write_bytes_at(INFO + 16, &0x409u32.to_le_bytes());
        let _ = m.write_bytes_at(INFO + 20, &wide("Safe for scripting"));
        assert_eq!(call(&mut m, "CatReg_RegisterCategories", &[register, 1, INFO]), S_OK);
        assert_eq!(call(&mut m, "CatReg_RegisterClassImplCategories", &[register, CLSID, 1, SAFE]), S_OK);
        let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
        assert_eq!(call(&mut m, "CatInfo_GetCategoryDesc", &[information, SAFE, 0x409, OUT]), S_OK);
        let text = read_ptr(&mut m, OUT);
        assert_eq!(crate::win32::nt6::typeinfo::wide_at(&mut m, text), "Safe for scripting", "a whole 8-byte pointer");
        assert_eq!(call(&mut m, "CatInfo_IsClassOfCategories", &[information, CLSID, 1, SAFE, u64::from(u32::MAX), 0]), S_OK);
        let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
        assert_eq!(call(&mut m, "CatInfo_EnumClassesOfCategories", &[information, 1, SAFE, u64::from(u32::MAX), 0, OUT + 8]), S_OK);
        let classes = read_ptr(&mut m, OUT + 8);
        assert!(classes != 0 && classes < 1 << 32, "the enumerator, 8 bytes: {classes:#x}");
        assert_eq!(call(&mut m, "CatInfo_EnumImplCategoriesOfClass", &[information, CLSID, OUT + 8]), S_OK);
        let classes = read_ptr(&mut m, OUT + 8);
        assert_eq!(call(&mut m, "CatEnum_Next", &[classes, 1, BUFFER, OUT + 16]), S_OK);
        assert_eq!(m.read_bytes_at(BUFFER, 16), Some(safe.to_vec()));
        assert_eq!(m.read_bytes_at(OUT + 16, 4), Some(vec![1, 0, 0, 0]));
        let _ = m.write_bytes_at(OUT + 24, &[0xAA; 8]);
        assert_eq!(call(&mut m, "CatEnum_Clone", &[classes, OUT + 24]), S_OK);
        let clone = read_ptr(&mut m, OUT + 24);
        assert!(clone != 0 && clone < 1 << 32, "{clone:#x}");
        assert_eq!(m.read_bytes(OUT as u32, 32), Some(vec![0; 32]), "nothing at the low halves");
    }

    #[test]
    fn an_outer_object_aggregates_the_category_manager() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const HIGH_OUTER: u64 = 0x2_0000_5000;
        const IID_AT: u64 = 0x2_0000_6000;
        const HIGH_OUT: u64 = 0x2_0000_7000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let outer_vt = [0x3_0000_0100u64, 0x3_0000_0110, 0x3_0000_0120];
        m.object(HIGH_OUTER, 0x2_0000_5100, &outer_vt);
        m.answers.push((outer_vt[0], 2, HIGH_OUTER));

        assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &IID_ICATREGISTER, 0x100), CLASS_E_NOAGGREGATION);
        assert_eq!(read_ptr(&mut m, 0x100), 0);
        assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &IID_IUNKNOWN, 0x100), S_OK);
        let inner = read_ptr(&mut m, 0x100);
        assert!(m.take_calls().is_empty());

        let call64 = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(IID_AT, &IID_IUNKNOWN);
        assert_eq!(call64(&mut m, "CatUnk_QueryInterface", &[inner, IID_AT, HIGH_OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, HIGH_OUT), inner);
        assert_eq!(call64(&mut m, "CatUnk_Release", &[inner]), 1);
        assert!(m.take_calls().is_empty());

        for (iid, prefix) in [(IID_ICATREGISTER, "CatReg"), (IID_ICATINFORMATION, "CatInfo")] {
            let _ = m.write_bytes_at(IID_AT, &iid);
            assert_eq!(call64(&mut m, "CatUnk_QueryInterface", &[inner, IID_AT, HIGH_OUT]), S_OK);
            let face = read_ptr(&mut m, HIGH_OUT);
            assert_ne!(face, inner);
            assert_eq!(m.take_calls(), [(outer_vt[1], vec![HIGH_OUTER])]);

            let _ = m.write_bytes_at(IID_AT, &IID_IUNKNOWN);
            assert_eq!(call64(&mut m, &format!("{prefix}_QueryInterface"), &[face, IID_AT, HIGH_OUT + 8]), S_OK);
            assert_eq!(read_ptr(&mut m, HIGH_OUT + 8), HIGH_OUTER);
            assert_eq!(call64(&mut m, &format!("{prefix}_AddRef"), &[face]), 0);
            assert_eq!(call64(&mut m, &format!("{prefix}_Release"), &[face]), 0);
            assert_eq!(
                m.take_calls(),
                [(outer_vt[0], vec![HIGH_OUTER, IID_AT, HIGH_OUT + 8]), (outer_vt[1], vec![HIGH_OUTER]), (outer_vt[2], vec![HIGH_OUTER])]
            );
        }
        assert_eq!(call64(&mut m, "CatUnk_Release", &[inner]), 0);
        assert!(ctx.shared.borrow().ext.get::<CatState>().managers.is_empty());
    }
}
