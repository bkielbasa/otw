//! A call's arguments through a proxy against what Windows answered
//! (`com1622.c`, run 51344663274, Server 2025 64-bit; Server 2022's and
//! the 32-bit runs the same): the `arg` lines of
//! `testdata/com1622-windows.txt`, replayed with the probe's objects
//! (`apartment_world`): thread 1 the callee's apartment, thread 2 the
//! caller's, both single-threaded.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::apartment_world::{iid, World, AUTO, DISPATCH, IARGS, OUT, OUT2, PERSIST};
use crate::win32::nt6::proxy;
use crate::win32::GuestMemory;
use crate::win32::nt6::psreg::{self, Arg, Iid, IID_IUNKNOWN};
use crate::win32::nt6::typeinfo::read_ptr;
use crate::win32::nt6::typelib::{self, vt, Func, Param, TypeDesc, TypeInfo, TypeLib};

const OWNER: u32 = 1;
const CALLER: u32 = 2;
/// IID_NULL, IID_IUnknown, and two out slots of the callee's.
const NULL_IID: u64 = 0x1F00;
const UNKNOWN_IID: u64 = 0x1F10;
const ARGS_IID: u64 = 0x1F20;
const CALLEE_OUT: u64 = 0x1F40;
const CALLEE_OUT2: u64 = 0x1F50;
/// The caller's VARIANTs, values, DISPPARAMS and result.
const VARIANTS: u64 = 0x2000;
const N: u64 = 0x2200;
const BS: u64 = 0x2210;
const ARRAY: u64 = 0x2300;
const PARAMS: u64 = 0x2400;
const RESULT: u64 = 0x2500;

fn proxy_call(w: &mut World, name: &str, args: &[u64]) -> u64 {
    w.outcome(name, args).wide.unwrap()
}

fn bstr(w: &mut World, text: &str) -> u64 {
    let ctx = w.ctx.clone();
    u64::from(crate::win32::ole::bstr_from(&ctx, w, text))
}

fn text(w: &mut World, b: u64) -> String {
    let bytes = w.memory.read_u32((b - 4) as u32).unwrap();
    let raw = w.memory.read_bytes(b as u32, bytes as usize).unwrap();
    String::from_utf16_lossy(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
}

fn length(w: &mut World, b: u64) -> u32 {
    w.memory.read_u32((b - 4) as u32).unwrap() / 2
}

fn variant_size(w: &World) -> u64 {
    if w.memory.ptr_size() == 8 {
        24
    } else {
        16
    }
}

fn put_variant(w: &mut World, at: u64, vt: u16, value: u64) {
    w.memory.write_bytes(at as u32, &[0; 24][..variant_size(w) as usize]).unwrap();
    w.memory.write_bytes(at as u32, &vt.to_le_bytes()).unwrap();
    w.put(at + 8, value);
}

fn vt_at(w: &mut World, at: u64) -> u16 {
    let b = w.memory.read_bytes(at as u32, 2).unwrap();
    u16::from_le_bytes([b[0], b[1]])
}

fn same(seen: u64, passed: u64) -> &'static str {
    match seen {
        0 => "null",
        s if s == passed => "same",
        _ => "copy",
    }
}

/// What a pointer is to the caller's object `object`: one of its own
/// interfaces, or another (a proxy).
fn rel(w: &World, p: u64, object: u64, me: u64) -> &'static str {
    match p {
        0 => "null",
        p if p == me => "self",
        p if w.objects.contains_key(&object) && p >= object && p < object + 0x40 => "obj",
        _ => "other",
    }
}

/// What Windows printed for the case, the words `keep` only.
fn windows(prefix: &str, keep: &[&str]) -> String {
    World::windows(prefix).split(' ').filter(|word| !word.contains('=') || keep.iter().any(|k| word.starts_with(&format!("{k}=")))).collect::<Vec<_>>().join(" ")
}

const VTS: [&str; 7] = ["vt0", "vt1", "vt2", "vt3", "vt4", "vt5", "vt6"];

