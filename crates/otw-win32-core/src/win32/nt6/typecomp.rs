//! `ITypeComp` (`ITypeInfo::GetTypeComp`, `ITypeLib::GetTypeComp`), with
//! which a script engine or a compiler binds a name to what it is, and
//! `CreateDispTypeInfo`, the description an old automation server builds
//! of its methods to hand to `CreateStdDispatch` (#611).
//!
//! A type's `Bind` finds a member by name (case ignored, as Windows'
//! hashes ignore it) among the functions its view shows and its
//! variables: DESCKIND_FUNCDESC with a FUNCDESC, DESCKIND_VARDESC with a
//! VARDESC (each in a block the ITypeInfo handed with it releases), else
//! DESCKIND_NONE; a member there of another kind than asked for is
//! TYPE_E_TYPEMISMATCH. A library's `Bind` finds an enum or module by
//! name (DESCKIND_TYPECOMP, its ITypeComp) or a constant or function of
//! one, and `BindType` a type by name. This follows Wine's
//! implementation, which Windows' tests pin down.
//!
//! `CreateDispTypeInfo(&INTERFACEDATA, lcid, &typeinfo)` describes a
//! coclass whose one interface has each METHODDATA's function (FUNC_VIRTUAL
//! at vtable slot iMeth, its DISPID, invoke kind, calling convention,
//! parameters' and result's VARTYPEs), as Windows and Wine do; Invoke and
//! GetIDsOfNames of the coclass look in that interface. Neither the
//! coclass nor the interface has an ITypeComp (GetTypeComp: E_NOTIMPL,
//! as Windows answers, #624).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::typeinfo::{self, read_ptr, write_ptr, Desc, View};
use super::typelib::{self, vt, Func, Param, TypeDesc, TypeInfo, TypeLib};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// TYPE_E_TYPEMISMATCH (winerror.h; what Windows' Bind answered, #624).
const TYPE_E_TYPEMISMATCH: u64 = 0x8002_8CA0;

/// DESCKINDs.
pub const DESCKIND_NONE: u32 = 0;
pub const DESCKIND_FUNCDESC: u32 = 1;
pub const DESCKIND_VARDESC: u32 = 2;
pub const DESCKIND_TYPECOMP: u32 = 3;
pub const DESCKIND_IMPLICITAPPOBJ: u32 = 4;
/// TYPEFLAG_FAPPOBJECT.
const TYPEFLAG_FAPPOBJECT: u32 = 1;

/// {00020403-0000-0000-C000-000000000046}
const IID_ITYPECOMP: [u8; 16] = [0x03, 0x04, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// The object's methods, in `ITypeComp`'s vtable order.
pub const METHODS: &[&str] = &["TypeComp_QueryInterface", "TypeComp_AddRef", "TypeComp_Release", "TypeComp_Bind", "TypeComp_BindType"];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateDispTypeInfo" => 3,
        "TypeComp_AddRef" | "TypeComp_Release" => 1,
        "TypeComp_QueryInterface" => 3,
        "TypeComp_BindType" => 5,
        "TypeComp_Bind" => 7,
        _ => return None,
    })
}

/// The object: vtable, references, library, type (NONE: the library's
/// own), view, a mark.
const NONE: u32 = u32::MAX;
const TAG: u32 = 0x504D_4354; // "TCMP"

fn fields(memory: &dyn GuestMemory) -> [u32; 5] {
    let p = memory.ptr_size();
    [p, p + 4, p + 8, p + 12, p + 16]
}

/// A new `ITypeComp` binding the names of `desc` (None: of library
/// `lib`'s types), counted once. 0: out of memory.
pub fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Option<Desc>, lib: u32) -> u32 {
    let [refs, number, index, view, mark] = fields(memory);
    let object = super::alloc(ctx, mark + 4);
    if object == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    let (index_value, view_value) = desc.map_or((NONE, 0), |d| (d.index, u32::from(d.view == View::Interface)));
    for (at, value) in [(refs, 1), (number, desc.map_or(lib, |d| d.lib)), (index, index_value), (view, view_value), (mark, TAG)] {
        let _ = memory.write_u32(object + at, value);
    }
    object
}

/// What a comp object binds: a type (Some) or a library's types (None),
/// and the library. None: not one of OTW's.
fn of(memory: &mut dyn GuestMemory, this: u64) -> Option<(Option<Desc>, u32)> {
    let [_, number, index, view, mark] = fields(memory);
    let this = u32::try_from(this).ok().filter(|&t| t != 0)?;
    let read = |memory: &mut dyn GuestMemory, at: u32| memory.read_u32(this + at).unwrap_or(0);
    if read(memory, mark) != TAG {
        return None;
    }
    let lib = read(memory, number);
    let index = read(memory, index);
    let view = if read(memory, view) == 1 { View::Interface } else { View::Stored };
    Some(((index != NONE).then_some(Desc { lib, index, view }), lib))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if name == "CreateDispTypeInfo" {
        return Some(create_disp_type_info(ctx, memory, a[0], a[1] as u32, a[2]));
    }
    let method = name.strip_prefix("TypeComp_")?;
    let this = a[0];
    let Some((desc, lib)) = of(memory, this) else { return Some(E_INVALIDARG) };
    let refs = fields(memory)[0];
    let this32 = this as u32;
    Some(match method {
        "QueryInterface" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let iid = memory.read_bytes_at(a[1], 16).unwrap_or_default();
            if iid == typeinfo::IID_IUNKNOWN || iid == IID_ITYPECOMP {
                let n = memory.read_u32(this32 + refs).unwrap_or(0) + 1;
                let _ = memory.write_u32(this32 + refs, n);
                write_ptr(memory, a[2], this);
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let n = memory.read_u32(this32 + refs).unwrap_or(0) + 1;
            let _ = memory.write_u32(this32 + refs, n);
            u64::from(n)
        }
        "Release" => {
            let n = memory.read_u32(this32 + refs).unwrap_or(0).saturating_sub(1);
            let _ = memory.write_u32(this32 + refs, n);
            if n == 0 {
                let mark = fields(memory)[4];
                let _ = memory.write_u32(this32 + mark, 0);
                ctx.shared.borrow_mut().heap.free(this32);
            }
            u64::from(n)
        }
        // (name, hash, flags, &typeinfo, &desckind, &bindptr)
        "Bind" => {
            if a[1] == 0 || a[4] == 0 || a[5] == 0 || a[6] == 0 {
                return Some(E_INVALIDARG);
            }
            let name = typeinfo::wide_at(memory, a[1]);
            let flags = a[3] as u32 & 0xFFFF;
            write_ptr(memory, a[4], 0);
            write_ptr(memory, a[6], 0);
            let _ = memory.write_bytes_at(a[5], &DESCKIND_NONE.to_le_bytes());
            let bound = match desc {
                Some(desc) => bind_member(ctx, memory, desc, &name, flags),
                None => bind_in_library(ctx, memory, lib, &name, flags),
            };
            match bound {
                Ok(Some(Bound { kind, info, pointer })) => {
                    write_ptr(memory, a[4], u64::from(info));
                    let _ = memory.write_bytes_at(a[5], &kind.to_le_bytes());
                    write_ptr(memory, a[6], u64::from(pointer));
                    S_OK
                }
                Ok(None) => S_OK,
                Err(code) => code,
            }
        }
        // (name, hash, &typeinfo, &typecomp)
        "BindType" => {
            if a[1] == 0 || a[3] == 0 || a[4] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[3], 0);
            write_ptr(memory, a[4], 0);
            // A type's comp binds no type names (Windows and Wine: S_OK,
            // nothing).
            if desc.is_some() {
                return Some(S_OK);
            }
            let name = typeinfo::wide_at(memory, a[1]);
            let Some(library) = typeinfo::library(ctx, lib) else { return Some(S_OK) };
            if let Some(index) = library.types.iter().position(|t| t.name.eq_ignore_ascii_case(&name)) {
                let info = typeinfo::new_object(ctx, memory, Desc { lib, index: index as u32, view: View::Stored });
                write_ptr(memory, a[3], u64::from(info));
            }
            S_OK
        }
        _ => E_INVALIDARG,
    })
}

/// What a name was bound to: DESCKIND, the ITypeInfo it belongs to, the
/// FUNCDESC, VARDESC or ITypeComp.
struct Bound {
    kind: u32,
    info: u32,
    pointer: u32,
}

