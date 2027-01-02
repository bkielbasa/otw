//! WIC as a 32-bit program calls it (#2897): the class, the stack slots
//! each method removes, DOUBLEs and LARGE_INTEGERs in two of them, and
//! 4-byte pointers out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::png;
use super::*;
use crate::win32::nt6::testing::{x86, Calls, Sparse};

const OUT: u32 = 0x10_0000;
const GUID_AT: u32 = 0x10_0100;
const DATA: u32 = 0x20_0000;
const PIXELS: u32 = 0x30_0000;
const OK: u32 = S_OK as u32;

/// A 32-bit program's call through the system call interface, as its
/// vtable's thunk makes it.
fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::syscall::{Args, SystemCalls};
    let import = ImportName::ByName(name.into());
    let count = SystemCalls::arg_count(ctx, DLL_NAME, &import).unwrap_or_else(|| panic!("{name}: no 32-bit implementation"));
    assert_eq!(count, args.len(), "{name}'s stack slots");
    let outcome = SystemCalls::call(ctx, memory, DLL_NAME, &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name}: not handled"));
    assert_eq!(outcome.arg_count, args.len(), "{name} removes its slots");
    outcome.value
}

fn made(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    // (Behind the pointer nothing is written: it is 4 bytes.)
    memory.write_u32(OUT + 4, 0xEEEE_EEEE).unwrap();
    assert_eq!(call32(ctx, memory, name, args), OK, "{name}");
    assert_eq!(memory.read_u32(OUT + 4), Some(0xEEEE_EEEE), "{name}");
    memory.read_u32(OUT).unwrap()
}

/// CoCreateInstance(clsid, NULL, IID_IWICImagingFactory).
fn factory_of(ctx: &ApiContext, memory: &mut Sparse, clsid: &str) -> u32 {
    memory.write_bytes(GUID_AT, &guid("ec5ec8a9-c395-4314-9c77-54d7a935ff70")).unwrap();
    let hr = crate::win32::dlls::Dll::create_instance(&DLL, ctx, memory, &guid(clsid), 0, GUID_AT, OUT);
    assert_eq!(hr, Some(OK), "{clsid}");
    memory.read_u32(OUT).unwrap()
}

#[test]
fn both_factory_classes_are_registered_for_32_bit_programs() {
    let (ctx, mut memory) = x86();
    for clsid in [CLSID_IMAGING_FACTORY, CLSID_IMAGING_FACTORY2] {
        let class = crate::win32::nt6::classobj::of(&ctx, &guid(clsid)).expect("the class");
        assert_eq!(class.dll, "windowscodecs.dll");
        assert_ne!(factory_of(&ctx, &mut memory, clsid), 0);
    }
}

