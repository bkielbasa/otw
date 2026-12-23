//! `psmidl` against proxy file lists and format strings laid out as a
//! MIDL-generated proxy/stub DLL has them (Microsoft's NDR format string
//! documentation), for 32- and 64-bit DLLs, `/Oicf` (with and without the
//! header's extensions) and `/Oi` (#1672).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::psreg::{self, IID_IDISPATCH, IID_IUNKNOWN};
use crate::win32::nt6::testing::Sparse;
use crate::win32::registry;

const IID_AT: u32 = 0x1000;
const DELEGATED_AT: u32 = 0x1010;
const CLSID_AT: u32 = 0x1020;
const PROCS: u32 = 0x2000;
const OFFSETS: u32 = 0x3000;
const TYPES: u32 = 0x3800;
const DESC: u32 = 0x4000;
const SERVER: u32 = 0x4100;
const STUB: u32 = 0x4200;
const STUBS: u32 = 0x4300;
const DELEGATES: u32 = 0x4340;
const FILE: u32 = 0x4400;
const LIST: u32 = 0x4500;

/// {16721672-1672-1672-1672-16721672AA0n}
const fn test_iid(last: u8) -> [u8; 16] {
    [0x72, 0x16, 0x72, 0x16, 0x72, 0x16, 0x72, 0x16, 0x16, 0x72, 0x16, 0x72, 0x16, 0x72, 0xAA, last]
}

/// A parameter of an `/Oicf` procedure: attributes, stack offset, base
/// type or type offset.
fn param(attr: u16, offset: u32, ty: u16) -> Vec<u8> {
    [attr.to_le_bytes(), (offset as u16).to_le_bytes(), ty.to_le_bytes()].concat()
}

/// An `/Oicf` procedure: FC_AUTO_HANDLE, object, Oi2, RPC flags; its
/// number, stack size, Oi2 flags, extension (empty: none) and parameters.
fn oicf(number: u16, stack: u32, oi2: u8, ext: &[u8], params: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x33, 0x6c, 0, 0, 0, 0];
    out.extend_from_slice(&number.to_le_bytes());
    out.extend_from_slice(&(stack as u16).to_le_bytes());
    out.extend_from_slice(&[8, 0, 8, 0, oi2, params.len() as u8]);
    out.extend_from_slice(ext);
    for p in params {
        out.extend_from_slice(p);
    }
    out
}

/// The extension: its size, flags, hints (a 64-bit one's with the
/// floating-point argument mask).
fn ext(p: u32, mask: u16) -> Vec<u8> {
    let mut out = vec![if p == 8 { 10 } else { 8 }, 1, 0, 0, 0, 0, 0, 0];
    if p == 8 {
        out.extend_from_slice(&mask.to_le_bytes());
    }
    out
}

const IN_BASE: u16 = 0x48;
const RETURN: u16 = 0x70;
const OUT_LONG: u16 = 0x2150;
const FC_LONG: u16 = 0x08;

/// The type format string: an [in] IUnknown* at 2, an [out, iid_is(riid at
/// `p`)] void** at 20, an [in, out] IDispatch** at 32, a GUID at 54.
fn types(p: u32) -> Vec<u8> {
    let mut out = vec![0, 0, 0x2f, 0x5a];
    out.extend_from_slice(&IID_IUNKNOWN);
    out.extend_from_slice(&[0x11, 0x14, 0x02, 0x00, 0x2f, 0x5c, 0x28, 0x00]);
    out.extend_from_slice(&(p as u16).to_le_bytes());
    out.extend_from_slice(&[0x01, 0x00]);
    out.extend_from_slice(&[0x11, 0x10, 0x02, 0x00, 0x2f, 0x5a]);
    out.extend_from_slice(&IID_IDISPATCH);
    out.extend_from_slice(&[0x15, 0x03, 0x10, 0x00]);
    out
}

