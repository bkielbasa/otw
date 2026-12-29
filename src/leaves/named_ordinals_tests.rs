//! The functions of Direct2D, DirectWrite, Direct3D 11, DXGI and WINSPOOL
//! by their ordinals (#2714): LibreOffice imports `d2d1.dll` ordinal 1, as
//! every program linked with `d2d1.lib` does, and `WINSPOOL.DRV` ordinal
//! 203, and ended (as it started, and as it opened a spreadsheet) where
//! OTW had D2D1CreateFactory and GetDefaultPrinterW by name only. This
//! crate has the test because only here every DLL family is registered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::{ImportName, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::{system_exports, ApiContext, GuestMemory};

/// The argument count a program of either width gets for an import.
fn count(ctx: &ApiContext, dll: &str, import: &ImportName, pe32: bool) -> Option<usize> {
    if pe32 {
        ctx.arg_count(dll, import)
    } else {
        ctx.arg_count64(dll, import)
    }
}

#[test]
fn every_function_otw_has_of_these_dlls_is_served_by_its_ordinal() {
    for (pe32, (ctx, _)) in [(false, x64()), (true, x86())] {
        let machine = if pe32 { IMAGE_FILE_MACHINE_I386 } else { IMAGE_FILE_MACHINE_AMD64 };
        for dll in ["d2d1.dll", "dwrite.dll", "d3d11.dll", "dxgi.dll", "winspool.drv"] {
            let exports = system_exports::of_machine(dll, machine);
            assert!(!exports.is_empty(), "{dll}");
            for export in &exports {
                let name = export.name.expect("OTW has only named ones of them");
                assert_eq!(system_exports::named_at(dll, export.ordinal, pe32), Some(name));
                let by_name = count(&ctx, dll, &ImportName::ByName(name.into()), pe32);
                let by_ordinal = count(&ctx, &dll.to_ascii_uppercase(), &ImportName::Ordinal(export.ordinal), pe32);
                assert_eq!(by_ordinal, by_name, "{dll}!#{} {name}, 32-bit: {pe32}", export.ordinal);
            }
            // An ordinal of a function OTW has not is still a missing one.
            let other = (1..60).find(|n| exports.iter().all(|e| e.ordinal != *n)).unwrap();
            assert_eq!(system_exports::named_at(dll, other, pe32), None);
            assert_eq!(count(&ctx, dll, &ImportName::Ordinal(other), pe32), None, "{dll}!#{other}");
        }
        // Another DLL's ordinal 1 is not Direct2D's.
        assert_eq!(system_exports::named_at("uxtheme.dll", 1, pe32), None);
        // The two of LibreOffice.
        assert_eq!(count(&ctx, "d2d1.dll", &ImportName::Ordinal(1), pe32), Some(4));
        assert_eq!(count(&ctx, "WINSPOOL.DRV", &ImportName::Ordinal(203), pe32), Some(2));
    }
}

/// CreateDXGIFactory2 has three parameters, the others two: a 64-bit
/// program's ordinal 12 taken for the 32-bit DLL's would lose one.
#[test]
fn dxgis_ordinals_are_those_of_the_programs_own_dll() {
    let of = |pe32| [10, 11, 12].map(|n| system_exports::named_at("DXGI.dll", n, pe32).unwrap());
    assert_eq!(of(false), ["CreateDXGIFactory", "CreateDXGIFactory1", "CreateDXGIFactory2"]);
    assert_eq!(of(true), ["CreateDXGIFactory1", "CreateDXGIFactory2", "CreateDXGIFactory"]);
    let counts = |ctx: &ApiContext, pe32| [10, 11, 12].map(|n| count(ctx, "dxgi.dll", &ImportName::Ordinal(n), pe32));
    assert_eq!(counts(&x64().0, false), [Some(2), Some(2), Some(3)]);
    assert_eq!(counts(&x86().0, true), [Some(2), Some(3), Some(2)]);
}

/// The call itself: ordinal 1 gives what the name gives.
#[test]
fn ordinal_1_of_d2d1_is_d2d1_create_factory() {
    const IID: u32 = 0x200;
    const OUT: u32 = 0x100;
    // IID_ID2D1Factory {06152247-6f50-465a-9245-118bfd3b6007}.
    const FACTORY: [u8; 16] = [0x47, 0x22, 0x15, 0x06, 0x50, 0x6F, 0x5A, 0x46, 0x92, 0x45, 0x11, 0x8B, 0xFD, 0x3B, 0x60, 0x07];
    for (wide, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        let mut answers = Vec::new();
        for import in [ImportName::Ordinal(1), ImportName::ByName("D2D1CreateFactory".into())] {
            let _ = m.write_bytes(IID, &FACTORY);
            let _ = m.write_ptr(OUT, 0);
            let args = if wide { Args::from_wide(&[0, IID.into(), 0, OUT.into()], true) } else { Args::narrow(&[0, IID, 0, OUT]) };
            let hr = SystemCalls::call(&ctx, &mut m, "d2d1.dll", &import, &args, 0).expect("an answer").value;
            answers.push((hr, m.read_u32(OUT) != Some(0)));
        }
        assert_eq!(answers[0], answers[1]);
        // (A 32-bit program is told there is no Direct2D.)
        assert_eq!(answers[0], if wide { (0, true) } else { (0x8000_4005, false) });
    }
}

/// Ordinal 203 of WINSPOOL is GetDefaultPrinterW: the default printer's
/// name, in the characters its size out parameter counts.
#[test]
fn ordinal_203_of_winspool_is_get_default_printer_w() {
    const NAME: u32 = 0x200;
    const SIZE: u32 = 0x100;
    for (wide, (ctx, mut m)) in [(true, x64()), (false, x86())] {
        let mut answers = Vec::new();
        for import in [ImportName::Ordinal(203), ImportName::ByName("GetDefaultPrinterW".into())] {
            let _ = m.write_bytes(NAME, &[0; 256]);
            let _ = m.write_u32(SIZE, 128);
            let args = if wide { Args::from_wide(&[NAME.into(), SIZE.into()], true) } else { Args::narrow(&[NAME, SIZE]) };
            let value = SystemCalls::call(&ctx, &mut m, "WINSPOOL.DRV", &import, &args, 0).expect("an answer").value;
            answers.push((value, m.read_u32(SIZE), m.read_u32(NAME)));
        }
        assert_eq!(answers[0], answers[1]);
        assert_eq!(answers[0].0, 1);
        assert_ne!(answers[0].2, Some(0), "a name is written");
    }
}