#[test]
fn every_vtable_method_has_its_32_bit_stack_slots() {
    for name in entry_names() {
        assert!(abi::arg_count32(&name).is_some(), "{name}");
    }
    // wincodec.h's prototypes, `this` included.
    for (name, slots) in [
        ("WIC_Inner_Release", 1),
        ("WIC_Factory_QueryInterface", 3),
        ("WIC_Factory_CreateDecoderFromFilename", 6),
        ("WIC_Factory_CreateDecoderFromStream", 5),
        ("WIC_Factory_CreateStream", 2),
        ("WIC_Factory_CreateBitmapFromMemory", 8),
        ("WIC_Factory_CreateBitmapFromHBITMAP", 5),
        ("WIC_Factory_CreateBitmapFromHICON", 3),
        ("WIC_Factory_CreateComponentEnumerator", 4),
        // A LARGE_INTEGER and two ULARGE_INTEGERs by value.
        ("WIC_Stream_Seek", 5),
        ("WIC_Stream_SetSize", 3),
        ("WIC_Stream_CopyTo", 6),
        ("WIC_Stream_LockRegion", 6),
        ("WIC_Stream_InitializeFromIStreamRegion", 6),
        ("WIC_Frame_CopyPixels", 5),
        // Two DOUBLEs, and one.
        ("WIC_Bitmap_SetResolution", 5),
        ("WIC_Converter_Initialize", 8),
        ("WIC_Scaler_Initialize", 5),
        ("WIC_Clipper_Initialize", 3),
        ("WIC_CodecInfo_GetPatterns", 5),
        ("WIC_PixelInfo_GetChannelMask", 5),
        ("WIC_Enumerator_Reset", 1),
        ("IWICBitmapSource_CopyPixels_Proxy", 5),
        ("IWICFormatConverter_Initialize_Proxy", 8),
        ("IEnumUnknown_Next_WIC_Proxy", 4),
        ("WICCreateImagingFactory_Proxy", 2),
        ("WICConvertBitmapSource", 3),
        ("WICCreateBitmapFromSectionEx", 8),
    ] {
        assert_eq!(abi::arg_count32(name), Some(slots), "{name}");
    }
    // Not guessed at: OTW has no encoder, and no such methods.
    for name in ["IWICBitmapEncoder_Commit_Proxy", "WIC_Factory_NoSuchMethod", "WIC_NoSuchKind_Release", "NoSuchFunction"] {
        assert_eq!(abi::arg_count32(name), None, "{name}");
    }
}

#[test]
fn a_32_bit_program_loads_and_scales_a_png_as_delphi_does() {
    let (ctx, mut m) = x86();
    let factory = factory_of(&ctx, &mut m, CLSID_IMAGING_FACTORY);
    let stream = made(&ctx, &mut m, "WIC_Factory_CreateStream", &[factory, OUT]);
    let file = png();
    m.write_bytes(DATA, &file).unwrap();
    assert_eq!(call32(&ctx, &mut m, "WIC_Stream_InitializeFromMemory", &[stream, DATA, file.len() as u32]), OK);
    // Stat(&stat, STATFLAG_NONAME): type at 4, cbSize at 8, 72 bytes.
    m.write_bytes(OUT + 0x40, &[0xEE; 80]).unwrap();
    assert_eq!(call32(&ctx, &mut m, "WIC_Stream_Stat", &[stream, OUT + 0x40, 1]), OK);
    assert_eq!(m.read_u32(OUT + 0x40), Some(0), "pwcsName");
    assert_eq!(m.read_u32(OUT + 0x44), Some(2), "STGTY_STREAM");
    assert_eq!(m.read_u64(OUT + 0x48), Some(file.len() as u64), "cbSize");
    assert_eq!(m.read_bytes(OUT + 0x40 + 71, 2), Some(vec![0, 0xEE]), "72-byte STATSTG");
    // Seek(-4, STREAM_SEEK_END, &position): the move in two slots.
    assert_eq!(call32(&ctx, &mut m, "WIC_Stream_Seek", &[stream, -4i32 as u32, u32::MAX, 2, OUT + 0x20]), OK);
    assert_eq!(m.read_u64(OUT + 0x20), Some(file.len() as u64 - 4));
    let decoder = made(&ctx, &mut m, "WIC_Factory_CreateDecoderFromStream", &[factory, stream, 0, 0, OUT]);
    let frame = made(&ctx, &mut m, "WIC_Decoder_GetFrame", &[decoder, 0, OUT]);
    // (source, &format, dither, palette, DOUBLE threshold, translate)
    let converter = made(&ctx, &mut m, "WIC_Factory_CreateFormatConverter", &[factory, OUT]);
    m.write_bytes(GUID_AT, &FORMAT_32BPP_PBGRA).unwrap();
    assert_eq!(call32(&ctx, &mut m, "WIC_Converter_Initialize", &[converter, frame, GUID_AT, 0, 0, 0, 0, 0]), OK);
    let scaler = made(&ctx, &mut m, "WIC_Factory_CreateBitmapScaler", &[factory, OUT]);
    assert_eq!(call32(&ctx, &mut m, "WIC_Scaler_Initialize", &[scaler, converter, 4, 4, 3]), OK);
    assert_eq!(call32(&ctx, &mut m, "WIC_Scaler_GetSize", &[scaler, OUT, OUT + 4]), OK);
    assert_eq!((m.read_u32(OUT), m.read_u32(OUT + 4)), (Some(4), Some(4)));
    assert_eq!(call32(&ctx, &mut m, "WIC_Scaler_CopyPixels", &[scaler, 0, 16, 64, PIXELS]), OK);
    assert_eq!(m.read_u32(PIXELS), Some(0xFFFF_0000), "red, top left");
    assert_eq!(m.read_u32(PIXELS + 60), Some(0xFFFF_FFFF), "white, bottom right");
}

