//! `ITypeInfo` over a loaded type library (`ITypeLib::GetTypeInfo`,
//! `GetTypeInfoOfGuid`), and OLE Automation's dispatch through it:
//! `DispGetIDsOfNames`, `DispInvoke`, `CreateStdDispatch` (#603) and
//! `DispGetParam` (#624).
//!
//! An ActiveX control or automation server that implements `IDispatch`
//! from its type library hands each call to its interface's `ITypeInfo`:
//! VLC's axvlc.dll loads its library with `LoadRegTypeLib`, takes
//! `IVLCControl2`'s description with `GetTypeInfoOfGuid`, and answers
//! `GetIDsOfNames` and `Invoke` with `DispGetIDsOfNames` and `DispInvoke`.
//! `ITypeInfo::Invoke` finds the function by its DISPID and kind, turns
//! the `DISPPARAMS`' VARIANTs into the arguments its parameters' types
//! want, calls the object's vtable at the function's slot, and turns its
//! `[out, retval]` parameter into the result VARIANT.
//!
//! The structures handed out (TYPEATTR, FUNCDESC, VARDESC and the
//! ELEMDESCs and TYPEDESCs under them) have Windows' layouts for the
//! process's pointer size, each in one block the matching `Release*`
//! frees.
//!
//! A dual interface is stored once, as its dispatch interface
//! (TKIND_DISPATCH with TYPEFLAG_FDUAL) whose functions are the vtable
//! interface's. As on Windows, that view lists IUnknown's and IDispatch's
//! seven functions first and shows each function as a dispatch one (its
//! `[retval]` as the result); `GetRefTypeInfo(-2)` gives the other view,
//! the vtable interface (TKIND_INTERFACE). IUnknown and IDispatch, which
//! a library imports from stdole2.tlb, are described here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

use super::typelib::{self, vt, Func, Param, TypeDesc, TypeInfo, TypeLib, Value, Var};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const CLASS_E_NOAGGREGATION: u64 = 0x8004_0110;
pub const DISP_E_UNKNOWNNAME: u64 = 0x8002_0006;
pub const DISP_E_MEMBERNOTFOUND: u64 = 0x8002_0003;
pub const DISP_E_PARAMNOTFOUND: u64 = 0x8002_0004;
pub const DISP_E_TYPEMISMATCH: u64 = 0x8002_0005;
pub const DISP_E_EXCEPTION: u64 = 0x8002_0009;
pub const DISP_E_BADPARAMCOUNT: u64 = 0x8002_000E;
pub const DISP_E_BADVARTYPE: u64 = 0x8002_0008;
const TYPE_E_ELEMENTNOTFOUND: u64 = typelib::TYPE_E_ELEMENTNOTFOUND;

/// DISPATCH_* flags of Invoke; DISPID_PROPERTYPUT.
pub const DISPATCH_METHOD: u32 = 1;
pub const DISPATCH_PROPERTYGET: u32 = 2;
pub const DISPATCH_PROPERTYPUT: u32 = 4;
pub const DISPID_PROPERTYPUT: i32 = -3;
const MEMBERID_NIL: i32 = -1;
const TYPEFLAG_FDUAL: u32 = typelib::TYPEFLAG_FDUAL;
const TYPEFLAG_FOLEAUTOMATION: u32 = typelib::TYPEFLAG_FOLEAUTOMATION;
const FUNCFLAG_FRESTRICTED: u16 = 1;
const CC_STDCALL: u32 = 4;

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
pub const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
pub const IID_IDISPATCH: [u8; 16] = ole_guid(0x2_0400);
pub const IID_ITYPEINFO: [u8; 16] = ole_guid(0x2_0401);

/// The HREFTYPE OTW gives IDispatch where a library names none (a pure
/// dispinterface's base): odd, as an imported type's are.
const IDISPATCH_HREF: u32 = 0x7FFF_0001;

/// The type libraries the process has loaded, by the number their
/// objects keep; and which objects are OTW's own type descriptions.
#[derive(Default)]
pub struct Libraries {
    libs: Vec<Rc<TypeLib>>,
    stdole: Option<u32>,
    objects: std::collections::HashSet<u64>,
    /// The libraries loaded for others' imports: (libid, major, minor).
    imported: std::collections::HashMap<([u8; 16], u16, u16), u32>,
    /// The libraries `CreateDispTypeInfo` made.
    disp: std::collections::HashSet<u32>,
}

/// Mark library `lib` as one `CreateDispTypeInfo` made: its types have
/// no ITypeComp (E_NOTIMPL on Windows, #624).
pub fn mark_disp_library(ctx: &ApiContext, lib: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<Libraries>().disp.insert(lib);
}

fn is_disp_library(ctx: &ApiContext, lib: u32) -> bool {
    ctx.shared.borrow().ext.find::<Libraries>().is_some_and(|l| l.disp.contains(&lib))
}

/// Keep `lib`: its number.
pub fn add_library(ctx: &ApiContext, lib: TypeLib) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let libraries = shared.ext.get_mut::<Libraries>();
    libraries.libs.push(Rc::new(lib));
    libraries.libs.len() as u32 - 1
}

pub fn library(ctx: &ApiContext, index: u32) -> Option<Rc<TypeLib>> {
    ctx.shared.borrow().ext.find::<Libraries>()?.libs.get(index as usize).cloned()
}

fn stdole(ctx: &ApiContext) -> u32 {
    if let Some(index) = ctx.shared.borrow().ext.find::<Libraries>().and_then(|l| l.stdole) {
        return index;
    }
    let index = add_library(ctx, stdole_library());
    ctx.shared.borrow_mut().ext.get_mut::<Libraries>().stdole = Some(index);
    index
}

/// A new `ITypeInfo` of stdole2.tlb's type with this GUID (IDispatch,
/// IPictureDisp's `Picture`, ...): 0 if OTW does not describe it.
/// IPictureDisp::GetTypeInfo hands one out as Windows does (#625).
pub fn stdole_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, guid: &[u8; 16]) -> u32 {
    let lib = stdole(ctx);
    let Some(index) = library(ctx, lib).and_then(|l| l.types.iter().position(|t| t.guid.as_ref() == Some(guid))) else { return 0 };
    new_object(ctx, memory, Desc { lib, index: index as u32, view: View::Stored })
}

/// {6650430x-BE0F-101A-8BBB-00AA00300CAB}: stdole's OLE_* aliases.
const fn ole_type_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0x0F, 0xBE, 0x1A, 0x10, 0x8B, 0xBB, 0x00, 0xAA, 0x00, 0x30, 0x0C, 0xAB]
}

/// IPictureDisp, stdole's `Picture` dispinterface
/// {7BF80981-BF32-101A-8BBB-00AA00300CAB}.
pub const IID_IPICTUREDISP: [u8; 16] = [0x81, 0x09, 0xF8, 0x7B, 0x32, 0xBF, 0x1A, 0x10, 0x8B, 0xBB, 0x00, 0xAA, 0x00, 0x30, 0x0C, 0xAB];

/// What OTW knows of stdole2.tlb: IUnknown (type 0) and IDispatch (1),
/// as Windows describes them (their functions restricted, IDispatch's
/// base IUnknown); the OLE_HANDLE and OLE_*_HIMETRIC aliases (2-6) and
/// the `Picture` dispinterface (7) that IPictureDisp is, as stdole2.idl
/// declares them.
pub fn stdole_library() -> TypeLib {
    let p = |name: &str, desc: TypeDesc, flags: u16| Param { name: Some(name.into()), desc, flags, default: None };
    let ptr = |d: TypeDesc| TypeDesc::Ptr(Box::new(d));
    let base = TypeDesc::Base;
    let guid = TypeDesc::UserDefined(0x7FFF_0003);
    let mut index = 0;
    let mut f = |memid: i32, name: &str, ret: u16, params: Vec<Param>| {
        let func = Func {
            memid,
            name: name.into(),
            kind: typelib::FUNC_PUREVIRTUAL,
            invoke: typelib::INVOKE_FUNC,
            callconv: CC_STDCALL,
            vtable: index * 4,
            flags: FUNCFLAG_FRESTRICTED,
            ret: base(ret),
            params,
            optional: 0,
            doc: None,
            help_context: 0,
        };
        index = if index == 2 { 0 } else { index + 1 };
        func
    };
    let (i, o) = (typelib::PARAMFLAG_FIN, typelib::PARAMFLAG_FOUT);
    let unknown = vec![
        f(0x6000_0000, "QueryInterface", vt::HRESULT, vec![p("riid", ptr(guid.clone()), i), p("ppvObj", ptr(ptr(base(vt::VOID))), o)]),
        f(0x6000_0001, "AddRef", vt::UI4, vec![]),
        f(0x6000_0002, "Release", vt::UI4, vec![]),
    ];
    let mut dispatch = vec![
        f(0x6001_0000, "GetTypeInfoCount", vt::HRESULT, vec![p("pctinfo", ptr(base(vt::UINT)), o)]),
        f(0x6001_0001, "GetTypeInfo", vt::HRESULT, vec![p("itinfo", base(vt::UINT), i), p("lcid", base(vt::UI4), i), p("pptinfo", ptr(ptr(base(vt::VOID))), o)]),
        f(
            0x6001_0002,
            "GetIDsOfNames",
            vt::HRESULT,
            vec![p("riid", ptr(guid.clone()), i), p("rgszNames", ptr(ptr(base(vt::I1))), i), p("cNames", base(vt::UINT), i), p("lcid", base(vt::UI4), i), p("rgdispid", ptr(base(vt::I4)), o)],
        ),
        f(
            0x6001_0003,
            "Invoke",
            vt::HRESULT,
            vec![
                p("dispidMember", base(vt::I4), i),
                p("riid", ptr(guid), i),
                p("lcid", base(vt::UI4), i),
                p("wFlags", base(vt::UI2), i),
                p("pdispparams", ptr(base(vt::VOID)), i),
                p("pvarResult", ptr(base(vt::VARIANT)), o),
                p("pexcepinfo", ptr(base(vt::VOID)), o),
                p("puArgErr", ptr(base(vt::UINT)), o),
            ],
        ),
    ];
    for (n, func) in dispatch.iter_mut().enumerate() {
        func.vtable = (3 + n as u16) * 4;
    }
    let interface = |name: &str, guid: [u8; 16], impls: Vec<(u32, u32)>, funcs: Vec<Func>| TypeInfo {
        kind: typelib::TKIND_INTERFACE,
        flags: 0,
        name: name.into(),
        guid: Some(guid),
        major: 0,
        minor: 0,
        alignment: 4,
        size: 4,
        vft: 4 * (funcs.len() as u16 + if impls.is_empty() { 0 } else { 3 }),
        impls,
        alias: None,
        funcs,
        vars: Vec::new(),
        doc: None,
        help_context: 0,
    };
    TypeLib {
        libid: ole_guid(0x2_0430),
        lcid: 0,
        syskind: 1,
        major: 2,
        minor: 0,
        flags: 0,
        name: "stdole".into(),
        doc: Some("OLE Automation".into()),
        help_file: None,
        help_context: 0,
        types: {
            let mut types = vec![interface("IUnknown", IID_IUNKNOWN, Vec::new(), unknown), interface("IDispatch", IID_IDISPATCH, vec![(0, 0)], dispatch)];
            types.extend(picture_types(types.len() as u32));
            types
        },
        imports: Vec::new(),
        import_libs: Vec::new(),
    }
}

/// stdole2's OLE_HANDLE (int) and OLE_[XY]{POS,SIZE}_HIMETRIC (long)
/// aliases, then `dispinterface Picture` over them, its properties
/// (Handle, hPal, Type, Width, Height) and method (Render) at their
/// DISPID_PICT_* numbers; `first` is the first one's index.
fn picture_types(first: u32) -> Vec<TypeInfo> {
    let href = |n: u32| TypeDesc::UserDefined((first + n) * 0x64);
    let blank = |kind: u32, name: &str, guid: [u8; 16]| TypeInfo {
        kind,
        flags: 0,
        name: name.into(),
        guid: Some(guid),
        major: 0,
        minor: 0,
        alignment: 4,
        size: 4,
        vft: 0,
        impls: Vec::new(),
        alias: None,
        funcs: Vec::new(),
        vars: Vec::new(),
        doc: None,
        help_context: 0,
    };
    let aliases = [("OLE_HANDLE", 0x6650_4313, vt::INT), ("OLE_XPOS_HIMETRIC", 0x6650_4306, vt::I4), ("OLE_YPOS_HIMETRIC", 0x6650_4307, vt::I4), ("OLE_XSIZE_HIMETRIC", 0x6650_4308, vt::I4), ("OLE_YSIZE_HIMETRIC", 0x6650_4309, vt::I4)];
    let mut types: Vec<TypeInfo> = aliases
        .iter()
        .map(|&(name, guid, kind)| TypeInfo { alias: Some(TypeDesc::Base(kind)), ..blank(typelib::TKIND_ALIAS, name, ole_type_guid(guid)) })
        .collect();
    let (handle, xpos, ypos, xsize, ysize) = (href(0), href(1), href(2), href(3), href(4));
    // VARFLAG_FREADONLY; VAR_DISPATCH.
    let var = |memid: i32, name: &str, desc: TypeDesc, readonly: bool| Var { memid, name: name.into(), kind: 3, flags: u16::from(readonly), desc, offset: 0, value: None, doc: None };
    let p = |name: &str, desc: TypeDesc| Param { name: Some(name.into()), desc, flags: 0, default: None };
    let render = Func {
        memid: 6,
        name: "Render".into(),
        kind: typelib::FUNC_DISPATCH,
        invoke: typelib::INVOKE_FUNC,
        callconv: CC_STDCALL,
        vtable: 0,
        flags: 0,
        ret: TypeDesc::Base(vt::VOID),
        params: vec![
            p("hdc", TypeDesc::Base(vt::INT)),
            p("x", TypeDesc::Base(vt::I4)),
            p("y", TypeDesc::Base(vt::I4)),
            p("cx", TypeDesc::Base(vt::I4)),
            p("cy", TypeDesc::Base(vt::I4)),
            p("xSrc", xpos),
            p("ySrc", ypos),
            p("cxSrc", xsize.clone()),
            p("cySrc", ysize.clone()),
            p("prcWBounds", TypeDesc::Ptr(Box::new(TypeDesc::Base(vt::VOID)))),
        ],
        optional: 0,
        doc: None,
        help_context: 0,
    };
    types.push(TypeInfo {
        // TYPEFLAG_FDISPATCHABLE; IDispatch's seven slots.
        flags: 0x1000,
        vft: 7 * 4,
        impls: vec![(0x64, 0)],
        funcs: vec![render],
        vars: vec![
            var(0, "Handle", handle.clone(), true),
            var(2, "hPal", handle, false),
            var(3, "Type", TypeDesc::Base(vt::I2), true),
            var(4, "Width", xsize, true),
            var(5, "Height", ysize, true),
        ],
        ..blank(typelib::TKIND_DISPATCH, "Picture", IID_IPICTUREDISP)
    });
    types
}

/// How a type description is shown: as the library keeps it, or (a dual
/// interface's) as its vtable interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Stored,
    Interface,
}

/// One description seen one way: library, type, view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desc {
    pub lib: u32,
    pub index: u32,
    pub view: View,
}

/// A function as a view lists it: where it is kept, and whether it is
/// shown as a dispatch one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Member {
    lib: u32,
    index: u32,
    func: usize,
}

impl Desc {
    fn get(self, ctx: &ApiContext) -> Option<(Rc<TypeLib>, usize)> {
        let lib = library(ctx, self.lib)?;
        ((self.index as usize) < lib.types.len()).then_some((lib, self.index as usize))
    }

    /// Its TYPEKIND as shown.
    fn kind(self, info: &TypeInfo) -> u32 {
        if self.view == View::Interface { typelib::TKIND_INTERFACE } else { info.kind }
    }

    /// Whether it is shown as a dispatch interface: its functions as
    /// IDispatch calls them, the inherited ones listed first.
    fn dispatch(self, info: &TypeInfo) -> bool {
        self.kind(info) == typelib::TKIND_DISPATCH
    }
}