fn seen(w: &World, key: &str) -> u64 {
    w.seen.get(key).copied().unwrap_or_else(|| panic!("{key}"))
}

/// The probe's callee: IDispatch::Invoke by DISPID, IArgs1622's Take,
/// Give and Back (on the object's IAuto1622 face).
fn callee(w: &mut World, kind: u64, slot: u64, a: &[u64]) -> Option<u64> {
    match (kind, slot) {
        (DISPATCH, 6) => Some(invoke(w, a)),
        (AUTO, 3) => Some(take(w, a)),
        (AUTO, 4) => Some(give(w, a)),
        (AUTO, 5) => Some(back(w, a)),
        _ => None,
    }
}

fn invoke(w: &mut World, a: &[u64]) -> u64 {
    let (this, id, dp, res) = (a[0], a[1], a[5], a[6]);
    w.seen.insert("dp", dp);
    w.seen.insert("res", res);
    let value = u64::from(vt_at(w, res));
    w.seen.insert("res-vt", value);
    let size = variant_size(w);
    match id {
        21 => {
            let v = read_ptr(w, dp);
            w.seen.insert("rgvarg", v);
            let value = u64::from(w.memory.read_u32((dp + 2 * u64::from(w.memory.ptr_size())) as u32).unwrap());
            w.seen.insert("n", value);
            for (i, key) in VTS.iter().enumerate() {
                let value = u64::from(vt_at(w, v + i as u64 * size));
                w.seen.insert(key, value);
            }
            let unk = w.get(v + 8);
            let disp = w.get(v + size + 8);
            w.seen.insert("unk", unk);
            w.seen.insert("disp", disp);
            // Their IUnknown: one for both, the VT_UNKNOWN itself.
            let ctx = w.ctx.clone();
            proxy::query_interface(&ctx, w, unk, UNKNOWN_IID, CALLEE_OUT);
            proxy::query_interface(&ctx, w, disp, UNKNOWN_IID, CALLEE_OUT2);
            let (u0, u1) = (w.get(CALLEE_OUT), w.get(CALLEE_OUT2));
            w.seen.insert("ident", u64::from(u0 != 0 && u0 == u1));
            w.seen.insert("unk-is-v0", u64::from(u0 == unk));
            proxy_call(w, "OleProxy_2", &[u0]);
            proxy_call(w, "OleProxy_2", &[u1]);
            // Kept: an event sink to call later.
            proxy_call(w, "OleProxy_1", &[unk]);
            w.seen.insert("kept", unk);
            let b = w.get(v + 2 * size + 8);
            w.seen.insert("bstr", b);
            let value = u64::from(length(w, b));
            w.seen.insert("bstr-len", value);
            let value = w.get(v + 3 * size + 8);
            w.seen.insert("sa", value);
            let pn = w.get(v + 4 * size + 8);
            w.seen.insert("byref", pn);
            let value = u64::from(w.memory.read_u32(pn as u32).unwrap());
            w.seen.insert("byref-value", value);
            w.memory.write_u32(pn as u32, 77).unwrap();
            let value = u64::from(w.memory.read_u32((v + 5 * size + 8) as u32).unwrap());
            w.seen.insert("i4", value);
            let pb = w.get(v + 6 * size + 8);
            w.seen.insert("bstrref", pb);
            let old = w.get(pb);
            w.seen.insert("bstrref-value", old);
            let ctx = w.ctx.clone();
            crate::win32::nt6::win32(&ctx, w, "OLEAUT32.dll", "SysFreeString", &[old as u32]);
            let given = bstr(w, "pqrst");
            w.seen.insert("given-b", given);
            w.put(pb, given);
            put_variant(w, res, 9, this);
            add_ref_of(w, this);
        }
        22 => {
            let kept = seen(w, "kept");
            proxy_call(w, "OleProxy_1", &[kept]);
            put_variant(w, res, 13, kept);
        }
        23 => {
            let kept = seen(w, "kept");
            let left = proxy_call(w, "OleProxy_2", &[kept]);
            w.seen.insert("left", left);
        }
        24 => {
            let given = bstr(w, "hello");
            w.seen.insert("given-b", given);
            put_variant(w, res, 8, given);
        }
        26 => {
            let given = w.object();
            w.seen.insert("given-o", given);
            put_variant(w, res, 13, given);
        }
        _ => {}
    }
    0
}

