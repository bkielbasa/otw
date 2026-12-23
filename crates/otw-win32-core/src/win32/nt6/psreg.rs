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
//! interfaces' below (from their declarations), a registered type
//! library's description of the interface (`TypeLib` under its key), or
//! the format strings of the MIDL proxy/stub DLL that marshals it
//! (`psmidl`, #1672). Of an interface whose layout is not known a 32-bit
//! program gets no proxy.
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

/// Which interface an interface argument is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Iid {
    Of([u8; 16]),
    /// The IID another argument (at that position) points at.
    At(u8),
}

/// What a proxy does with one argument of a method (#1671), as measured
/// on Windows (the `arg` lines of `testdata/com1622-windows.txt`): an
/// interface reaches the callee as a proxy of the caller's object (or the
/// object itself when it lives in the callee's apartment), a BSTR, VARIANT
/// or SAFEARRAY as a copy, a pointer as a pointer to a copy of what it
/// points at, written back to the caller's after the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    /// An interface pointer in.
    In(Iid),
    /// A pointer to an interface pointer out (in and out when `true`).
    Out(Iid, bool),
    /// IEnum*::Next's array of interfaces (its length the argument at 1,
    /// the count fetched at 3).
    OutArray(Iid),
    /// A BSTR in.
    Bstr,
    /// A pointer to a BSTR out (in and out when `true`).
    BstrOut(bool),
    /// A pointer to a VARIANT in (a 64-bit caller's VARIANT by value: its
    /// copy's address).
    Variant,
    /// A 32-bit caller's VARIANT by value: four stack slots from here.
    VariantInline,
    /// A pointer to a VARIANT out (in and out when `true`).
    VariantOut(bool),
    /// IEnumVARIANT::Next's array of VARIANTs.
    VariantArray,
    /// A SAFEARRAY in.
    SafeArray,
    /// A pointer to a SAFEARRAY out (in and out when `true`).
    SafeArrayOut(bool),
    /// IDispatch::Invoke's DISPPARAMS.
    DispParams,
    /// A pointer to `size` bytes of plain data: copied in, out or both.
    Data { size: u8, input: bool, output: bool },
    /// An optional pointer a call to another process passes NULL for
    /// (IDispatch::Invoke's EXCEPINFO, #1673).
    Null,
}

/// The arguments of one method that are more than values, by position
/// (`this` 0; a 32-bit call's stack slots).
pub type Args = Vec<(u8, Arg)>;

/// An interface's methods as its proxy calls them, by vtable slot (None:
/// not known), and which are wholly described (every argument that points
/// at something among `args`): those a call to another process can carry
/// (#1673).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub methods: Vec<Option<Shape>>,
    pub args: Vec<Args>,
    pub whole: Vec<bool>,
}

impl Layout {
    /// Whether method `slot`'s every argument is a value or described.
    pub fn whole(&self, slot: usize) -> bool {
        self.whole.get(slot).copied().unwrap_or(false)
    }

    pub fn shape(&self, slot: usize) -> Option<Shape> {
        match slot {
            0 => Some(Shape { slots: 3, floats: [false; 4] }),
            1 | 2 => Some(Shape { slots: 1, floats: [false; 4] }),
            _ => self.methods.get(slot).copied().flatten(),
        }
    }

    /// What the proxy does with method `slot`'s arguments.
    pub fn args(&self, slot: usize) -> &[(u8, Arg)] {
        self.args.get(slot).map_or(&[], Vec::as_slice)
    }
}

const fn cp_guid(first: u8) -> [u8; 16] {
    [first, 0xb2, 0x96, 0xb1, 0xb4, 0xba, 0x1a, 0x10, 0xb6, 0x9c, 0x00, 0xaa, 0x00, 0x34, 0x1d, 0x07]
}
const IID_ISTREAM: [u8; 16] = ole_guid(0xC);
const IID_ISTORAGE: [u8; 16] = ole_guid(0xB);
const IID_IMONIKER: [u8; 16] = ole_guid(0xF);
const IID_ITYPEINFO: [u8; 16] = ole_guid(0x2_0401);