/// A member of `desc` named `name` of a kind `flags` allows (0: any).
fn bind_member(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: Desc, name: &str, flags: u32) -> Result<Option<Bound>, u64> {
    let ptr = memory.ptr_size();
    let mut mismatch = false;
    for member in typeinfo::searched(ctx, desc) {
        let Some((func, vtable)) = typeinfo::shown(ctx, desc, member, ptr) else { continue };
        if !func.name.eq_ignore_ascii_case(name) {
            continue;
        }
        if flags != 0 && func.invoke & flags == 0 {
            mismatch = true;
            continue;
        }
        let pointer = typeinfo::func_desc(ctx, memory, &func, vtable);
        let info = typeinfo::new_object(ctx, memory, desc);
        return Ok(Some(Bound { kind: DESCKIND_FUNCDESC, info, pointer }));
    }
    let lib = typeinfo::library(ctx, desc.lib).ok_or(E_INVALIDARG)?;
    let info: &TypeInfo = lib.types.get(desc.index as usize).ok_or(E_INVALIDARG)?;
    if let Some(var) = info.vars.iter().find(|v| v.name.eq_ignore_ascii_case(name)) {
        let pointer = typeinfo::var_desc(ctx, memory, var);
        let object = typeinfo::new_object(ctx, memory, desc);
        return Ok(Some(Bound { kind: DESCKIND_VARDESC, info: object, pointer }));
    }
    if mismatch { Err(TYPE_E_TYPEMISMATCH) } else { Ok(None) }
}

/// A name of library `lib`: an enum or module (its ITypeComp), one of
/// their members, or an application object's coclass.
fn bind_in_library(ctx: &ApiContext, memory: &mut dyn GuestMemory, lib: u32, name: &str, flags: u32) -> Result<Option<Bound>, u64> {
    let library = typeinfo::library(ctx, lib).ok_or(E_INVALIDARG)?;
    let mut mismatch = false;
    for (index, info) in library.types.iter().enumerate() {
        let desc = Desc { lib, index: index as u32, view: View::Stored };
        let container = matches!(info.kind, typelib::TKIND_ENUM | typelib::TKIND_MODULE);
        if container && info.name.eq_ignore_ascii_case(name) {
            let comp = new_object(ctx, memory, Some(desc), lib);
            return Ok(Some(Bound { kind: DESCKIND_TYPECOMP, info: 0, pointer: comp }));
        }
        if container {
            match bind_member(ctx, memory, desc, name, flags) {
                Ok(Some(bound)) => return Ok(Some(bound)),
                Err(TYPE_E_TYPEMISMATCH) => mismatch = true,
                _ => {}
            }
        }
        if info.kind == typelib::TKIND_COCLASS && info.flags & TYPEFLAG_FAPPOBJECT != 0 && info.name.eq_ignore_ascii_case(name) {
            // Its default interface's description, as a variable of
            // that type.
            let var = typelib::Var {
                memid: -1,
                name: info.name.clone(),
                kind: typelib::VAR_PERINSTANCE,
                flags: 0,
                desc: TypeDesc::UserDefined((index as u32) * 0x64),
                offset: 0,
                value: None,
                doc: None,
            };
            let pointer = typeinfo::var_desc(ctx, memory, &var);
            let object = typeinfo::new_object(ctx, memory, desc);
            return Ok(Some(Bound { kind: DESCKIND_IMPLICITAPPOBJ, info: object, pointer }));
        }
    }
    if mismatch { Err(TYPE_E_TYPEMISMATCH) } else { Ok(None) }
}

/// The library `CreateDispTypeInfo` describes from INTERFACEDATA at
/// `data`: {METHODDATA*, count}; METHODDATA {name, PARAMDATA*, dispid,
/// iMeth, cc, cArgs, wFlags, vtReturn}; PARAMDATA {name, vt}.
pub fn disp_library(memory: &mut dyn GuestMemory, data: u64, lcid: u32) -> Option<TypeLib> {
    let ptr = u64::from(memory.ptr_size());
    let methods = read_ptr(memory, data);
    let count = memory.read_bytes_at(data + ptr, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))?;
    if count > 4096 || (count > 0 && methods == 0) {
        return None;
    }
    let u32_at = |memory: &mut dyn GuestMemory, at: u64| memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let u16_at = |memory: &mut dyn GuestMemory, at: u64| memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    // METHODDATA: 28 bytes (32-bit), 40 (64-bit); PARAMDATA 8, 16.
    let (method_size, param_size) = if ptr == 8 { (40, 16) } else { (28, 8) };
    let element = |vt: u16| {
        let base = TypeDesc::Base(vt & 0xFFF);
        if vt & vt::BYREF != 0 { TypeDesc::Ptr(Box::new(base)) } else { base }
    };
    let mut funcs = Vec::new();
    for n in 0..u64::from(count) {
        let at = methods + n * method_size;
        let name_at = read_ptr(memory, at);
        let params_at = read_ptr(memory, at + ptr);
        let fields = at + 2 * ptr;
        let (dispid, slot, callconv, args) = (u32_at(memory, fields) as i32, u32_at(memory, fields + 4), u32_at(memory, fields + 8), u32_at(memory, fields + 12));
        let (flags, ret) = (u16_at(memory, fields + 16), u16_at(memory, fields + 18));
        if args > 64 {
            return None;
        }
        let mut params = Vec::new();
        for k in 0..u64::from(args) {
            let p = params_at + k * param_size;
            let name = read_ptr(memory, p);
            let kind = u16_at(memory, p + ptr);
            params.push(Param { name: (name != 0).then(|| typeinfo::wide_at(memory, name)), desc: element(kind), flags: 0, default: None });
        }
        funcs.push(Func {
            memid: dispid,
            name: typeinfo::wide_at(memory, name_at),
            kind: typelib::FUNC_VIRTUAL,
            invoke: u32::from(flags),
            callconv,
            vtable: (slot * ptr as u32) as u16,
            flags: 0,
            ret: element(ret),
            params,
            optional: 0,
            doc: None,
            help_context: 0,
        });
    }
    let vft = funcs.iter().map(|f| f.vtable + ptr as u16).max().unwrap_or(0);
    let info = |kind: u32, impls: Vec<(u32, u32)>, funcs: Vec<Func>, vft: u16| TypeInfo {
        kind,
        flags: 0,
        name: String::new(),
        guid: Some([0; 16]),
        major: 0,
        minor: 0,
        alignment: ptr as u16,
        size: ptr as u32,
        vft,
        impls,
        alias: None,
        funcs,
        vars: Vec::new(),
        doc: None,
        help_context: 0,
    };
    Some(TypeLib {
        libid: [0; 16],
        lcid,
        syskind: if ptr == 8 { 3 } else { 1 },
        major: 0,
        minor: 0,
        flags: 0,
        name: String::new(),
        doc: None,
        help_file: None,
        help_context: 0,
        // The coclass (its interface the type at 0x64, default), then the
        // interface.
        types: vec![info(typelib::TKIND_COCLASS, vec![(0x64, 1)], Vec::new(), 0), info(typelib::TKIND_INTERFACE, Vec::new(), funcs, vft)],
        imports: Vec::new(),
        import_libs: Vec::new(),
    })
}

