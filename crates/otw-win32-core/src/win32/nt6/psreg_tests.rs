//! `psreg` against what Windows answered (`com1622.c`, run 51330462244:
//! the `ps` and `tlb` lines of `testdata/com1622-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, IAUTO_REGISTERED, ICUSTOM, OUT, OUT2};
use crate::win32::nt6::typelib::{Func, Param, TypeInfo, TypeLib};

/// The interfaces the probe asks CoGetPSClsid about, by its names.
const ASKED: &[(&str, &str)] = &[
    ("IUnknown", "{00000000-0000-0000-C000-000000000046}"),
    ("IClassFactory", "{00000001-0000-0000-C000-000000000046}"),
    ("IMarshal", "{00000003-0000-0000-C000-000000000046}"),
    ("IMalloc", "{00000002-0000-0000-C000-000000000046}"),
    ("IStorage", "{0000000B-0000-0000-C000-000000000046}"),
    ("IStream", "{0000000C-0000-0000-C000-000000000046}"),
    ("IBindCtx", "{0000000E-0000-0000-C000-000000000046}"),
    ("IMoniker", "{0000000F-0000-0000-C000-000000000046}"),
    ("IRunningObjectTable", "{00000010-0000-0000-C000-000000000046}"),
    ("IEnumUnknown", "{00000100-0000-0000-C000-000000000046}"),
    ("IEnumString", "{00000101-0000-0000-C000-000000000046}"),
    ("IEnumMoniker", "{00000102-0000-0000-C000-000000000046}"),
    ("IEnumFORMATETC", "{00000103-0000-0000-C000-000000000046}"),
    ("IEnumOLEVERB", "{00000104-0000-0000-C000-000000000046}"),
    ("IEnumSTATDATA", "{00000105-0000-0000-C000-000000000046}"),
    ("IPersistStream", "{00000109-0000-0000-C000-000000000046}"),
    ("IPersistStorage", "{0000010A-0000-0000-C000-000000000046}"),
    ("IPersistFile", "{0000010B-0000-0000-C000-000000000046}"),
    ("IPersist", "{0000010C-0000-0000-C000-000000000046}"),
    ("IDataObject", "{0000010E-0000-0000-C000-000000000046}"),
    ("IAdviseSink", "{0000010F-0000-0000-C000-000000000046}"),
    ("IOleObject", "{00000112-0000-0000-C000-000000000046}"),
    ("IOleWindow", "{00000114-0000-0000-C000-000000000046}"),
    ("IOleClientSite", "{00000118-0000-0000-C000-000000000046}"),
    ("IDropSource", "{00000121-0000-0000-C000-000000000046}"),
    ("IDropTarget", "{00000122-0000-0000-C000-000000000046}"),
    ("IClientSecurity", "{0000013D-0000-0000-C000-000000000046}"),
    ("IGlobalInterfaceTable", "{00000146-0000-0000-C000-000000000046}"),
    ("IDispatch", "{00020400-0000-0000-C000-000000000046}"),
    ("ITypeInfo", "{00020401-0000-0000-C000-000000000046}"),
    ("ITypeLib", "{00020402-0000-0000-C000-000000000046}"),
    ("IEnumVARIANT", "{00020404-0000-0000-C000-000000000046}"),
    ("IErrorInfo", "{1CF2B120-547D-101B-8E65-08002B2BD119}"),
    ("ISupportErrorInfo", "{DF0B3D60-548F-101B-8E65-08002B2BD119}"),
    ("IConnectionPointContainer", "{B196B284-BAB4-101A-B69C-00AA00341D07}"),
    ("IConnectionPoint", "{B196B286-BAB4-101A-B69C-00AA00341D07}"),
    ("IProvideClassInfo", "{B196B283-BAB4-101A-B69C-00AA00341D07}"),
    ("IServiceProvider", "{6D5140C1-7436-11CE-8034-00AA006009FA}"),
    ("IAgileObject", "{94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90}"),
    ("IInspectable", "{AF86E2E0-B12D-4C6A-9C5A-D7AA65101E90}"),
    ("IAgileReference", "{C03F6A43-65A4-9818-987E-E0B810D2A6F2}"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn co_get_ps_clsid_names_the_classes_windows_names() {
    let mut w = World::new(8);
    for (name, text) in ASKED {
        let guid = crate::win32::shell::parse_guid(text).unwrap();
        w.memory.write_bytes(0x900, &guid).unwrap();
        w.memory.write_bytes(0x920, &[0xAA; 16]).unwrap();
        let hr = w.api("CoGetPSClsid", &[0x900, 0x920]);
        let clsid = w.memory.read_bytes(0x920, 16).unwrap();
        assert_eq!(format!("ps {name} hr={hr:08x} clsid={}", hex(&clsid)), World::windows(&format!("ps {name} ")));
    }
    w.memory.write_bytes(0x920, &[0xAA; 16]).unwrap();
    let hr = w.api("CoGetPSClsid", &[iid("custom"), 0x920]);
    assert_eq!(format!("ps custom hr={hr:08x} clsid={}", hex(&w.memory.read_bytes(0x920, 16).unwrap())), World::windows("ps custom "));
    assert_eq!(format!("ps custom-null hr={:08x}", w.api("CoGetPSClsid", &[iid("custom"), 0])), World::windows("ps custom-null"));
    assert_eq!(format!("ps null-iid hr={:08x}", w.api("CoGetPSClsid", &[0, 0x920])), World::windows("ps null-iid"));
    // IUnknown has none to name, yet is marshalled; an interface with none
    // is not.
    assert!(has_marshaller(&w.ctx, &IID_IUNKNOWN));
    assert!(!has_marshaller(&w.ctx, &ICUSTOM));
}

#[test]
fn a_registered_proxy_stub_class_is_a_marshaller() {
    let ctx = ApiContext::default();
    let iid = crate::win32::shell::parse_guid("{16221622-1622-1622-1622-16221622BB09}").unwrap();
    assert_eq!(ps_clsid(&ctx, &iid), None);
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB09}\\ProxyStubClsid32", "", b"{00020424-0000-0000-C000-000000000046}");
    assert_eq!(ps_clsid(&ctx, &iid).map(|c| hex(&c)), Some("2404020000000000c000000000000046".to_string()));
    assert!(has_marshaller(&ctx, &iid));
    registry::delete_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB09}\\ProxyStubClsid32");
}