/// The system interfaces' arguments that are more than values, from their
/// declarations: (IID, vtable slot, arguments).
fn system_args(iid: &[u8; 16]) -> Vec<(usize, Args)> {
    use Arg::*;
    let me = Iid::Of(*iid);
    let unknown = Iid::Of(IID_IUNKNOWN);
    let first = u32::from_le_bytes([iid[0], iid[1], iid[2], iid[3]]);
    if iid[4..] == IID_IUNKNOWN[4..] {
        return match first {
            // IClassFactory::CreateInstance(outer, riid, &object).
            0x1 => vec![(3, vec![(1, In(unknown)), (2, IID_IN), (3, Out(Iid::At(2), false))])],
            // IPersist::GetClassID(&clsid).
            0x10C => vec![(3, vec![(1, CLSID_OUT)])],
            // IStream::CopyTo(stream, ...), Clone(&stream).
            0xC => vec![(7, vec![(1, In(me))]), (13, vec![(1, Out(me, false))])],
            // IEnumUnknown, IEnumMoniker: Next(n, items, &fetched), Clone.
            0x100 => vec![(3, vec![(2, OutArray(unknown))]), (6, vec![(1, Out(me, false))])],
            0x102 => vec![(3, vec![(2, OutArray(Iid::Of(IID_IMONIKER)))]), (6, vec![(1, Out(me, false))])],
            // IEnumString, IEnumFORMATETC, IEnumOLEVERB, IEnumSTATDATA: Clone.
            0x101 | 0x103 | 0x104 | 0x105 => vec![(6, vec![(1, Out(me, false))])],
            // IPersistStream::GetClassID(&clsid), Load(stream), Save(stream,
            // clear), GetSizeMax(&size).
            0x109 => vec![
                (3, vec![(1, CLSID_OUT)]),
                (5, vec![(1, In(Iid::Of(IID_ISTREAM)))]),
                (6, vec![(1, In(Iid::Of(IID_ISTREAM)))]),
                (7, vec![(1, Data { size: 8, input: false, output: true })]),
            ],
            // IPersistStorage::InitNew, Load, Save, SaveCompleted(storage).
            0x10A => (5..=8).map(|slot| (slot, vec![(1, In(Iid::Of(IID_ISTORAGE)))])).collect(),
            // IDataObject::EnumFormatEtc(direction, &enum), DAdvise(format,
            // flags, sink, &cookie), EnumDAdvise(&enum).
            0x10E => vec![
                (8, vec![(2, Out(Iid::Of(ole_guid(0x103)), false))]),
                (9, vec![(3, In(Iid::Of(ole_guid(0x10F))))]),
                (11, vec![(1, Out(Iid::Of(ole_guid(0x105)), false))]),
            ],
            // IAdviseSink::OnRename(moniker).
            0x10F => vec![(5, vec![(1, In(Iid::Of(IID_IMONIKER)))])],
            // IOleClientSite::GetMoniker(assign, which, &moniker),
            // GetContainer(&container).
            0x118 => vec![(4, vec![(3, Out(Iid::Of(IID_IMONIKER), false))]), (5, vec![(1, Out(Iid::Of(ole_guid(0x11B)), false))])],
            // IDropTarget::DragEnter(data, ...), Drop(data, ...).
            0x122 => vec![(3, vec![(1, In(Iid::Of(ole_guid(0x10E))))]), (6, vec![(1, In(Iid::Of(ole_guid(0x10E))))])],
            // IDispatch::GetTypeInfo(index, lcid, &info), Invoke(id, riid,
            // lcid, flags, params, &result, &exception, &bad).
            0x2_0400 => dispatch_args(),
            // IEnumVARIANT::Next(n, items, &fetched), Clone.
            0x2_0404 => vec![(3, vec![(2, VariantArray)]), (6, vec![(1, Out(me, false))])],
            _ => Vec::new(),
        };
    }
    match *iid {
        // IErrorInfo::GetSource, GetDescription, GetHelpFile(&text).
        [0x20, 0xb1, 0xf2, 0x1c, ..] => (4..=6).map(|slot| (slot, vec![(1, BstrOut(false))])).collect(),
        // IProvideClassInfo::GetClassInfo(&info).
        x if x == cp_guid(0x83) => vec![(3, vec![(1, Out(Iid::Of(IID_ITYPEINFO), false))])],
        // IConnectionPointContainer::EnumConnectionPoints(&enum),
        // FindConnectionPoint(riid, &point).
        x if x == cp_guid(0x84) => vec![(3, vec![(1, Out(Iid::Of(cp_guid(0x85)), false))]), (4, vec![(2, Out(Iid::Of(cp_guid(0x86)), false))])],
        // IConnectionPoint::GetConnectionPointContainer(&container),
        // Advise(sink, &cookie), EnumConnections(&enum).
        x if x == cp_guid(0x86) => vec![
            (4, vec![(1, Out(Iid::Of(cp_guid(0x84)), false))]),
            (5, vec![(1, In(unknown)), (2, Data { size: 4, input: false, output: true })]),
            (7, vec![(1, Out(Iid::Of(cp_guid(0x87)), false))]),
        ],
        // IServiceProvider::QueryService(service, riid, &object).
        [0xc1, 0x40, 0x51, 0x6d, ..] => vec![(3, vec![(3, Out(Iid::At(2), false))])],
        _ => Vec::new(),
    }
}