fn add_ref_of(w: &mut World, face: u64) {
    if let Some((_, object)) = w.objects.iter_mut().find(|(&at, _)| face >= at && face < at + 0x40) {
        object.refs += 1;
    }
}

/// Take(u, b, v, sa, &n): what it was given; *n = 55.
fn take(w: &mut World, a: &[u64]) -> u64 {
    let x64 = w.memory.ptr_size() == 8;
    w.seen.insert("u", a[1]);
    w.seen.insert("b", a[2]);
    let (vt, value, rest) = if x64 {
        (vt_at(w, a[3]), w.get(a[3] + 8), 4)
    } else {
        (a[3] as u16, a[5], 7)
    };
    w.seen.insert("v-vt", u64::from(vt));
    w.seen.insert("v", value);
    w.seen.insert("sa", a[rest]);
    let n = a[rest + 1];
    w.seen.insert("n", n);
    let value = u64::from(w.memory.read_u32(n as u32).unwrap());
    w.seen.insert("n-value", value);
    w.memory.write_u32(n as u32, 55).unwrap();
    0
}

/// Give(&u, &b, &v, &r): a new object, "given", VT_BSTR "vv", 3.
fn give(w: &mut World, a: &[u64]) -> u64 {
    for (key, at) in [("u", a[1]), ("b", a[2]), ("v", a[3]), ("r", a[4])] {
        w.seen.insert(key, at);
    }
    let (u_in, b_in) = (w.get(a[1]), w.get(a[2]));
    w.seen.insert("u-in", u_in);
    w.seen.insert("b-in", b_in);
    let v_vt = vt_at(w, a[3]);
    w.seen.insert("v-vt", u64::from(v_vt));
    let given = w.object();
    w.seen.insert("given-o", given);
    w.put(a[1], given);
    let b = bstr(w, "given");
    w.seen.insert("given-b", b);
    w.put(a[2], b);
    let vv = bstr(w, "vv");
    put_variant(w, a[3], 8, vv);
    w.memory.write_u32(a[4] as u32, 3).unwrap();
    0
}

/// Back(u, &r): r = u.
fn back(w: &mut World, a: &[u64]) -> u64 {
    proxy_call(w, "OleProxy_1", &[a[1]]);
    w.put(a[2], a[1]);
    0
}

/// The callee's object of thread 1 marshalled as `as_iid` and had by
/// thread 2: the object and the proxy.
fn server(w: &mut World, as_iid: u64) -> (u64, u64) {
    w.hook = Some(callee);
    w.memory.write_bytes(UNKNOWN_IID as u32, &IID_IUNKNOWN).unwrap();
    w.memory.write_bytes(ARGS_IID as u32, &IARGS).unwrap();
    w.memory.write_bytes(NULL_IID as u32, &[0; 16]).unwrap();
    w.apartment(OWNER, true);
    w.apartment(CALLER, true);
    w.thread = OWNER;
    let object = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, as_iid, object, 3, 0, 0]), 0);
    w.rewind(stream);
    w.thread = CALLER;
    assert_eq!(w.api("CoUnmarshalInterface", &[stream, as_iid, OUT]), 0);
    let p = w.get(OUT);
    assert!(proxy::get(&w.ctx, p).is_some());
    (object, p)
}

/// IDispatch::Invoke(id) through `d` with no arguments: its HRESULT.
fn invoke_empty(w: &mut World, d: u64, id: u64) -> u64 {
    w.put(PARAMS, 0);
    w.put(PARAMS + u64::from(w.memory.ptr_size()), 0);
    w.memory.write_bytes((PARAMS + 2 * u64::from(w.memory.ptr_size())) as u32, &[0; 8]).unwrap();
    put_variant(w, RESULT, 0, 0);
    w.through(OWNER, "OleProxy_6", &[d, id, NULL_IID, 0, 1, PARAMS, RESULT, 0, 0]).wide.unwrap()
}

