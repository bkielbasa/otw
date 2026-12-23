//! Which interfaces COM can marshal between apartments, and how their
//! methods are called (#1622): `CoGetPSClsid`, the marshaller a standard
//! marshal and a proxy need, and each method's arguments for the proxy
//! that hands a call on.
//!
//! As measured on Windows (`scripts/windows-oracle/com1622.c`, the `ps`
//! lines of `testdata/com1622-windows.txt`): an interface has a
//! marshaller when `Interface\{iid}\ProxyStubClsid32` names one (the user's
//! classes, then the machine's; RegisterTypeLib writes the universal
//! marshaler's for an `[oleautomation]` or dual interface, a proxy DLL's
//! NdrDllRegisterProxy its own), or when it is one of the system's, whose
//! keys a Windows installation has and OTW's registry does not (the table
//! below, the classes Windows names). IUnknown has none to name
//! (REGDB_E_IIDNOTREG) yet is marshalled all the same; an interface
//! without one is refused by CoMarshalInterface with REGDB_E_IIDNOTREG and
//! a proxy answers E_NOINTERFACE for it.
//!
//! A proxy of a 64-bit program hands every method's arguments on as they
//! came (each in a slot of its own, the caller taking them off its stack);
//! a 32-bit method takes its own arguments off the stack, so its proxy
//! has to know how many: IUnknown's, IDispatch's and the system
//! interfaces' below (from their declarations), or a registered type
//! library's description of the interface (`TypeLib` under its key). Of an
//! interface whose layout is not known a 32-bit program gets no proxy
//! (#1672).
//! The type library also tells which arguments are floating-point ones,
//! which a 64-bit caller passes in XMM1-XMM3.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::rc::Rc;