/// The type `href` names in library `lib`: one of its own (its base's
/// offset), or one it imports (IUnknown, IDispatch: OTW's own).
pub fn resolve(ctx: &ApiContext, lib: u32, href: u32) -> Option<Desc> {
    if href == IDISPATCH_HREF {
        return Some(Desc { lib: stdole(ctx), index: 1, view: View::Stored });
    }
    if href == 0x7FFF_0003 {
        return None;
    }
    let library = library(ctx, lib)?;
    if href & 3 == 0 {
        let index = href / 0x64;
        return ((index as usize) < library.types.len()).then_some(Desc { lib, index, view: View::Stored });
    }
    let guid = library.imports.iter().find(|(offset, _)| *offset == href & !2).and_then(|(_, guid)| *guid);
    if let Some(index) = guid.and_then(|guid| [IID_IUNKNOWN, IID_IDISPATCH].iter().position(|g| *g == guid)) {
        return Some(Desc { lib: stdole(ctx), index: index as u32, view: View::Stored });
    }
    // A type of another library: that library as LoadRegTypeLib finds
    // it (loaded once), the type by its GUID or index there.
    let from = library.import_libs.iter().find(|(offset, _)| *offset == href & !2).map(|(_, lib)| lib.clone())?;
    let other = imported_library(ctx, &from)?;
    let found = library_of(ctx, other)?;
    let index = match (guid, from.index) {
        (Some(guid), _) => found.types.iter().position(|t| t.guid == Some(guid))? as u32,
        (None, Some(index)) => index.min(found.types.len() as u32),
        (None, None) => return None,
    };
    ((index as usize) < found.types.len()).then_some(Desc { lib: other, index, view: View::Stored })
}

fn library_of(ctx: &ApiContext, index: u32) -> Option<Rc<TypeLib>> {
    library(ctx, index)
}

/// The library an import names, as the registry has it: its number,
/// loaded the first time.
fn imported_library(ctx: &ApiContext, from: &typelib::ImportLib) -> Option<u32> {
    let key = (from.libid, from.major, from.minor);
    if let Some(&index) = ctx.shared.borrow().ext.find::<Libraries>().and_then(|l| l.imported.get(&key)) {
        return Some(index);
    }
    let (token, x64) = {
        let shared = ctx.shared.borrow();
        (shared.token.clone(), shared.x64)
    };
    let path = typelib::registered_path(&token, &from.libid, from.major, from.minor, from.lcid, x64)?;
    let lib = typelib::load_file(ctx, &path).ok()?;
    let index = add_library(ctx, lib);
    ctx.shared.borrow_mut().ext.get_mut::<Libraries>().imported.insert(key, index);
    Some(index)
}

/// The base of an interface (or a dual interface's dispatch view):
/// what it inherits from. A dispinterface that names none: IDispatch.
fn base(ctx: &ApiContext, desc: Desc, info: &TypeInfo) -> Option<Desc> {
    match (desc.kind(info), info.impls.first()) {
        (typelib::TKIND_COCLASS, _) => None,
        (_, Some(&(href, _))) => resolve(ctx, desc.lib, href),
        (typelib::TKIND_DISPATCH, None) => resolve(ctx, desc.lib, IDISPATCH_HREF),
        _ => None,
    }
}

/// The functions a view lists, in GetFuncDesc's order: a dispatch
/// interface's inherited ones first (a pure dispinterface inherits none
/// in that list), else the type's own.
fn funcs(ctx: &ApiContext, desc: Desc) -> Vec<Member> {
    let Some((lib, index)) = desc.get(ctx) else { return Vec::new() };
    let info = &lib.types[index];
    let own = (0..info.funcs.len()).map(|func| Member { lib: desc.lib, index: desc.index, func });
    if !desc.dispatch(info) || info.flags & TYPEFLAG_FDUAL == 0 {
        return own.collect();
    }
    let mut list = all_funcs(ctx, base(ctx, desc, info), 0);
    list.extend(own);
    list
}

/// Every function of an interface, its bases' first (for a name or a
/// DISPID's search, and a dual interface's dispatch view).
fn all_funcs(ctx: &ApiContext, desc: Option<Desc>, depth: u32) -> Vec<Member> {
    let Some(desc) = desc.filter(|_| depth < 16) else { return Vec::new() };
    let Some((lib, index)) = desc.get(ctx) else { return Vec::new() };
    let info = &lib.types[index];
    let mut list = all_funcs(ctx, base(ctx, desc, info), depth + 1);
    list.extend((0..info.funcs.len()).map(|func| Member { lib: desc.lib, index: desc.index, func }));
    list
}

/// The functions a name or DISPID is looked for in: a view's, then its
/// bases'.
pub(super) fn searched(ctx: &ApiContext, desc: Desc) -> Vec<Member> {
    let Some((lib, index)) = desc.get(ctx) else { return Vec::new() };
    let info = &lib.types[index];
    // A coclass: its default interface's (as Windows' and Wine's Invoke
    // and GetIDsOfNames look there; CreateDispTypeInfo's description is
    // one).
    if info.kind == typelib::TKIND_COCLASS {
        let default = info.impls.iter().find(|&&(_, flags)| flags & 1 != 0 && flags & 2 == 0).or(info.impls.first());
        return all_funcs(ctx, default.and_then(|&(href, _)| resolve(ctx, desc.lib, href)), 0);
    }
    let mut list = funcs(ctx, desc);
    if !(desc.dispatch(info) && info.flags & TYPEFLAG_FDUAL != 0) {
        let mut inherited = all_funcs(ctx, base(ctx, desc, info), 0);
        inherited.extend(list);
        list = inherited;
    }
    list
}

pub(super) fn func_of(ctx: &ApiContext, member: Member) -> Option<(Rc<TypeLib>, Func)> {
    let lib = library(ctx, member.lib)?;
    let func = lib.types.get(member.index as usize)?.funcs.get(member.func)?.clone();
    Some((lib, func))
}

/// A function as a dispatch view shows it (Windows' and Wine's rule):
/// FUNC_DISPATCH, stdcall, its `[retval]` parameter the result, else no
/// result.
pub fn as_dispatch(func: &Func) -> Func {
    let mut shown = func.clone();
    if func.kind == typelib::FUNC_DISPATCH {
        return shown;
    }
    shown.kind = typelib::FUNC_DISPATCH;
    shown.callconv = CC_STDCALL;
    match shown.params.last() {
        Some(last) if last.flags & typelib::PARAMFLAG_FRETVAL != 0 => {
            shown.ret = match &last.desc {
                TypeDesc::Ptr(inner) => (**inner).clone(),
                other => other.clone(),
            };
            shown.params.pop();
        }
        _ => shown.ret = TypeDesc::Base(vt::VOID),
    }
    shown
}

/// The function `member` as `desc` shows it, with its vtable offset in
/// bytes of the process's pointers. A pure dispinterface shows what it
/// inherits (IDispatch's own functions) as they are: Windows' ITypeComp
/// binds its `Invoke` to IDispatch's FUNC_PUREVIRTUAL one with its eight
/// parameters (#624).
pub(super) fn shown(ctx: &ApiContext, desc: Desc, member: Member, ptr: u32) -> Option<(Func, u32)> {
    let (lib, func) = func_of(ctx, member)?;
    let (view_lib, index) = desc.get(ctx)?;
    let offset = u32::from(func.vtable) * ptr / lib.ptr_size();
    let view = &view_lib.types[index];
    let own = member.lib == desc.lib && member.index == desc.index;
    let func = if desc.dispatch(view) && (own || view.flags & TYPEFLAG_FDUAL != 0) { as_dispatch(&func) } else { func };
    Some((func, offset))
}

// ── Guest structures ─────────────────────────────────────────────────

/// A block of guest memory being laid out: its bytes, and where pointers
/// to its own places go.
struct Block {
    data: Vec<u8>,
    fixups: Vec<(usize, usize)>,
    ptr: usize,
}

impl Block {
    fn new(ptr: u32) -> Self {
        Block { data: Vec::new(), fixups: Vec::new(), ptr: ptr as usize }
    }

    fn reserve(&mut self, size: usize) -> usize {
        while self.data.len() % 8 != 0 {
            self.data.push(0);
        }
        let at = self.data.len();
        self.data.resize(at + size, 0);
        at
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn u16(&mut self, at: usize, value: u16) {
        self.put(at, &value.to_le_bytes());
    }

    fn u32(&mut self, at: usize, value: u32) {
        self.put(at, &value.to_le_bytes());
    }

    fn pointer_to(&mut self, at: usize, target: usize) {
        self.fixups.push((at, target));
    }

    /// A TYPEDESC at `at`: what it points to or names, then its VARTYPE.
    fn typedesc(&mut self, at: usize, desc: &TypeDesc) {
        let ptr = self.ptr;
        self.u16(at + ptr, desc.vt());
        match desc {
            TypeDesc::Ptr(inner) | TypeDesc::SafeArray(inner) => {
                let slot = self.reserve(2 * ptr);
                self.typedesc(slot, inner);
                self.pointer_to(at, slot);
            }
            TypeDesc::UserDefined(href) => self.u32(at, *href),
            TypeDesc::Base(_) | TypeDesc::CArray => {}
        }
    }

    /// A VARIANT of a constant at `at`.
    fn variant(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, at: usize, value: &Value) {
        match value {
            Value::Int(kind, number) => {
                self.u16(at, *kind);
                self.put(at + 8, &number.to_le_bytes());
            }
            Value::Text(text) => {
                self.u16(at, vt::BSTR);
                let bstr = alloc_bstr(ctx, memory, text);
                self.put(at + 8, &u64::from(bstr).to_le_bytes()[..self.ptr]);
            }
        }
    }

    /// Into guest memory: its address (0: out of memory).
    fn place(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
        let base = super::alloc(ctx, self.data.len().max(1) as u32);
        if base == 0 {
            return 0;
        }
        let mut data = self.data;
        for (at, target) in self.fixups {
            let value = u64::from(base) + target as u64;
            data[at..at + self.ptr].copy_from_slice(&value.to_le_bytes()[..self.ptr]);
        }
        let _ = memory.write_bytes(base, &data);
        base
    }
}

/// A VARIANT's size: 16 bytes, 24 in a 64-bit process.
fn variant_size(ptr: u32) -> u32 {
    if ptr == 8 { 24 } else { 16 }
}

/// An ELEMDESC at `at`: TYPEDESC, then PARAMDESC (PARAMDESCEX pointer,
/// PARAMFLAGs).
fn elemdesc(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: &mut Block, at: usize, desc: &TypeDesc, flags: u16, default: Option<&Value>) {
    let ptr = block.ptr;
    block.typedesc(at, desc);
    block.u16(at + 3 * ptr, flags);
    if let Some(value) = default.filter(|_| flags & typelib::PARAMFLAG_FHASDEFAULT != 0) {
        // PARAMDESCEX: its size, then the VARIANT (8-aligned).
        let size = 8 + variant_size(ptr as u32) as usize;
        let ex = block.reserve(size);
        block.u32(ex, size as u32);
        block.variant(ctx, memory, ex + 8, value);
        block.pointer_to(at + 2 * ptr, ex);
    }
}

/// TYPEATTR (76 bytes, 96 in a 64-bit process).
pub fn type_attr(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Desc) -> u32 {
    let Some((lib, index)) = desc.get(ctx) else { return 0 };
    let info = &lib.types[index];
    let ptr = memory.ptr_size();
    let p = ptr as usize;
    let mut block = Block::new(ptr);
    let size = if ptr == 8 { 96 } else { 76 };
    let at = block.reserve(size);
    block.put(at, &info.guid.unwrap_or([0; 16]));
    block.u32(at + 16, lib.lcid);
    block.u32(at + 24, MEMBERID_NIL as u32);
    block.u32(at + 28, MEMBERID_NIL as u32);
    let after_schema = 32 + p;
    let kind = desc.kind(info);
    let dispatch = desc.dispatch(info);
    let scale = |bytes: u16| (u32::from(bytes) * ptr / lib.ptr_size()) as u16;
    let (funcs, vft, impls, flags) = if dispatch {
        // IDispatch's vtable; a dual one's functions with the inherited.
        (funcs(ctx, desc).len() as u16, 7 * ptr as u16, 1, info.flags & !TYPEFLAG_FOLEAUTOMATION)
    } else if desc.view == View::Interface {
        (info.funcs.len() as u16, scale(info.vft), 1, info.flags)
    } else {
        (info.funcs.len() as u16, scale(info.vft), info.impls.len() as u16, info.flags)
    };
    let instance = if matches!(kind, typelib::TKIND_INTERFACE | typelib::TKIND_DISPATCH) { ptr } else { info.size };
    block.u32(at + after_schema, instance);
    block.u32(at + after_schema + 4, kind);
    let words = after_schema + 8;
    for (n, value) in [funcs, info.vars.len() as u16, impls, vft, info.alignment, flags as u16, info.major, info.minor].into_iter().enumerate() {
        block.u16(at + words + 2 * n, value);
    }
    if let Some(alias) = &info.alias {
        block.typedesc(at + words + 16, alias);
    }
    block.place(ctx, memory)
}

/// FUNCDESC (52 bytes, 88 in a 64-bit process) with its parameters'
/// ELEMDESCs after it.
pub fn func_desc(ctx: &ApiContext, memory: &mut dyn GuestMemory, func: &Func, vtable: u32) -> u32 {
    let ptr = memory.ptr_size();
    let p = ptr as usize;
    let mut block = Block::new(ptr);
    let at = block.reserve(if ptr == 8 { 88 } else { 52 });
    block.u32(at, func.memid as u32);
    if !func.params.is_empty() {
        let params = block.reserve(4 * p * func.params.len());
        for (n, param) in func.params.iter().enumerate() {
            elemdesc(ctx, memory, &mut block, params + n * 4 * p, &param.desc, param.flags, param.default.as_ref());
        }
        block.pointer_to(at + 2 * p, params);
    }
    let fields = 3 * p;
    block.u32(at + fields, func.kind);
    block.u32(at + fields + 4, func.invoke);
    block.u32(at + fields + 8, func.callconv);
    block.u16(at + fields + 12, func.params.len() as u16);
    block.u16(at + fields + 14, func.optional as u16);
    let vtable = if func.kind == typelib::FUNC_DISPATCH && vtable == 0 { 0 } else { vtable };
    block.u16(at + fields + 16, vtable as u16);
    let elem = if ptr == 8 { 48 } else { 32 };
    elemdesc(ctx, memory, &mut block, at + elem, &func.ret, 0, None);
    block.u16(at + elem + 4 * p, func.flags);
    block.place(ctx, memory)
}

/// VARDESC (36 bytes, 64 in a 64-bit process); a constant's VARIANT
/// after it.
pub fn var_desc(ctx: &ApiContext, memory: &mut dyn GuestMemory, var: &Var) -> u32 {
    let ptr = memory.ptr_size();
    let p = ptr as usize;
    let mut block = Block::new(ptr);
    let at = block.reserve(if ptr == 8 { 64 } else { 36 });
    block.u32(at, var.memid as u32);
    match &var.value {
        Some(value) => {
            let slot = block.reserve(variant_size(ptr) as usize);
            block.variant(ctx, memory, slot, value);
            block.pointer_to(at + 2 * p, slot);
        }
        None => block.u32(at + 2 * p, var.offset),
    }
    let elem = 3 * p;
    elemdesc(ctx, memory, &mut block, at + elem, &var.desc, 0, None);
    block.u16(at + elem + 4 * p, var.flags);
    block.u32(at + elem + 4 * p + 4, var.kind);
    block.place(ctx, memory)
}

pub(super) fn alloc_bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let block = super::alloc(ctx, units.len() as u32 + 6);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_u32(block, units.len() as u32);
    let _ = memory.write_bytes(block + 4, &units);
    let _ = memory.write_bytes(block + 4 + units.len() as u32, &[0, 0]);
    block + 4
}

fn free_bstr(ctx: &ApiContext, bstr: u64) {
    if bstr >= 4 && bstr < 1 << 32 {
        ctx.shared.borrow_mut().heap.free(bstr as u32 - 4);
    }
}