/// A proxy DLL's list in `m`: one file of one interface (`iid`, its
/// methods' procedures by vtable slot from 3, None a delegated one), a
/// stub descriptor of `version`, the IID it delegates to.
fn dll(m: &mut Sparse, iid: &[u8; 16], version: u32, procs: &[Option<Vec<u8>>], delegated: Option<[u8; 16]>) -> u64 {
    let p = m.ptr_size();
    m.write_bytes(IID_AT, iid).unwrap();
    let mut format = Vec::new();
    for (index, proc) in procs.iter().enumerate() {
        let offset = match proc {
            Some(bytes) => {
                let at = format.len() as u16;
                format.extend_from_slice(bytes);
                at
            }
            None => 0xFFFF,
        };
        m.write_bytes(OFFSETS + 2 * (index as u32 + 3), &offset.to_le_bytes()).unwrap();
    }
    m.write_bytes(PROCS, &format).unwrap();
    m.write_bytes(TYPES, &types(p)).unwrap();
    // MIDL_STUB_DESC: the type format string the ninth pointer, Version
    // after fCheckBounds.
    m.write_ptr(DESC + 8 * p, u64::from(TYPES)).unwrap();
    m.write_u32(DESC + 9 * p + 4, version).unwrap();
    // MIDL_SERVER_INFO: the stub descriptor, dispatch table, procedures,
    // offsets.
    m.write_ptr(SERVER, u64::from(DESC)).unwrap();
    m.write_ptr(SERVER + 2 * p, u64::from(PROCS)).unwrap();
    m.write_ptr(SERVER + 3 * p, u64::from(OFFSETS)).unwrap();
    // CInterfaceStubVtbl's header: &IID, server info, dispatch count.
    m.write_ptr(STUB, u64::from(IID_AT)).unwrap();
    m.write_ptr(STUB + p, u64::from(SERVER)).unwrap();
    m.write_u32(STUB + 2 * p, 3 + procs.len() as u32).unwrap();
    m.write_ptr(STUBS, u64::from(STUB)).unwrap();
    // ProxyFileInfo: proxies, stubs, names, delegated IIDs, lookup,
    // TableSize 1, TableVersion 2.
    m.write_ptr(FILE + p, u64::from(STUBS)).unwrap();
    if let Some(base) = delegated {
        m.write_bytes(DELEGATED_AT, &base).unwrap();
        m.write_ptr(DELEGATES, u64::from(DELEGATED_AT)).unwrap();
        m.write_ptr(FILE + 3 * p, u64::from(DELEGATES)).unwrap();
    }
    m.write_bytes(FILE + 5 * p, &[1, 0, 2, 0]).unwrap();
    m.write_ptr(LIST, u64::from(FILE)).unwrap();
    m.write_ptr(LIST + p, 0).unwrap();
    u64::from(LIST)
}

fn shape(slots: u16, floats: [bool; 4]) -> Option<Shape> {
    Some(Shape { slots, floats })
}

const NONE: [bool; 4] = [false; 4];

/// IFoo's methods as MIDL /Oicf lays them out for a `p`-byte process.
fn oicf_methods(p: u32) -> Vec<Option<Vec<u8>>> {
    // A double: two slots of a 32-bit call, one of a 64-bit one.
    let double = 8;
    vec![
        // Take([in] long a, [in] IUnknown *u, [out] long *n).
        Some(oicf(3, 5 * p, 0x46, &ext(p, 0), &[param(IN_BASE, p, FC_LONG), param(0x0b, 2 * p, 2), param(OUT_LONG, 3 * p, FC_LONG), param(RETURN, 4 * p, FC_LONG)])),
        // Give([in] REFIID riid, [out, iid_is(riid)] void **object).
        Some(oicf(4, 4 * p, 0x46, &ext(p, 0), &[param(0x10a, p, 54), param(0x13, 2 * p, 20), param(RETURN, 3 * p, FC_LONG)])),
        // Mix([in] double d): its mask says XMM1 (2, a double).
        Some(oicf(5, p + double + p, 0x44, &ext(p, 2 << 2), &[param(IN_BASE, p, 0x0c), param(RETURN, p + double, FC_LONG)])),
        // Ping([in] long a, [in] long b), without extensions.
        Some(oicf(6, 4 * p, 0x04, &[], &[param(IN_BASE, p, FC_LONG), param(IN_BASE, 2 * p, FC_LONG), param(RETURN, 3 * p, FC_LONG)])),
        // Swap([in, out] IDispatch **d).
        Some(oicf(7, 3 * p, 0x44, &ext(p, 0), &[param(0x1b, p, 32), param(RETURN, 2 * p, FC_LONG)])),
        // Poke([in] long a) returning nothing.
        Some(oicf(8, 2 * p, 0x40, &ext(p, 0), &[param(IN_BASE, p, FC_LONG)])),
    ]
}