#[test]
fn the_system_interfaces_methods_take_their_declared_arguments() {
    let ctx = ApiContext::default();
    let m = &mut crate::win32::nt6::testing::Sparse::new(4);
    let stream = layout(&ctx, m, &ole_guid(0xC)).unwrap();
    // IStream::Seek: this, a LARGE_INTEGER (two slots), origin, &new.
    assert_eq!(stream.shape(5).map(|s| s.slots), Some(5));
    assert_eq!(stream.shape(0).map(|s| s.slots), Some(3));
    let dispatch = layout(&ctx, m, &IID_IDISPATCH).unwrap();
    assert_eq!((3..7).map(|slot| dispatch.shape(slot).unwrap().slots).collect::<Vec<_>>(), [2, 4, 6, 9]);
    // IStorage: none known here (a 32-bit program gets no proxy of it).
    assert!(layout(&ctx, m, &ole_guid(0xB)).is_none());
}

/// The probe's type library: IAuto1622 : IUnknown, [oleautomation], with
/// Ping(long, long, [out, retval] long*), Mix(double, [out, retval]
/// long*), Self([out, retval] IUnknown**).
fn library(x64: bool) -> TypeLib {
    let pointer = if x64 { 8 } else { 4 };
    let param = |desc: TypeDesc, flags: u16| Param { name: None, desc, flags, default: None };
    let out_long = || param(TypeDesc::Ptr(Box::new(TypeDesc::Base(vt::I4))), 2 | 8);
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
        name: "IAuto1622".into(),
        guid: Some(IAUTO_REGISTERED),
        major: 0,
        minor: 0,
        alignment: pointer,
        size: u32::from(pointer),
        vft: 6 * pointer,
        impls: vec![(1, 0)],
        alias: None,
        funcs: vec![
            func("Ping", 3, vec![param(TypeDesc::Base(vt::I4), 1), param(TypeDesc::Base(vt::I4), 1), out_long()]),
            func("Mix", 4, vec![param(TypeDesc::Base(vt::R8), 1), out_long()]),
            func("Self", 5, vec![param(TypeDesc::Ptr(Box::new(TypeDesc::Base(vt::UNKNOWN))), 2 | 8)]),
        ],
        vars: Vec::new(),
        doc: None,
        help_context: 0,
    };
    TypeLib {
        libid: [0x16; 16],
        lcid: 0,
        syskind: if x64 { 3 } else { 1 },
        major: 1,
        minor: 0,
        flags: 0,
        name: "Lib1622".into(),
        doc: None,
        help_file: None,
        help_context: 0,
        types: vec![info],
        imports: vec![(1, Some(IID_IUNKNOWN))],
        import_libs: Vec::new(),
    }
}