/// `CreateDispTypeInfo(&interfacedata, lcid, &typeinfo)`.
fn create_disp_type_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, lcid: u32, out: u64) -> u64 {
    if data == 0 || out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let Some(lib) = disp_library(memory, data, lcid) else { return E_INVALIDARG };
    let lib = typeinfo::add_library(ctx, lib);
    typeinfo::mark_disp_library(ctx, lib);
    let object = typeinfo::new_object(ctx, memory, Desc { lib, index: 0, view: View::Stored });
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    write_ptr(memory, out, u64::from(object));
    S_OK
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::wide;
    use super::super::typeinfo::tests::{call, library, params, result, setup, Object, INSTANCE};
    use super::*;

    const OUT: u64 = 0x5800;
    const NAME: u64 = 0x5000;

    fn bind(ctx: &ApiContext, m: &mut Object, comp: u64, name: &str, flags: u64) -> (u64, u64, u32, u64) {
        m.memory.write_bytes(NAME as u32, &wide(name)).unwrap();
        m.memory.write_bytes(OUT as u32, &[0xEE; 24]).unwrap();
        let hr = call(ctx, m, "TypeComp_Bind", &[comp, NAME, 0, flags, OUT, OUT + 8, OUT + 16]);
        let info = read_ptr(m, OUT);
        let kind = m.memory.read_u32(OUT as u32 + 8).unwrap();
        let pointer = read_ptr(m, OUT + 16);
        (hr, info, kind, pointer)
    }

    #[test]
    fn a_types_comp_binds_its_members_by_name() {
        // A script engine binding `thing.count`, `thing.Name = ...` (#611).
        for ptr in [4u32, 8] {
            let (ctx, mut m, info) = setup(ptr);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetTypeComp", &[info, 0x5400]), S_OK);
            let comp = read_ptr(&mut m, 0x5400);
            assert_ne!(comp, 0);
            // Any kind: Count's get, a FUNCDESC of the dispatch view.
            let (hr, owner, kind, funcdesc) = bind(&ctx, &mut m, comp, "count", 0);
            assert_eq!((hr, kind), (S_OK, DESCKIND_FUNCDESC));
            assert_ne!(owner, 0, "the description it is in, to release the FUNCDESC with");
            assert_eq!(m.memory.read_u32(funcdesc as u32), Some(0x6002_0002));
            assert_eq!(call(&ctx, &mut m, "TypeInfo_ReleaseFuncDesc", &[owner, funcdesc]), S_OK);
            // A property put asked for: Name's put, not its get.
            let (hr, _, kind, funcdesc) = bind(&ctx, &mut m, comp, "Name", u64::from(typelib::INVOKE_PROPERTYPUT));
            assert_eq!((hr, kind), (S_OK, DESCKIND_FUNCDESC));
            let invkind = if ptr == 8 { 28 } else { 16 };
            assert_eq!(m.memory.read_u32(funcdesc as u32 + invkind), Some(typelib::INVOKE_PROPERTYPUT));
            // There, but not of the kind asked for; not there.
            assert_eq!(bind(&ctx, &mut m, comp, "Count", u64::from(typelib::INVOKE_PROPERTYPUT)).0, TYPE_E_TYPEMISMATCH);
            assert_eq!(bind(&ctx, &mut m, comp, "Nothing", 0), (S_OK, 0, DESCKIND_NONE, 0));
            // A type's comp binds no type names.
            m.memory.write_bytes(NAME as u32, &wide("IThing")).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_BindType", &[comp, NAME, 0, OUT, OUT + 8]), S_OK);
            assert_eq!((read_ptr(&mut m, OUT), read_ptr(&mut m, OUT + 8)), (0, 0));
            assert_eq!(call(&ctx, &mut m, "TypeComp_Release", &[comp]), 0);
        }
    }

    #[test]
    fn a_librarys_comp_binds_its_enums_their_constants_and_its_types() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, info) = setup(ptr);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetContainingTypeLib", &[info, 0x5400, 0]), S_OK);
            let lib = read_ptr(&mut m, 0x5400);
            assert_eq!(call(&ctx, &mut m, "TypeLib_GetTypeComp", &[lib, 0x5400]), S_OK);
            let comp = read_ptr(&mut m, 0x5400);
            // The enum: its own comp; its constant: a VARDESC.
            let (hr, owner, kind, inner) = bind(&ctx, &mut m, comp, "thingmode", 0);
            assert_eq!((hr, owner, kind), (S_OK, 0, DESCKIND_TYPECOMP));
            assert_ne!(inner, 0);
            let (hr, owner, kind, vardesc) = bind(&ctx, &mut m, comp, "FAST", 0);
            assert_eq!((hr, kind), (S_OK, DESCKIND_VARDESC));
            assert_ne!(owner, 0);
            assert_eq!(m.memory.read_u32(vardesc as u32), Some(0x4000_0001));
            assert_eq!(bind(&ctx, &mut m, inner, "Slow", 0).2, DESCKIND_VARDESC);
            // An interface's member is not a name of the library.
            assert_eq!(bind(&ctx, &mut m, comp, "Count", 0).2, DESCKIND_NONE);
            // BindType: a type by name.
            m.memory.write_bytes(NAME as u32, &wide("ithing")).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_BindType", &[comp, NAME, 0, OUT, OUT + 8]), S_OK);
            let found = read_ptr(&mut m, OUT);
            assert_ne!(found, 0);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetDocumentation", &[found, u64::MAX >> 32, OUT + 16, 0, 0, 0]), S_OK);
            m.memory.write_bytes(NAME as u32, &wide("Nothing")).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_BindType", &[comp, NAME, 0, OUT, OUT + 8]), S_OK);
            assert_eq!(read_ptr(&mut m, OUT), 0);
            // ITypeComp's own IID; another one.
            m.memory.write_bytes(0x5600, &IID_ITYPECOMP).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_QueryInterface", &[comp, 0x5600, OUT]), S_OK);
            assert_eq!(read_ptr(&mut m, OUT), comp);
            m.memory.write_bytes(0x5600, &[0x11; 16]).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_QueryInterface", &[comp, 0x5600, OUT]), E_NOINTERFACE);
        }
    }

    /// INTERFACEDATA at 0x7000 as an old automation server fills it:
    /// `long Add(long a, long b)` (DISPID 1, vtable slot 3) and the get
    /// of `BSTR Name` (DISPID 2, slot 4).
    fn interface_data(m: &mut Object) -> u64 {
        let ptr = m.ptr_size();
        let (method, param) = if ptr == 8 { (40u32, 16u32) } else { (28, 8) };
        let (data, methods, params, names) = (0x7000u32, 0x7100u32, 0x7300u32, 0x7400u32);
        let text = |m: &mut Object, n: u32, s: &str| {
            let at = names + n * 32;
            m.memory.write_bytes(at, &wide(s)).unwrap();
            at
        };
        let (add, a, b, name) = (text(m, 0, "Add"), text(m, 1, "a"), text(m, 2, "b"), text(m, 3, "Name"));
        for (n, at) in [a, b].iter().enumerate() {
            m.memory.write_ptr(params + n as u32 * param, u64::from(*at)).unwrap();
            m.memory.write_bytes(params + n as u32 * param + ptr, &vt::I4.to_le_bytes()).unwrap();
        }
        // {name, params, dispid, iMeth, cc, cArgs, wFlags, vtReturn}
        for (n, (text, params, dispid, slot, args, flags, ret)) in [(add, params, 1u32, 3u32, 2u32, 1u16, vt::I4), (name, 0, 2, 4, 0, 2, vt::BSTR)].into_iter().enumerate() {
            let at = methods + n as u32 * method;
            m.memory.write_ptr(at, u64::from(text)).unwrap();
            m.memory.write_ptr(at + ptr, u64::from(params)).unwrap();
            for (k, v) in [dispid, slot, 4, args].iter().enumerate() {
                m.memory.write_u32(at + 2 * ptr + 4 * k as u32, *v).unwrap();
            }
            m.memory.write_bytes(at + 2 * ptr + 16, &flags.to_le_bytes()).unwrap();
            m.memory.write_bytes(at + 2 * ptr + 18, &ret.to_le_bytes()).unwrap();
        }
        m.memory.write_ptr(data, u64::from(methods)).unwrap();
        m.memory.write_u32(data + ptr, 2).unwrap();
        u64::from(data)
    }

    #[test]
    fn create_disp_type_info_describes_a_coclass_whose_interface_invoke_calls() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, _) = setup(ptr);
            let data = interface_data(&mut m);
            assert_eq!(call(&ctx, &mut m, "CreateDispTypeInfo", &[data, 0x409, OUT]), S_OK);
            let info = read_ptr(&mut m, OUT);
            // TYPEATTR: a coclass with one interface.
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetTypeAttr", &[info, OUT]), S_OK);
            let attr = read_ptr(&mut m, OUT) as u32;
            let kind_at = if ptr == 8 { 44 } else { 40 };
            assert_eq!(m.memory.read_u32(attr + kind_at), Some(typelib::TKIND_COCLASS));
            assert_eq!(m.memory.read_bytes(attr + kind_at + 4 + 4, 2).unwrap(), [1, 0], "cImplTypes");
            // The interface: its functions, FUNC_VIRTUAL at their slots.
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetRefTypeOfImplType", &[info, 0, OUT]), S_OK);
            let href = u64::from(m.memory.read_u32(OUT as u32).unwrap());
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetRefTypeInfo", &[info, href, OUT]), S_OK);
            let interface = read_ptr(&mut m, OUT);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetFuncDesc", &[interface, 1, OUT]), S_OK);
            let funcdesc = read_ptr(&mut m, OUT) as u32;
            let (funckind, oft) = if ptr == 8 { (24, 40) } else { (12, 28) };
            assert_eq!(m.memory.read_u32(funcdesc), Some(2));
            assert_eq!(m.memory.read_u32(funcdesc + funckind), Some(typelib::FUNC_VIRTUAL));
            assert_eq!(m.memory.read_bytes(funcdesc + oft, 2).unwrap(), (4 * ptr as u16).to_le_bytes(), "oVft: slot 4");
            // Names and calls through the coclass, as CreateStdDispatch's
            // object makes them.
            m.memory.write_bytes(0x5100, &wide("ADD")).unwrap();
            m.memory.write_ptr(0x5200, 0x5100).unwrap();
            assert_eq!(call(&ctx, &mut m, "DispGetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
            assert_eq!(m.memory.read_u32(0x5300), Some(1));
            m.result = 5;
            m.calls.clear();
            let p = params(&mut m, &[(vt::I4, 3), (vt::I4, 2)], &[]);
            assert_eq!(call(&ctx, &mut m, "DispInvoke", &[INSTANCE, info, 1, 1, p, 0x6800, 0, 0]), S_OK);
            assert_eq!((m.calls[0].0, &m.calls[0].1[..]), (0xF003, &[INSTANCE, 2, 3][..]));
            assert_eq!(result(&mut m), (vt::I4, 5));
            m.result = 0x1234;
            let p = params(&mut m, &[], &[]);
            assert_eq!(call(&ctx, &mut m, "DispInvoke", &[INSTANCE, info, 2, 2, p, 0x6800, 0, 0]), S_OK);
            assert_eq!(m.calls.last().unwrap().0, 0xF004);
            assert_eq!(result(&mut m), (vt::BSTR, 0x1234));
            // Nothing to describe from.
            assert_eq!(call(&ctx, &mut m, "CreateDispTypeInfo", &[0, 0x409, OUT]), E_INVALIDARG);
        }
    }

    /// #623: an old automation server's `float Level()` and `double
    /// Rate()` (no HRESULT; CreateDispTypeInfo, DispInvoke). 64-bit, the
    /// result is XMM0's (a float in its low 32 bits); 32-bit, ST0's, which
    /// the call gives back as a double: a VT_R4 narrowed from it.
    #[test]
    fn a_float_or_double_a_method_returns_itself_comes_back_on_both_widths() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, _) = setup(ptr);
            let (method, data, methods, names) = (if ptr == 8 { 40u32 } else { 28 }, 0x7000u32, 0x7100u32, 0x7400u32);
            for (n, (name, dispid, slot, ret)) in [("Level", 1u32, 3u32, vt::R4), ("Rate", 2, 4, vt::R8)].into_iter().enumerate() {
                let text = names + n as u32 * 32;
                m.memory.write_bytes(text, &wide(name)).unwrap();
                let at = methods + n as u32 * method;
                m.memory.write_ptr(at, u64::from(text)).unwrap();
                m.memory.write_ptr(at + ptr, 0).unwrap();
                for (k, v) in [dispid, slot, 4, 0].iter().enumerate() {
                    m.memory.write_u32(at + 2 * ptr + 4 * k as u32, *v).unwrap();
                }
                m.memory.write_bytes(at + 2 * ptr + 16, &2u16.to_le_bytes()).unwrap();
                m.memory.write_bytes(at + 2 * ptr + 18, &ret.to_le_bytes()).unwrap();
            }
            m.memory.write_ptr(data, u64::from(methods)).unwrap();
            m.memory.write_u32(data + ptr, 2).unwrap();
            assert_eq!(call(&ctx, &mut m, "CreateDispTypeInfo", &[u64::from(data), 0x409, OUT]), S_OK);
            let info = read_ptr(&mut m, OUT);
            let get = |m: &mut Object, dispid: u64, vector: u64| {
                m.vector = vector;
                m.calls.clear();
                let p = params(m, &[], &[]);
                assert_eq!(call(&ctx, m, "DispInvoke", &[INSTANCE, info, dispid, 2, p, 0x6800, 0, 0]), S_OK);
                assert_eq!(m.calls.len(), 1, "one call");
                result(m)
            };
            if ptr == 8 {
                assert_eq!(get(&mut m, 1, u64::from(0.25f32.to_bits())), (vt::R4, u64::from(0.25f32.to_bits())));
            } else {
                // ST0 held the float's value: 0.1f, as a double.
                assert_eq!(get(&mut m, 1, f64::from(0.1f32).to_bits()), (vt::R4, u64::from(0.1f32.to_bits())));
            }
            assert_eq!(get(&mut m, 2, 2.5f64.to_bits()), (vt::R8, 2.5f64.to_bits()));
            assert_eq!(m.calls[0].0, 0xF004, "Rate at slot 4");
        }
    }

    #[test]
    fn create_instance_makes_a_coclasss_object_through_com() {
        let root = crate::win32::crt::TestDir::drive("typecomp-create").kept();
        std::fs::create_dir_all(&root).unwrap();
        let (ctx, mut m, info) = setup(8);
        assert_eq!(call(&ctx, &mut m, "TypeInfo_GetContainingTypeLib", &[info, 0x5400, 0]), S_OK);
        let lib = read_ptr(&mut m, 0x5400);
        assert_eq!(call(&ctx, &mut m, "TypeLib_GetTypeInfo", &[lib, 3, 0x5400]), S_OK);
        let thing = read_ptr(&mut m, 0x5400);
        m.memory.write_bytes(0x5500, &typeinfo::IID_IDISPATCH).unwrap();
        // Not aggregated; not of an interface.
        assert_eq!(call(&ctx, &mut m, "TypeInfo_CreateInstance", &[thing, 0x9999, 0x5500, OUT]), 0x8004_0110);
        assert_eq!(call(&ctx, &mut m, "TypeInfo_CreateInstance", &[info, 0, 0x5500, OUT]), E_INVALIDARG);
        // Thing's class, served by a DLL that is not there: COM looked
        // for it by the coclass's GUID.
        let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{A4A4A4A4-A4A4-A4A4-A4A4-A4A4A4A4A4A4}\\InprocServer32";
        crate::win32::registry::set_string(key, "", b"C:\\none\\thing.dll");
        m.memory.write_ptr(OUT as u32, 0x77).unwrap();
        assert_eq!(call(&ctx, &mut m, "TypeInfo_CreateInstance", &[thing, 0, 0x5500, OUT]), 0x8004_01F8, "CO_E_DLLNOTFOUND");
        assert_eq!(read_ptr(&mut m, OUT), 0);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_type_imported_from_another_registered_library_is_found_there() {
        // A library naming IThing of THINGLIB 1.2 (registered, in
        // C:\Thing\thing.tlb), by GUID and by index (#611).
        let root = crate::win32::crt::TestDir::drive("typecomp-import").kept();
        std::fs::create_dir_all(root.join("Thing")).unwrap();
        std::fs::write(root.join("Thing/thing.tlb"), library(3)).unwrap();
        let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib\\{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}\\1.2\\0\\win64";
        crate::win32::registry::set_string(key, "", b"C:\\Thing\\thing.tlb");
        let (ctx, _m, _) = setup(8);
        let thinglib = typelib::ImportLib { libid: [0xA0; 16], lcid: 0, major: 1, minor: 2, index: None };
        let mut user = typecomp_lib();
        user.imports = vec![(1, Some([0xA1; 16])), (13, None)];
        user.import_libs = vec![(1, thinglib.clone()), (13, typelib::ImportLib { index: Some(1), ..thinglib })];
        let user = typeinfo::add_library(&ctx, user);
        let found = typeinfo::resolve(&ctx, user, 1).expect("IThing");
        assert_ne!(found.lib, user);
        assert_eq!(typeinfo::library(&ctx, found.lib).unwrap().types[found.index as usize].name, "IThing");
        // By index (ThingMode); the library loaded once.
        let mode = typeinfo::resolve(&ctx, user, 13).expect("ThingMode");
        assert_eq!((mode.lib, mode.index), (found.lib, 1));
        // A library not registered: nothing.
        let mut other = typecomp_lib();
        other.imports = vec![(1, Some([0xA1; 16]))];
        other.import_libs = vec![(1, typelib::ImportLib { libid: [0x5A; 16], lcid: 0, major: 1, minor: 0, index: None })];
        let other = typeinfo::add_library(&ctx, other);
        assert_eq!(typeinfo::resolve(&ctx, other, 1), None);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An empty 64-bit library to give imports.
    fn typecomp_lib() -> TypeLib {
        let mut lib = typelib::parse(&library(3)).unwrap();
        lib.libid = [0x77; 16];
        lib.types.clear();
        lib
    }

    // ── #624: the paths programs take, end to end ─────────────────────
    //
    // What Windows answers is measured by scripts/windows-oracle/
    // oleaut624.c (its output in testdata/oleaut624-windows.txt, 32- and
    // 64-bit the same), on libraries like these made with ICreateTypeLib2.

    use super::super::testing::Sparse;
    use super::super::typeinfo::tests::library_importing;
    use super::super::typeinfo::{alloc_bstr, DISP_E_BADPARAMCOUNT, DISP_E_MEMBERNOTFOUND, DISP_E_PARAMNOTFOUND, DISP_E_TYPEMISMATCH, DISP_E_UNKNOWNNAME};

    /// TYPEATTR's typekind and its words (cFuncs ...), FUNCDESC's
    /// funckind, invkind and cParams, VARDESC's varkind: where they are.
    fn layout(ptr: u32) -> (u32, u32, [u32; 3], u32) {
        if ptr == 8 { (44, 48, [24, 28, 36], 60) } else { (40, 44, [12, 16, 24], 32) }
    }

    fn funcdesc(m: &mut Object, at: u64) -> (i32, u32, u32, u16) {
        let (_, _, [kind, invoke, count], _) = layout(m.ptr_size());
        let at = at as u32;
        let words = m.memory.read_bytes(at + count, 2).unwrap();
        (m.memory.read_u32(at).unwrap() as i32, m.memory.read_u32(at + kind).unwrap(), m.memory.read_u32(at + invoke).unwrap(), u16::from_le_bytes([words[0], words[1]]))
    }

    /// DispGetIDsOfNames' answer and DISPIDs for these names.
    fn ids(ctx: &ApiContext, m: &mut Object, info: u64, names: &[&str]) -> (u64, Vec<i32>) {
        let ptr = m.ptr_size();
        for (n, name) in names.iter().enumerate() {
            m.memory.write_bytes(0x4000 + 0x80 * n as u32, &wide(name)).unwrap();
            m.memory.write_ptr(0x3800 + ptr * n as u32, 0x4000 + 0x80 * n as u64).unwrap();
        }
        m.memory.write_bytes(0x3900, &[0x77; 16]).unwrap();
        let hr = call(ctx, m, "DispGetIDsOfNames", &[info, 0x3800, names.len() as u64, 0x3900]);
        (hr, (0..names.len()).map(|n| m.memory.read_u32(0x3900 + 4 * n as u32).unwrap() as i32).collect())
    }

    /// A script engine's late binding (VBScript's `thing.Add(b:=3,
    /// a:=2)`): the library's ITypeComp finds the type, the type's finds
    /// the member, GetIDsOfNames the arguments' DISPIDs, and the object's
    /// IDispatch (CreateStdDispatch's) calls it with named arguments.
    #[test]
    fn a_script_host_binds_names_and_invokes_with_named_arguments() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, thing) = setup(ptr);
            let (_, _, [_, invkind, _], varkind) = layout(ptr);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetContainingTypeLib", &[thing, 0x5400, 0]), S_OK);
            let lib = read_ptr(&mut m, 0x5400);
            assert_eq!(call(&ctx, &mut m, "TypeLib_GetTypeComp", &[lib, 0x5400]), S_OK);
            let comp = read_ptr(&mut m, 0x5400);
            // The library binds no interface or coclass by name (Windows:
            // S_OK, DESCKIND_NONE, both pointers null), an enum's constant
            // to its VARDESC (VAR_CONST), an enum to its ITypeComp.
            assert_eq!(bind(&ctx, &mut m, comp, "IThing", 0), (S_OK, 0, DESCKIND_NONE, 0));
            assert_eq!(bind(&ctx, &mut m, comp, "Thing", 0), (S_OK, 0, DESCKIND_NONE, 0));
            assert_eq!(bind(&ctx, &mut m, comp, "Changed", 0), (S_OK, 0, DESCKIND_NONE, 0), "a dispinterface's member");
            let (hr, owner, kind, vardesc) = bind(&ctx, &mut m, comp, "fast", 0);
            assert_eq!((hr, kind, m.memory.read_u32(vardesc as u32), m.memory.read_u32(vardesc as u32 + varkind)), (S_OK, DESCKIND_VARDESC, Some(0x4000_0001), Some(typelib::VAR_CONST)));
            assert_eq!(call(&ctx, &mut m, "TypeInfo_ReleaseVarDesc", &[owner, vardesc]), S_OK);
            assert_eq!(bind(&ctx, &mut m, comp, "ThingMode", 0).2, DESCKIND_TYPECOMP);
            // BindType: the type, no ITypeComp with it.
            m.memory.write_bytes(NAME as u32, &wide("ithing")).unwrap();
            m.memory.write_bytes(OUT as u32, &[0x77; 16]).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeComp_BindType", &[comp, NAME, 0, OUT, OUT + 8]), S_OK);
            let info = read_ptr(&mut m, OUT);
            assert_ne!(info, 0);
            assert_eq!(read_ptr(&mut m, OUT + 8), 0);
            // The type's comp: Add, a method; Name with no kind asked for
            // its get; asked for as a method, TYPE_E_TYPEMISMATCH
            // (0x80028CA0); a name it has not, S_OK and nothing.
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetTypeComp", &[info, 0x5400]), S_OK);
            let members = read_ptr(&mut m, 0x5400);
            let (hr, owner, kind, add) = bind(&ctx, &mut m, members, "add", u64::from(typelib::INVOKE_FUNC));
            assert_eq!((hr, kind), (S_OK, DESCKIND_FUNCDESC));
            let (memid, _, invoke, count) = funcdesc(&mut m, add);
            assert_eq!((memid, invoke, count), (0x6002_0003, typelib::INVOKE_FUNC, 2), "the dispatch view: a, b; the [retval] the result");
            assert_eq!(call(&ctx, &mut m, "TypeInfo_ReleaseFuncDesc", &[owner, add]), S_OK);
            let (hr, _, kind, name) = bind(&ctx, &mut m, members, "Name", 0);
            assert_eq!((hr, kind, m.memory.read_u32(name as u32 + invkind)), (S_OK, DESCKIND_FUNCDESC, Some(typelib::INVOKE_PROPERTYGET)));
            assert_eq!(bind(&ctx, &mut m, members, "Name", u64::from(typelib::INVOKE_FUNC)), (0x8002_8CA0, 0, DESCKIND_NONE, 0));
            assert_eq!(bind(&ctx, &mut m, members, "Nothing", 0), (S_OK, 0, DESCKIND_NONE, 0));
            // The arguments' DISPIDs: their places.
            assert_eq!(ids(&ctx, &mut m, info, &["Add", "b", "a"]), (S_OK, vec![0x6002_0003, 1, 0]));
            // IDispatch::Invoke with them, named (the VARIANTs in any
            // order), and one named beside one positional.
            assert_eq!(call(&ctx, &mut m, "CreateStdDispatch", &[0, INSTANCE, info, 0x3F00]), S_OK);
            let dispatch = read_ptr(&mut m, 0x3F00);
            m.memory.write_bytes(0x3F10, &[0; 16]).unwrap();
            let invoke = |m: &mut Object, args: &[(u16, u64)], named: &[i32]| {
                m.calls.clear();
                m.memory.write_u32(0x6A00, 0xEEEE).unwrap();
                let p = params(m, args, named);
                call(&ctx, m, "StdDispatch_Invoke", &[dispatch, 0x6002_0003, 0x3F10, 0x409, 1, p, 0x6800, 0x6900, 0x6A00])
            };
            m.reply = Some(23u32.to_le_bytes().to_vec());
            assert_eq!(invoke(&mut m, &[(vt::I4, 3), (vt::I4, 2)], &[1, 0]), S_OK);
            assert_eq!((m.calls[0].0, &m.calls[0].1[..3]), (0xF00A, &[INSTANCE, 2, 3][..]), "a = 2, b = 3");
            assert_eq!(result(&mut m), (vt::I4, 23));
            assert_eq!(invoke(&mut m, &[(vt::I4, 4), (vt::I4, 5)], &[1]), S_OK);
            assert_eq!(&m.calls[0].1[..3], &[INSTANCE, 5, 4], "b named = 4, a positional = 5");
            // A named DISPID no parameter has: DISP_E_PARAMNOTFOUND,
            // argerr untouched; more arguments than parameters:
            // DISP_E_BADPARAMCOUNT, whatever their DISPIDs.
            assert_eq!(invoke(&mut m, &[(vt::I4, 3), (vt::I4, 2)], &[0, 5]), DISP_E_PARAMNOTFOUND);
            assert_eq!(m.memory.read_u32(0x6A00), Some(0xEEEE));
            assert_eq!(invoke(&mut m, &[(vt::I4, 3), (vt::I4, 2), (vt::I4, 1)], &[0, 1, 5]), DISP_E_BADPARAMCOUNT);
            assert!(m.calls.is_empty(), "nothing called");
        }
    }

    /// An old automation server's object: CreateDispTypeInfo describes
    /// it, DispGetIDsOfNames and DispInvoke answer its IDispatch as
    /// Windows answered the same INTERFACEDATA (oleaut624.c's `disp`
    /// lines: `long Add(long a, long b)` at DISPID 1, `BSTR Name` 2).
    #[test]
    fn create_disp_type_info_answers_dispatch_calls_as_windows_does() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, _) = setup(ptr);
            let data = interface_data(&mut m);
            assert_eq!(call(&ctx, &mut m, "CreateDispTypeInfo", &[data, 0x409, OUT]), S_OK);
            let info = read_ptr(&mut m, OUT);
            assert_eq!(ids(&ctx, &mut m, info, &["Add", "b", "a"]), (S_OK, vec![1, 1, 0]));
            assert_eq!(ids(&ctx, &mut m, info, &["ADD"]), (S_OK, vec![1]));
            assert_eq!(ids(&ctx, &mut m, info, &["Name"]), (S_OK, vec![2]));
            assert_eq!(ids(&ctx, &mut m, info, &["Nothing"]), (DISP_E_UNKNOWNNAME, vec![-1]));
            assert_eq!(ids(&ctx, &mut m, info, &["Add", "c"]), (DISP_E_UNKNOWNNAME, vec![1, -1]));
            m.result = 23;
            let invoke = |m: &mut Object, memid: u64, flags: u64, args: &[(u16, u64)], named: &[i32]| {
                m.calls.clear();
                m.memory.write_u32(0x6A00, 0xEEEE).unwrap();
                let p = params(m, args, named);
                let hr = call(&ctx, m, "DispInvoke", &[INSTANCE, info, memid, flags, p, 0x6800, 0x6900, 0x6A00]);
                let called = m.calls.first().map(|c| (c.0, c.1[1..].to_vec()));
                (hr, m.memory.read_u32(0x6A00).unwrap(), called)
            };
            let add = |a: u64, b: u64| Some((0xF003, vec![a, b]));
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3), (vt::I4, 2)], &[]), (S_OK, 0xEEEE, add(2, 3)), "positional");
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3), (vt::I4, 2)], &[1, 0]), (S_OK, 0xEEEE, add(2, 3)), "named");
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 4), (vt::I4, 5)], &[1]), (S_OK, 0xEEEE, add(5, 4)), "named and positional");
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3), (vt::I4, 2)], &[0, 5]), (DISP_E_PARAMNOTFOUND, 0xEEEE, None));
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3)], &[5]), (DISP_E_BADPARAMCOUNT, 0xEEEE, None), "one argument for two");
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3), (vt::I4, 2), (vt::I4, 1)], &[0, 1, 5]), (DISP_E_BADPARAMCOUNT, 0xEEEE, None));
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::I4, 3), (vt::I4, 2)], &[1, 1]), (DISP_E_PARAMNOTFOUND, 0xEEEE, None), "b twice, a missing");
            let seven = u64::from(alloc_bstr(&ctx, &mut m, "7"));
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::BSTR, seven), (vt::I4, 1)], &[]), (S_OK, 0xEEEE, add(1, 7)), "a string for a long");
            let x = u64::from(alloc_bstr(&ctx, &mut m, "x"));
            assert_eq!(invoke(&mut m, 1, 1, &[(vt::BSTR, x), (vt::I4, 1)], &[]), (DISP_E_TYPEMISMATCH, 0, None), "argerr: rgvarg[0]");
            for count in [3usize, 1, 0] {
                let args = vec![(vt::I4, 1u64); count];
                assert_eq!(invoke(&mut m, 1, 1, &args, &[]), (DISP_E_BADPARAMCOUNT, 0xEEEE, None), "{count} arguments");
            }
            assert_eq!(invoke(&mut m, 99, 1, &[], &[]).0, DISP_E_MEMBERNOTFOUND);
            assert_eq!(invoke(&mut m, 2, 2, &[], &[]).2, Some((0xF004, vec![])), "Name's get");
            assert_eq!(invoke(&mut m, 2, 1, &[], &[]).0, DISP_E_MEMBERNOTFOUND, "Name as a method");
            assert_eq!(invoke(&mut m, 2, 3, &[], &[]).0, S_OK, "as a method or a get");
            assert_eq!(invoke(&mut m, 1, 2, &[(vt::I4, 3), (vt::I4, 2)], &[]).0, DISP_E_MEMBERNOTFOUND, "Add as a get");
            // No ITypeComp, the coclass's nor its interface's.
            m.memory.write_ptr(0x5400, 0x77).unwrap();
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetTypeComp", &[info, 0x5400]), 0x8000_4001);
            assert_eq!(read_ptr(&mut m, 0x5400), 0);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetRefTypeOfImplType", &[info, 0, OUT]), S_OK);
            let href = u64::from(m.memory.read_u32(OUT as u32).unwrap());
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetRefTypeInfo", &[info, href, OUT]), S_OK);
            let interface = read_ptr(&mut m, OUT);
            assert_eq!(call(&ctx, &mut m, "TypeInfo_GetTypeComp", &[interface, 0x5400]), 0x8000_4001);
        }
    }

    /// DispGetParam, with which an event sink's own Invoke reads its
    /// arguments: rgvarg {"12" named DISPID 2, 70000, 2.5}, two
    /// positional (oleaut624.c's `getparam` lines).
    #[test]
    fn disp_get_param_finds_named_then_positional_arguments_and_converts_them() {
        for ptr in [4u32, 8] {
            let (ctx, mut m, _) = setup(ptr);
            let twelve = u64::from(alloc_bstr(&ctx, &mut m, "12"));
            let p = params(&mut m, &[(vt::BSTR, twelve), (vt::I4, 70000), (vt::R8, 2.5f64.to_bits())], &[2]);
            let get = |m: &mut Object, position: u64, kind: u16| {
                m.memory.write_bytes(0x6800, &[0; 24]).unwrap();
                m.memory.write_u32(0x6A00, 0xEEEE).unwrap();
                let hr = call(&ctx, m, "DispGetParam", &[p, position, u64::from(kind), 0x6800, 0x6A00]);
                let (vt, data) = result(m);
                let data = if vt == vt::BSTR { u64::from(read_bstr(m, data).parse::<f64>().unwrap_or(-1.0).to_bits()) } else { data };
                (hr, m.memory.read_u32(0x6A00).unwrap(), vt, data)
            };
            assert_eq!(get(&mut m, 0, vt::I4), (S_OK, 0xEEEE, vt::I4, 2), "2.5 to the even 2");
            assert_eq!(get(&mut m, 1, vt::I4), (S_OK, 0xEEEE, vt::I4, 70000));
            assert_eq!(get(&mut m, 1, vt::I2), (0x8002_000A, 1, 0, 0), "DISP_E_OVERFLOW, argerr its place in rgvarg");
            assert_eq!(get(&mut m, 2, vt::I4), (S_OK, 0xEEEE, vt::I4, 12), "the named one");
            assert_eq!(get(&mut m, 2, vt::BSTR), (S_OK, 0xEEEE, vt::BSTR, 12f64.to_bits()));
            assert_eq!(get(&mut m, 0, vt::BSTR), (S_OK, 0xEEEE, vt::BSTR, 2.5f64.to_bits()));
            assert_eq!(get(&mut m, 3, vt::I4), (DISP_E_PARAMNOTFOUND, 0xEEEE, 0, 0), "argerr untouched");
            assert_eq!(get(&mut m, 0, vt::DISPATCH), (DISP_E_TYPEMISMATCH, 2, 0, 0));
            assert_eq!(get(&mut m, 0, vt::VARIANT), (DISP_E_TYPEMISMATCH, 2, 0, 0));
            // A named DISPID 1 comes before the positional argument 1.
            m.memory.write_u32(0x6300, 1).unwrap();
            assert_eq!(get(&mut m, 1, vt::I4), (S_OK, 0xEEEE, vt::I4, 12));
            // None named: three positional, the last VARIANT the first.
            let p0 = params(&mut m, &[(vt::BSTR, twelve), (vt::I4, 70000), (vt::R8, 2.5f64.to_bits())], &[]);
            assert_eq!(p0, p);
            assert_eq!(get(&mut m, 0, vt::I4).3, 2);
            assert_eq!(get(&mut m, 2, vt::I4).3, 12);
            assert_eq!(call(&ctx, &mut m, "DispGetParam", &[p, 0, u64::from(vt::I4), 0, 0x6A00]), E_INVALIDARG);
        }
    }

    fn read_bstr(m: &mut Object, at: u64) -> String {
        super::super::testing::read_wide(&mut m.memory, at as u32)
    }

    /// A program reading a type of a library ADO-like (USERLIB, whose
    /// IThing derives from THINGLIB's IThing, as ADO's types derive from
    /// stdole's): LoadRegTypeLib, then GetRefTypeInfo of the base finds it
    /// in the registered THINGLIB. A library whose import is not
    /// registered: TYPE_E_CANTLOADLIBRARY, its file there or not (Windows,
    /// oleaut624.c's `import` lines).
    #[test]
    fn a_registered_library_importing_another_finds_its_types_there() {
        let root = crate::win32::crt::TestDir::drive("typecomp-adolike").kept();
        for dir in ["Thing", "User"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("Thing/thing.tlb"), library(3)).unwrap();
        std::fs::write(root.join("User/user.tlb"), library_importing(3, "USERLIB", 0xB0, [0xA1; 16], [0xA0; 16], 0x0002_0001)).unwrap();
        std::fs::write(root.join("User/other.tlb"), library_importing(3, "OTHERLIB", 0xB8, [0xC1; 16], [0xC0; 16], 0x0002_0001)).unwrap();
        let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib";
        crate::win32::registry::set_string(&format!("{classes}\\{{A0A0A0A0-A0A0-A0A0-A0A0-A0A0A0A0A0A0}}\\1.2\\0\\win64"), "", b"C:\\Thing\\thing.tlb");
        crate::win32::registry::set_string(&format!("{classes}\\{{B0B0B0B0-B0B0-B0B0-B0B0-B0B0B0B0B0B0}}\\1.2\\0\\win64"), "", b"C:\\User\\user.tlb");
        crate::win32::registry::set_string(&format!("{classes}\\{{B8B8B8B8-B8B8-B8B8-B8B8-B8B8B8B8B8B8}}\\1.2\\0\\win64"), "", b"C:\\User\\other.tlb");
        let (ctx, mut m, _) = setup(8);
        // The base of USERLIB's IThing (its vtable interface's first).
        let base = |m: &mut Object, libid: u8| {
            m.memory.write_bytes(0x5000, &[libid; 16]).unwrap();
            assert_eq!(call(&ctx, m, "LoadRegTypeLib", &[0x5000, 1, 2, 0, OUT]), S_OK);
            let lib = read_ptr(m, OUT);
            m.memory.write_bytes(0x5000, &[libid + 1; 16]).unwrap();
            assert_eq!(call(&ctx, m, "TypeLib_GetTypeInfoOfGuid", &[lib, 0x5000, OUT]), S_OK);
            let thing = read_ptr(m, OUT);
            assert_eq!(call(&ctx, m, "TypeInfo_GetRefTypeInfo", &[thing, 0xFFFF_FFFE, OUT]), S_OK);
            let interface = read_ptr(m, OUT);
            assert_eq!(call(&ctx, m, "TypeInfo_GetRefTypeOfImplType", &[interface, 0, OUT]), S_OK);
            let href = u64::from(m.memory.read_u32(OUT as u32).unwrap());
            assert_eq!(href & 1, 1, "an imported type's");
            m.memory.write_ptr(OUT as u32, 0x77).unwrap();
            let hr = call(&ctx, m, "TypeInfo_GetRefTypeInfo", &[interface, href, OUT]);
            (hr, read_ptr(m, OUT))
        };
        let (hr, found) = base(&mut m, 0xB0);
        assert_eq!(hr, S_OK);
        let name = |m: &mut Object, call_name: &str, object: u64| {
            assert_eq!(call(&ctx, m, call_name, &[object, u64::MAX >> 32, 0x5800, 0, 0, 0]), S_OK);
            let bstr = read_ptr(m, 0x5800);
            read_bstr(m, bstr)
        };
        assert_eq!(name(&mut m, "TypeInfo_GetDocumentation", found), "IThing");
        assert_eq!(call(&ctx, &mut m, "TypeInfo_GetContainingTypeLib", &[found, 0x5400, 0x5408]), S_OK);
        assert_eq!(m.memory.read_u32(0x5408), Some(0), "its index there");
        let thinglib = read_ptr(&mut m, 0x5400);
        assert_eq!(name(&mut m, "TypeLib_GetDocumentation", thinglib), "THINGLIB");
        // OTHERLIB imports from a library nobody registered.
        assert_eq!(base(&mut m, 0xB8), (0x8002_9C4A, 0));
        m.memory.write_bytes(0x5000, &[0xC0; 16]).unwrap();
        assert_eq!(call(&ctx, &mut m, "LoadRegTypeLib", &[0x5000, 1, 2, 0, OUT]), 0x8002_801D, "TYPE_E_LIBNOTREGISTERED");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ── An event sink, through a control's connection point ──────────

    const CONTROL: u64 = 0x9000;
    const POINT: u64 = 0x9200;
    const SINK: u64 = 0x9400;
    /// The program's own methods: the control's IConnectionPointContainer,
    /// its IConnectionPoint (DThingEvents'), the host's event sink.
    const PROGRAM: u64 = 0xC000_0000;
    const CPC: [u64; 5] = [PROGRAM, PROGRAM + 1, PROGRAM + 2, PROGRAM + 3, PROGRAM + 4];
    const CP: [u64; 8] = [PROGRAM + 0x10, PROGRAM + 0x11, PROGRAM + 0x12, PROGRAM + 0x13, PROGRAM + 0x14, PROGRAM + 0x15, PROGRAM + 0x16, PROGRAM + 0x17];
    const SINK_METHODS: [u64; 7] = [PROGRAM + 0x20, PROGRAM + 0x21, PROGRAM + 0x22, PROGRAM + 0x23, PROGRAM + 0x24, PROGRAM + 0x25, PROGRAM + 0x26];
    const DIID_EVENTS: [u8; 16] = [0xA2; 16];

    /// A process whose guest calls run: a call to one of OTW's methods
    /// (at the address its vtable has) goes back into OTW as it does in a
    /// real process, a call to one of the program's runs it here.
    struct World {
        memory: Sparse,
        ctx: ApiContext,
        names: std::collections::HashMap<u64, &'static str>,
        /// The control's advised sinks, by cookie.
        sinks: Vec<u64>,
        /// The host's sink: the DISPID it handles as Changed (from
        /// GetIDsOfNames), what it was given, its references.
        changed: i32,
        heard: Vec<(i32, u64, Vec<u64>)>,
        sink_refs: u32,
    }

    impl GuestMemory for World {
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
            if let Some(name) = self.names.get(&func).copied() {
                let ctx = self.ctx.clone();
                return super::super::call(&ctx, self, name, args).and_then(|outcome| outcome.wide);
            }
            Some(self.program(func, args))
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
    }

    impl World {
        fn new(ptr: u32) -> (World, u64) {
            let mut ctx = ApiContext::default();
            let mut builtin = std::collections::HashMap::new();
            let mut names = std::collections::HashMap::new();
            let all = typeinfo::METHODS.iter().chain(typeinfo::STD_DISPATCH_METHODS).chain(typelib::METHODS).chain(METHODS);
            for (n, name) in all.enumerate() {
                let at = 0xE000_0000u32 + 16 * n as u32;
                builtin.insert((*name).to_string(), at);
                names.insert(u64::from(at), *name);
            }
            ctx.builtin = std::rc::Rc::new(builtin);
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut world = World { memory: Sparse::new(ptr), ctx: ctx.clone(), names, sinks: Vec::new(), changed: -1, heard: Vec::new(), sink_refs: 1 };
            let index = typeinfo::add_library(&ctx, typelib::parse(&library(if ptr == 8 { 3 } else { 1 })).unwrap());
            let lib = u64::from(typelib::new_object(&ctx, &mut world, index));
            for (object, vtable, methods) in [(CONTROL, 0x9100u64, &CPC[..]), (POINT, 0x9300, &CP[..]), (SINK, 0x9500, &SINK_METHODS[..])] {
                write_ptr(&mut world, object, vtable);
                for (n, &method) in methods.iter().enumerate() {
                    write_ptr(&mut world, vtable + n as u64 * u64::from(ptr), method);
                }
            }
            (world, lib)
        }

        /// One of OTW's calls, as the program makes it.
        fn api(&mut self, name: &str, args: &[u64]) -> u64 {
            let ctx = self.ctx.clone();
            super::super::call(&ctx, self, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
        }

        /// `object`'s method `slot` called, as the program calls it.
        fn method(&mut self, object: u64, slot: u64, args: &[u64]) -> u64 {
            let ptr = u64::from(self.ptr_size());
            let vtable = read_ptr(self, object);
            let function = read_ptr(self, vtable + slot * ptr);
            let mut all = vec![object];
            all.extend_from_slice(args);
            self.call_guest_at(function, &all).unwrap() & 0xFFFF_FFFF
        }

        fn iid_at(&mut self, at: u64) -> Vec<u8> {
            self.memory.read_bytes(at as u32, 16).unwrap()
        }

        /// The program's methods.
        fn program(&mut self, func: u64, a: &[u64]) -> u64 {
            const CONNECT_E_NOCONNECTION: u64 = 0x8004_0200;
            match func {
                // The control: QueryInterface (itself), AddRef, Release,
                // EnumConnectionPoints, FindConnectionPoint(iid, &point).
                f if f == CPC[0] => {
                    write_ptr(self, a[2], CONTROL);
                    S_OK
                }
                f if f == CPC[1] || f == CPC[2] => 1,
                f if f == CPC[4] => {
                    let found = self.iid_at(a[1]) == DIID_EVENTS;
                    write_ptr(self, a[2], if found { POINT } else { 0 });
                    if found { S_OK } else { CONNECT_E_NOCONNECTION }
                }
                // Its connection point: Advise(sink, &cookie) asks the sink
                // for the events' interface, else IDispatch, and keeps it;
                // Unadvise(cookie) releases it.
                f if f == CP[5] => {
                    let (sink, out) = (a[1], a[2]);
                    for iid in [DIID_EVENTS, typeinfo::IID_IDISPATCH] {
                        self.memory.write_bytes(0xA000, &iid).unwrap();
                        if self.method(sink, 0, &[0xA000, 0xA010]) == S_OK {
                            let held = read_ptr(self, 0xA010);
                            self.sinks.push(held);
                            self.memory.write_u32(out as u32, self.sinks.len() as u32).unwrap();
                            return S_OK;
                        }
                    }
                    CONNECT_E_NOCONNECTION
                }
                f if f == CP[6] => {
                    let Some(sink) = self.sinks.get_mut(a[1] as usize - 1).map(std::mem::take) else { return CONNECT_E_NOCONNECTION };
                    self.method(sink, 2, &[]);
                    S_OK
                }
                f if CP.contains(&f) => 0x8000_4001,
                // The host's sink: QueryInterface (DThingEvents, IDispatch,
                // IUnknown: itself), AddRef, Release; Invoke runs its
                // handler for Changed, which reads `what` with
                // DispGetParam as C hosts do.
                f if f == SINK_METHODS[0] => {
                    let iid = self.iid_at(a[1]);
                    if iid == DIID_EVENTS || iid == typeinfo::IID_IDISPATCH || iid == typeinfo::IID_IUNKNOWN {
                        self.sink_refs += 1;
                        write_ptr(self, a[2], SINK);
                        S_OK
                    } else {
                        write_ptr(self, a[2], 0);
                        E_NOINTERFACE
                    }
                }
                f if f == SINK_METHODS[1] => {
                    self.sink_refs += 1;
                    u64::from(self.sink_refs)
                }
                f if f == SINK_METHODS[2] => {
                    self.sink_refs -= 1;
                    u64::from(self.sink_refs)
                }
                f if f == SINK_METHODS[6] => {
                    // (dispid, riid, lcid, flags, params, &result, &excepinfo, &argerr)
                    let dispid = a[1] as i32;
                    if dispid != self.changed {
                        return DISP_E_MEMBERNOTFOUND;
                    }
                    let hr = self.api("DispGetParam", &[a[5], 0, u64::from(vt::I4), 0xA100, 0xA120]);
                    let what = u64::from(self.memory.read_u32(0xA108).unwrap());
                    self.heard.push((dispid, hr, vec![a[3], a[4], what]));
                    hr
                }
                _ => panic!("no program method at {func:#x}"),
            }
        }

        /// The control fires Changed(what) at each advised sink: IDispatch::
        /// Invoke(1, IID_NULL, lcid, DISPATCH_METHOD, {what}); the answers.
        fn fire(&mut self, what: u32) -> Vec<u64> {
            let ptr = self.ptr_size();
            let size = if ptr == 8 { 24 } else { 16 };
            self.memory.write_bytes(0xB100, &vec![0; size]).unwrap();
            self.memory.write_bytes(0xB100, &vt::I4.to_le_bytes()).unwrap();
            self.memory.write_u32(0xB108, what).unwrap();
            write_ptr(self, 0xB000, 0xB100);
            write_ptr(self, 0xB000 + u64::from(ptr), 0);
            self.memory.write_u32(0xB000 + 2 * ptr, 1).unwrap();
            self.memory.write_u32(0xB000 + 2 * ptr + 4, 0).unwrap();
            self.memory.write_bytes(0xB200, &[0; 16]).unwrap();
            let sinks: Vec<u64> = self.sinks.iter().copied().filter(|&s| s != 0).collect();
            sinks.into_iter().map(|sink| self.method(sink, 6, &[1, 0xB200, 0x409, 1, 0xB000, 0, 0, 0])).collect()
        }
    }

    /// A host sinking a control's events (VB, an MFC or ATL container):
    /// the control's coclass names its [default, source] interface, a
    /// pure dispinterface, whose GUID FindConnectionPoint takes and whose
    /// member names give the handlers their DISPIDs; the sink is advised
    /// and the control's Invoke reaches its handler, which reads the
    /// argument with DispGetParam. A sink made with CreateStdDispatch
    /// over the dispinterface answers DISP_E_MEMBERNOTFOUND, as Windows'
    /// does: it cannot call a dispinterface's member (oleaut624.c's
    /// `event` lines).
    #[test]
    fn an_event_sink_is_advised_on_the_controls_connection_point_and_fired_with_invoke() {
        for ptr in [4u32, 8] {
            let (mut w, lib) = World::new(ptr);
            let (kind_at, words_at, [funckind, _, count], _) = layout(ptr);
            // The coclass, through the library's vtable as the program
            // calls it.
            assert_eq!(w.method(lib, 4, &[3, 0x8000]), S_OK, "ITypeLib::GetTypeInfo(3): Thing");
            let thing = read_ptr(&mut w, 0x8000);
            // Its implemented interfaces: the second is [default, source].
            assert_eq!(w.method(thing, 9, &[1, 0x8010]), S_OK, "GetImplTypeFlags");
            assert_eq!(w.memory.read_u32(0x8010), Some(3));
            assert_eq!(w.method(thing, 8, &[1, 0x8010]), S_OK, "GetRefTypeOfImplType");
            let href = u64::from(w.memory.read_u32(0x8010).unwrap());
            assert_eq!(w.method(thing, 14, &[href, 0x8020]), S_OK, "GetRefTypeInfo");
            let events = read_ptr(&mut w, 0x8020);
            assert_eq!(w.method(events, 3, &[0x8030]), S_OK, "GetTypeAttr");
            let attr = read_ptr(&mut w, 0x8030) as u32;
            assert_eq!(w.memory.read_bytes(attr, 16).unwrap(), DIID_EVENTS);
            assert_eq!(w.memory.read_u32(attr + kind_at), Some(typelib::TKIND_DISPATCH));
            let words = w.memory.read_bytes(attr + words_at, 12).unwrap();
            assert_eq!((words[0], words[4], u16::from_le_bytes([words[10], words[11]])), (1, 1, 0x1000), "cFuncs, cImplTypes, TYPEFLAG_FDISPATCHABLE");
            assert_eq!(w.method(events, 19, &[u64::from(attr)]), 0, "ReleaseTypeAttr");
            // The handlers' DISPIDs: Changed 1, its argument `what` 0;
            // IDispatch's own Invoke is a name of it too (0x60010003).
            for (n, name) in ["Changed", "what", "Invoke"].iter().enumerate() {
                w.memory.write_bytes(0x8100 + 0x40 * n as u32, &wide(name)).unwrap();
                write_ptr(&mut w, 0x8200 + u64::from(ptr) * n as u64, 0x8100 + 0x40 * n as u64);
            }
            assert_eq!(w.method(events, 10, &[0x8200, 2, 0x8300]), S_OK, "GetIDsOfNames");
            assert_eq!((w.memory.read_u32(0x8300), w.memory.read_u32(0x8304)), (Some(1), Some(0)));
            w.changed = 1;
            assert_eq!(w.method(events, 10, &[0x8200 + u64::from(ptr) * 2, 1, 0x8300]), S_OK);
            assert_eq!(w.memory.read_u32(0x8300), Some(0x6001_0003));
            // Its comp binds Changed (FUNC_DISPATCH) and Invoke
            // (IDispatch's, FUNC_PUREVIRTUAL, eight parameters).
            assert_eq!(w.method(events, 4, &[0x8400]), S_OK, "GetTypeComp");
            let comp = read_ptr(&mut w, 0x8400);
            for (name, kind, params) in [("Changed", typelib::FUNC_DISPATCH, 1u8), ("Invoke", typelib::FUNC_PUREVIRTUAL, 8)] {
                w.memory.write_bytes(0x8500, &wide(name)).unwrap();
                assert_eq!(w.method(comp, 3, &[0x8500, 0, 0, 0x8600, 0x8610, 0x8620]), S_OK);
                assert_eq!(w.memory.read_u32(0x8610), Some(DESCKIND_FUNCDESC));
                let desc = read_ptr(&mut w, 0x8620) as u32;
                assert_eq!((w.memory.read_u32(desc + funckind), w.memory.read_bytes(desc + count, 1).unwrap()[0]), (Some(kind), params), "{name}");
            }
            // The control's connection point for that GUID; Advise.
            w.memory.write_bytes(0x8700, &DIID_EVENTS).unwrap();
            w.memory.write_bytes(0x8710, &[0x3C; 16]).unwrap();
            assert_eq!(w.method(CONTROL, 4, &[0x8710, 0x8720]), 0x8004_0200, "CONNECT_E_NOCONNECTION for another");
            assert_eq!(w.method(CONTROL, 4, &[0x8700, 0x8720]), S_OK);
            let point = read_ptr(&mut w, 0x8720);
            assert_eq!(w.method(point, 5, &[SINK, 0x8730]), S_OK, "Advise");
            assert_eq!(w.memory.read_u32(0x8730), Some(1));
            // Fired: the handler heard Changed(7), a method, the argument
            // read with DispGetParam.
            assert_eq!(w.fire(7), [S_OK]);
            assert_eq!(w.heard, [(1, S_OK, vec![0x409, 1, 7])]);
            // A second sink: a standard dispatch object over the
            // dispinterface. Advised (the control asks it for IDispatch),
            // fired: DISP_E_MEMBERNOTFOUND, the object behind it never
            // called.
            assert_eq!(w.api("CreateStdDispatch", &[0, SINK, events, 0x8800]), S_OK);
            let standard = read_ptr(&mut w, 0x8800);
            assert_eq!(w.method(point, 5, &[standard, 0x8730]), S_OK);
            assert_eq!(w.memory.read_u32(0x8730), Some(2));
            w.heard.clear();
            assert_eq!(w.fire(9), [S_OK, DISP_E_MEMBERNOTFOUND]);
            assert_eq!(w.heard, [(1, S_OK, vec![0x409, 1, 9])], "only the host's own sink heard it");
            // Unadvised: the sinks released, nothing fired at them.
            assert_eq!(w.method(point, 6, &[1]), S_OK);
            assert_eq!(w.method(point, 6, &[2]), S_OK);
            assert_eq!(w.sink_refs, 1, "the host's sink back to its own reference");
            assert_eq!(w.fire(3), Vec::<u64>::new());
            assert_eq!(w.method(standard, 2, &[]), 0, "the standard dispatch object's last reference");
        }
    }
}