/// A pointer to an IID passed in; one to a CLSID passed out.
const IID_IN: Arg = Arg::Data { size: 16, input: true, output: false };
const CLSID_OUT: Arg = Arg::Data { size: 16, input: false, output: true };

/// The system interfaces' methods a call to another process carries
/// (#1673): those whose every argument is a value or among `system_args`.
fn system_whole(iid: &[u8; 16]) -> &'static [usize] {
    if iid[4..] != IID_IUNKNOWN[4..] {
        return &[];
    }
    match u32::from_le_bytes([iid[0], iid[1], iid[2], iid[3]]) {
        0x1 => &[3, 4],
        0x10C => &[3],
        0x109 => &[3, 4, 5, 6, 7],
        0x2_0400 => DISPATCH_WHOLE,
        _ => &[],
    }
}

/// IDispatch's GetTypeInfoCount, GetTypeInfo and Invoke (not
/// GetIDsOfNames: its names are not carried).
const DISPATCH_WHOLE: &[usize] = &[3, 4, 6];

fn dispatch_args() -> Vec<(usize, Args)> {
    vec![
        (3, vec![(1, Arg::Data { size: 4, input: false, output: true })]),
        (4, vec![(3, Arg::Out(Iid::Of(IID_ITYPEINFO), false))]),
        (6, vec![(2, IID_IN), (5, Arg::DispParams), (6, Arg::VariantOut(false)), (7, Arg::Null), (8, Arg::Data { size: 4, input: false, output: true })]),
    ]
}

fn whole_of(slots: &[usize]) -> Vec<bool> {
    let mut whole = Vec::new();
    for &slot in slots {
        if whole.len() <= slot {
            whole.resize(slot + 1, false);
        }
        whole[slot] = true;
    }
    whole
}

/// `from`'s whole methods also `into`'s at the slots `own` (`into`'s
/// methods, before the base's filled them) has none of its own.
fn fill_whole(into: &mut Vec<bool>, from: &[bool], own: &[Option<Shape>]) {
    for (slot, &whole) in from.iter().enumerate() {
        if into.len() <= slot {
            into.resize(slot + 1, false);
        }
        if own.get(slot).copied().flatten().is_none() {
            into[slot] = whole;
        }
    }
}

fn by_slot(list: Vec<(usize, Args)>) -> Vec<Args> {
    let mut args: Vec<Args> = Vec::new();
    for (slot, these) in list {
        if args.len() <= slot {
            args.resize(slot + 1, Vec::new());
        }
        args[slot] = these;
    }
    args
}

/// The layouts found so far, by IID (None: none found).
#[derive(Default)]
pub struct Layouts {
    found: BTreeMap<[u8; 16], Option<Rc<Layout>>>,
}

fn plain(slots: &[u8], first: usize) -> Layout {
    let mut methods = vec![None; first];
    methods.extend(slots.iter().map(|&slots| Some(Shape { slots: u16::from(slots), floats: [false; 4] })));
    Layout { methods, args: Vec::new(), whole: Vec::new() }
}