fn read_bstr(memory: &mut dyn GuestMemory, bstr: u64) -> String {
    if bstr == 0 {
        return String::new();
    }
    let length = memory.read_bytes_at(bstr - 4, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let bytes = memory.read_bytes_at(bstr, length.min(1 << 20)).unwrap_or_default();
    String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
}

// ── The object ───────────────────────────────────────────────────────

/// The type description object's methods, in `ITypeInfo`'s vtable order.
pub const METHODS: &[&str] = &[
    "TypeInfo_QueryInterface",
    "TypeInfo_AddRef",
    "TypeInfo_Release",
    "TypeInfo_GetTypeAttr",
    "TypeInfo_GetTypeComp",
    "TypeInfo_GetFuncDesc",
    "TypeInfo_GetVarDesc",
    "TypeInfo_GetNames",
    "TypeInfo_GetRefTypeOfImplType",
    "TypeInfo_GetImplTypeFlags",
    "TypeInfo_GetIDsOfNames",
    "TypeInfo_Invoke",
    "TypeInfo_GetDocumentation",
    "TypeInfo_GetDllEntry",
    "TypeInfo_GetRefTypeInfo",
    "TypeInfo_AddressOfMember",
    "TypeInfo_CreateInstance",
    "TypeInfo_GetMops",
    "TypeInfo_GetContainingTypeLib",
    "TypeInfo_ReleaseTypeAttr",
    "TypeInfo_ReleaseFuncDesc",
    "TypeInfo_ReleaseVarDesc",
];

/// The standard dispatch object's methods (`CreateStdDispatch`).
pub const STD_DISPATCH_METHODS: &[&str] = &[
    "StdDispatch_QueryInterface",
    "StdDispatch_AddRef",
    "StdDispatch_Release",
    "StdDispatch_GetTypeInfoCount",
    "StdDispatch_GetTypeInfo",
    "StdDispatch_GetIDsOfNames",
    "StdDispatch_Invoke",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DispGetIDsOfNames" | "CreateStdDispatch" => 4,
        "DispInvoke" => 8,
        "DispGetParam" => 5,
        "TypeInfo_AddRef" | "TypeInfo_Release" | "StdDispatch_AddRef" | "StdDispatch_Release" => 1,
        "TypeInfo_GetTypeAttr" | "TypeInfo_GetTypeComp" | "TypeInfo_ReleaseTypeAttr" | "TypeInfo_ReleaseFuncDesc" | "TypeInfo_ReleaseVarDesc"
        | "StdDispatch_GetTypeInfoCount" => 2,
        "TypeInfo_QueryInterface" | "TypeInfo_GetFuncDesc" | "TypeInfo_GetVarDesc" | "TypeInfo_GetRefTypeOfImplType" | "TypeInfo_GetImplTypeFlags"
        | "TypeInfo_GetRefTypeInfo" | "TypeInfo_GetMops" | "TypeInfo_GetContainingTypeLib" | "StdDispatch_QueryInterface" => 3,
        "TypeInfo_GetIDsOfNames" | "TypeInfo_AddressOfMember" | "TypeInfo_CreateInstance" | "StdDispatch_GetTypeInfo" => 4,
        "TypeInfo_GetNames" => 5,
        "TypeInfo_GetDocumentation" | "TypeInfo_GetDllEntry" | "StdDispatch_GetIDsOfNames" => 6,
        "TypeInfo_Invoke" => 8,
        "StdDispatch_Invoke" => 9,
        _ => return None,
    })
}

/// The object: vtable, references, library, type, view.
fn fields(memory: &dyn GuestMemory) -> (u32, u32, u32, u32) {
    let p = memory.ptr_size();
    (p, p + 4, p + 8, p + 12)
}

/// A new `ITypeInfo` for `desc`, counted once. 0: out of memory.
pub fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Desc) -> u32 {
    let (refs, lib, index, view) = fields(memory);
    let object = super::alloc(ctx, view + 4);
    if object == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    let _ = memory.write_u32(object + refs, 1);
    let _ = memory.write_u32(object + lib, desc.lib);
    let _ = memory.write_u32(object + index, desc.index);
    let _ = memory.write_u32(object + view, u32::from(desc.view == View::Interface));
    ctx.shared.borrow_mut().ext.get_mut::<Libraries>().objects.insert(u64::from(object));
    object
}

/// Whether `object` is one of OTW's type descriptions: what it describes.
pub fn ours(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Option<Desc> {
    if !ctx.shared.borrow().ext.find::<Libraries>().is_some_and(|l| l.objects.contains(&object)) {
        return None;
    }
    let object = object as u32;
    let (_, lib, index, view) = fields(memory);
    let read = |memory: &mut dyn GuestMemory, at: u32| memory.read_u32(object + at).unwrap_or(0);
    Some(Desc { lib: read(memory, lib), index: read(memory, index), view: if read(memory, view) == 1 { View::Interface } else { View::Stored } })
}

/// A pointer of the process's width written at a whole address (the one
/// helper OTW's COM code uses for a program's objects, #1637, #1648).
pub fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let bytes = value.to_le_bytes();
    let size = memory.ptr_size() as usize;
    let _ = memory.write_bytes_at(at, &bytes[..size]);
}

/// A pointer of the process's width read at a whole address, whole.
pub fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let bytes = memory.read_bytes_at(at, size).unwrap_or_default();
    let mut wide = [0u8; 8];
    wide[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    u64::from_le_bytes(wide)
}

fn read_u32_at(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A program's UTF-16 string at a whole address.
pub fn wide_at(memory: &mut dyn GuestMemory, va: u64) -> String {
    let mut units = Vec::new();
    while units.len() < 4096 {
        let Some(b) = memory.read_bytes_at(va + 2 * units.len() as u64, 2) else { break };
        let unit = u16::from_le_bytes([b[0], b[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

/// A guest object's method `slot` called: what it returned. The object,
/// its vtable and the method at their whole addresses, the vtable's
/// entries of the process's width (a 64-bit program's above 4 GiB too).
pub fn call_method(memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u64> {
    let ptr = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    let function = read_ptr(memory, vtable + u64::from(slot) * ptr);
    let mut all = vec![object];
    all.extend_from_slice(args);
    memory.call_guest_at(function, &all)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if let Some(method) = name.strip_prefix("StdDispatch_") {
        return Some(std_dispatch(ctx, memory, method, a));
    }
    Some(match name {
        // (typeinfo, names, count, &dispids)
        "DispGetIDsOfNames" => match ours(ctx, memory, a[0]) {
            Some(desc) => get_ids_of_names(ctx, memory, desc, a[1], a[2] as u32, a[3]),
            None if a[0] != 0 => call_method(memory, a[0], 10, &a[1..4]).unwrap_or(E_NOTIMPL),
            None => E_INVALIDARG,
        },
        // (this, typeinfo, dispid, flags, params, &result, &excepinfo, &argerr)
        "DispInvoke" => match ours(ctx, memory, a[1]) {
            Some(desc) => invoke(ctx, memory, desc, a[0], a[2] as i32, a[3] as u32, a[4], a[5], a[6], a[7]),
            None if a[1] != 0 => call_method(memory, a[1], 11, &[a[0], a[2], a[3], a[4], a[5], a[6], a[7]]).unwrap_or(E_NOTIMPL),
            None => E_INVALIDARG,
        },
        // (outer, this, typeinfo, &object)
        "CreateStdDispatch" => create_std_dispatch(ctx, memory, a[0], a[1], a[2], a[3]),
        // (&params, position, vt, &result, &argerr)
        "DispGetParam" => disp_get_param(ctx, memory, a[0], a[1] as u32, a[2] as u16, a[3], a[4]),
        _ => return method(ctx, memory, name.strip_prefix("TypeInfo_")?, a),
    })
}

fn add_ref(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if ours(ctx, memory, object).is_some() {
        let refs = fields(memory).0;
        let n = memory.read_u32(object as u32 + refs).unwrap_or(0) + 1;
        let _ = memory.write_u32(object as u32 + refs, n);
    } else if object != 0 {
        let _ = call_method(memory, object, 1, &[]);
    }
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if ours(ctx, memory, object).is_some() {
        let _ = method(ctx, memory, "Release", &[object]);
    } else if object != 0 {
        let _ = call_method(memory, object, 2, &[]);
    }
}

fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> Option<u64> {
    let this = a[0];
    let (refs, _, _, _) = fields(memory);
    let desc = ours(ctx, memory, this);
    let Some(desc) = desc else {
        return Some(E_INVALIDARG);
    };
    let ptr = memory.ptr_size();
    let found = desc.get(ctx);
    let Some((lib, index)) = found else { return Some(E_INVALIDARG) };
    let info = &lib.types[index];
    Some(match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return Some(0x8000_4003); // E_POINTER
            }
            let iid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
            if iid == IID_IUNKNOWN || iid == IID_ITYPEINFO {
                add_ref(ctx, memory, this);
                write_ptr(memory, a[2], this);
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let n = memory.read_u32(this as u32 + refs).unwrap_or(0) + 1;
            let _ = memory.write_u32(this as u32 + refs, n);
            u64::from(n)
        }
        "Release" => {
            let n = memory.read_u32(this as u32 + refs).unwrap_or(0).saturating_sub(1);
            let _ = memory.write_u32(this as u32 + refs, n);
            if n == 0 {
                let mut shared = ctx.shared.borrow_mut();
                shared.ext.get_mut::<Libraries>().objects.remove(&this);
                shared.heap.free(this as u32);
            }
            u64::from(n)
        }
        // (&attr)
        "GetTypeAttr" => {
            let attr = type_attr(ctx, memory, desc);
            out(memory, a[1], attr)
        }
        // (index, &desc)
        "GetFuncDesc" => {
            let list = funcs(ctx, desc);
            let Some(&member) = list.get(a[1] as usize) else {
                write_ptr(memory, a[2], 0);
                return Some(TYPE_E_ELEMENTNOTFOUND);
            };
            let Some((func, vtable)) = shown(ctx, desc, member, ptr) else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let block = func_desc(ctx, memory, &func, vtable);
            out(memory, a[2], block)
        }
        "GetVarDesc" => {
            let Some(var) = info.vars.get(a[1] as usize) else {
                write_ptr(memory, a[2], 0);
                return Some(TYPE_E_ELEMENTNOTFOUND);
            };
            let block = var_desc(ctx, memory, var);
            out(memory, a[2], block)
        }
        "ReleaseTypeAttr" | "ReleaseFuncDesc" | "ReleaseVarDesc" => {
            if a[1] != 0 {
                ctx.shared.borrow_mut().heap.free(a[1] as u32);
            }
            S_OK
        }
        // (memid, names, max, &count)
        "GetNames" => {
            let memid = a[1] as i32;
            let names = names_of(ctx, desc, info, memid, ptr);
            let Some(names) = names else {
                return Some(TYPE_E_ELEMENTNOTFOUND);
            };
            let count = names.len().min(a[3] as usize);
            for (n, name) in names.iter().take(count).enumerate() {
                let bstr = alloc_bstr(ctx, memory, name);
                write_ptr(memory, a[2] + n as u64 * u64::from(ptr), u64::from(bstr));
            }
            if a[4] != 0 {
                let _ = memory.write_bytes_at(a[4], &(count as u32).to_le_bytes());
            }
            S_OK
        }
        // (index, &href)
        "GetRefTypeOfImplType" => {
            let index = a[1] as i32;
            let dual = info.flags & TYPEFLAG_FDUAL != 0;
            let href = match (desc.kind(info), index) {
                (typelib::TKIND_DISPATCH, -1) if dual => Some(0xFFFF_FFFE),
                (typelib::TKIND_DISPATCH, 0) => Some(info.impls.first().filter(|_| dual).map_or(IDISPATCH_HREF, |&(h, _)| h)),
                (_, index) if index >= 0 => info.impls.get(index as usize).map(|&(href, _)| href),
                _ => None,
            };
            let Some(href) = href else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let _ = memory.write_bytes_at(a[2], &href.to_le_bytes());
            S_OK
        }
        "GetImplTypeFlags" => {
            let index = a[1] as usize;
            let flags = if info.kind == typelib::TKIND_COCLASS { info.impls.get(index).map(|&(_, f)| f) } else { (index == 0).then_some(0) };
            let Some(flags) = flags else { return Some(TYPE_E_ELEMENTNOTFOUND) };
            let _ = memory.write_bytes_at(a[2], &flags.to_le_bytes());
            S_OK
        }
        // (names, count, &memids)
        "GetIDsOfNames" => get_ids_of_names(ctx, memory, desc, a[1], a[2] as u32, a[3]),
        "Invoke" => invoke(ctx, memory, desc, a[1], a[2] as i32, a[3] as u32, a[4], a[5], a[6], a[7]),
        // (memid, &name, &doc, &help context, &help file)
        "GetDocumentation" => {
            let memid = a[1] as i32;
            let (name, doc, help) = if memid == MEMBERID_NIL {
                (info.name.clone(), info.doc.clone(), info.help_context)
            } else if let Some(func) = searched(ctx, desc).into_iter().filter_map(|m| func_of(ctx, m)).map(|(_, f)| f).find(|f| f.memid == memid) {
                (func.name, func.doc, func.help_context)
            } else if let Some(var) = info.vars.iter().find(|v| v.memid == memid) {
                (var.name.clone(), var.doc.clone(), 0)
            } else {
                return Some(TYPE_E_ELEMENTNOTFOUND);
            };
            for (at, text) in [(a[2], Some(name)), (a[3], doc), (a[5], lib.help_file.clone())] {
                if at != 0 {
                    let bstr = text.map_or(0, |t| alloc_bstr(ctx, memory, &t));
                    write_ptr(memory, at, u64::from(bstr));
                }
            }
            if a[4] != 0 {
                let _ = memory.write_bytes_at(a[4], &help.to_le_bytes());
            }
            S_OK
        }
        // (href, &typeinfo)
        "GetRefTypeInfo" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let href = a[1] as u32;
            let target = if href == 0xFFFF_FFFE && info.flags & TYPEFLAG_FDUAL != 0 {
                Some(Desc { view: if desc.view == View::Stored { View::Interface } else { View::Stored }, ..desc })
            } else {
                resolve(ctx, desc.lib, href)
            };
            let Some(target) = target else {
                write_ptr(memory, a[2], 0);
                // A type another library has whose library is not
                // registered (or is gone): Windows' TYPE_E_CANTLOADLIBRARY,
                // whether or not the file is still there (#624).
                let import = href & 3 != 0 && lib.import_libs.iter().any(|(offset, _)| *offset == href & !2);
                return Some(if import { typelib::TYPE_E_CANTLOADLIBRARY } else { TYPE_E_ELEMENTNOTFOUND });
            };
            let object = new_object(ctx, memory, target);
            out(memory, a[2], object)
        }
        // (&lib, &index)
        "GetContainingTypeLib" => {
            if a[1] != 0 {
                let object = typelib::new_object(ctx, memory, desc.lib);
                write_ptr(memory, a[1], u64::from(object));
            }
            if a[2] != 0 {
                let _ = memory.write_bytes_at(a[2], &desc.index.to_le_bytes());
            }
            S_OK
        }
        // (&comp): its members bound by name (`typecomp`).
        "GetTypeComp" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            // CreateDispTypeInfo's descriptions, the coclass and its
            // interface, have none (#624: E_NOTIMPL on Windows).
            if is_disp_library(ctx, desc.lib) {
                write_ptr(memory, a[1], 0);
                return Some(E_NOTIMPL);
            }
            let comp = super::typecomp::new_object(ctx, memory, Some(desc), desc.lib);
            out(memory, a[1], comp)
        }
        // (outer, riid, &object): a coclass's object, as CoCreateInstance
        // makes it (in-process or local; no aggregation), as Windows and
        // Wine do.
        "CreateInstance" => {
            if a[3] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[3], 0);
            if a[1] != 0 {
                return Some(CLASS_E_NOAGGREGATION);
            }
            if desc.kind(info) != typelib::TKIND_COCLASS {
                return Some(E_INVALIDARG);
            }
            let Some(guid) = info.guid else { return Some(E_INVALIDARG) };
            create_instance(ctx, memory, &guid, a[2], a[3])
        }
        "GetDllEntry" | "AddressOfMember" | "GetMops" => {
            let at = match method {
                "AddressOfMember" => a[3],
                "GetMops" => a[2],
                _ => 0,
            };
            if at != 0 {
                write_ptr(memory, at, 0);
            }
            E_NOTIMPL
        }
        _ => E_NOTIMPL,
    })
}

/// CoCreateInstance(clsid, NULL, CLSCTX_INPROC_SERVER |
/// CLSCTX_LOCAL_SERVER, riid, out), called as a program calls it (the
/// class, the IID and the result in blocks of OTW's own).
fn create_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], riid: u64, out: u64) -> u64 {
    let iid = memory.read_bytes_at(riid, 16).unwrap_or_else(|| vec![0; 16]);
    let block = super::alloc(ctx, 48);
    if block == 0 {
        return E_OUTOFMEMORY;
    }
    let _ = memory.write_bytes(block, clsid);
    let _ = memory.write_bytes(block + 16, &iid);
    let _ = memory.write_bytes(block + 32, &[0; 8]);
    let name = crate::kernel::pe::ImportName::ByName("CoCreateInstance".into());
    let result = crate::win32::dispatch_with_memory(ctx, memory, "ole32.dll", &name, &[block, 0, 5, block + 16, block + 32], 0).map_or(E_NOTIMPL, |o| u64::from(o.value));
    let object = read_ptr(memory, u64::from(block + 32));
    write_ptr(memory, out, object);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// DISP_E_OVERFLOW.
const DISP_E_OVERFLOW: u64 = 0x8002_000A;

/// `DispGetParam(&params, position, vt, &result, &argerr)`: the argument
/// for parameter `position` (a named one whose DISPID it is first, else
/// the positional one there, the last VARIANT the first), turned into
/// `vt` as VariantChangeType turns it, into a new VARIANT. As Windows
/// does (#624, oleaut624.c's `getparam` lines): DISP_E_PARAMNOTFOUND
/// with argerr untouched for a position no argument has;
/// DISP_E_TYPEMISMATCH (VT_VARIANT asked for, or no such conversion) and
/// DISP_E_OVERFLOW (out of the type's range) with argerr the argument's
/// place in rgvarg. Event sinks implementing a dispinterface's Invoke
/// read their arguments with it.
fn disp_get_param(ctx: &ApiContext, memory: &mut dyn GuestMemory, params: u64, position: u32, to: u16, result: u64, argerr: u64) -> u64 {
    if params == 0 || result == 0 {
        return E_INVALIDARG;
    }
    let ptr = memory.ptr_size();
    let p = u64::from(ptr);
    let rgvarg = read_ptr(memory, params);
    let named_ids = read_ptr(memory, params + p);
    let count = read_u32_at(memory, params + 2 * p) as usize;
    let named = read_u32_at(memory, params + 2 * p + 4) as usize;
    if named > count || count > 64 {
        return E_INVALIDARG;
    }
    let by_name = (0..named).find(|&k| read_u32_at(memory, named_ids + 4 * k as u64) == position);
    let index = match by_name {
        Some(k) => k,
        None if (position as usize) < count - named => count - 1 - position as usize,
        None => return DISP_E_PARAMNOTFOUND,
    };
    let fail = |memory: &mut dyn GuestMemory, code: u64| {
        if argerr != 0 {
            let _ = memory.write_bytes_at(argerr, &(index as u32).to_le_bytes());
        }
        code
    };
    let size = variant_size(ptr);
    let bytes = memory.read_bytes_at(rgvarg + index as u64 * u64::from(size), 16).unwrap_or_else(|| vec![0; 16]);
    let mut from = u16::from_le_bytes([bytes[0], bytes[1]]);
    let mut data = bytes[8..16].to_vec();
    if from & vt::BYREF != 0 && from & !vt::BYREF != vt::VARIANT {
        let mask = if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF };
        let reference = u64::from_le_bytes(data[..8].try_into().unwrap()) & mask;
        data = memory.read_bytes_at(reference, 8).unwrap_or_else(|| vec![0; 8]);
        from &= !vt::BYREF;
    }
    if to == vt::VARIANT {
        return fail(memory, DISP_E_TYPEMISMATCH);
    }
    let mut made = Vec::new();
    let Some(mut value) = coerce(ctx, memory, from, &data, to, &mut made) else { return fail(memory, DISP_E_TYPEMISMATCH) };
    let whole = i64::from_le_bytes(value);
    let range = match to {
        vt::I1 => Some((i64::from(i8::MIN), i64::from(i8::MAX))),
        vt::UI1 => Some((0, i64::from(u8::MAX))),
        vt::I2 => Some((i64::from(i16::MIN), i64::from(i16::MAX))),
        vt::UI2 => Some((0, i64::from(u16::MAX))),
        vt::I4 | vt::INT => Some((i64::from(i32::MIN), i64::from(i32::MAX))),
        vt::UI4 | vt::UINT => Some((0, i64::from(u32::MAX))),
        _ => None,
    };
    if from != to && range.is_some_and(|(low, high)| whole < low || whole > high) {
        return fail(memory, DISP_E_OVERFLOW);
    }
    let width = match to {
        vt::I1 | vt::UI1 => 1,
        vt::I2 | vt::UI2 | vt::BOOL => 2,
        vt::I4 | vt::INT | vt::UI4 | vt::UINT | vt::R4 => 4,
        _ => 8,
    };
    value[width..].fill(0);
    if from == vt::BSTR && to == vt::BSTR {
        // The caller's own copy.
        let mask = if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF };
        let text = read_bstr(memory, u64::from_le_bytes(value) & mask);
        value = u64::from(alloc_bstr(ctx, memory, &text)).to_le_bytes();
    }
    let mut variant = vec![0u8; size as usize];
    variant[..2].copy_from_slice(&to.to_le_bytes());
    variant[8..16].copy_from_slice(&value);
    let _ = memory.write_bytes_at(result, &variant);
    S_OK
}

