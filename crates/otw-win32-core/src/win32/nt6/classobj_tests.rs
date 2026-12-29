//! The class objects of the core's own classes (#2488). What Windows
//! answers for every class and DLL is replayed in
//! `src/leaves/classobj_tests.rs`, where the leaves' classes are too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::also_exported;
use crate::win32::nt6::moniker::CLSID_FILE_MONIKER;
use crate::win32::nt6::testing::{x64, x86, High};

#[test]
fn only_the_dlls_that_export_them_have_the_entry_points() {
    for pe32 in [true, false] {
        for name in ["DllGetClassObject", "DllCanUnloadNow", "DllRegisterServer", "DllUnregisterServer"] {
            let count = if name == "DllGetClassObject" { 3 } else { 0 };
            assert_eq!(arg_count("SHELL32.dll", name, pe32), Some(Some(count)), "{name}");
            assert_eq!(arg_count("shell32", name, pe32), Some(Some(count)), "{name}");
            for dll in ["KERNEL32.dll", "xul.dll", "SHFOLDER.dll", "api-ms-win-core-com-l1-1-0.dll"] {
                assert_eq!(arg_count(dll, name, pe32), Some(None), "{dll}!{name}");
            }
            assert_eq!(also_exported::host("combase.dll", name), "combase.dll", "not OLE32's {name}");
        }
        assert_eq!(arg_count("combase.dll", "DllGetClassObject", pe32), Some(Some(3)));
        assert_eq!(arg_count("combase.dll", "DllRegisterServer", pe32), Some(None));
        assert_eq!(arg_count("ole32.dll", "DllCanUnloadNow", pe32), Some(None));
        assert_eq!(arg_count("ole32.dll", "CoCreateInstance", pe32), None, "none of these");
    }
}

/// The two ways to a class object give the same one, for both widths.
#[test]
fn com_and_the_dll_give_the_same_class_object() {
    const CLSID: u64 = 0x1000;
    const IID: u64 = 0x1010;
    const OUT: u64 = 0x1020;
    for (ctx, mut m) in [x86(), x64()] {
        let _ = m.write_bytes_at(CLSID, &CLSID_FILE_MONIKER);
        let _ = m.write_bytes_at(IID, &IID_ICLASSFACTORY);
        assert_eq!(crate::win32::com::get_class_object(&ctx, &mut m, &CLSID_FILE_MONIKER, IID, OUT), S_OK);
        let given = super::super::typeinfo::read_ptr(&mut m, OUT);
        assert_ne!(given, 0);
        let outcome = call(&ctx, &mut m, "ole32.dll", "DllGetClassObject", &[CLSID, IID, OUT + 8]).unwrap().unwrap();
        assert_eq!(outcome.value, S_OK);
        assert_eq!(super::super::typeinfo::read_ptr(&mut m, OUT + 8), given);
        // No out pointer: refused, nothing given.
        assert_eq!(call(&ctx, &mut m, "ole32.dll", "DllGetClassObject", &[CLSID, IID, 0]).unwrap().unwrap().value, E_INVALIDARG);
        // An object that is none of them.
        assert_eq!(call(&ctx, &mut m, "OLE32.dll", "ClassObject_AddRef", &[0x5000]).unwrap().unwrap().value, E_FAIL);
    }
}

/// A 64-bit program's class, interface and out pointers above 4 GiB.
#[test]
fn a_64_bit_programs_pointers_are_taken_whole() {
    const CLSID: u64 = 0x2_0000_1000;
    const IID: u64 = 0x2_0000_1010;
    const OUT: u64 = 0x2_0000_9000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(CLSID, &CLSID_FILE_MONIKER);
    let _ = m.write_bytes_at(IID, &IID_ICLASSFACTORY);
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "combase.dll", "DllGetClassObject", &[CLSID, IID, OUT]).unwrap().unwrap().value, S_OK);
    let object = super::super::typeinfo::read_ptr(&mut m, OUT);
    assert!(object != 0 && object < 1 << 32, "{object:#x}");
    assert_eq!(m.read_u32(OUT as u32), Some(0), "nothing at the low half of the out pointer");
    // CreateInstance: a new moniker, its pointer whole too; with an outer
    // object, refused (CLASS_E_NOAGGREGATION) and the out pointer cleared.
    let _ = m.write_bytes_at(IID, &IID_IUNKNOWN);
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "OLE32.dll", "ClassObject_CreateInstance", &[object, 0, IID, OUT]).unwrap().unwrap().value, S_OK);
    let moniker = super::super::typeinfo::read_ptr(&mut m, OUT);
    assert!(moniker != 0 && moniker != object && moniker < 1 << 32, "{moniker:#x}");
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "OLE32.dll", "ClassObject_CreateInstance", &[object, 0x2_0000_8000, IID, OUT]).unwrap().unwrap().value, CLASS_E_NOAGGREGATION);
    assert_eq!(super::super::typeinfo::read_ptr(&mut m, OUT), 0);
    // GlobalInterfaceTable via CoCreateInstance with an outer object: refused too.
    let _ = m.write_bytes_at(CLSID, &super::super::git::CLSID_STD_GLOBAL_INTERFACE_TABLE);
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    let wide = [CLSID, 0x2_0000_8000, 1, IID, OUT];
    let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
    let hr = crate::win32::x64::with_whole(&ctx, &wide, || crate::win32::com::dispatch(&ctx, &mut m, "CoCreateInstance", &narrow)).unwrap().value;
    assert_eq!(hr, CLASS_E_NOAGGREGATION);
    assert_eq!(super::super::typeinfo::read_ptr(&mut m, OUT), 0);
}
