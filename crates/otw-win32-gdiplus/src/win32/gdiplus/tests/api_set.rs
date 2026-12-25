//! GDI+ through its API set (#2138): Windows hosts
//! `ext-ms-win-gdi-gdiplus-l1-1-*` in gdiplus.dll (apiset2129.c, run
//! 51753617944); an import or a GetProcAddress through it is GDI+'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::GuestMemory;

const SET: &str = "ext-ms-win-gdi-gdiplus-l1-1-0.dll";

fn by_name(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

#[test]
fn an_import_through_gdipluss_api_set_is_gdipluss_function() {
    assert_eq!(crate::win32::api_set_host(SET), Some("gdiplus.dll"));
    for name in ["GdipCreateBitmapFromScan0", "GdiplusStartup", "GdipGetImageWidth"] {
        assert!(crate::win32::arg_count("gdiplus.dll", &by_name(name)).is_some(), "{name}");
        assert_eq!(crate::win32::arg_count(SET, &by_name(name)), crate::win32::arg_count("gdiplus.dll", &by_name(name)), "{name}");
    }
    // 32-bit: the call is GDI+'s.
    let (ctx, mut memory) = x86();
    let out = 0x10_0000;
    assert_eq!(call32(&ctx, &mut memory, SET, "GdipCreateBitmapFromScan0", &[3, 2, 0, image::FORMAT_32BPP_ARGB, 0, out]), u64::from(OK));
    assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), 1);

    // 64-bit: GDI+'s own 64-bit code, its arguments whole.
    let (ctx, mut memory) = x64();
    for name in ["GdipCreateBitmapFromScan0", "GdipGetImageWidth"] {
        assert_eq!(crate::win32::x64::arg_count(&ctx, SET, &by_name(name)), crate::win32::x64::arg_count(&ctx, "gdiplus.dll", &by_name(name)), "{name}");
    }
    let call = |memory: &mut Sparse, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, memory, SET, &by_name(name), &Args::from_wide(args, true), 0).map(|outcome| outcome.value)
    };
    assert_eq!(call(&mut memory, "GdipCreateBitmapFromScan0", &[5, 2, 0, u64::from(image::FORMAT_32BPP_ARGB), 0, u64::from(out)]), Some(OK));
    let bitmap = memory.read_u32(out).unwrap();
    assert_eq!(call(&mut memory, "GdipGetImageWidth", &[u64::from(bitmap), u64::from(out + 8)]), Some(OK));
    assert_eq!(memory.read_u32(out + 8), Some(5));
}

#[test]
fn get_proc_address_through_gdipluss_api_set_gives_gdipluss_function() {
    for x64_process in [false, true] {
        let (ctx, mut memory) = if x64_process { x64() } else { x86() };
        ctx.shared.borrow_mut().x64 = x64_process;
        let mut builtin = (*ctx.builtin).clone();
        builtin.insert("__dynamic_base".to_owned(), 0x7000_0000);
        let mut ctx = ctx;
        ctx.builtin = std::rc::Rc::new(builtin);
        let kernel32 = |memory: &mut Sparse, function: &str, text: &str, first: &[u32]| {
            let _ = memory.write_bytes(0x10400, &[text.as_bytes(), b"\0"].concat());
            let args: Vec<u32> = first.iter().copied().chain([0x10400]).collect();
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &by_name(function), &args, 0).unwrap().value
        };
        let module = kernel32(&mut memory, "LoadLibraryA", SET, &[]);
        assert_ne!(module, 0, "x64 {x64_process}");
        assert_eq!(module, kernel32(&mut memory, "LoadLibraryA", "gdiplus.dll", &[]), "x64 {x64_process}");
        assert_ne!(kernel32(&mut memory, "GetProcAddress", "GdiplusStartup", &[module]), 0, "x64 {x64_process}");
    }
}