/// The layout of `iid`'s methods: IUnknown's, the system's, a registered
/// type library's, or its proxy DLL's (#1672).
pub fn layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16]) -> Option<Rc<Layout>> {
    if let Some(found) = ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.get(iid) {
        return found.clone();
    }
    // (None meanwhile: an interface delegating to itself ends.)
    ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.insert(*iid, None);
    let found = if *iid == IID_IUNKNOWN {
        Some(Layout::default())
    } else if let Some((_, _, Some(slots))) = system(iid) {
        let mut layout = plain(slots, 3);
        layout.args = by_slot(system_args(iid));
        layout.whole = whole_of(system_whole(iid));
        Some(layout)
    } else {
        typelib_layout(ctx, iid).or_else(|| midl_layout(ctx, memory, iid))
    }
    .map(Rc::new);
    ctx.shared.borrow_mut().ext.get_mut::<Layouts>().found.insert(*iid, found.clone());
    found
}

/// The layout the proxy DLL of `iid`'s ProxyStubClsid32 gives it (its
/// format strings, `psmidl`): the methods it delegates those of the
/// interface it delegates to.
fn midl_layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16]) -> Option<Layout> {
    let clsid = interface_value(ctx, iid, "ProxyStubClsid32", "").and_then(|text| crate::win32::shell::parse_guid(&text))?;
    let list = super::psmidl::list_of(ctx, memory, &clsid)?;
    let (mut found, base) = super::psmidl::layout(memory, list, iid)?;
    if let Some(inherited) = base.and_then(|base| layout(ctx, memory, &base)) {
        let own = found.methods.clone();
        fill_whole(&mut found.whole, &inherited.whole, &own);
        fill(&mut found.methods, &inherited.methods);
        for (slot, these) in inherited.args.iter().enumerate() {
            if found.args.len() <= slot {
                found.args.resize(slot + 1, Vec::new());
            }
            if found.args[slot].is_empty() {
                found.args[slot] = these.clone();
            }
        }
    }
    Some(found)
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
    let mut args: Vec<Args> = Vec::new();
    let mut whole: Vec<bool> = Vec::new();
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
            let own = methods.clone();
            fill_whole(&mut whole, &whole_of(DISPATCH_WHOLE), &own);
            fill(&mut methods, &dispatch.methods);
            for (slot, these) in dispatch_args() {
                if args.len() <= slot {
                    args.resize(slot + 1, Vec::new());
                }
                if args[slot].is_empty() {
                    args[slot] = these;
                }
            }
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
            if args.len() <= slot {
                args.resize(slot + 1, Vec::new());
            }
            if whole.len() <= slot {
                whole.resize(slot + 1, false);
            }
            if args[slot].is_empty() {
                let (these, all) = func_args(ctx, at.lib, func, pointer == 8);
                args[slot] = these;
                whole[slot] = all;
            }
        }
        fill(&mut methods, &own);
        desc = info.impls.first().and_then(|&(href, _)| super::typeinfo::resolve(ctx, at.lib, href));
    }
    Some(Layout { methods, args, whole })
}

/// What a proxy does with a type library function's parameters (#1671),
/// by their types and PARAMFLAGs: interfaces, BSTRs, VARIANTs and
/// SAFEARRAYs in, and pointers to them or to plain values in, out or both;
/// and whether its every parameter is a value or among them (#1673).
fn func_args(ctx: &ApiContext, lib: u32, func: &typelib::Func, x64: bool) -> (Args, bool) {
    const FIN: u16 = 1;
    const FOUT: u16 = 2;
    let mut list = Vec::new();
    let mut whole = true;
    let mut position: u16 = 1;
    for param in &func.params {
        let at = u8::try_from(position).unwrap_or(u8::MAX);
        let output = param.flags & FOUT != 0;
        // (No flags: in.)
        let input = param.flags & FIN != 0 || !output;
        let arg = match &param.desc {
            TypeDesc::Ptr(inner) => match pointee(ctx, lib, inner) {
                Pointee::Interface(iid) if output => Some(Arg::Out(Iid::Of(iid), input)),
                Pointee::Bstr if output => Some(Arg::BstrOut(input)),
                Pointee::Variant if output => Some(Arg::VariantOut(input)),
                Pointee::Variant => Some(Arg::Variant),
                Pointee::SafeArray if output => Some(Arg::SafeArrayOut(input)),
                Pointee::Plain(size) => Some(Arg::Data { size, input, output }),
                // A pointer to an interface: the interface pointer.
                Pointee::Object(iid) => Some(Arg::In(Iid::Of(iid))),
                _ => None,
            },
            TypeDesc::Base(vt::UNKNOWN) => Some(Arg::In(Iid::Of(IID_IUNKNOWN))),
            TypeDesc::Base(vt::DISPATCH) => Some(Arg::In(Iid::Of(IID_IDISPATCH))),
            TypeDesc::Base(vt::BSTR) => Some(Arg::Bstr),
            TypeDesc::Base(vt::VARIANT) => Some(if x64 { Arg::Variant } else { Arg::VariantInline }),
            TypeDesc::SafeArray(_) => Some(Arg::SafeArray),
            _ => None,
        };
        match arg {
            Some(arg) => list.push((at, arg)),
            // (A value: no pointer, string or user type but an enum.)
            None => {
                whole &= match &param.desc {
                    TypeDesc::Base(kind) => !matches!(*kind, vt::PTR | vt::LPSTR | vt::LPWSTR),
                    desc @ TypeDesc::UserDefined(_) => matches!(user_type(ctx, lib, desc), Some(UserType::Enum)),
                    _ => false,
                }
            }
        }
        position += if x64 { 1 } else { slots_of(&param.desc) };
    }
    (list, whole)
}