use super::typelib::{self, vt, TypeDesc};
use crate::win32::{registry, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
pub const REGDB_E_IIDNOTREG: u64 = 0x8004_0155;

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
pub const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
pub const IID_IDISPATCH: [u8; 16] = ole_guid(0x2_0400);

/// The system's interfaces with a marshaller and the class Windows names
/// for each (CoGetPSClsid's answers, the GUIDs' bytes as in memory), with
/// the stack slots a 32-bit call of each of their methods after IUnknown's
/// takes, `this` included (None: not known here).
const SYSTEM: &[(&str, &str, Option<&[u8]>)] = &[
    // IClassFactory: CreateInstance, LockServer.
    ("0100000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2])),
    ("0b00000000000000c000000000000046", "2003000000000000c000000000000046", None), // IStorage
    // IStream: Read, Write, Seek (a LARGE_INTEGER), SetSize, CopyTo,
    // Commit, Revert, LockRegion, UnlockRegion, Stat, Clone.
    ("0c00000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 4, 5, 3, 6, 2, 1, 6, 6, 3, 2])),
    ("0e00000000000000c000000000000046", "2003000000000000c000000000000046", None), // IBindCtx
    ("0f00000000000000c000000000000046", "2003000000000000c000000000000046", None), // IMoniker
    ("1000000000000000c000000000000046", "2003000000000000c000000000000046", None), // IRunningObjectTable
    // IEnumUnknown, IEnumString, IEnumMoniker, IEnumFORMATETC,
    // IEnumOLEVERB, IEnumSTATDATA: Next, Skip, Reset, Clone.
    ("0001000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    ("0101000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    ("0201000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    ("0301000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    ("0401000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    ("0501000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[4, 2, 1, 2])),
    // IPersistStream: GetClassID, IsDirty, Load, Save, GetSizeMax.
    ("0901000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[2, 1, 2, 3, 2])),
    // IPersistStorage: GetClassID, IsDirty, InitNew, Load, Save,
    // SaveCompleted, HandsOffStorage.
    ("0a01000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[2, 1, 2, 2, 3, 2, 1])),
    // IPersistFile: GetClassID, IsDirty, Load, Save, SaveCompleted,
    // GetCurFile.
    ("0b01000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[2, 1, 3, 3, 2, 2])),
    // IPersist: GetClassID.
    ("0c01000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[2])),
    // IDataObject: GetData, GetDataHere, QueryGetData,
    // GetCanonicalFormatEtc, SetData, EnumFormatEtc, DAdvise, DUnadvise,
    // EnumDAdvise.
    ("0e01000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[3, 3, 2, 3, 4, 3, 5, 2, 2])),
    // IAdviseSink: OnDataChange, OnViewChange, OnRename, OnSave, OnClose.
    ("0f01000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[3, 3, 2, 1, 1])),
    ("1201000000000000c000000000000046", "2003000000000000c000000000000046", None), // IOleObject
    // IOleWindow: GetWindow, ContextSensitiveHelp.
    ("1401000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[2, 2])),
    // IOleClientSite: SaveObject, GetMoniker, GetContainer, ShowObject,
    // OnShowWindow, RequestNewObjectLayout.
    ("1801000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[1, 4, 2, 1, 2, 1])),
    // IDropTarget: DragEnter, DragOver (a POINTL by value), DragLeave, Drop.
    ("2201000000000000c000000000000046", "2003000000000000c000000000000046", Some(&[6, 5, 1, 6])),
    // IDispatch: GetTypeInfoCount, GetTypeInfo, GetIDsOfNames, Invoke.
    ("0004020000000000c000000000000046", "2004020000000000c000000000000046", Some(&[2, 4, 6, 9])),
    ("0104020000000000c000000000000046", "2204020000000000c000000000000046", None), // ITypeInfo
    ("0204020000000000c000000000000046", "2304020000000000c000000000000046", None), // ITypeLib
    // IEnumVARIANT: Next, Skip, Reset, Clone.
    ("0404020000000000c000000000000046", "2104020000000000c000000000000046", Some(&[4, 2, 1, 2])),
    // IErrorInfo: GetGUID, GetSource, GetDescription, GetHelpFile,
    // GetHelpContext.
    ("20b1f21c7d541b108e6508002b2bd119", "86b296b1b4ba1a10b69c00aa00341d07", Some(&[2, 2, 2, 2, 2])),
    // ISupportErrorInfo: InterfaceSupportsErrorInfo.
    ("603d0bdf8f541b108e6508002b2bd119", "603d0bdf8f541b108e6508002b2bd119", Some(&[2])),
    // IConnectionPointContainer: EnumConnectionPoints, FindConnectionPoint.
    ("84b296b1b4ba1a10b69c00aa00341d07", "2003000000000000c000000000000046", Some(&[2, 3])),
    // IConnectionPoint: GetConnectionInterface,
    // GetConnectionPointContainer, Advise, Unadvise, EnumConnections.
    ("86b296b1b4ba1a10b69c00aa00341d07", "2003000000000000c000000000000046", Some(&[2, 2, 3, 2, 2])),
    // IProvideClassInfo: GetClassInfo.
    ("83b296b1b4ba1a10b69c00aa00341d07", "86b296b1b4ba1a10b69c00aa00341d07", Some(&[2])),
    // IServiceProvider: QueryService.
    ("c140516d3674ce11803400aa006009fa", "c050ffa6c056ca715732bed303a59628", Some(&[4])),
    // IInspectable: GetIids, GetRuntimeClassName, GetTrustLevel.
    ("e0e286af2db16a4c9c5ad7aa65101e90", "2003000000000000c000000000000046", Some(&[3, 2, 2])),
];

fn bytes_of(text: &str) -> [u8; 16] {
    let digits: Vec<u8> = text.bytes().filter(|b| b.is_ascii_hexdigit()).collect();
    let mut guid = [0u8; 16];
    for (index, byte) in guid.iter_mut().enumerate() {
        let pair = core::str::from_utf8(&digits[index * 2..index * 2 + 2]).unwrap_or("00");
        *byte = u8::from_str_radix(pair, 16).unwrap_or(0);
    }
    guid
}

fn system(iid: &[u8; 16]) -> Option<&'static (&'static str, &'static str, Option<&'static [u8]>)> {
    SYSTEM.iter().find(|(text, _, _)| bytes_of(text) == *iid)
}

/// The classes keys of the user and the machine, in the order COM reads
/// them.
fn classes_roots(ctx: &ApiContext) -> [String; 2] {
    let token = ctx.shared.borrow().token.clone();
    [format!("{}\\Software\\Classes", token.hkcu().join("\\")), "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes".to_string()]
}

/// A string value of `Interface\{iid}\sub` in the registry.
fn interface_value(ctx: &ApiContext, iid: &[u8; 16], sub: &str, value: &str) -> Option<String> {
    let key = format!("Interface\\{}\\{sub}", crate::win32::shell::guid_text(iid));
    classes_roots(ctx).iter().find_map(|root| {
        let (kind, data) = registry::query(&format!("{root}\\{key}"), value)?;
        (kind == 1 || kind == 2).then(|| String::from_utf8_lossy(&data).trim_end_matches('\0').trim().to_string()).filter(|text| !text.is_empty())
    })
}

/// The class that marshals `iid` (CoGetPSClsid): the registry's, else the
/// system's; None for one with no marshaller (and IUnknown).
pub fn ps_clsid(ctx: &ApiContext, iid: &[u8; 16]) -> Option<[u8; 16]> {
    interface_value(ctx, iid, "ProxyStubClsid32", "")
        .and_then(|text| crate::win32::shell::parse_guid(&text))
        .or_else(|| system(iid).map(|(_, clsid, _)| bytes_of(clsid)))
}

/// Whether `iid` can be marshalled the standard way (and has a proxy).
pub fn has_marshaller(ctx: &ApiContext, iid: &[u8; 16]) -> bool {
    *iid == IID_IUNKNOWN || ps_clsid(ctx, iid).is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "CoGetPSClsid").then_some(2)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    (name == "CoGetPSClsid").then(|| co_get_ps_clsid(ctx, memory, a[0], a[1]))
}

/// CoGetPSClsid(riid, &clsid): S_OK with the class, else REGDB_E_IIDNOTREG
/// with CLSID_NULL written; a NULL argument E_INVALIDARG.
pub fn co_get_ps_clsid(ctx: &ApiContext, memory: &mut dyn GuestMemory, riid: u64, out: u64) -> u64 {
    if riid == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let mut iid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(riid, 16) {
        iid.copy_from_slice(&bytes);
    }
    let clsid = ps_clsid(ctx, &iid);
    let _ = memory.write_bytes_at(out, &clsid.unwrap_or([0; 16]));
    if clsid.is_some() {
        S_OK
    } else {
        REGDB_E_IIDNOTREG
    }
}

/// How a proxy calls one method: the arguments it hands on (`this`
/// included; a 32-bit one's stack slots, which it takes off the caller's
/// stack) and which of the first four a 64-bit caller passes in XMM
/// registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shape {
    pub slots: u16,
    pub floats: [bool; 4],
}

/// An interface's methods as its proxy calls them, by vtable slot (None:
/// not known).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub methods: Vec<Option<Shape>>,
}

impl Layout {
    pub fn shape(&self, slot: usize) -> Option<Shape> {
        match slot {
            0 => Some(Shape { slots: 3, floats: [false; 4] }),
            1 | 2 => Some(Shape { slots: 1, floats: [false; 4] }),
            _ => self.methods.get(slot).copied().flatten(),
        }
    }
}

/// The layouts found so far, by IID (None: none found).
#[derive(Default)]
pub struct Layouts {
    found: BTreeMap<[u8; 16], Option<Rc<Layout>>>,
}

fn plain(slots: &[u8], first: usize) -> Layout {
    let mut methods = vec![None; first];
    methods.extend(slots.iter().map(|&slots| Some(Shape { slots: u16::from(slots), floats: [false; 4] })));
    Layout { methods }
}

/// The layout of `iid`'s methods: IUnknown's, the system's, or a
/// registered type library's.
pub fn layout(ctx: &ApiContext, iid: &[u8; 16]) -> Option<Rc<Layout>> {
    if let Some(found) = ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.get(iid) {
        return found.clone();
    }
    let found = if *iid == IID_IUNKNOWN {
        Some(Layout::default())
    } else if let Some((_, _, Some(slots))) = system(iid) {
        Some(plain(slots, 3))
    } else {
        typelib_layout(ctx, iid)
    }
    .map(Rc::new);
    ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.insert(*iid, found.clone());
    found
}

/// `lib`'s layout of `iid` kept as the one found for it (a test's library,
/// not registered).
#[cfg(test)]
pub fn keep_library_layout(ctx: &ApiContext, lib: typelib::TypeLib, iid: &[u8; 16]) -> Option<Layout> {
    let found = library_layout(ctx, lib, iid);
    ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.insert(*iid, found.clone().map(Rc::new));
    found
}

/// The stack slots a value of `desc` takes in a 32-bit call.
fn slots_of(desc: &TypeDesc) -> u16 {
    match desc {
        TypeDesc::Base(vt::I8 | vt::UI8 | vt::R8 | vt::CY | vt::DATE) => 2,
        // VARIANT and DECIMAL by value: 16 bytes.
        TypeDesc::Base(vt::VARIANT | 14) => 4,
        _ => 1,
    }
}

/// The layout a registered type library gives `iid`: each function of it
/// and of the interfaces it derives from at its vtable slot.
fn typelib_layout(ctx: &ApiContext, iid: &[u8; 16]) -> Option<Layout> {
    let libid = crate::win32::shell::parse_guid(&interface_value(ctx, iid, "TypeLib", "")?)?;
    let (major, minor) = interface_value(ctx, iid, "TypeLib", "Version")
        .and_then(|text| {
            let (major, minor) = text.split_once('.')?;
            Some((u16::from_str_radix(major, 16).ok()?, u16::from_str_radix(minor, 16).ok()?))
        })
        .unwrap_or((0xFFFF, 0xFFFF));
    let (token, x64) = {
        let shared = ctx.shared.borrow();
        (shared.token.clone(), shared.x64)
    };
    let path = typelib::registered_path(&token, &libid, major, minor, 0, x64)?;
    library_layout(ctx, typelib::load_file(ctx, &path).ok()?, iid)
}

/// The layout library `lib` gives its interface `iid`.
fn library_layout(ctx: &ApiContext, lib: typelib::TypeLib, iid: &[u8; 16]) -> Option<Layout> {
    let index = lib.types.iter().position(|t| t.guid.as_ref() == Some(iid))?;
    let number = super::typeinfo::add_library(ctx, lib);
    let mut methods: Vec<Option<Shape>> = Vec::new();
    let mut desc = Some(super::typeinfo::Desc { lib: number, index: index as u32, view: super::typeinfo::View::Stored });
    // The interface, then each base (to IUnknown, which the proxy knows).
    for _ in 0..16 {
        let Some(at) = desc else { break };
        let lib = super::typeinfo::library(ctx, at.lib)?;
        let info = lib.types.get(at.index as usize)?;
        if info.guid == Some(IID_IUNKNOWN) {
            break;
        }
        if info.guid == Some(IID_IDISPATCH) {
            let dispatch = plain(&[2, 4, 6, 9], 3);
            fill(&mut methods, &dispatch.methods);
            break;
        }
        let pointer = if lib.syskind == 3 { 8 } else { 4 };
        let mut own = Vec::new();
        for func in &info.funcs {
            let slot = usize::from(func.vtable) / pointer;
            if own.len() <= slot {
                own.resize(slot + 1, None);
            }
            let mut floats = [false; 4];
            for (position, param) in func.params.iter().enumerate().take(3) {
                floats[position + 1] = matches!(param.desc, TypeDesc::Base(vt::R4 | vt::R8));
            }
            let slots = 1 + func.params.iter().map(|p| slots_of(&p.desc)).sum::<u16>();
            own[slot] = Some(Shape { slots, floats });
        }
        fill(&mut methods, &own);
        desc = info.impls.first().and_then(|&(href, _)| super::typeinfo::resolve(ctx, at.lib, href));
    }
    Some(Layout { methods })
}

/// `from`'s known slots put into `into` where it knows none.
fn fill(into: &mut Vec<Option<Shape>>, from: &[Option<Shape>]) {
    if into.len() < from.len() {
        into.resize(from.len(), None);
    }
    for (slot, shape) in from.iter().enumerate() {
        if into[slot].is_none() {
            into[slot] = *shape;
        }
    }
}

#[cfg(test)]
#[path = "psreg_tests.rs"]
mod tests;