#[test]
fn a_type_library_tells_each_methods_arguments() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let layout = keep_library_layout(&ctx, library(x64), &IAUTO_REGISTERED).unwrap();
        let shape = |slot: usize| layout.shape(slot).unwrap();
        // Ping: this and three slots; Mix: a double (two 32-bit slots, an
        // XMM register for a 64-bit caller) and a pointer; Self: one.
        assert_eq!((shape(3).slots, shape(3).floats), (4, [false; 4]));
        assert_eq!((shape(4).slots, shape(4).floats), (4, [false, true, false, false]));
        assert_eq!(shape(5).slots, 2);
        assert_eq!(shape(1).slots, 1);
    }
}

#[test]
fn an_oleautomation_interface_is_called_through_its_proxy() {
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        // RegisterTypeLib's key (the universal marshaler), the library's
        // layout.
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB0A}\\ProxyStubClsid32", "", b"{00020424-0000-0000-C000-000000000046}");
        keep_library_layout(&w.ctx, library(ptr_size == 8), &IAUTO_REGISTERED);
        w.apartment(1, true);
        w.apartment(2, true);
        let object = w.object();
        let stream = w.stream();
        let hr = w.api("CoMarshalInterface", &[stream, iid("autoreg"), object, 3, 0, 0]);
        w.rewind(stream);
        w.thread = 2;
        let unmarshal = w.api("CoUnmarshalInterface", &[stream, iid("autoreg"), OUT]);
        let p = w.get(OUT);
        assert_eq!(format!("tlb marshal hr={hr:08x} unmarshal hr={unmarshal:08x} p={}", if p == w.face(object, crate::win32::nt6::apartment_world::AUTO) { "obj" } else { "other" }), World::windows("tlb marshal"));
        let ping = w.through(1, "OleProxy_3", &[p, 3, 4, OUT2]);
        let r = w.memory.read_u32(OUT2 as u32).unwrap();
        assert_eq!(format!("tlb ping hr={:08x} r={r} ran={}", ping.wide.unwrap(), if w.ran_on(object) == 1 { "owner" } else { "caller" }), World::windows("tlb ping"));
        if ptr_size == 4 {
            assert_eq!(ping.arg_count, 4);
            // The double in two slots.
            let bits = 2.5f64.to_bits();
            let mix = w.through(1, "OleProxy_4", &[p, bits & 0xFFFF_FFFF, bits >> 32, OUT2]);
            assert_eq!(mix.arg_count, 4);
        } else {
            // The double in XMM1.
            w.xmm[1] = 2.5f64.to_bits();
            let mix = w.through(1, "OleProxy_4", &[p, 0xDEAD, OUT2]);
            let r = w.memory.read_u32(OUT2 as u32).unwrap();
            assert_eq!(format!("tlb mix hr={:08x} r={r} ran=owner", mix.wide.unwrap()), World::windows("tlb mix"));
            assert_eq!(w.floats.last().map(|(args, floats)| (args[1], floats[1])), Some((2.5f64.to_bits(), true)));
        }
        registry::delete_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface\\{16221622-1622-1622-1622-16221622BB0A}\\ProxyStubClsid32");
    }
}