#[test]
fn a_bitmaps_resolution_comes_as_two_doubles_on_the_stack() {
    let (ctx, mut m) = x86();
    let factory = factory_of(&ctx, &mut m, CLSID_IMAGING_FACTORY);
    m.write_bytes(GUID_AT, &FORMAT_32BPP_BGRA).unwrap();
    let bitmap = made(&ctx, &mut m, "WIC_Factory_CreateBitmap", &[factory, 2, 2, GUID_AT, 1, OUT]);
    let half = |v: f64| [v.to_bits() as u32, (v.to_bits() >> 32) as u32];
    let ([x, x_high], [y, y_high]) = (half(120.5), half(144.25));
    assert_eq!(call32(&ctx, &mut m, "WIC_Bitmap_SetResolution", &[bitmap, x, x_high, y, y_high]), OK);
    assert_eq!(call32(&ctx, &mut m, "WIC_Bitmap_GetResolution", &[bitmap, OUT, OUT + 8]), OK);
    assert_eq!((m.read_u64(OUT).map(f64::from_bits), m.read_u64(OUT + 8).map(f64::from_bits)), (Some(120.5), Some(144.25)));
}

#[test]
fn an_enumerators_objects_are_4_bytes_apart() {
    let (ctx, mut m) = x86();
    let factory = factory_of(&ctx, &mut m, CLSID_IMAGING_FACTORY);
    let list = made(&ctx, &mut m, "WIC_Factory_CreateComponentEnumerator", &[factory, 1, 0, OUT]);
    assert_eq!(call32(&ctx, &mut m, "WIC_Enumerator_Next", &[list, 2, OUT, OUT + 0x20]), OK);
    assert_eq!(m.read_u32(OUT + 0x20), Some(2));
    for at in [OUT, OUT + 4] {
        let info = m.read_u32(at).unwrap();
        assert!(matches!(object(&ctx, info.into()), Some(Object::CodecInfo(_))), "{info:#x}");
    }
}

#[test]
fn a_flat_export_hands_a_programs_own_object_its_slots() {
    // A 32-bit program's own IWICFormatConverter and IWICBitmapSource:
    // each method gets the slots it removes, the DOUBLE in two.
    const OBJECT: u32 = 0x5000;
    let (ctx, sparse) = x86();
    let mut m = Calls::new(sparse);
    m.write_u32(OBJECT, 0x5100).unwrap();
    for slot in 0..10 {
        m.write_u32(0x5100 + 4 * slot, 0x7000 + 0x10 * slot).unwrap();
    }
    let args = [OBJECT, 0x11, 0x22, 0, 0x33, 0x4444, 0x5555, 1];
    call32(&ctx, &mut m, "IWICFormatConverter_Initialize_Proxy", &args);
    call32(&ctx, &mut m, "IWICBitmapSource_GetSize_Proxy", &[OBJECT, OUT, OUT + 4]);
    let calls: Vec<(u64, Vec<u64>)> = m.calls.clone();
    assert_eq!(calls[0], (0x7080, args.iter().map(|&a| a.into()).collect()));
    assert_eq!(calls[1], (0x7030, vec![OBJECT.into(), OUT.into(), (OUT + 4).into()]));
}