#[test]
fn invoke_through_a_proxy_has_copies_of_its_dispparams_and_a_proxy_of_the_callers_object() {
    let mut w = World::new(8);
    let (server_object, d) = server(&mut w, iid("dispatch"));
    let mine = w.object();
    let size = variant_size(&w);
    let b = bstr(&mut w, "abcd");
    let bs = bstr(&mut w, "xy");
    w.memory.write_u32(N as u32, 5).unwrap();
    w.put(BS, bs);
    let (persist, dispatch) = (w.face(mine, PERSIST), w.face(mine, DISPATCH));
    put_variant(&mut w, VARIANTS, 13, persist);
    put_variant(&mut w, VARIANTS + size, 9, dispatch);
    put_variant(&mut w, VARIANTS + 2 * size, 8, b);
    put_variant(&mut w, VARIANTS + 3 * size, 0x2003, ARRAY);
    put_variant(&mut w, VARIANTS + 4 * size, 0x4003, N);
    put_variant(&mut w, VARIANTS + 5 * size, 3, 9);
    put_variant(&mut w, VARIANTS + 6 * size, 0x4008, BS);
    w.put(PARAMS, VARIANTS);
    w.put(PARAMS + 8, 0);
    w.memory.write_bytes((PARAMS + 16) as u32, &[7, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    put_variant(&mut w, RESULT, 0, 0);
    let before = w.refs(mine);
    let hr = w.through(OWNER, "OleProxy_6", &[d, 21, NULL_IID, 0, 1, PARAMS, RESULT, 0, 0]).wide.unwrap();
    // What the callee saw: copies, proxies of the caller's object.
    let vts: Vec<String> = VTS.iter().map(|key| format!("{:x}", seen(&w, key))).collect();
    let line = format!(
        "arg sta-sta invoke 21 dp={} res={}:{:x} n={} rgvarg={} vt={} unk={} disp={} ident={} unk-is-v0={} bstr={}:{} byref={}:{} i4={} bstrref={}:{}",
        same(seen(&w, "dp"), PARAMS),
        same(seen(&w, "res"), RESULT),
        seen(&w, "res-vt"),
        seen(&w, "n"),
        same(seen(&w, "rgvarg"), VARIANTS),
        vts.join(","),
        rel(&w, seen(&w, "unk"), mine, 0),
        rel(&w, seen(&w, "disp"), mine, 0),
        seen(&w, "ident"),
        seen(&w, "unk-is-v0"),
        same(seen(&w, "bstr"), b),
        seen(&w, "bstr-len"),
        same(seen(&w, "byref"), N),
        seen(&w, "byref-value"),
        seen(&w, "i4"),
        same(seen(&w, "bstrref"), BS),
        same(seen(&w, "bstrref-value"), bs),
    );
    assert_eq!(line, windows("arg sta-sta invoke 21", &["dp", "res", "n", "rgvarg", "vt", "unk", "disp", "ident", "unk-is-v0", "bstr", "byref", "i4", "bstrref"]));
    // (A SAFEARRAY is OLEAUT32's to copy: without it, handed on.)
    assert_eq!(seen(&w, "sa"), ARRAY);
    // What the caller has after it: the VT_BYREF values written back (a
    // copy of the callee's BSTR), the callee's own interface as the proxy
    // it has, its own VARIANTs untouched.
    let n = w.memory.read_u32(N as u32).unwrap();
    let got_bs = w.get(BS);
    let res = w.get(RESULT + 8);
    let (bs_len, res_vt, v0_vt) = (length(&mut w, got_bs), vt_at(&mut w, RESULT), vt_at(&mut w, VARIANTS));
    let (v0, v2, v3) = (w.get(VARIANTS + 8), w.get(VARIANTS + 2 * size + 8), w.get(VARIANTS + 3 * size + 8));
    let line = format!(
        "arg sta-sta in hr={hr:08x} n={n} bs={}:{bs_len} res={res_vt:x}:{} v0={v0_vt:x}:{} v2={} v3={}",
        same(got_bs, seen(&w, "given-b")),
        rel(&w, res, mine, d),
        rel(&w, v0, mine, 0),
        same(v2, b),
        same(v3, ARRAY),
    );
    assert_eq!(line, windows("arg sta-sta in ", &["hr", "n", "bs", "res", "v0", "v2", "v3"]));
    assert_eq!(text(&mut w, got_bs), "pqrst");
    // The callee keeps the proxy it was given: the caller's object has a
    // reference more while it does.
    assert!(w.refs(mine) > before);
    let kept = seen(&w, "kept");
    assert_eq!(proxy::get(&w.ctx, kept).map(|p| p.owner), Some(CALLER));
    // Called later from the callee's thread, it runs on the caller's.
    w.thread = OWNER;
    w.through(CALLER, "OleProxy_0", &[kept, iid("persist"), CALLEE_OUT]);
    let persist = w.get(CALLEE_OUT);
    let call = w.through(CALLER, "OleProxy_3", &[persist, CALLEE_OUT2]).wide.unwrap();
    let ran = if w.ran_on(mine) == CALLER { "caller" } else { "other" };
    w.through(CALLER, "OleProxy_2", &[persist]);
    assert_eq!(format!("arg sta-sta invoke 22 call={call:08x} ran={ran}"), windows("arg sta-sta invoke 22", &["call", "ran"]));
    // Given back as a result: the caller's own object.
    w.thread = CALLER;
    let hr = invoke_empty(&mut w, d, 22);
    let (res, res_vt) = (w.get(RESULT + 8), vt_at(&mut w, RESULT));
    assert_eq!(format!("arg sta-sta call 22 hr={hr:08x} res={res_vt:x}:{}", rel(&w, res, mine, 0)), windows("arg sta-sta call 22", &["hr", "res"]));
    proxy::release_direct(&mut w, res);
    // Let go by the callee: the caller's object's references as they were.
    invoke_empty(&mut w, d, 23);
    w.pump(CALLER);
    assert_eq!(format!("left={} refs={:+}", seen(&w, "left"), w.refs(mine) - before), format!("left=0 {}", windows("arg sta-sta call 23", &["refs"]).split(' ').last().unwrap()));
    // A BSTR result: a copy, the callee's freed.
    let hr = invoke_empty(&mut w, d, 24);
    let (res, res_vt) = (w.get(RESULT + 8), vt_at(&mut w, RESULT));
    let res_len = length(&mut w, res);
    assert_eq!(format!("arg sta-sta call 24 hr={hr:08x} res={res_vt:x}:{}:{res_len}", same(res, seen(&w, "given-b"))), windows("arg sta-sta call 24", &["hr", "res"]));
    assert_eq!(text(&mut w, res), "hello");
    // A new object of the callee's: a proxy, its calls in the callee's
    // apartment.
    let hr = invoke_empty(&mut w, d, 26);
    let (res, res_vt) = (w.get(RESULT + 8), vt_at(&mut w, RESULT));
    let given = seen(&w, "given-o");
    w.through(OWNER, "OleProxy_0", &[res, iid("persist"), OUT2]);
    let persist = w.get(OUT2);
    let call = w.through(OWNER, "OleProxy_3", &[persist, CALLEE_OUT2]).wide.unwrap();
    let ran = if w.ran_on(given) == OWNER { "owner" } else { "other" };
    assert_eq!(
        format!("arg sta-sta call 26 hr={hr:08x} res={res_vt:x}:{} call={call:08x} ran={ran}", rel(&w, res, given, 0)),
        windows("arg sta-sta call 26", &["hr", "res", "call", "ran"])
    );
    let _ = server_object;
}

/// The probe's IArgs1622 : IUnknown: Take(IUnknown*, BSTR, VARIANT,
/// SAFEARRAY(long), [in, out] long*), Give([out] IUnknown**, [out] BSTR*,
/// [out] VARIANT*, [out, retval] long*), Back(IUnknown*, [out, retval]
/// IUnknown**).
fn args_library(x64: bool) -> TypeLib {
    let pointer = if x64 { 8 } else { 4 };
    let param = |desc: TypeDesc, flags: u16| Param { name: None, desc, flags, default: None };
    let ptr = |desc: TypeDesc| TypeDesc::Ptr(Box::new(desc));
    let func = |name: &str, slot: u16, params: Vec<Param>| Func {
        memid: 0x6001_0000 + i32::from(slot),
        name: name.into(),
        kind: 1,
        invoke: 1,
        callconv: 4,
        vtable: slot * pointer,
        flags: 0,
        ret: TypeDesc::Base(vt::HRESULT),
        params,
        optional: 0,
        doc: None,
        help_context: 0,
    };
    let info = TypeInfo {
        kind: typelib::TKIND_INTERFACE,
        flags: 0x100,
        name: "IArgs1622".into(),
        guid: Some(IARGS),
        major: 0,
        minor: 0,
        alignment: pointer,
        size: u32::from(pointer),
        vft: 6 * pointer,
        impls: vec![(1, 0)],
        alias: None,
        funcs: vec![
            func(
                "Take",
                3,
                vec![
                    param(TypeDesc::Base(vt::UNKNOWN), 1),
                    param(TypeDesc::Base(vt::BSTR), 1),
                    param(TypeDesc::Base(vt::VARIANT), 1),
                    param(TypeDesc::SafeArray(Box::new(TypeDesc::Base(vt::I4))), 1),
                    param(ptr(TypeDesc::Base(vt::I4)), 1 | 2),
                ],
            ),
            func(
                "Give",
                4,
                vec![param(ptr(TypeDesc::Base(vt::UNKNOWN)), 2), param(ptr(TypeDesc::Base(vt::BSTR)), 2), param(ptr(TypeDesc::Base(vt::VARIANT)), 2), param(ptr(TypeDesc::Base(vt::I4)), 2 | 8)],
            ),
            func("Back", 5, vec![param(TypeDesc::Base(vt::UNKNOWN), 1), param(ptr(TypeDesc::Base(vt::UNKNOWN)), 2 | 8)]),
        ],
        vars: Vec::new(),
        doc: None,
        help_context: 0,
    };
    TypeLib {
        libid: [0x17; 16],
        lcid: 0,
        syskind: if x64 { 3 } else { 1 },
        major: 1,
        minor: 0,
        flags: 0,
        name: "Args1622".into(),
        doc: None,
        help_file: None,
        help_context: 0,
        types: vec![info],
        imports: vec![(1, Some(IID_IUNKNOWN))],
        import_libs: Vec::new(),
    }
}

const ARGS_KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB04}\\ProxyStubClsid32";

#[test]
fn a_type_librarys_parameters_say_what_is_copied_in_and_out() {
    for x64 in [true, false] {
        let ctx = crate::win32::ApiContext::default();
        let layout = psreg::keep_library_layout(&ctx, args_library(x64), &IARGS).unwrap();
        let unknown = Iid::Of(IID_IUNKNOWN);
        let n = Arg::Data { size: 4, input: true, output: true };
        let r = Arg::Data { size: 4, input: false, output: true };
        // A 32-bit VARIANT by value: four stack slots.
        let take: Vec<(u8, Arg)> = if x64 {
            vec![(1, Arg::In(unknown)), (2, Arg::Bstr), (3, Arg::Variant), (4, Arg::SafeArray), (5, n)]
        } else {
            vec![(1, Arg::In(unknown)), (2, Arg::Bstr), (3, Arg::VariantInline), (7, Arg::SafeArray), (8, n)]
        };
        assert_eq!(layout.args(3), &take[..]);
        // (The 32-bit stack slots, which a 64-bit call does not take.)
        assert_eq!(layout.shape(3).unwrap().slots, 9);
        assert_eq!(layout.args(4), &[(1, Arg::Out(unknown, false)), (2, Arg::BstrOut(false)), (3, Arg::VariantOut(false)), (4, r)][..]);
        assert_eq!(layout.args(5), &[(1, Arg::In(unknown)), (2, Arg::Out(unknown, false))][..]);
    }
}

#[test]
fn the_system_interfaces_arguments_are_their_declarations() {
    let ctx = crate::win32::ApiContext::default();
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    // IConnectionPoint::Advise(sink, &cookie): the caller's sink a proxy.
    let point = psreg::layout(&ctx, &mut m, &[0x86, 0xb2, 0x96, 0xb1, 0xb4, 0xba, 0x1a, 0x10, 0xb6, 0x9c, 0x00, 0xaa, 0x00, 0x34, 0x1d, 0x07]).unwrap();
    assert_eq!(point.args(5), &[(1, Arg::In(Iid::Of(IID_IUNKNOWN))), (2, Arg::Data { size: 4, input: false, output: true })][..]);
    // IDispatch::Invoke's DISPPARAMS and result; IClassFactory's object of
    // the IID asked.
    let dispatch = psreg::layout(&ctx, &mut m, &psreg::IID_IDISPATCH).unwrap();
    assert_eq!(dispatch.args(6)[1..3], [(5, Arg::DispParams), (6, Arg::VariantOut(false))]);
    let factory = psreg::layout(&ctx, &mut m, &crate::win32::nt6::apartment_world::ole(1)).unwrap();
    let iid_in = Arg::Data { size: 16, input: true, output: false };
    assert_eq!(factory.args(3), &[(1, Arg::In(Iid::Of(IID_IUNKNOWN))), (2, iid_in), (3, Arg::Out(Iid::At(2), false))][..]);
    // IPersist's GetClassID: the CLSID out (#1673).
    let persist = psreg::layout(&ctx, &mut m, &crate::win32::nt6::apartment_world::ole(0x10C)).unwrap();
    assert_eq!(persist.args(3), &[(1, Arg::Data { size: 16, input: false, output: true })][..]);
    // What a call to another process carries (#1673): IDispatch's methods
    // but GetIDsOfNames, IClassFactory's and IPersist's; not IStream's
    // Read (its buffer undescribed).
    assert_eq!((3..=6).map(|slot| dispatch.whole(slot)).collect::<Vec<_>>(), [true, true, false, true]);
    assert!(factory.whole(3) && factory.whole(4) && persist.whole(3));
    let stream = psreg::layout(&ctx, &mut m, &crate::win32::nt6::apartment_world::ole(0xC)).unwrap();
    assert!(!stream.whole(3));
}

#[test]
fn an_oleautomation_interfaces_parameters_are_copied_and_its_interfaces_proxies() {
    crate::win32::registry::set_string(ARGS_KEY, "", b"{00020424-0000-0000-C000-000000000046}");
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        psreg::keep_library_layout(&w.ctx, args_library(ptr_size == 8), &IARGS);
        let (_, p) = server(&mut w, ARGS_IID);
        let mine = w.object();
        let b = bstr(&mut w, "abcd");
        let persist = w.face(mine, PERSIST);
        put_variant(&mut w, VARIANTS, 13, persist);
        w.memory.write_u32(N as u32, 5).unwrap();
        let before = w.refs(mine);
        let mut args = vec![p, persist, b];
        if ptr_size == 8 {
            args.push(VARIANTS);
        } else {
            args.extend((0..4).map(|i| u64::from(w.memory.read_u32((VARIANTS + 4 * i) as u32).unwrap())));
        }
        args.extend([ARRAY, N]);
        let hr = w.through(OWNER, "OleProxy_3", &args);
        assert_eq!(hr.arg_count, 9);
        let seen_b = seen(&w, "b");
        let b_len = length(&mut w, seen_b);
        let line = format!(
            "arg sta-sta take-seen u={} bstr={}:{b_len} v={:x}:{} n={}:{}",
            rel(&w, seen(&w, "u"), mine, 0),
            same(seen(&w, "b"), b),
            seen(&w, "v-vt"),
            rel(&w, seen(&w, "v"), mine, 0),
            same(seen(&w, "n"), N),
            seen(&w, "n-value"),
        );
        assert_eq!(line, windows("arg sta-sta take-seen", &["u", "bstr", "v", "n"]), "{ptr_size}");
        let n = w.memory.read_u32(N as u32).unwrap();
        assert_eq!(
            format!("arg sta-sta take hr={:08x} n={n} refs={:+}", hr.wide.unwrap(), w.refs(mine) - before),
            windows("arg sta-sta take hr", &["hr", "n", "refs"])
        );
        // Give: fresh out slots; the callee's object a proxy, its BSTR a
        // copy.
        w.put(OUT, 0xAAAA);
        w.put(OUT2, 0xAAAA);
        put_variant(&mut w, VARIANTS, 0, 0);
        w.memory.write_u32(N as u32, 0xFFFF_FFFF).unwrap();
        let hr = w.through(OWNER, "OleProxy_4", &[p, OUT, OUT2, VARIANTS, N]).wide.unwrap();
        let line = format!(
            "arg sta-sta give-seen u={}:{} b={}:{} v={}:{:x} r={}",
            same(seen(&w, "u"), OUT),
            if seen(&w, "u-in") == 0 { "null" } else { "set" },
            same(seen(&w, "b"), OUT2),
            if seen(&w, "b-in") == 0 { "null" } else { "set" },
            same(seen(&w, "v"), VARIANTS),
            seen(&w, "v-vt"),
            same(seen(&w, "r"), N),
        );
        assert_eq!(line, windows("arg sta-sta give-seen", &["u", "b", "v", "r"]));
        let given = seen(&w, "given-o");
        let u = w.get(OUT);
        let got_b = w.get(OUT2);
        let (b_len, v_vt, r) = (length(&mut w, got_b), vt_at(&mut w, VARIANTS), w.memory.read_u32(N as u32).unwrap());
        let line = format!("arg sta-sta give hr={hr:08x} u={} b={}:{b_len} v={v_vt:x} r={r}", rel(&w, u, given, 0), same(got_b, seen(&w, "given-b")));
        assert_eq!(line, windows("arg sta-sta give hr", &["hr", "u", "b", "v", "r"]));
        assert_eq!(proxy::get(&w.ctx, u).map(|found| found.owner), Some(OWNER));
        // Back: the caller's own object given back is the object itself.
        let hr = w.through(OWNER, "OleProxy_5", &[p, persist, OUT]).wide.unwrap();
        let u = w.get(OUT);
        assert_eq!(
            format!("arg sta-sta back hr={hr:08x} u={} refs={:+}", rel(&w, u, mine, 0), w.refs(mine) - before),
            windows("arg sta-sta back", &["hr", "u", "refs"])
        );
    }
    crate::win32::registry::delete_key(ARGS_KEY);
}