/// A new block's address written out: S_OK, or E_OUTOFMEMORY.
fn out(memory: &mut dyn GuestMemory, at: u64, value: u32) -> u64 {
    if at == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, at, u64::from(value));
    if value == 0 { E_OUTOFMEMORY } else { S_OK }
}

/// GetNames: a function's name and its parameters' (as the view shows
/// them; a property put's value has none), or a variable's name.
fn names_of(ctx: &ApiContext, desc: Desc, info: &TypeInfo, memid: i32, ptr: u32) -> Option<Vec<String>> {
    for member in searched(ctx, desc) {
        let Some((func, _)) = shown(ctx, desc, member, ptr) else { continue };
        if func.memid == memid {
            let mut names = vec![func.name.clone()];
            names.extend(func.params.iter().map_while(|p| p.name.clone()));
            return Some(names);
        }
    }
    info.vars.iter().find(|v| v.memid == memid).map(|v| vec![v.name.clone()])
}

/// GetIDsOfNames: the first name a member's (case ignored), the rest its
/// parameters' places. DISP_E_UNKNOWNNAME, with MEMBERID_NIL for each
/// name not found.
fn get_ids_of_names(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Desc, names: u64, count: u32, ids: u64) -> u64 {
    if names == 0 || ids == 0 || count == 0 {
        return E_INVALIDARG;
    }
    let ptr = memory.ptr_size();
    let wanted: Vec<String> = (0..count.min(256)).map(|n| {
        let va = read_ptr(memory, names + u64::from(n * ptr));
        wide_at(memory, va)
    }).collect();
    let mut result = vec![MEMBERID_NIL; wanted.len()];
    let found = searched(ctx, desc).into_iter().filter_map(|m| shown(ctx, desc, m, ptr)).map(|(f, _)| f).find(|f| f.name.eq_ignore_ascii_case(&wanted[0]));
    let mut code = S_OK;
    match found {
        Some(func) => {
            result[0] = func.memid;
            for (n, name) in wanted.iter().enumerate().skip(1) {
                match func.params.iter().position(|p| p.name.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(name))) {
                    Some(place) => result[n] = place as i32,
                    None => code = DISP_E_UNKNOWNNAME,
                }
            }
        }
        None => {
            let var = desc.get(ctx).and_then(|(lib, index)| lib.types[index].vars.iter().find(|v| v.name.eq_ignore_ascii_case(&wanted[0])).map(|v| v.memid));
            match var {
                Some(memid) if wanted.len() == 1 => result[0] = memid,
                Some(memid) => {
                    result[0] = memid;
                    code = DISP_E_UNKNOWNNAME;
                }
                None => code = DISP_E_UNKNOWNNAME,
            }
        }
    }
    for (n, id) in result.iter().enumerate() {
        let _ = memory.write_bytes_at(ids + 4 * n as u64, &id.to_le_bytes());
    }
    code
}

// ── Invoke ───────────────────────────────────────────────────────────

/// A type as a call passes it: what a user-defined type stands for (an
/// enum: a 4-byte integer; an interface: its pointer).
fn plain(ctx: &ApiContext, lib: u32, desc: &TypeDesc, depth: u32) -> TypeDesc {
    match desc {
        TypeDesc::UserDefined(href) if depth < 16 => {
            let Some(target) = resolve(ctx, lib, *href) else { return TypeDesc::Base(vt::I4) };
            let Some((library, index)) = target.get(ctx) else { return TypeDesc::Base(vt::I4) };
            let info = &library.types[index];
            match info.kind {
                typelib::TKIND_ENUM => TypeDesc::Base(vt::I4),
                typelib::TKIND_ALIAS => info.alias.as_ref().map_or(TypeDesc::Base(vt::I4), |alias| plain(ctx, target.lib, alias, depth + 1)),
                typelib::TKIND_DISPATCH => TypeDesc::Base(vt::DISPATCH),
                typelib::TKIND_INTERFACE | typelib::TKIND_COCLASS => TypeDesc::Base(vt::UNKNOWN),
                _ => TypeDesc::Base(vt::USERDEFINED),
            }
        }
        // A pointer to an interface: the interface pointer itself.
        TypeDesc::Ptr(inner) => match plain(ctx, lib, inner, depth + 1) {
            TypeDesc::Base(vt::DISPATCH | vt::UNKNOWN) if matches!(**inner, TypeDesc::UserDefined(_)) => plain(ctx, lib, inner, depth + 1),
            inner => TypeDesc::Ptr(Box::new(inner)),
        },
        other => other.clone(),
    }
}

/// How many bytes a value of `vt` has in a VARIANT.
fn value_size(kind: u16, ptr: u32) -> usize {
    match kind {
        vt::I1 | vt::UI1 => 1,
        vt::I2 | vt::UI2 | vt::BOOL => 2,
        vt::I8 | vt::UI8 | vt::R8 | vt::CY | vt::DATE => 8,
        vt::BSTR | vt::DISPATCH | vt::UNKNOWN => ptr as usize,
        _ => 4,
    }
}

fn is_integer(kind: u16) -> bool {
    matches!(kind, vt::I1 | vt::UI1 | vt::I2 | vt::UI2 | vt::I4 | vt::UI4 | vt::INT | vt::UINT | vt::I8 | vt::UI8 | vt::BOOL | vt::ERROR | vt::HRESULT)
}

/// The value of `bytes` (a VARIANT's data) of type `kind`, as an integer
/// (sign-extended) or a double.
fn read_number(bytes: &[u8], kind: u16) -> Option<f64> {
    let at = |n: usize| -> Option<i64> {
        let mut wide = [0u8; 8];
        wide[..n].copy_from_slice(bytes.get(..n)?);
        Some(i64::from_le_bytes(wide))
    };
    Some(match kind {
        vt::I1 => at(1)? as i8 as f64,
        vt::UI1 => at(1)? as f64,
        vt::I2 | vt::BOOL => at(2)? as i16 as f64,
        vt::UI2 => at(2)? as f64,
        vt::I4 | vt::INT | vt::ERROR | vt::HRESULT => at(4)? as i32 as f64,
        vt::UI4 | vt::UINT => at(4)? as u32 as f64,
        vt::I8 => at(8)? as f64,
        vt::UI8 => at(8)? as u64 as f64,
        vt::R4 => f32::from_bits(at(4)? as u32) as f64,
        vt::R8 | vt::DATE => f64::from_bits(at(8)? as u64),
        _ => return None,
    })
}

/// A VARIANT's value turned into type `to` (VariantChangeType's numeric
/// rules: VARIANT_TRUE is -1, a double rounds to the nearest even); the
/// 8 bytes a VARIANT keeps it in. None: no such conversion.
pub fn coerce(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u16, data: &[u8], to: u16, made: &mut Vec<u64>) -> Option<[u8; 8]> {
    let mut out = [0u8; 8];
    if from == to {
        out.copy_from_slice(&data[..8]);
        return Some(out);
    }
    if matches!(to, vt::DISPATCH | vt::UNKNOWN) {
        return matches!(from, vt::DISPATCH | vt::UNKNOWN | vt::EMPTY).then(|| {
            out.copy_from_slice(&data[..8]);
            out
        });
    }
    let number = if from == vt::BSTR {
        let bstr = u64::from_le_bytes(data[..8].try_into().ok()?);
        let mask = if memory.ptr_size() == 8 { u64::MAX } else { 0xFFFF_FFFF };
        let text = read_bstr(memory, bstr & mask);
        let text = text.trim();
        if to == vt::BOOL && (text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false")) {
            Some(if text.eq_ignore_ascii_case("true") { -1.0 } else { 0.0 })
        } else {
            text.parse::<f64>().ok()
        }
    } else if from == vt::EMPTY {
        Some(0.0)
    } else {
        read_number(data, from)
    };
    if to == vt::BSTR {
        let text = if from == vt::BOOL {
            (if number? != 0.0 { "True" } else { "False" }).to_string()
        } else if is_integer(from) {
            format!("{}", number? as i64)
        } else {
            format!("{}", number?)
        };
        let bstr = alloc_bstr(ctx, memory, &text);
        made.push(u64::from(bstr));
        out[..4].copy_from_slice(&bstr.to_le_bytes());
        return Some(out);
    }
    let number = number?;
    // To the nearest, a half to the even one.
    let floor = number.floor();
    let rounded = match number - floor {
        d if d > 0.5 => floor + 1.0,
        d if d < 0.5 => floor,
        _ if floor as i64 % 2 == 0 => floor,
        _ => floor + 1.0,
    } as i64;
    match to {
        vt::BOOL => out[..2].copy_from_slice(&(if number != 0.0 { -1i16 } else { 0 }).to_le_bytes()),
        vt::R4 => out[..4].copy_from_slice(&(number as f32).to_bits().to_le_bytes()),
        vt::R8 | vt::DATE => out.copy_from_slice(&number.to_bits().to_le_bytes()),
        kind if is_integer(kind) => out.copy_from_slice(&rounded.to_le_bytes()),
        _ => return None,
    }
    Some(out)
}

/// A call's arguments as the guest's calling convention lays them out:
/// 64-bit, one per argument (a VARIANT by value: a pointer to a copy);
/// 32-bit stdcall, 4-byte stack slots (8-byte values and VARIANTs over
/// several).
struct Args {
    x64: bool,
    slots: Vec<u64>,
    /// Which slots are `float`s or `double`s (64-bit: they go in vector
    /// registers, XMM0-XMM3 by position; 32-bit: on the stack as any
    /// value, so none is marked).
    floats: Vec<bool>,
}

impl Args {
    fn push(&mut self, value: u64, size: usize) {
        if self.x64 || size <= 4 {
            self.slots.push(if self.x64 { value } else { value & 0xFFFF_FFFF });
        } else {
            self.slots.push(value & 0xFFFF_FFFF);
            self.slots.push(value >> 32);
        }
        self.floats.resize(self.slots.len(), false);
    }

    /// A `float` or `double` by value: 64-bit, marked for its register.
    fn push_float(&mut self, bits: u64, size: usize) {
        self.push(bits, size);
        if self.x64 {
            if let Some(last) = self.floats.last_mut() {
                *last = true;
            }
        }
    }
}