#[test]
fn oicf_procedures_give_each_methods_stack_and_arguments() {
    for p in [4, 8] {
        let mut m = Sparse::new(p);
        let iid = test_iid(1);
        let list = dll(&mut m, &iid, 0x5_0002, &oicf_methods(p), None);
        let (layout, delegated) = layout(&mut m, list, &iid).unwrap();
        assert_eq!(delegated, None);
        let x86 = p == 4;
        assert_eq!(
            layout.methods[3..],
            [
                shape(4, NONE),
                shape(3, NONE),
                // (A 32-bit double two slots; a 64-bit one in XMM1.)
                if x86 { shape(3, NONE) } else { shape(2, [false, true, false, false]) },
                shape(3, NONE),
                shape(2, NONE),
                // (No return value: the whole stack.)
                shape(2, NONE),
            ],
            "{p}-byte pointers"
        );
        assert_eq!(layout.args(3), &[(2, Arg::In(Iid::Of(IID_IUNKNOWN))), (3, Arg::Data { size: 4, input: false, output: true })][..]);
        // The IID another argument points at; the GUID itself a simple
        // structure by reference: its 16 bytes copied in (#1673).
        assert_eq!(layout.args(4), &[(1, Arg::Data { size: 16, input: true, output: false }), (2, Arg::Out(Iid::At(1), false))][..]);
        assert!(layout.args(5).is_empty());
        assert!(layout.args(6).is_empty());
        assert_eq!(layout.args(7), &[(1, Arg::Out(Iid::Of(IID_IDISPATCH), true))][..]);
        // Each argument a value or described: carried to another process.
        assert_eq!(layout.whole[3..], [true; 6], "{p}-byte pointers");
        // Another IID: not in the list.
        assert!(super::layout(&mut m, list, &test_iid(9)).is_none());
    }
}

#[test]
fn oi_procedures_give_each_methods_stack() {
    for p in [4, 8] {
        let mut m = Sparse::new(p);
        let iid = test_iid(2);
        // (/Oi: object, RPC flags or not; the old parameters, `this` not
        // among them.)
        let header = |flags: u8, number: u16, stack: u32| {
            let mut out = vec![0x33, flags];
            if flags & 0x08 != 0 {
                out.extend_from_slice(&[0; 4]);
            }
            out.extend_from_slice(&number.to_le_bytes());
            out.extend_from_slice(&(stack as u16).to_le_bytes());
            out
        };
        let methods = vec![
            // Ping(long a, long b).
            Some([header(0x0c, 3, 4 * p), vec![0x4e, 0x08, 0x4e, 0x08, 0x53, 0x08]].concat()),
            // Take(IUnknown *u): one slot, a type.
            Some([header(0x04, 4, 3 * p), vec![0x4d, 0x01, 0x02, 0x00, 0x53, 0x08]].concat()),
            // Mix(double d).
            Some([header(0x04, 5, if p == 4 { 16 } else { 24 }), vec![0x4e, 0x0c, 0x53, 0x08]].concat()),
        ];
        let list = dll(&mut m, &iid, 0x1_0001, &methods, None);
        let (layout, _) = layout(&mut m, list, &iid).unwrap();
        assert_eq!(layout.methods[3..], [shape(3, NONE), shape(2, NONE), shape(if p == 4 { 3 } else { 2 }, NONE)], "{p}-byte pointers");
        assert!(layout.args.iter().all(Vec::is_empty));
        // (Take's interface not read from its type: not carried to
        // another process, #1673.)
        assert_eq!(layout.whole[3..], [true, false, true], "{p}-byte pointers");
    }
}

/// `iid`'s ProxyStubClsid32 (the machine's classes) names `clsid`.
fn register(iid: &[u8; 16], clsid: &[u8; 16]) -> String {
    let key = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{}\\ProxyStubClsid32", crate::win32::shell::guid_text(iid));
    registry::set_string(&key, "", crate::win32::shell::guid_text(clsid).as_bytes());
    key
}