/// What a pointer parameter points at.
enum Pointee {
    /// An interface pointer (`IUnknown**`, `IFoo**`).
    Interface([u8; 16]),
    /// An interface itself (`IFoo*`: the pointer is the interface).
    Object([u8; 16]),
    Bstr,
    Variant,
    SafeArray,
    Plain(u8),
    Other,
}

fn pointee(ctx: &ApiContext, lib: u32, desc: &TypeDesc) -> Pointee {
    match desc {
        TypeDesc::Base(vt::UNKNOWN) => Pointee::Interface(IID_IUNKNOWN),
        TypeDesc::Base(vt::DISPATCH) => Pointee::Interface(IID_IDISPATCH),
        TypeDesc::Base(vt::BSTR) => Pointee::Bstr,
        TypeDesc::Base(vt::VARIANT) => Pointee::Variant,
        TypeDesc::Base(vt::I1 | vt::UI1) => Pointee::Plain(1),
        TypeDesc::Base(vt::I2 | vt::UI2 | vt::BOOL) => Pointee::Plain(2),
        TypeDesc::Base(vt::I4 | vt::UI4 | vt::INT | vt::UINT | vt::R4 | vt::ERROR | vt::HRESULT) => Pointee::Plain(4),
        TypeDesc::Base(vt::I8 | vt::UI8 | vt::R8 | vt::CY | vt::DATE) => Pointee::Plain(8),
        TypeDesc::SafeArray(_) => Pointee::SafeArray,
        TypeDesc::Ptr(inner) => match user_type(ctx, lib, inner) {
            Some(UserType::Interface(iid)) => Pointee::Interface(iid),
            _ => Pointee::Other,
        },
        TypeDesc::UserDefined(_) => match user_type(ctx, lib, desc) {
            Some(UserType::Interface(iid)) => Pointee::Object(iid),
            Some(UserType::Enum) => Pointee::Plain(4),
            _ => Pointee::Other,
        },
        _ => Pointee::Other,
    }
}

enum UserType {
    Interface([u8; 16]),
    Enum,
}

/// The interface or enum a user-defined type names (through an alias).
fn user_type(ctx: &ApiContext, lib: u32, desc: &TypeDesc) -> Option<UserType> {
    let TypeDesc::UserDefined(href) = desc else { return None };
    let at = super::typeinfo::resolve(ctx, lib, *href)?;
    let library = super::typeinfo::library(ctx, at.lib)?;
    let info = library.types.get(at.index as usize)?;
    match info.kind {
        typelib::TKIND_INTERFACE | typelib::TKIND_DISPATCH => info.guid.map(UserType::Interface),
        typelib::TKIND_ENUM => Some(UserType::Enum),
        typelib::TKIND_ALIAS => match info.alias.as_ref()? {
            inner @ TypeDesc::UserDefined(_) => user_type(ctx, at.lib, inner),
            _ => None,
        },
        _ => None,
    }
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