/// `ITypeInfo::Invoke(instance, memid, flags, params, &result, &excepinfo,
/// &argerr)`.
#[allow(clippy::too_many_arguments)]
pub fn invoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Desc, instance: u64, memid: i32, flags: u32, params: u64, result: u64, excepinfo: u64, argerr: u64) -> u64 {
    let ptr = memory.ptr_size();
    let trace = std::env::var_os("OTW_TRACE_COM").is_some();
    if instance == 0 || params == 0 {
        return E_INVALIDARG;
    }
    // The function: its DISPID, of a kind the flags allow.
    let wanted = flags & 0xF;
    let found = searched(ctx, desc).into_iter().find_map(|member| {
        let (lib, func) = func_of(ctx, member)?;
        (func.memid == memid && func.invoke & wanted != 0 && func.flags & FUNCFLAG_FRESTRICTED == 0).then_some((member, lib, func))
    });
    let Some((member, lib, func)) = found else {
        if trace {
            eprintln!("[com] ITypeInfo::Invoke {memid:#x} flags {flags:#x}: no such member");
        }
        return DISP_E_MEMBERNOTFOUND;
    };
    if func.kind == typelib::FUNC_DISPATCH {
        // A pure dispinterface's member has no vtable slot. Windows does
        // not call the object's own IDispatch for it: the member is not
        // found, and the object is not asked anything (#624; measured,
        // scripts/windows-oracle/oleaut624.c's `event` lines). An event
        // sink implements its Invoke itself.
        if trace {
            eprintln!("[com] ITypeInfo::Invoke {memid:#x}: a pure dispinterface's member");
        }
        return DISP_E_MEMBERNOTFOUND;
    }
    // DISPPARAMS: the VARIANTs (named ones first, then the positional
    // ones last to first), the named ones' DISPIDs, how many of each.
    let p = u64::from(ptr);
    let rgvarg = read_ptr(memory, params);
    let named_ids = read_ptr(memory, params + p);
    let count = read_u32_at(memory, params + 2 * p) as usize;
    let named = read_u32_at(memory, params + 2 * p + 4) as usize;
    if named > count || count > 64 {
        return E_INVALIDARG;
    }
    let size = u64::from(variant_size(ptr));
    let retval = func.params.last().is_some_and(|last| last.flags & typelib::PARAMFLAG_FRETVAL != 0);
    let inputs = func.params.len() - usize::from(retval);
    let positional = count - named;
    // More arguments than parameters, or fewer than those that are not
    // optional, before any named one is looked at (#624: Windows'
    // DispInvoke gives DISP_E_BADPARAMCOUNT for a lone named argument
    // no parameter has when two are wanted, DISP_E_PARAMNOTFOUND for it
    // beside a second one).
    let required = func.params.iter().take(inputs).filter(|p| p.flags & typelib::PARAMFLAG_FOPT == 0 && p.default.is_none()).count();
    if count > inputs || count < required {
        return DISP_E_BADPARAMCOUNT;
    }
    // Which VARIANT each parameter takes.
    let mut source: Vec<Option<u64>> = vec![None; inputs];
    for (j, slot) in source.iter_mut().enumerate().take(positional) {
        *slot = Some(rgvarg + (count - 1 - j) as u64 * size);
    }
    for k in 0..named {
        let id = read_u32_at(memory, named_ids + 4 * k as u64) as i32;
        let place = if id == DISPID_PROPERTYPUT { inputs.checked_sub(1) } else { usize::try_from(id).ok().filter(|&n| n < inputs) };
        let Some(place) = place else { return DISP_E_PARAMNOTFOUND };
        source[place] = Some(rgvarg + k as u64 * size);
    }
    let mut args = Args { x64: ptr == 8, slots: vec![instance], floats: vec![false] };
    let mut temps: Vec<u32> = Vec::new();
    let mut made: Vec<u64> = Vec::new();
    let finish = |ctx: &ApiContext, temps: &[u32], made: &[u64]| {
        for &bstr in made {
            free_bstr(ctx, bstr);
        }
        for &temp in temps {
            ctx.shared.borrow_mut().heap.free(temp);
        }
    };
    let arg_error = |memory: &mut dyn GuestMemory, j: usize| {
        if argerr != 0 {
            let _ = memory.write_bytes_at(argerr, &((count.saturating_sub(1 + j)) as u32).to_le_bytes());
        }
    };
    // A zeroed VARIANT-sized place holding `bytes`, freed after the call.
    fn temp(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Vec<u32>, bytes: &[u8]) -> u64 {
        let size = variant_size(memory.ptr_size());
        let va = super::alloc(ctx, size);
        let _ = memory.write_bytes(va, &vec![0u8; size as usize]);
        let _ = memory.write_bytes(va, &bytes[..bytes.len().min(size as usize)]);
        temps.push(va);
        u64::from(va)
    }
    for (j, param) in func.params.iter().take(inputs).enumerate() {
        let kind = plain(ctx, member.lib, &param.desc, 0);
        let variant = source[j];
        // A missing argument: an optional VARIANT's "not there", or the
        // parameter's default.
        let (from, data, at) = match variant {
            Some(at) => {
                let bytes = memory.read_bytes_at(at, size as usize).unwrap_or_default();
                (u16::from_le_bytes([bytes[0], bytes[1]]), bytes[8..16].to_vec(), Some(at))
            }
            None => match (&param.default, &kind) {
                (Some(Value::Int(kind, value)), _) => (*kind, value.to_le_bytes().to_vec(), None),
                (Some(Value::Text(text)), _) => {
                    let bstr = alloc_bstr(ctx, memory, text);
                    made.push(u64::from(bstr));
                    (vt::BSTR, u64::from(bstr).to_le_bytes().to_vec(), None)
                }
                (None, TypeDesc::Base(vt::VARIANT)) if param.flags & typelib::PARAMFLAG_FOPT != 0 => (vt::ERROR, (DISP_E_PARAMNOTFOUND as u32 as u64).to_le_bytes().to_vec(), None),
                _ => {
                    finish(ctx, &temps, &made);
                    return DISP_E_PARAMNOTFOUND;
                }
            },
        };
        let byref = from & vt::BYREF != 0;
        let pointed = from & !vt::BYREF;
        let reference = u64::from_le_bytes(data[..8].try_into().unwrap()) & if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF };
        match &kind {
            TypeDesc::Base(vt::VARIANT) => {
                // By value: 32-bit, the 16 bytes on the stack; 64-bit, a
                // pointer to a copy.
                let bytes = match at {
                    Some(_) if byref && pointed == vt::VARIANT => memory.read_bytes_at(reference, size as usize).unwrap_or_default(),
                    Some(at) => memory.read_bytes_at(at, size as usize).unwrap_or_default(),
                    None => {
                        let mut v = vec![0u8; size as usize];
                        v[..2].copy_from_slice(&from.to_le_bytes());
                        v[8..16].copy_from_slice(&data[..8]);
                        v
                    }
                };
                if args.x64 {
                    let copy = temp(ctx, memory, &mut temps, &bytes);
                    args.slots.push(copy);
                } else {
                    for chunk in bytes[..16].chunks_exact(4) {
                        args.slots.push(u64::from(u32::from_le_bytes(chunk.try_into().unwrap())));
                    }
                }
            }
            TypeDesc::Ptr(inner) => {
                let inner_vt = inner.vt();
                if byref && (pointed == inner_vt || inner_vt == vt::VARIANT && pointed == vt::VARIANT) {
                    args.push(reference, ptr as usize);
                } else if inner_vt == vt::VARIANT {
                    // A VARIANT* given a VARIANT: its address.
                    match at {
                        Some(at) => args.push(at, ptr as usize),
                        None => {
                            let mut v = vec![0u8; size as usize];
                            v[..2].copy_from_slice(&from.to_le_bytes());
                            v[8..16].copy_from_slice(&data[..8]);
                            let copy = temp(ctx, memory, &mut temps, &v);
                            args.push(copy, ptr as usize);
                        }
                    }
                } else {
                    let value = if byref {
                        memory.read_bytes_at(reference, 8).unwrap_or_default()
                    } else {
                        data.clone()
                    };
                    let Some(value) = coerce(ctx, memory, pointed, &value, inner_vt, &mut made) else {
                        arg_error(memory, j);
                        finish(ctx, &temps, &made);
                        return DISP_E_TYPEMISMATCH;
                    };
                    let copy = temp(ctx, memory, &mut temps, &value);
                    args.push(copy, ptr as usize);
                }
            }
            TypeDesc::Base(target) => {
                let value = if byref { memory.read_bytes_at(reference, 8).unwrap_or_default() } else { data.clone() };
                let Some(value) = coerce(ctx, memory, pointed, &value, *target, &mut made) else {
                    arg_error(memory, j);
                    finish(ctx, &temps, &made);
                    return DISP_E_TYPEMISMATCH;
                };
                let n = value_size(*target, ptr);
                let float = matches!(*target, vt::R4 | vt::R8 | vt::DATE);
                let mut wide = [0u8; 8];
                wide[..n].copy_from_slice(&value[..n]);
                // Narrow integers go sign-extended to a whole slot.
                let raw = u64::from_le_bytes(wide);
                let raw = match *target {
                    vt::I1 => raw as u8 as i8 as i64 as u64,
                    vt::I2 | vt::BOOL => raw as u16 as i16 as i64 as u64,
                    vt::I4 | vt::INT | vt::ERROR | vt::HRESULT if args.x64 => raw as u32 as i32 as i64 as u64,
                    _ => raw,
                };
                if float {
                    args.push_float(raw, n);
                } else {
                    args.push(raw, n);
                }
            }
            _ => {
                arg_error(memory, j);
                finish(ctx, &temps, &made);
                return DISP_E_BADVARTYPE;
            }
        }
    }
    // A function that returns a `float` or `double` itself (not through
    // an HRESULT's [retval]): 64-bit, in XMM0; 32-bit, in x87 ST0, which
    // `call_guest_float` gives back as a double (#623).
    let ret = plain(ctx, member.lib, &func.ret, 0);
    let float_ret = matches!(ret.vt(), vt::R4 | vt::R8 | vt::DATE);
    // The [retval] parameter: a place for the result.
    let ret_kind = retval.then(|| match plain(ctx, member.lib, &func.params[inputs].desc, 0) {
        TypeDesc::Ptr(inner) => *inner,
        other => other,
    });
    let ret_slot = ret_kind.as_ref().map(|_| temp(ctx, memory, &mut temps, &[]));
    if let Some(slot) = ret_slot {
        args.push(slot, ptr as usize);
    }
    // The function: the object's vtable at its slot.
    let offset = u64::from(func.vtable) * p / u64::from(lib.ptr_size());
    let vtable = read_ptr(memory, instance);
    let function = read_ptr(memory, vtable + offset);
    if trace {
        eprintln!("[com] ITypeInfo::Invoke {} ({memid:#x}, flags {flags:#x}) -> vtable+{offset:#x} = {function:#x} ({} args)", func.name, args.slots.len());
    }
    let returned = if float_ret || args.floats.contains(&true) {
        memory.call_guest_float(function, &args.slots, &args.floats)
    } else {
        memory.call_guest_at(function, &args.slots).map(|value| (value, 0))
    };
    let Some((returned, vector)) = returned else {
        finish(ctx, &temps, &made);
        return E_NOTIMPL;
    };
    let returned = match ret.vt() {
        // ST0's double, as the `float` FSTP DWORD would have stored.
        vt::R4 if !args.x64 => u64::from((f64::from_bits(vector) as f32).to_bits()),
        _ if float_ret => vector,
        _ => returned,
    };
    let mut code = S_OK;
    if ret.vt() == vt::HRESULT {
        let hr = returned as u32;
        if hr & 0x8000_0000 != 0 {
            if excepinfo != 0 {
                // EXCEPINFO: all zero but its scode (the last field).
                let size = if ptr == 8 { 64 } else { 32 };
                let _ = memory.write_bytes_at(excepinfo, &vec![0u8; size]);
                let _ = memory.write_bytes_at(excepinfo + size as u64 - if ptr == 8 { 8 } else { 4 }, &hr.to_le_bytes());
            }
            code = DISP_E_EXCEPTION;
        }
    }
    // The result VARIANT: the [retval]'s value, else what a function that
    // returns something other than an HRESULT returned.
    let value: Option<(u16, Vec<u8>)> = match (&ret_kind, ret_slot) {
        (Some(TypeDesc::Base(vt::VARIANT)), Some(slot)) => {
            let bytes = memory.read_bytes_at(slot, size as usize).unwrap_or_default();
            Some((u16::from_le_bytes([bytes[0], bytes[1]]), bytes))
        }
        (Some(TypeDesc::Base(kind)), Some(slot)) => Some((*kind, memory.read_bytes_at(slot, 8).unwrap_or_default())),
        (Some(TypeDesc::Ptr(_)), Some(slot)) => Some((vt::BYREF | vt::VOID, memory.read_bytes_at(slot, 8).unwrap_or_default())),
        (None, _) if !matches!(ret.vt(), vt::HRESULT | vt::VOID) => Some((ret.vt(), returned.to_le_bytes().to_vec())),
        _ => None,
    };
    if let Some((kind, bytes)) = value.filter(|_| code == S_OK) {
        if result != 0 {
            let mut variant = vec![0u8; size as usize];
            if kind & 0xFFF == vt::VARIANT || bytes.len() == size as usize {
                variant.copy_from_slice(&bytes[..size as usize]);
            } else {
                variant[..2].copy_from_slice(&kind.to_le_bytes());
                let n = value_size(kind, ptr).min(8);
                variant[8..8 + n].copy_from_slice(&bytes[..n]);
            }
            let _ = memory.write_bytes_at(result, &variant);
        } else if kind == vt::BSTR {
            made.push(u64::from_le_bytes(bytes[..8].try_into().unwrap()) & if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF });
        }
    }
    if trace {
        eprintln!("[com] ITypeInfo::Invoke {} returned {returned:#x}: {code:#x}", func.name);
    }
    finish(ctx, &temps, &made);
    code
}

// ── CreateStdDispatch ────────────────────────────────────────────────

/// The standard dispatch object: vtable, references, the object it calls
/// (pvThis), its description (an ITypeInfo it holds), the controlling
/// IUnknown.
fn std_fields(memory: &dyn GuestMemory) -> (u32, u32, u32, u32) {
    let p = memory.ptr_size();
    (p, 2 * p, 3 * p, 4 * p)
}

fn create_std_dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, this: u64, typeinfo: u64, out_at: u64) -> u64 {
    if out_at == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out_at, 0);
    if this == 0 || typeinfo == 0 {
        return E_INVALIDARG;
    }
    let (refs, target, info, controlling) = std_fields(memory);
    let object = super::alloc(ctx, controlling + memory.ptr_size());
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    crate::win32::set_vtable(ctx, memory, object, STD_DISPATCH_METHODS);
    let o = u64::from(object);
    let _ = memory.write_u32(object + refs, 1);
    write_ptr(memory, o + u64::from(target), this);
    write_ptr(memory, o + u64::from(info), typeinfo);
    write_ptr(memory, o + u64::from(controlling), outer);
    add_ref(ctx, memory, typeinfo);
    write_ptr(memory, out_at, o);
    S_OK
}