#[test]
fn a_call_made_again_after_its_thread_came_off_the_cpu_reuses_its_copies() {
    let mut w = World::new(8);
    let (_, d) = server(&mut w, iid("dispatch"));
    let b = bstr(&mut w, "abcd");
    put_variant(&mut w, VARIANTS, 8, b);
    w.put(PARAMS, VARIANTS);
    w.put(PARAMS + 8, 0);
    w.memory.write_bytes((PARAMS + 16) as u32, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    put_variant(&mut w, RESULT, 0, 0);
    let args = [d, 30, NULL_IID, 0, 1, PARAMS, RESULT, 0, 0];
    // Made, not yet run: made again, the same call waits (one call into the
    // apartment, not two).
    w.outcome("OleProxy_6", &args);
    w.outcome("OleProxy_6", &args);
    w.pump(OWNER);
    assert_eq!(same(seen(&w, "dp"), PARAMS), "copy");
    let dp = seen(&w, "dp");
    assert_eq!(w.outcome("OleProxy_6", &args).wide, Some(0));
    assert!(!crate::win32::nt6::apartment::incoming(&w.ctx, OWNER));
    // Its copies freed once it ended; the caller's BSTR its own.
    assert_eq!(w.get(VARIANTS + 8), b);
    let _ = dp;
}