#[test]
fn a_proxy_dlls_list_tells_psreg_its_interfaces_methods_and_its_delegated_ones() {
    let ctx = crate::win32::ApiContext::default();
    let mut m = Sparse::new(4);
    let iid = test_iid(3);
    let clsid = test_iid(0x33);
    // A dual interface's: IDispatch's four delegated, Ping its own.
    let ping = oicf(7, 16, 0x46, &ext(4, 0), &[param(IN_BASE, 4, FC_LONG), param(IN_BASE, 8, FC_LONG), param(RETURN, 12, FC_LONG)]);
    let list = dll(&mut m, &iid, 0x5_0002, &[None, None, None, None, Some(ping)], Some(IID_IDISPATCH));
    // Its DllGetClassObject hands RPCRT4 the list.
    m.write_bytes(CLSID_AT, &clsid).unwrap();
    let outcome = crate::win32::rpcrt4::dispatch(&ctx, &mut m, "NdrDllGetClassObject", &[CLSID_AT, 0, 0x800, list as u32, 0, 0]).unwrap();
    assert_eq!(outcome.arg_count, 6);
    let key = register(&iid, &clsid);
    let found = psreg::layout(&ctx, &mut m, &iid).unwrap();
    let dispatch = psreg::layout(&ctx, &mut m, &IID_IDISPATCH).unwrap();
    assert_eq!(found.methods[3..7], dispatch.methods[3..7]);
    assert_eq!(found.args(6), dispatch.args(6));
    assert_eq!(found.shape(7), shape(3, NONE));
    registry::delete_key(&key);
}

#[test]
fn a_32_bit_program_calls_a_proxy_dlls_interface_through_its_proxy() {
    use crate::win32::nt6::apartment_world::{World, AUTO, OUT, OUT2};
    // (Where the program has IAuto1622's IID of this test.)
    const MIDL_AT: u64 = 0x780;
    let mut w = World::new(4);
    let clsid = test_iid(0x44);
    let midl = crate::win32::nt6::apartment_world::IMIDL;
    // IAuto1622's Ping([in] long, [in] long, [out] long*) and
    // Mix([in] double, [out] long*), from its proxy DLL.
    let methods = vec![
        Some(oicf(3, 20, 0x46, &ext(4, 0), &[param(IN_BASE, 4, FC_LONG), param(IN_BASE, 8, FC_LONG), param(OUT_LONG, 12, FC_LONG), param(RETURN, 16, FC_LONG)])),
        Some(oicf(4, 20, 0x46, &ext(4, 0), &[param(IN_BASE, 4, 0x0c), param(OUT_LONG, 12, FC_LONG), param(RETURN, 16, FC_LONG)])),
    ];
    let list = dll(&mut w.memory, &midl, 0x5_0002, &methods, None);
    w.memory.write_bytes(MIDL_AT as u32, &midl).unwrap();
    let key = register(&midl, &clsid);
    // No list handed over yet (and no DLL to ask): the object itself, as
    // before #1672.
    w.apartment(1, true);
    w.apartment(2, true);
    let object = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, MIDL_AT, object, 3, 0, 0]), 0);
    w.rewind(stream);
    w.thread = 2;
    assert_eq!(w.api("CoUnmarshalInterface", &[stream, MIDL_AT, OUT]), 0);
    assert_eq!(w.get(OUT), w.face(object, AUTO));
    w.thread = 1;
    // Once the DLL handed its list over: a proxy, its calls run on the
    // owner's thread and take their arguments off the stack.
    let w2 = &mut World::new(4);
    let list2 = dll(&mut w2.memory, &midl, 0x5_0002, &methods, None);
    assert_eq!(list2, list);
    w2.memory.write_bytes(CLSID_AT, &clsid).unwrap();
    w2.memory.write_bytes(MIDL_AT as u32, &midl).unwrap();
    let ctx = w2.ctx.clone();
    crate::win32::rpcrt4::dispatch(&ctx, w2, "NdrDllGetClassObject", &[CLSID_AT, 0, 0, list as u32, 0, 0]).unwrap();
    w2.apartment(1, true);
    w2.apartment(2, true);
    let object = w2.object();
    let stream = w2.stream();
    assert_eq!(w2.api("CoMarshalInterface", &[stream, MIDL_AT, object, 3, 0, 0]), 0);
    w2.rewind(stream);
    w2.thread = 2;
    assert_eq!(w2.api("CoUnmarshalInterface", &[stream, MIDL_AT, OUT]), 0);
    let p = w2.get(OUT);
    assert_ne!(p, w2.face(object, AUTO));
    let ping = w2.through(1, "OleProxy_3", &[p, 3, 4, OUT2]);
    assert_eq!((ping.wide, ping.arg_count, w2.memory.read_u32(OUT2 as u32).unwrap(), w2.ran_on(object)), (Some(0), 4, 34, 1));
    let bits = 2.5f64.to_bits();
    let mix = w2.through(1, "OleProxy_4", &[p, bits & 0xFFFF_FFFF, bits >> 32, OUT2]);
    assert_eq!(mix.arg_count, 4);
    registry::delete_key(&key);
}