fn std_dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let this = a[0];
    let (refs, target, info, controlling) = std_fields(memory);
    let field = |memory: &mut dyn GuestMemory, at: u32| read_ptr(memory, this + u64::from(at));
    match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return 0x8000_4003;
            }
            let iid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
            if iid == IID_IUNKNOWN || iid == IID_IDISPATCH {
                std_dispatch(ctx, memory, "AddRef", &[this]);
                write_ptr(memory, a[2], this);
                return S_OK;
            }
            let outer = field(memory, controlling);
            if outer != 0 {
                return call_method(memory, outer, 0, &[a[1], a[2]]).unwrap_or(E_NOINTERFACE);
            }
            write_ptr(memory, a[2], 0);
            E_NOINTERFACE
        }
        "AddRef" => {
            let n = read_u32_at(memory, this + u64::from(refs)) + 1;
            let _ = memory.write_bytes_at(this + u64::from(refs), &n.to_le_bytes());
            u64::from(n)
        }
        "Release" => {
            let n = read_u32_at(memory, this + u64::from(refs)).saturating_sub(1);
            let _ = memory.write_bytes_at(this + u64::from(refs), &n.to_le_bytes());
            if n == 0 {
                let typeinfo = field(memory, info);
                release(ctx, memory, typeinfo);
                ctx.shared.borrow_mut().heap.free(this as u32);
            }
            u64::from(n)
        }
        "GetTypeInfoCount" => {
            if a[1] != 0 {
                let _ = memory.write_bytes_at(a[1], &1u32.to_le_bytes());
            }
            S_OK
        }
        // (index, lcid, &typeinfo)
        "GetTypeInfo" => {
            if a[3] == 0 {
                return E_INVALIDARG;
            }
            if a[1] != 0 {
                write_ptr(memory, a[3], 0);
                return 0x8002_000B; // DISP_E_BADINDEX
            }
            let typeinfo = field(memory, info);
            add_ref(ctx, memory, typeinfo);
            write_ptr(memory, a[3], typeinfo);
            S_OK
        }
        // (riid, names, count, lcid, &dispids)
        "GetIDsOfNames" => {
            let typeinfo = field(memory, info);
            match ours(ctx, memory, typeinfo) {
                Some(desc) => get_ids_of_names(ctx, memory, desc, a[2], a[3] as u32, a[5]),
                None => call_method(memory, typeinfo, 10, &[a[2], a[3], a[5]]).unwrap_or(E_NOTIMPL),
            }
        }
        // (dispid, riid, lcid, flags, params, &result, &excepinfo, &argerr)
        "Invoke" => {
            let (typeinfo, object) = (field(memory, info), field(memory, target));
            match ours(ctx, memory, typeinfo) {
                Some(desc) => invoke(ctx, memory, desc, object, a[1] as i32, a[4] as u32, a[5], a[6], a[7], a[8]),
                None => call_method(memory, typeinfo, 11, &[object, a[1], a[4], a[5], a[6], a[7], a[8]]).unwrap_or(E_NOTIMPL),
            }
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{wide, Sparse};
    use super::*;

    /// A function for [`library`]: name, memid, FKCCIC's kind and invoke
    /// kind, vtable offset, return type, parameters (type, name, flags,
    /// default packed as MSFT packs small constants), with defaults.
    struct F(&'static str, i32, u32, u32, i16, i32, Vec<(i32, Option<&'static str>, i32)>, Option<Vec<i32>>);

    /// A small type library laid out as MIDL/WIDL lay one out (VLC's
    /// axvlc.dll's, read with scripts' dump, is the model): a dual
    /// interface IThing (TKIND_DISPATCH, TYPEFLAG_FDUAL, its functions
    /// FUNC_PUREVIRTUAL after IDispatch's seven vtable slots, IDispatch
    /// imported from stdole2 by GUID), an enum ThingMode, a pure
    /// dispinterface DThingEvents, a coclass Thing and an alias.
    pub fn library(syskind: u32) -> Vec<u8> {
        library_importing(syskind, "THINGLIB", 0xA0, IID_IDISPATCH, ole_guid(0x2_0430), 2)
    }

    /// [`library`] named `lib`, its GUIDs from `first` (the library's
    /// `first` repeated, IThing's `first + 1`, DThingEvents' `first + 2`,
    /// Thing's `first + 4`), IThing's base the type `import` of library
    /// `from` at `version` (MSFT's major | minor << 16) where [`library`]'s
    /// is stdole 2.0's IDispatch: a library that imports another, as ADO's
    /// imports stdole and its own.
    pub fn library_importing(syskind: u32, lib: &str, first: u8, import: [u8; 16], from: [u8; 16], version: i32) -> Vec<u8> {
        let ptr: i16 = if syskind == 3 { 8 } else { 4 };
        let vt = |kind: u16| (0x8000_0000u32 | u32::from(kind) << 16 | u32::from(kind)) as i32;
        // Type descriptions: BSTR*, LONG*, ThingMode, ThingMode*, VARIANT*,
        // IThing, IThing* (an interface [retval] as WIDL writes it, VLC's
        // `IVLCAudio** obj`), IThing** (as MIDL writes it).
        let typedescs: [[i16; 4]; 8] =
            [[26, 0, 8, -32760], [26, 0, 3, -32765], [29, 0, 0x64, 0], [26, 0, 16, 0], [26, 0, 12, -32756], [29, 0, 0, 0], [26, 0, 40, 0], [26, 0, 48, 0]];
        let (bstr_ptr, long_ptr, mode, mode_ptr, variant_ptr, thing_ptr, thing_ptr_ptr) = (0, 8, 16, 24, 32, 48, 56);
        let (fin, fout_retval, fopt_default) = (1, 0xA, 0x31);
        let hresult = vt(25);
        let funcs = vec![
            F("Name", 0x6002_0000, 1, 2, 7 * ptr, hresult, vec![(bstr_ptr, Some("name"), fout_retval)], None),
            F("Name", 0x6002_0000, 1, 4, 8 * ptr, hresult, vec![(vt(8), None, fin)], None),
            F("Count", 0x6002_0002, 1, 2, 9 * ptr, hresult, vec![(long_ptr, Some("count"), fout_retval)], None),
            F("Add", 0x6002_0003, 1, 1, 10 * ptr, hresult, vec![(vt(3), Some("a"), fin), (vt(3), Some("b"), fopt_default), (long_ptr, Some("sum"), fout_retval)], Some(vec![-1, 0x8C00_000Au32 as i32, -1])),
            F("Mode", 0x6002_0004, 1, 2, 11 * ptr, hresult, vec![(mode_ptr, Some("mode"), fout_retval)], None),
            F("Put", 0x6002_0005, 1, 1, 12 * ptr, hresult, vec![(vt(12), Some("value"), fin)], None),
            F("Scale", 0x6002_0006, 1, 1, 13 * ptr, hresult, vec![(vt(5), Some("by"), fin), (variant_ptr, Some("result"), fout_retval)], None),
            F("Child", 0x6002_0007, 1, 2, 14 * ptr, hresult, vec![(thing_ptr, Some("child"), fout_retval)], None),
            F("Parent", 0x6002_0008, 1, 2, 15 * ptr, hresult, vec![(thing_ptr_ptr, Some("parent"), fout_retval)], None),
            // double Ratio(float f, long n, double d): no HRESULT, the
            // double returned itself.
            F("Ratio", 0x6002_0009, 1, 1, 16 * ptr, vt(5), vec![(vt(4), Some("f"), fin), (vt(3), Some("n"), fin), (vt(5), Some("d"), fin)], None),
        ];
        let events = vec![F("Changed", 1, 4, 1, 0, vt(24), vec![(vt(3), Some("what"), fin)], None)];
        let mut names: Vec<u8> = Vec::new();
        let mut name = |text: &str| -> i32 {
            let at = names.len() as i32;
            names.extend([0xFF; 8]);
            names.extend((text.len() as i32 | 0x3800).to_le_bytes());
            names.extend(text.as_bytes());
            while names.len() % 4 != 0 {
                names.push(0x57);
            }
            at
        };
        let lib_name = name(lib);
        let mut strings: Vec<u8> = Vec::new();
        let mut string = |text: &str| -> i32 {
            let at = strings.len() as i32;
            strings.extend((text.len() as u16).to_le_bytes());
            strings.extend(text.as_bytes());
            while strings.len() % 4 != 0 {
                strings.push(0x57);
            }
            at
        };
        let thing_doc = string("A thing.");
        let add_doc = string("Adds two numbers.");
        // GUIDs (24 bytes each): the library, IThing, DThingEvents,
        // Thing, IDispatch.
        let mut guids = Vec::new();
        for n in [0u8, 1, 2, 4] {
            guids.extend([first + n; 16]);
            guids.extend([0xFF; 8]);
        }
        let idispatch_guid = guids.len() as i32;
        guids.extend(import);
        guids.extend([0xFF; 8]);
        let stdole_guid = guids.len() as i32;
        guids.extend(from);
        guids.extend([0xFF; 8]);
        // Custom data: a VT_I4 too large to pack.
        let mut custom = Vec::new();
        custom.extend(3u16.to_le_bytes());
        custom.extend(0x1234_5678u32.to_le_bytes());
        custom.extend([0x57, 0x57]);
        // The members' blocks, after the segments.
        let member_block = |records: Vec<Vec<u8>>, memids: Vec<i32>, names: Vec<i32>| -> Vec<u8> {
            let length: usize = records.iter().map(Vec::len).sum();
            let mut block = (length as i32).to_le_bytes().to_vec();
            let mut offsets = Vec::new();
            for record in &records {
                offsets.push((block.len() - 4) as i32);
                block.extend(record);
            }
            for list in [memids, names, offsets] {
                for value in list {
                    block.extend(value.to_le_bytes());
                }
            }
            block
        };
        let func_records = |funcs: &[F], name: &mut dyn FnMut(&str) -> i32, doc: Option<(usize, i32)>| -> (Vec<Vec<u8>>, Vec<i32>, Vec<i32>) {
            let mut records = Vec::new();
            let (mut memids, mut names) = (Vec::new(), Vec::new());
            for (n, F(fname, memid, kind, invoke, vtable, ret, params, defaults)) in funcs.iter().enumerate() {
                let mut record = vec![0u8; 24];
                record[4..8].copy_from_slice(&ret.to_le_bytes());
                record[12..14].copy_from_slice(&vtable.to_le_bytes());
                let fkccic = kind | invoke << 3 | 4 << 8 | if defaults.is_some() { 0x1000 } else { 0 };
                record[16..20].copy_from_slice(&fkccic.to_le_bytes());
                record[20..22].copy_from_slice(&(params.len() as i16).to_le_bytes());
                let optional = params.iter().filter(|p| p.2 & 0x10 != 0).count() as i16;
                record[22..24].copy_from_slice(&optional.to_le_bytes());
                // Optional fields: help context, help string.
                if let Some((_, doc)) = doc.filter(|(at, _)| *at == n) {
                    record.extend(0x77i32.to_le_bytes());
                    record.extend(doc.to_le_bytes());
                }
                if let Some(defaults) = defaults {
                    for value in defaults {
                        record.extend(value.to_le_bytes());
                    }
                }
                for (desc, pname, flags) in params {
                    record.extend(desc.to_le_bytes());
                    record.extend(pname.map_or(-1, &mut *name).to_le_bytes());
                    record.extend(flags.to_le_bytes());
                }
                let size = record.len() as i32 | (n as i32) << 16;
                record[0..4].copy_from_slice(&size.to_le_bytes());
                records.push(record);
                memids.push(*memid);
                // A property's put after its get: the name not given again.
                let repeated = n > 0 && funcs[n - 1].0 == *fname && *invoke == 4;
                names.push(if repeated { -1 } else { name(fname) });
            }
            (records, memids, names)
        };
        let (records, memids, func_names) = func_records(&funcs, &mut name, Some((3, add_doc)));
        let thing_members = member_block(records, memids, func_names);
        let (records, memids, event_names) = func_records(&events, &mut name, None);
        let event_members = member_block(records, memids, event_names);
        // The enum's two constants: Slow 1 (packed), Fast (custom data).
        let var = |value: i32| {
            let mut record = vec![0u8; 20];
            record[0..4].copy_from_slice(&20i32.to_le_bytes());
            record[4..8].copy_from_slice(&vt(3).to_le_bytes());
            record[12..14].copy_from_slice(&2i16.to_le_bytes());
            record[16..20].copy_from_slice(&value.to_le_bytes());
            record
        };
        let (slow, fast) = (name("Slow"), name("Fast"));
        let enum_members = member_block(vec![var(0x8C00_0001u32 as i32), var(0)], vec![0x4000_0000, 0x4000_0001], vec![slow, fast]);
        let type_names = [name("IThing"), name("ThingMode"), name("DThingEvents"), name("Thing"), name("ModeAlias")];
        // References of the coclass: IThing (default), DThingEvents
        // (default, source).
        let mut refs = Vec::new();
        for (href, flags, next) in [(0i32, 1i32, 16i32), (0xC8, 3, -1)] {
            for v in [href, flags, -1, next] {
                refs.extend(v.to_le_bytes());
            }
        }
        // The import: IDispatch by GUID (flags bit 16), from stdole2.tlb.
        let mut imports = Vec::new();
        for v in [0x0301_0000i32, 0, idispatch_guid] {
            imports.extend(v.to_le_bytes());
        }
        // Its file: stdole 2.0, any language, "stdole2.tlb".
        let mut import_files = Vec::new();
        for v in [stdole_guid, 0, version] {
            import_files.extend(v.to_le_bytes());
        }
        import_files.extend(((11u16) << 2).to_le_bytes());
        import_files.extend(b"stdole2.tlb\x57");
        let mut typedesc_bytes = Vec::new();
        for entry in typedescs {
            for word in entry {
                typedesc_bytes.extend(word.to_le_bytes());
            }
        }
        let count = 5usize;
        let mut header = vec![0u8; 0x54];
        let set = |h: &mut Vec<u8>, index: usize, value: i32| h[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        header[..8].copy_from_slice(b"MSFT\x02\x00\x01\x00");
        set(&mut header, 3, 0x409);
        set(&mut header, 5, syskind as i32 | 0x40);
        set(&mut header, 6, 0x0002_0001);
        set(&mut header, 8, count as i32);
        set(&mut header, 9, -1);
        set(&mut header, 14, lib_name);
        set(&mut header, 15, -1);
        let mut file = header;
        file.extend(vec![0u8; 4 * count]);
        let directory = file.len();
        file.extend(vec![0u8; 15 * 16]);
        for index in 0..15 {
            file[directory + index * 16..directory + index * 16 + 4].copy_from_slice(&(-1i32).to_le_bytes());
        }
        let place = |file: &mut Vec<u8>, index: usize, data: &[u8]| {
            let at = file.len();
            file.extend_from_slice(data);
            file[directory + index * 16..directory + index * 16 + 4].copy_from_slice(&(at as i32).to_le_bytes());
            file[directory + index * 16 + 4..directory + index * 16 + 8].copy_from_slice(&(data.len() as i32).to_le_bytes());
        };
        // The types' bases come after everything else, so their member
        // blocks' offsets are known: lay out the rest first.
        let infos_at = directory + 15 * 16;
        let infos_len = 0x64 * count;
        let mut rest = vec![0u8; infos_len];
        let mut blocks = Vec::new();
        for block in [&thing_members, &enum_members, &event_members] {
            blocks.push((infos_at + rest.len()) as i32);
            rest.extend(block);
        }
        // (kind | alignment << 11, member block, elements, guid, flags,
        // name, version, doc, impl count, vft, size, datatype1, datatype2)
        let base = |kind: i32, block: i32, elements: i32, guid: i32, flags: i32, name: i32, doc: i32, impls: i16, vft: i16, size: i32, dt1: i32, dt2: i32| {
            let mut b = vec![0u8; 0x64];
            let put = |b: &mut Vec<u8>, at: usize, v: i32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            put(&mut b, 0, kind | (if ptr == 8 { 3 } else { 2 }) << 11);
            put(&mut b, 4, block);
            put(&mut b, 0x18, elements);
            put(&mut b, 0x2C, guid);
            put(&mut b, 0x30, flags);
            put(&mut b, 0x34, name);
            put(&mut b, 0x38, 0x0000_0001);
            put(&mut b, 0x3C, doc);
            b[0x4C..0x4E].copy_from_slice(&impls.to_le_bytes());
            b[0x4E..0x50].copy_from_slice(&vft.to_le_bytes());
            put(&mut b, 0x50, size);
            put(&mut b, 0x54, dt1);
            put(&mut b, 0x58, dt2);
            b
        };
        let infos = [
            base(4, blocks[0], funcs.len() as i32, 24, 0x1140, type_names[0], thing_doc, 1, (7 + funcs.len() as i16) * ptr, ptr as i32, 1, 0x7_0002),
            base(0, blocks[1], 2 << 16, -1, 0, type_names[1], -1, 0, 0, 4, -1, 0),
            base(4, blocks[2], 1, 48, 0x1000, type_names[2], -1, 1, ptr, ptr as i32, -1, 0),
            base(5, -1, 0, 72, 0x2, type_names[3], -1, 2, 0, ptr as i32, 0, 0),
            base(6, -1, 0, -1, 0, type_names[4], -1, 0, 0, 4, mode, 0),
        ];
        for (n, info) in infos.iter().enumerate() {
            rest[n * 0x64..(n + 1) * 0x64].copy_from_slice(info);
        }
        file.extend(rest);
        // Segment 0 (the type table) is where the bases are; the blocks
        // follow it inside the same bytes.
        file[directory..directory + 4].copy_from_slice(&(infos_at as i32).to_le_bytes());
        file[directory + 4..directory + 8].copy_from_slice(&(infos_len as i32).to_le_bytes());
        place(&mut file, 1, &imports);
        place(&mut file, 2, &import_files);
        place(&mut file, 3, &refs);
        place(&mut file, 5, &guids);
        place(&mut file, 7, &names);
        place(&mut file, 8, &strings);
        place(&mut file, 9, &typedesc_bytes);
        place(&mut file, 11, &custom);
        file
    }

    #[test]
    fn functions_parameters_and_constants_are_read_as_the_file_keeps_them() {
        let lib = typelib::parse(&library(3)).expect("a library");
        assert_eq!(lib.name, "THINGLIB");
        assert_eq!(lib.imports, [(1, Some(IID_IDISPATCH))]);
        let stdole = typelib::ImportLib { libid: ole_guid(0x2_0430), lcid: 0, major: 2, minor: 0, index: None };
        assert_eq!(lib.import_libs, [(1, stdole)], "IDispatch is in stdole 2.0");
        let thing = &lib.types[0];
        assert_eq!((thing.kind, thing.flags, thing.vft, thing.alignment, thing.size), (typelib::TKIND_DISPATCH, 0x1140, 17 * 8, 3, 8));
        assert_eq!(thing.impls, [(1, 0)], "IDispatch, imported");
        assert_eq!(thing.doc.as_deref(), Some("A thing."));
        let names: Vec<&str> = thing.funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Name", "Name", "Count", "Add", "Mode", "Put", "Scale", "Child", "Parent", "Ratio"], "the put shares its get's name");
        let add = &thing.funcs[3];
        assert_eq!((add.memid, add.kind, add.invoke, add.callconv, add.vtable), (0x6002_0003, typelib::FUNC_PUREVIRTUAL, typelib::INVOKE_FUNC, 4, 80));
        assert_eq!(add.ret, TypeDesc::Base(vt::HRESULT));
        assert_eq!((add.doc.as_deref(), add.help_context, add.optional), (Some("Adds two numbers."), 0x77, 1));
        assert_eq!(add.params[1], Param { name: Some("b".into()), desc: TypeDesc::Base(vt::I4), flags: 0x31, default: Some(Value::Int(vt::I4, 10)) });
        assert_eq!(add.params[2].desc, TypeDesc::Ptr(Box::new(TypeDesc::Base(vt::I4))));
        assert_eq!(thing.funcs[4].params[0].desc, TypeDesc::Ptr(Box::new(TypeDesc::UserDefined(0x64))), "ThingMode*");
        let mode = &lib.types[1];
        let constants: Vec<(&str, i32, Option<Value>)> = mode.vars.iter().map(|v| (v.name.as_str(), v.memid, v.value.clone())).collect();
        assert_eq!(constants, [("Slow", 0x4000_0000, Some(Value::Int(vt::I4, 1))), ("Fast", 0x4000_0001, Some(Value::Int(vt::I4, 0x1234_5678)))]);
        assert_eq!(lib.types[2].funcs[0].kind, typelib::FUNC_DISPATCH);
        assert_eq!(lib.types[3].impls, [(0, 1), (0xC8, 3)], "the coclass's interfaces and their flags");
        assert_eq!(lib.types[4].alias, Some(TypeDesc::UserDefined(0x64)));
        // 32-bit: the same, its vtable in 4-byte slots.
        let lib32 = typelib::parse(&library(1)).unwrap();
        assert_eq!(lib32.types[0].funcs[3].vtable, 40);
        assert_eq!(lib32.ptr_size(), 4);
    }

    /// Memory whose guest calls are an object's methods: each call is
    /// kept, and `reply` (if any) writes the method's out value through
    /// its last argument; it returns `result`.
    pub struct Object {
        pub memory: Sparse,
        pub calls: Vec<(u64, Vec<u64>)>,
        pub reply: Option<Vec<u8>>,
        pub result: u64,
        /// The last call's arguments marked floating-point, and what it
        /// leaves in XMM0 (`call_guest_float`).
        pub floats: Vec<bool>,
        pub vector: u64,
    }

    impl GuestMemory for Object {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            if let (Some(reply), Some(&last)) = (&self.reply, args.last()) {
                let reply = reply.clone();
                self.memory.write_bytes(last as u32, &reply);
            }
            Some(self.result)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
            let value = self.call_guest_at(func, args)?;
            self.floats = floats.to_vec();
            Some((value, self.vector))
        }
    }

    pub(crate) const INSTANCE: u64 = 0x9000;
    pub(crate) const VTABLE: u64 = 0x9100;

    /// A process (`ptr` 4 or 8) with the library loaded, IThing's
    /// description as the library gives it, and an object at INSTANCE
    /// whose vtable's slot n holds 0xF000 + n.
    pub(crate) fn setup(ptr: u32) -> (ApiContext, Object, u64) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Object { memory: Sparse::new(ptr), calls: Vec::new(), reply: None, result: 0, floats: Vec::new(), vector: 0 };
        let lib = typelib::parse(&library(if ptr == 8 { 3 } else { 1 })).unwrap();
        let index = add_library(&ctx, lib);
        let object = typelib::new_object(&ctx, &mut memory, index);
        memory.write_bytes(0x3000, &[0xA1; 16]).unwrap();
        let call = |memory: &mut Object, name: &str, args: &[u64]| super::super::call(&ctx, memory, name, args).unwrap().wide.unwrap();
        assert_eq!(call(&mut memory, "TypeLib_GetTypeInfoOfGuid", &[u64::from(object), 0x3000, 0x3100]), S_OK);
        let info = read_ptr(&mut memory, 0x3100);
        write_ptr(&mut memory, INSTANCE, VTABLE);
        for n in 0..24u64 {
            write_ptr(&mut memory, VTABLE + n * u64::from(ptr), 0xF000 + n);
        }
        (ctx, memory, info)
    }

    pub(crate) fn call(ctx: &ApiContext, memory: &mut Object, name: &str, args: &[u64]) -> u64 {
        super::super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
    }

    #[test]
    fn a_dual_interface_is_described_as_windows_describes_it() {
        let (ctx, mut memory, info) = setup(8);
        // TYPEATTR (64-bit: 96 bytes): the dispatch view of a dual
        // interface lists IDispatch's seven functions with its own, its
        // vtable IDispatch's, FOLEAUTOMATION left out.
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetTypeAttr", &[info, 0x3200]), S_OK);
        let attr = read_ptr(&mut memory, 0x3200) as u32;
        let m = &mut memory.memory;
        assert_eq!(m.read_bytes(attr, 16).unwrap(), [0xA1; 16]);
        assert_eq!((m.read_u32(attr + 16), m.read_u32(attr + 24), m.read_u32(attr + 28)), (Some(0x409), Some(u32::MAX), Some(u32::MAX)));
        assert_eq!((m.read_u32(attr + 40), m.read_u32(attr + 44)), (Some(8), Some(typelib::TKIND_DISPATCH)), "cbSizeInstance, typekind");
        let words: Vec<u16> = (0..8).map(|n| u16::from_le_bytes(m.read_bytes(attr + 48 + 2 * n, 2).unwrap().try_into().unwrap())).collect();
        assert_eq!(words, [17, 0, 1, 56, 3, 0x1040, 1, 0], "cFuncs, cVars, cImplTypes, cbSizeVft, cbAlignment, wTypeFlags, version");
        call(&ctx, &mut memory, "TypeInfo_ReleaseTypeAttr", &[info, u64::from(attr)]);
        // FUNCDESC 0: IUnknown's QueryInterface, restricted.
        let func = |memory: &mut Object, info: u64, index: u64| {
            assert_eq!(call(&ctx, memory, "TypeInfo_GetFuncDesc", &[info, index, 0x3300]), S_OK);
            read_ptr(memory, 0x3300) as u32
        };
        let desc = func(&mut memory, info, 0);
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(desc), m.read_u32(desc + 24), m.read_u32(desc + 28)), (Some(0x6000_0000), Some(typelib::FUNC_DISPATCH), Some(typelib::INVOKE_FUNC)));
        assert_eq!(m.read_bytes(desc + 80, 2).unwrap(), [1, 0], "FUNCFLAG_FRESTRICTED");
        // FUNCDESC 7: Name's get, as a dispatch function: no parameters,
        // its [retval] BSTR the result (ELEMDESC at 48: TYPEDESC vt at 56).
        let desc = func(&mut memory, info, 7);
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(desc), m.read_u32(desc + 24), m.read_u32(desc + 28), m.read_u32(desc + 32)), (Some(0x6002_0000), Some(4), Some(2), Some(4)));
        assert_eq!(m.read_bytes(desc + 36, 4).unwrap(), [0, 0, 0, 0], "cParams, cParamsOpt");
        assert_eq!(m.read_bytes(desc + 56, 2).unwrap(), (vt::BSTR).to_le_bytes());
        // Add: two parameters, the second optional with its default
        // (PARAMDESCEX: size, then VARIANT VT_I4 10).
        let desc = func(&mut memory, info, 10);
        let m = &mut memory.memory;
        assert_eq!(m.read_bytes(desc + 36, 4).unwrap(), [2, 0, 1, 0]);
        let params = m.read_u64(desc + 16).unwrap() as u32;
        assert_eq!(m.read_bytes(params + 8, 2).unwrap(), (vt::I4).to_le_bytes(), "ELEMDESC 0's vt");
        assert_eq!(m.read_bytes(params + 32 + 24, 2).unwrap(), [0x31, 0], "ELEMDESC 1's PARAMFLAGs");
        let ex = m.read_u64(params + 32 + 16).unwrap() as u32;
        assert_eq!((m.read_u32(ex), m.read_bytes(ex + 8, 2).unwrap(), m.read_u32(ex + 16)), (Some(32), (vt::I4).to_le_bytes().to_vec(), Some(10)));
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetFuncDesc", &[info, 17, 0x3300]), TYPE_E_ELEMENTNOTFOUND);
        // The vtable interface: GetRefTypeInfo(-2).
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetRefTypeOfImplType", &[info, u64::from(u32::MAX), 0x3400]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3400), Some(0xFFFF_FFFE));
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetRefTypeInfo", &[info, 0xFFFF_FFFE, 0x3408]), S_OK);
        let interface = read_ptr(&mut memory, 0x3408);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetTypeAttr", &[interface, 0x3200]), S_OK);
        let attr = read_ptr(&mut memory, 0x3200) as u32;
        let m = &mut memory.memory;
        assert_eq!(m.read_u32(attr + 44), Some(typelib::TKIND_INTERFACE));
        assert_eq!((m.read_bytes(attr + 48, 2).unwrap(), m.read_bytes(attr + 54, 2).unwrap()), (vec![10, 0], vec![136, 0]), "its own functions; the whole vtable");
        // Name's get as it is: pure virtual at 56, a BSTR* [out, retval].
        let desc = func(&mut memory, interface, 0);
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(desc + 24), m.read_u32(desc + 32)), (Some(typelib::FUNC_PUREVIRTUAL), Some(4)));
        assert_eq!(m.read_bytes(desc + 36, 2).unwrap(), [1, 0]);
        assert_eq!(m.read_bytes(desc + 40, 2).unwrap(), [56, 0], "oVft");
        assert_eq!(m.read_bytes(desc + 56, 2).unwrap(), (vt::HRESULT).to_le_bytes());
        let params = m.read_u64(desc + 16).unwrap() as u32;
        assert_eq!(m.read_bytes(params + 8, 2).unwrap(), (vt::PTR).to_le_bytes());
        let pointed = m.read_u64(params).unwrap() as u32;
        assert_eq!(m.read_bytes(pointed + 8, 2).unwrap(), (vt::BSTR).to_le_bytes(), "lptdesc: BSTR");
        assert_eq!(m.read_bytes(params + 24, 2).unwrap(), [0xA, 0], "FOUT | FRETVAL");
        // Its base: IDispatch, which describes itself (stdole2's).
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetRefTypeOfImplType", &[interface, 0, 0x3400]), S_OK);
        let href = memory.memory.read_u32(0x3400).unwrap();
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetRefTypeInfo", &[interface, u64::from(href), 0x3410]), S_OK);
        let dispatch = read_ptr(&mut memory, 0x3410);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetDocumentation", &[dispatch, u64::from(u32::MAX), 0x3418, 0, 0, 0]), S_OK);
        let name = read_ptr(&mut memory, 0x3418) as u32;
        assert_eq!(super::super::testing::read_wide(&mut memory.memory, name), "IDispatch");
    }

    #[test]
    fn names_ids_and_constants() {
        let (ctx, mut memory, info) = setup(8);
        let names = |memory: &mut Object, list: &[&str]| -> (u64, Vec<i32>) {
            for (n, name) in list.iter().enumerate() {
                memory.write_bytes(0x4000 + 0x100 * n as u32, &wide(name)).unwrap();
                write_ptr(memory, 0x3800 + 8 * n as u64, 0x4000 + 0x100 * n as u64);
            }
            let code = call(&ctx, memory, "TypeInfo_GetIDsOfNames", &[info, 0x3800, list.len() as u64, 0x3900]);
            (code, (0..list.len()).map(|n| memory.memory.read_u32(0x3900 + 4 * n as u32).unwrap() as i32).collect())
        };
        assert_eq!(names(&mut memory, &["count"]), (S_OK, vec![0x6002_0002]), "case ignored");
        assert_eq!(names(&mut memory, &["Add", "B"]), (S_OK, vec![0x6002_0003, 1]));
        assert_eq!(names(&mut memory, &["Add", "c"]), (DISP_E_UNKNOWNNAME, vec![0x6002_0003, -1]));
        assert_eq!(names(&mut memory, &["Invoke"]), (S_OK, vec![0x6001_0003]), "IDispatch's, inherited");
        assert_eq!(names(&mut memory, &["Nothing"]), (DISP_E_UNKNOWNNAME, vec![-1]));
        // GetNames: the function and its parameters (no [retval]).
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetNames", &[info, 0x6002_0003, 0x3A00, 8, 0x3B00]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3B00), Some(3));
        let got: Vec<String> = (0..3).map(|n| {
            let bstr = read_ptr(&mut memory, 0x3A00 + 8 * n) as u32;
            super::super::testing::read_wide(&mut memory.memory, bstr)
        }).collect();
        assert_eq!(got, ["Add", "a", "b"]);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetDocumentation", &[info, 0x6002_0003, 0, 0x3C00, 0x3C08, 0]), S_OK);
        let doc = read_ptr(&mut memory, 0x3C00) as u32;
        assert_eq!((super::super::testing::read_wide(&mut memory.memory, doc), memory.memory.read_u32(0x3C08)), ("Adds two numbers.".into(), Some(0x77)));
        // The enum: GetTypeInfo(1), VARDESC (64-bit: 64 bytes), its value
        // a VARIANT the description points to; VAR_CONST.
        let library = 0x3D00;
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetContainingTypeLib", &[info, library, 0x3D08]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3D08), Some(0));
        let lib = read_ptr(&mut memory, library);
        assert_eq!(call(&ctx, &mut memory, "TypeLib_GetTypeInfo", &[lib, 1, 0x3D10]), S_OK);
        let mode = read_ptr(&mut memory, 0x3D10);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetVarDesc", &[mode, 1, 0x3D18]), S_OK);
        let var = read_ptr(&mut memory, 0x3D18) as u32;
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(var), m.read_u32(var + 60)), (Some(0x4000_0001), Some(typelib::VAR_CONST)));
        let value = m.read_u64(var + 16).unwrap() as u32;
        assert_eq!((m.read_bytes(value, 2).unwrap(), m.read_u32(value + 8)), ((vt::I4).to_le_bytes().to_vec(), Some(0x1234_5678)));
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetVarDesc", &[mode, 2, 0x3D18]), TYPE_E_ELEMENTNOTFOUND);
        // The library's names, and the coclass's interfaces.
        memory.write_bytes(0x3E00, &wide("ithing")).unwrap();
        assert_eq!(call(&ctx, &mut memory, "TypeLib_IsName", &[lib, 0x3E00, 0, 0x3E80]), S_OK);
        assert_eq!((memory.memory.read_u32(0x3E80), super::super::testing::read_wide(&mut memory.memory, 0x3E00)), (Some(1), "IThing".into()));
        assert_eq!(call(&ctx, &mut memory, "TypeLib_GetTypeInfo", &[lib, 3, 0x3D10]), S_OK);
        let coclass = read_ptr(&mut memory, 0x3D10);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetImplTypeFlags", &[coclass, 1, 0x3E90]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3E90), Some(3));
        assert_eq!(call(&ctx, &mut memory, "TypeLib_GetTypeInfo", &[lib, 5, 0x3D10]), TYPE_E_ELEMENTNOTFOUND);
    }

    /// DISPPARAMS at 0x6000 with these VARIANTs (vt, 8 data bytes), the
    /// positional ones last to first as a caller writes them, and named
    /// DISPIDs.
    pub(crate) fn params(memory: &mut Object, args: &[(u16, u64)], named: &[i32]) -> u64 {
        let ptr = u64::from(memory.ptr_size());
        let size = u64::from(variant_size(ptr as u32));
        for (n, &(kind, data)) in args.iter().enumerate() {
            let at = 0x6100 + n as u64 * size;
            memory.write_bytes(at as u32, &vec![0u8; size as usize]).unwrap();
            memory.write_bytes(at as u32, &kind.to_le_bytes()).unwrap();
            memory.write_bytes(at as u32 + 8, &data.to_le_bytes()).unwrap();
        }
        for (n, id) in named.iter().enumerate() {
            memory.write_bytes(0x6300 + 4 * n as u32, &id.to_le_bytes()).unwrap();
        }
        write_ptr(memory, 0x6000, 0x6100);
        write_ptr(memory, 0x6000 + ptr, if named.is_empty() { 0 } else { 0x6300 });
        memory.write_bytes(0x6000 + 2 * ptr as u32, &(args.len() as u32).to_le_bytes()).unwrap();
        memory.write_bytes(0x6000 + 2 * ptr as u32 + 4, &(named.len() as u32).to_le_bytes()).unwrap();
        0x6000
    }

    pub(crate) fn result(memory: &mut Object) -> (u16, u64) {
        let bytes = memory.memory.read_bytes(0x6800, 16).unwrap();
        (u16::from_le_bytes([bytes[0], bytes[1]]), u64::from_le_bytes(bytes[8..16].try_into().unwrap()))
    }

    /// A pure dispinterface's member (DThingEvents::Changed, an event
    /// sink's) has no vtable slot. Windows' ITypeInfo::Invoke, DispInvoke
    /// and a standard dispatch object over it answer DISP_E_MEMBERNOTFOUND
    /// without asking the object anything (#624, oleaut624.c's `event`
    /// lines, 32- and 64-bit alike; #611 had it call the object's
    /// IDispatch, as Wine does).
    #[test]
    fn invoke_of_a_pure_dispinterface_finds_no_member_and_asks_the_object_nothing() {
        for ptr in [4u32, 8] {
            let (ctx, mut memory, thing) = setup(ptr);
            memory.memory.write_bytes(0x3000, &[0xA2; 16]).unwrap();
            let info = {
                assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetContainingTypeLib", &[thing, 0x3100, 0]), S_OK);
                let lib = read_ptr(&mut memory, 0x3100);
                assert_eq!(call(&ctx, &mut memory, "TypeLib_GetTypeInfoOfGuid", &[lib, 0x3000, 0x3100]), S_OK);
                read_ptr(&mut memory, 0x3100)
            };
            memory.reply = Some(INSTANCE.to_le_bytes()[..ptr as usize].to_vec());
            memory.calls.clear();
            let p = params(&mut memory, &[(vt::I4, 7)], &[]);
            memory.memory.write_u32(0x6A00, 0xEEEE).unwrap();
            assert_eq!(call(&ctx, &mut memory, "TypeInfo_Invoke", &[info, INSTANCE, 1, 1, p, 0x6800, 0x6900, 0x6A00]), DISP_E_MEMBERNOTFOUND);
            assert_eq!(call(&ctx, &mut memory, "TypeInfo_Invoke", &[info, INSTANCE, 1, 1, p, 0, 0, 0]), DISP_E_MEMBERNOTFOUND);
            assert_eq!(call(&ctx, &mut memory, "DispInvoke", &[INSTANCE, info, 1, 1, p, 0x6800, 0x6900, 0x6A00]), DISP_E_MEMBERNOTFOUND);
            assert_eq!(call(&ctx, &mut memory, "CreateStdDispatch", &[0, INSTANCE, info, 0x3F00]), S_OK);
            let dispatch = read_ptr(&mut memory, 0x3F00);
            memory.write_bytes(0x3F10, &[0; 16]).unwrap();
            assert_eq!(call(&ctx, &mut memory, "StdDispatch_Invoke", &[dispatch, 1, 0x3F10, 0x409, 1, p, 0x6800, 0x6900, 0x6A00]), DISP_E_MEMBERNOTFOUND);
            assert!(memory.calls.is_empty(), "the object was asked nothing: {:?}", memory.calls);
            assert_eq!(memory.memory.read_u32(0x6A00), Some(0xEEEE), "argerr untouched");
        }
    }

    #[test]
    fn invoke_calls_the_objects_vtable_with_the_arguments_its_parameters_want() {
        let (ctx, mut memory, info) = setup(8);
        let invoke = |memory: &mut Object, memid: u32, flags: u64, params: u64| {
            memory.memory.write_bytes(0x6800, &[0xEE; 24]).unwrap();
            memory.calls.clear();
            call(&ctx, memory, "TypeInfo_Invoke", &[info, INSTANCE, u64::from(memid), flags, params, 0x6800, 0x6900, 0x6A00])
        };
        // Count's get: slot 9 (72 bytes in), the [retval] a LONG.
        memory.reply = Some(42u32.to_le_bytes().to_vec());
        let p = params(&mut memory, &[], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0002, 2, p), S_OK);
        assert_eq!(memory.calls[0].0, 0xF009);
        assert_eq!(memory.calls[0].1.len(), 2, "this, &retval");
        assert_eq!(memory.calls[0].1[0], INSTANCE);
        assert_eq!(result(&mut memory), (vt::I4, 42));
        // A method asked for as method or property (VB asks both).
        memory.reply = Some(5u32.to_le_bytes().to_vec());
        let p = params(&mut memory, &[(vt::I4, 3), (vt::I4, 2)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 3, p), S_OK);
        assert_eq!((memory.calls[0].0, &memory.calls[0].1[..3]), (0xF00A, &[INSTANCE, 2, 3][..]), "a = 2, b = 3: the last VARIANT is the first");
        assert_eq!(result(&mut memory), (vt::I4, 5));
        // b left out: its default, 10. Arguments turned into the types
        // wanted: a BSTR "7", a double 2.5 (to the even 2).
        let p = params(&mut memory, &[(vt::I2, 0xFFFF)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 1, p), S_OK);
        assert_eq!(&memory.calls[0].1[1..3], &[u64::MAX, 10], "-1 sign-extended; the default");
        let seven = alloc_bstr(&ctx, &mut memory, "7");
        let p = params(&mut memory, &[(vt::R8, 2.5f64.to_bits()), (vt::BSTR, u64::from(seven))], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 1, p), S_OK);
        assert_eq!(&memory.calls[0].1[1..3], &[7, 2]);
        // A VARIANT parameter: 64-bit, a pointer to a copy.
        memory.reply = None;
        let p = params(&mut memory, &[(vt::I4, 99)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0005, 1, p), S_OK);
        let copy = memory.calls[0].1[1];
        assert_ne!(copy, 0x6100);
        // A property put: the value is the named DISPID_PROPERTYPUT one.
        let name = alloc_bstr(&ctx, &mut memory, "new");
        let p = params(&mut memory, &[(vt::BSTR, u64::from(name))], &[DISPID_PROPERTYPUT]);
        assert_eq!(invoke(&mut memory, 0x6002_0000, 4, p), S_OK);
        assert_eq!((memory.calls[0].0, &memory.calls[0].1[..]), (0xF008, &[INSTANCE, u64::from(name)][..]));
        assert_eq!(result(&mut memory).0, 0xEEEE, "nothing returned: the result untouched");
        // Not there; too many arguments; one of the wrong type (argerr:
        // its place in rgvarg); a failing HRESULT: DISP_E_EXCEPTION with
        // it as EXCEPINFO's scode.
        let p = params(&mut memory, &[], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0099, 1, p), DISP_E_MEMBERNOTFOUND);
        assert_eq!(invoke(&mut memory, 0x6002_0002, 4, p), DISP_E_MEMBERNOTFOUND, "Count has no put");
        let p = params(&mut memory, &[(vt::I4, 1), (vt::I4, 2), (vt::I4, 3)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 1, p), DISP_E_BADPARAMCOUNT);
        let p = params(&mut memory, &[(vt::DISPATCH, 0x1234), (vt::I4, 2)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 1, p), DISP_E_TYPEMISMATCH);
        assert_eq!(memory.memory.read_u32(0x6A00), Some(0), "b is rgvarg[0]");
        assert!(memory.calls.is_empty(), "nothing called");
        memory.result = 0x8007_0005;
        let p = params(&mut memory, &[], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0002, 2, p), DISP_E_EXCEPTION);
        assert_eq!(memory.memory.read_u32(0x6900 + 56), Some(0x8007_0005));
        // An enum result: a LONG.
        memory.result = 0;
        memory.reply = Some(1u32.to_le_bytes().to_vec());
        assert_eq!(invoke(&mut memory, 0x6002_0004, 2, p), S_OK);
        assert_eq!(result(&mut memory), (vt::I4, 1));
        // An interface [retval]: the object's IDispatch, as WIDL writes it
        // (IThing*) and as MIDL does (IThing**).
        memory.reply = Some(0x7777u64.to_le_bytes().to_vec());
        assert_eq!(invoke(&mut memory, 0x6002_0007, 2, p), S_OK);
        assert_eq!((memory.calls[0].0, result(&mut memory)), (0xF00E, (vt::DISPATCH, 0x7777)));
        assert_eq!(invoke(&mut memory, 0x6002_0008, 2, p), S_OK);
        assert_eq!((memory.calls[0].0, result(&mut memory)), (0xF00F, (vt::DISPATCH, 0x7777)));
        // A double on 64-bit goes in an XMM register by its position
        // (IVLCInput::put_rate(double), #610): XMM1 here, the integer
        // register holding the same bits.
        memory.reply = Some({
            let mut v = vec![0u8; 24];
            v[..2].copy_from_slice(&(vt::I4).to_le_bytes());
            v[8..12].copy_from_slice(&6u32.to_le_bytes());
            v
        });
        memory.floats.clear();
        let p = params(&mut memory, &[(vt::R8, 2.0f64.to_bits())], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0006, 1, p), S_OK);
        assert_eq!((memory.calls[0].0, &memory.calls[0].1[..2]), (0xF00D, &[INSTANCE, 2.0f64.to_bits()][..]));
        assert_eq!(memory.floats, [false, true, false], "this, by, &result");
        assert_eq!(result(&mut memory), (vt::I4, 6));
        // A float, a long and a double; the double returned itself, in
        // XMM0: a VT_R8. (A VT_R8 given for the float is narrowed; a
        // VT_I4 given for the double widened.)
        memory.reply = None;
        memory.vector = 0.5f64.to_bits();
        let p = params(&mut memory, &[(vt::I4, 4), (vt::I4, 3), (vt::R8, 1.5f64.to_bits())], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0009, 1, p), S_OK);
        assert_eq!(memory.calls[0], (0xF010, vec![INSTANCE, u64::from(1.5f32.to_bits()), 3, 4.0f64.to_bits()]));
        assert_eq!(memory.floats, [false, true, false, true]);
        assert_eq!(result(&mut memory), (vt::R8, 0.5f64.to_bits()));
    }

    #[test]
    fn a_32_bit_call_lays_its_arguments_out_on_the_stack() {
        let (ctx, mut memory, info) = setup(4);
        let invoke = |memory: &mut Object, memid: u32, flags: u64, params: u64| {
            memory.calls.clear();
            call(&ctx, memory, "TypeInfo_Invoke", &[info, INSTANCE, u64::from(memid), flags, params, 0x6800, 0x6900, 0x6A00])
        };
        // Add: slot 10 of 4 bytes; a VARIANT by value: its 16 bytes as
        // four stack slots; a double: two.
        memory.reply = Some(9u32.to_le_bytes().to_vec());
        let p = params(&mut memory, &[(vt::I4, 4), (vt::I4, 5)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0003, 1, p), S_OK);
        assert_eq!((memory.calls[0].0, &memory.calls[0].1[..3]), (0xF00A, &[INSTANCE, 5, 4][..]));
        assert_eq!(result(&mut memory), (vt::I4, 9));
        memory.reply = None;
        let p = params(&mut memory, &[(vt::I4, 0x55)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0005, 1, p), S_OK);
        assert_eq!(&memory.calls[0].1[..], &[INSTANCE, 3, 0, 0x55, 0]);
        memory.reply = Some({
            let mut v = vec![0u8; 16];
            v[..2].copy_from_slice(&(vt::R8).to_le_bytes());
            v[8..].copy_from_slice(&5.0f64.to_bits().to_le_bytes());
            v
        });
        let p = params(&mut memory, &[(vt::I4, 2)], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0006, 1, p), S_OK);
        let bits = 2.0f64.to_bits();
        assert_eq!(&memory.calls[0].1[1..3], &[bits & 0xFFFF_FFFF, bits >> 32]);
        assert_eq!(result(&mut memory), (vt::R8, 5.0f64.to_bits()), "a VARIANT [retval] as it is");
        // 32-bit: the float and the double on the stack (a double's two
        // halves), nothing marked for a register; the double returned
        // itself is ST0, which the call gives back as a double (#623).
        memory.reply = None;
        memory.vector = 0.75f64.to_bits();
        let p = params(&mut memory, &[(vt::I4, 4), (vt::I4, 3), (vt::R8, 1.5f64.to_bits())], &[]);
        assert_eq!(invoke(&mut memory, 0x6002_0009, 1, p), S_OK);
        let four = 4.0f64.to_bits();
        assert_eq!(memory.calls[0], (0xF010, vec![INSTANCE, u64::from(1.5f32.to_bits()), 3, four & 0xFFFF_FFFF, four >> 32]));
        assert!(memory.floats.iter().all(|&float| !float), "{:?}", memory.floats);
        assert_eq!(result(&mut memory), (vt::R8, 0.75f64.to_bits()));
    }

    #[test]
    fn disp_invoke_and_the_standard_dispatch_object_go_through_the_description() {
        // VLC's axvlc.dll: GetIDsOfNames with DispGetIDsOfNames, Invoke
        // with DispInvoke(this, typeinfo, ...) (#603).
        let (ctx, mut memory, info) = setup(8);
        memory.write_bytes(0x4000, &wide("Count")).unwrap();
        write_ptr(&mut memory, 0x3800, 0x4000);
        assert_eq!(call(&ctx, &mut memory, "DispGetIDsOfNames", &[info, 0x3800, 1, 0x3900]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3900), Some(0x6002_0002));
        memory.reply = Some(7u32.to_le_bytes().to_vec());
        let p = params(&mut memory, &[], &[]);
        assert_eq!(call(&ctx, &mut memory, "DispInvoke", &[INSTANCE, info, 0x6002_0002, 2, p, 0x6800, 0, 0]), S_OK);
        assert_eq!(result(&mut memory), (vt::I4, 7));
        // CreateStdDispatch: an IDispatch over the object.
        assert_eq!(call(&ctx, &mut memory, "CreateStdDispatch", &[0, INSTANCE, info, 0x3F00]), S_OK);
        let dispatch = read_ptr(&mut memory, 0x3F00);
        memory.write_bytes(0x3F10, &IID_IDISPATCH).unwrap();
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_QueryInterface", &[dispatch, 0x3F10, 0x3F20]), S_OK);
        assert_eq!(read_ptr(&mut memory, 0x3F20), dispatch);
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_GetTypeInfoCount", &[dispatch, 0x3F28]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3F28), Some(1));
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_GetIDsOfNames", &[dispatch, 0x3F10, 0x3800, 1, 0x409, 0x3900]), S_OK);
        assert_eq!(memory.memory.read_u32(0x3900), Some(0x6002_0002));
        memory.calls.clear();
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_Invoke", &[dispatch, 0x6002_0002, 0x3F10, 0x409, 2, p, 0x6800, 0, 0]), S_OK);
        assert_eq!(memory.calls[0].1[0], INSTANCE);
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_Release", &[dispatch]), 1);
        assert_eq!(call(&ctx, &mut memory, "StdDispatch_Release", &[dispatch]), 0);
        // The description it held is released too (2 → 1).
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_Release", &[info]), 0);
        // A description that is not OTW's: its own Invoke (slot 11).
        memory.calls.clear();
        memory.reply = None;
        let _ = call(&ctx, &mut memory, "DispInvoke", &[INSTANCE, INSTANCE, 5, 1, p, 0, 0, 0]);
        assert_eq!(memory.calls[0].0, 0xF00B);
    }

    #[test]
    fn the_32_bit_structures_have_windows_32_bit_layouts() {
        let (ctx, mut memory, info) = setup(4);
        // TYPEATTR 76 bytes: cbSizeInstance 36, typekind 40, the words
        // from 44, tdescAlias at 60.
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetTypeAttr", &[info, 0x3200]), S_OK);
        let attr = read_ptr(&mut memory, 0x3200) as u32;
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(attr + 36), m.read_u32(attr + 40)), (Some(4), Some(typelib::TKIND_DISPATCH)));
        assert_eq!(m.read_bytes(attr + 44, 8).unwrap(), [17, 0, 0, 0, 1, 0, 28, 0]);
        // FUNCDESC 52 bytes: funckind 12, invkind 16, callconv 20,
        // cParams 24, oVft 28, elemdescFunc 32 (vt at 36), flags 48.
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetRefTypeInfo", &[info, 0xFFFF_FFFE, 0x3408]), S_OK);
        let interface = read_ptr(&mut memory, 0x3408);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetFuncDesc", &[interface, 3, 0x3300]), S_OK);
        let desc = read_ptr(&mut memory, 0x3300) as u32;
        let m = &mut memory.memory;
        assert_eq!((m.read_u32(desc), m.read_u32(desc + 12), m.read_u32(desc + 16), m.read_u32(desc + 20)), (Some(0x6002_0003), Some(1), Some(1), Some(4)));
        assert_eq!(m.read_bytes(desc + 24, 6).unwrap(), [3, 0, 1, 0, 40, 0], "cParams, cParamsOpt, oVft");
        assert_eq!(m.read_bytes(desc + 36, 2).unwrap(), (vt::HRESULT).to_le_bytes());
        // ELEMDESC 16 bytes: TYPEDESC (vt at 4), PARAMDESC (flags at 12).
        let params = m.read_u32(desc + 8).unwrap();
        assert_eq!((m.read_bytes(params + 16 + 4, 2).unwrap(), m.read_bytes(params + 16 + 12, 2).unwrap()), ((vt::I4).to_le_bytes().to_vec(), vec![0x31, 0]));
        // VARDESC 36 bytes: lpvarValue at 8, varkind at 32.
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetContainingTypeLib", &[info, 0x3D00, 0]), S_OK);
        let lib = read_ptr(&mut memory, 0x3D00);
        assert_eq!(call(&ctx, &mut memory, "TypeLib_GetTypeInfo", &[lib, 1, 0x3D10]), S_OK);
        let mode = read_ptr(&mut memory, 0x3D10);
        assert_eq!(call(&ctx, &mut memory, "TypeInfo_GetVarDesc", &[mode, 0, 0x3D18]), S_OK);
        let var = read_ptr(&mut memory, 0x3D18) as u32;
        let m = &mut memory.memory;
        let value = m.read_u32(var + 8).unwrap();
        assert_eq!((m.read_u32(var + 32), m.read_u32(value + 8)), (Some(typelib::VAR_CONST), Some(1)));
    }
}
