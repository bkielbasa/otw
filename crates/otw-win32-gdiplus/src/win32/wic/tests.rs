//! WIC as WPF uses it: through the flat `_Proxy` exports (#58).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gdiplus::image::{encode_png, Bitmap, FORMAT_32BPP_ARGB};
use crate::win32::nt6::testing::{x64, Sparse};


const OUT: u32 = 0x10_0000;
const DATA: u32 = 0x20_0000;
const PIXELS: u32 = 0x30_0000;

fn wic(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

fn ptr(memory: &mut Sparse, at: u32) -> u64 {
    memory.read_ptr(at).unwrap()
}

fn u32_at(memory: &mut Sparse, at: u32) -> u32 {
    memory.read_u32(at).unwrap()
}

fn factory(ctx: &ApiContext, memory: &mut Sparse) -> u64 {
    assert_eq!(wic(ctx, memory, "WICCreateImagingFactory_Proxy", &[0x237, OUT.into()]), S_OK);
    ptr(memory, OUT)
}

/// A decoder of `file`, from a WIC stream over it in memory.
fn decoder_of(ctx: &ApiContext, memory: &mut Sparse, file: &[u8]) -> u64 {
    let factory = factory(ctx, memory);
    assert_eq!(wic(ctx, memory, "IWICImagingFactory_CreateStream_Proxy", &[factory, OUT.into()]), S_OK);
    let stream = ptr(memory, OUT);
    memory.write_bytes(DATA, file).unwrap();
    assert_eq!(wic(ctx, memory, "IWICStream_InitializeFromMemory_Proxy", &[stream, DATA.into(), file.len() as u64]), S_OK);
    let vendor = OUT + 0x100;
    assert_eq!(wic(ctx, memory, "IWICImagingFactory_CreateDecoderFromStream_Proxy", &[factory, stream, vendor.into(), 0, OUT.into()]), S_OK);
    ptr(memory, OUT)
}

fn frame0(ctx: &ApiContext, memory: &mut Sparse, decoder: u64) -> u64 {
    assert_eq!(wic(ctx, memory, "IWICBitmapDecoder_GetFrame_Proxy", &[decoder, 0, OUT.into()]), S_OK);
    ptr(memory, OUT)
}

fn size(ctx: &ApiContext, memory: &mut Sparse, source: u64) -> (u32, u32) {
    assert_eq!(wic(ctx, memory, "IWICBitmapSource_GetSize_Proxy", &[source, OUT.into(), (OUT + 4).into()]), S_OK);
    (u32_at(memory, OUT), u32_at(memory, OUT + 4))
}

fn format(ctx: &ApiContext, memory: &mut Sparse, source: u64) -> Guid {
    assert_eq!(wic(ctx, memory, "IWICBitmapSource_GetPixelFormat_Proxy", &[source, OUT.into()]), S_OK);
    memory.read_bytes(OUT, 16).unwrap().try_into().unwrap()
}

/// All of a 32-bit-per-pixel source's pixels, as the little-endian words
/// they are in memory.
fn words(ctx: &ApiContext, memory: &mut Sparse, source: u64) -> Vec<u32> {
    let (w, h) = size(ctx, memory, source);
    let stride = w * 4;
    assert_eq!(wic(ctx, memory, "IWICBitmapSource_CopyPixels_Proxy", &[source, 0, stride.into(), (stride * h).into(), PIXELS.into()]), S_OK);
    (0..w * h).map(|i| u32_at(memory, PIXELS + i * 4)).collect()
}

/// A 2 by 2 PNG: opaque red, half-transparent green, transparent, white.
pub(super) fn png() -> Vec<u8> {
    encode_png(&Bitmap::new(2, 2, FORMAT_32BPP_ARGB, vec![0xFFFF_0000, 0x8000_FF00, 0x0000_0000, 0xFFFF_FFFF]))
}

/// An icon file with a 1 by 1 and a 2 by 2 32-bit image (bottom-up DIBs
/// with their AND masks).
fn ico() -> Vec<u8> {
    let dib = |size: u32, pixel: u32| {
        let mut d = Vec::new();
        for v in [40u32, size, size * 2] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&32u16.to_le_bytes());
        d.extend_from_slice(&[0; 24]);
        for _ in 0..size * size {
            d.extend_from_slice(&pixel.to_le_bytes());
        }
        d.extend_from_slice(&vec![0; (4 * size) as usize]);
        d
    };
    let images = [(1u8, dib(1, 0xFF00_00FF)), (2u8, dib(2, 0xFF12_3456))];
    let mut file = vec![0, 0, 1, 0, images.len() as u8, 0];
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        file.extend_from_slice(&[*size, *size, 0, 0, 1, 0, 32, 0]);
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        file.extend_from_slice(data);
    }
    file
}

#[test]
fn a_png_from_a_stream_decodes_to_a_frame_of_bgra_pixels() {
    let (ctx, mut memory) = x64();
    let decoder = decoder_of(&ctx, &mut memory, &png());
    // WPF picks its decoder class by the container format, through the
    // decoder's information, and reads the MIME types in two calls.
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetDecoderInfo_Proxy", &[decoder, OUT.into()]), S_OK);
    let info = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapCodecInfo_GetContainerFormat_Proxy", &[info, OUT.into()]), S_OK);
    assert_eq!(memory.read_bytes(OUT, 16).unwrap(), guid("1b7cfaf4-713f-473c-bbcd-6137425faeaf"));
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapCodecInfo_GetMimeTypes_Proxy", &[info, 0, 0, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 10, "image/png and its zero");
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapCodecInfo_GetMimeTypes_Proxy", &[info, 5, DATA.into(), OUT.into()]), WINCODEC_ERR_INSUFFICIENTBUFFER);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapCodecInfo_GetMimeTypes_Proxy", &[info, 10, (OUT + 0x40).into(), OUT.into()]), S_OK);
    assert_eq!(read_wide(&mut memory, (OUT + 0x40).into()), "image/png");

    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetFrameCount_Proxy", &[decoder, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 1);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetFrame_Proxy", &[decoder, 1, OUT.into()]), WINCODEC_ERR_FRAMEMISSING);
    let frame = frame0(&ctx, &mut memory, decoder);
    assert_eq!(size(&ctx, &mut memory, frame), (2, 2));
    assert_eq!(format(&ctx, &mut memory, frame), FORMAT_32BPP_BGRA);
    assert_eq!(words(&ctx, &mut memory, frame), [0xFFFF_0000, 0x8000_FF00, 0x0000_0000, 0xFFFF_FFFF]);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_GetResolution_Proxy", &[frame, OUT.into(), (OUT + 8).into()]), S_OK);
    assert_eq!(f64::from_bits(ptr(&mut memory, OUT)), 96.0);

    // One row of a rectangle, into a buffer of its own size.
    let rect = OUT + 0x80;
    for (i, v) in [1u32, 1, 1, 1].iter().enumerate() {
        memory.write_u32(rect + 4 * i as u32, *v).unwrap();
    }
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_CopyPixels_Proxy", &[frame, rect.into(), 4, 4, PIXELS.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, PIXELS), 0xFFFF_FFFF);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_CopyPixels_Proxy", &[frame, 0, 8, 12, PIXELS.into()]), WINCODEC_ERR_INSUFFICIENTBUFFER);
}

#[test]
fn what_a_decoder_has_not_got_is_the_answer_wpf_takes_for_none() {
    let (ctx, mut memory) = x64();
    let decoder = decoder_of(&ctx, &mut memory, &png());
    let frame = frame0(&ctx, &mut memory, decoder);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapFrameDecode_GetMetadataQueryReader_Proxy", &[frame, OUT.into()]), WINCODEC_ERR_UNSUPPORTEDOPERATION);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapFrameDecode_GetThumbnail_Proxy", &[frame, OUT.into()]), WINCODEC_ERR_CODECNOTHUMBNAIL);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_CopyPalette_Proxy", &[frame, 0]), WINCODEC_ERR_PALETTEUNAVAILABLE);
    memory.write_u32(OUT, 7).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapFrameDecode_GetColorContexts_Proxy", &[frame, 0, 0, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 0, "no colour profiles");
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetMetadataQueryReader_Proxy", &[decoder, OUT.into()]), WINCODEC_ERR_UNSUPPORTEDOPERATION);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetThumbnail_Proxy", &[decoder, OUT.into()]), WINCODEC_ERR_CODECNOTHUMBNAIL);
    // Data no codec knows.
    let factory = factory(&ctx, &mut memory);
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateStream_Proxy", &[factory, OUT.into()]), S_OK);
    let stream = ptr(&mut memory, OUT);
    memory.write_bytes(DATA, b"not an image").unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICStream_InitializeFromMemory_Proxy", &[stream, DATA.into(), 12]), S_OK);
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateDecoderFromStream_Proxy", &[factory, stream, 0, 0, OUT.into()]), WINCODEC_ERR_COMPONENTNOTFOUND);
    assert_eq!(ptr(&mut memory, OUT), 0);
}

#[test]
fn an_icon_is_the_icon_container_and_its_largest_image() {
    let (ctx, mut memory) = x64();
    let decoder = decoder_of(&ctx, &mut memory, &ico());
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapDecoder_GetContainerFormat_Proxy", &[decoder, OUT.into()]), S_OK);
    assert_eq!(memory.read_bytes(OUT, 16).unwrap(), guid("a3a860c4-338f-4c17-919a-fba4b5628f21"));
    let frame = frame0(&ctx, &mut memory, decoder);
    assert_eq!(size(&ctx, &mut memory, frame), (2, 2));
    assert_eq!(words(&ctx, &mut memory, frame), [0xFF12_3456; 4]);
}

#[test]
fn a_format_converter_premultiplies_and_a_bitmap_of_it_locks_onto_its_pixels() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    let decoder = decoder_of(&ctx, &mut memory, &png());
    let frame = frame0(&ctx, &mut memory, decoder);
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateFormatConverter_Proxy", &[factory, OUT.into()]), S_OK);
    let converter = ptr(&mut memory, OUT);
    let pbgra = OUT + 0x200;
    memory.write_bytes(pbgra, &FORMAT_32BPP_PBGRA).unwrap();
    // Before Initialize it has no pixels.
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_GetSize_Proxy", &[converter, OUT.into(), (OUT + 4).into()]), WINCODEC_ERR_NOTINITIALIZED);
    assert_eq!(wic(&ctx, &mut memory, "IWICFormatConverter_Initialize_Proxy", &[converter, frame, pbgra.into(), 0, 0, 0, 0]), S_OK);
    assert_eq!(format(&ctx, &mut memory, converter), FORMAT_32BPP_PBGRA);
    assert_eq!(words(&ctx, &mut memory, converter), [0xFFFF_0000, 0x8000_8000, 0, 0xFFFF_FFFF]);

    // WPF's cached bitmap: a bitmap of the converter's pixels.
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateBitmapFromSource_Proxy", &[factory, converter, 1, OUT.into()]), S_OK);
    let bitmap = ptr(&mut memory, OUT);
    assert_eq!(format(&ctx, &mut memory, bitmap), FORMAT_32BPP_PBGRA);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmap_Lock_Proxy", &[bitmap, 0, 1, OUT.into()]), S_OK);
    let lock = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapLock_GetStride_Proxy", &[lock, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 8);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapLock_GetDataPointer_STA_Proxy", &[lock, OUT.into(), (OUT + 8).into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 16);
    let data = ptr(&mut memory, OUT + 8) as u32;
    assert_eq!(u32_at(&mut memory, data + 4), 0x8000_8000);
    // What is written through the lock is the bitmap's.
    memory.write_u32(data, 0xFF00_00FF).unwrap();
    assert_eq!(words(&ctx, &mut memory, bitmap)[0], 0xFF00_00FF);
    // A converter to a format with no conversion.
    memory.write_bytes(pbgra, &native_format(0x1C)).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateFormatConverter_Proxy", &[factory, OUT.into()]), S_OK);
    let other = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICFormatConverter_Initialize_Proxy", &[other, frame, pbgra.into(), 0, 0, 0, 0]), WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT);
}

#[test]
fn a_bitmap_from_memory_keeps_the_programs_pixels_and_its_resolution() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    let bgr = OUT + 0x200;
    memory.write_bytes(bgr, &FORMAT_24BPP_BGR).unwrap();
    // Two rows of one pixel, a 4-byte stride.
    memory.write_bytes(DATA, &[1, 2, 3, 0, 4, 5, 6, 0]).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateBitmapFromMemory_Proxy", &[factory, 1, 2, bgr.into(), 4, 8, DATA.into(), OUT.into()]), S_OK);
    let bitmap = ptr(&mut memory, OUT);
    assert_eq!(size(&ctx, &mut memory, bitmap), (1, 2));
    assert_eq!(format(&ctx, &mut memory, bitmap), FORMAT_24BPP_BGR);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapSource_CopyPixels_Proxy", &[bitmap, 0, 3, 6, PIXELS.into()]), S_OK);
    assert_eq!(memory.read_bytes(PIXELS, 6).unwrap(), [1, 2, 3, 4, 5, 6]);
    // WICConvertBitmapSource: to BGRA, opaque.
    let bgra = OUT + 0x300;
    memory.write_bytes(bgra, &FORMAT_32BPP_BGRA).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "WICConvertBitmapSource", &[bgra.into(), bitmap, OUT.into()]), S_OK);
    let converted = ptr(&mut memory, OUT);
    assert_eq!(words(&ctx, &mut memory, converted), [0xFF03_0201, 0xFF06_0504]);
}

#[test]
fn a_scaler_a_clipper_and_a_flip_rotator_give_their_sources_pixels_moved() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    let decoder = decoder_of(&ctx, &mut memory, &png());
    let frame = frame0(&ctx, &mut memory, decoder);
    // Twice the size: each pixel four times.
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateBitmapScaler_Proxy", &[factory, OUT.into()]), S_OK);
    let scaler = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapScaler_Initialize_Proxy", &[scaler, frame, 4, 4, 0]), S_OK);
    assert_eq!(size(&ctx, &mut memory, scaler), (4, 4));
    let scaled = words(&ctx, &mut memory, scaler);
    assert_eq!(scaled[..4], [0xFFFF_0000, 0xFFFF_0000, 0x8000_FF00, 0x8000_FF00]);
    assert_eq!(scaled[12..], [0, 0, 0xFFFF_FFFF, 0xFFFF_FFFF]);
    // The right column.
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateBitmapClipper_Proxy", &[factory, OUT.into()]), S_OK);
    let clipper = ptr(&mut memory, OUT);
    let rect = OUT + 0x80;
    for (i, v) in [1u32, 0, 1, 2].iter().enumerate() {
        memory.write_u32(rect + 4 * i as u32, *v).unwrap();
    }
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapClipper_Initialize_Proxy", &[clipper, frame, rect.into()]), S_OK);
    assert_eq!(words(&ctx, &mut memory, clipper), [0x8000_FF00, 0xFFFF_FFFF]);
    memory.write_u32(rect + 8, 2).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapClipper_Initialize_Proxy", &[clipper, frame, rect.into()]), E_INVALIDARG);
    // A quarter turn clockwise: the left column becomes the top row.
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateBitmapFlipRotator_Proxy", &[factory, OUT.into()]), S_OK);
    let rotator = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapFlipRotator_Initialize_Proxy", &[rotator, frame, 1]), S_OK);
    assert_eq!(words(&ctx, &mut memory, rotator), [0, 0xFFFF_0000, 0xFFFF_FFFF, 0x8000_FF00]);
    // Flipped horizontally.
    assert_eq!(wic(&ctx, &mut memory, "IWICBitmapFlipRotator_Initialize_Proxy", &[rotator, frame, 8]), S_OK);
    assert_eq!(words(&ctx, &mut memory, rotator), [0x8000_FF00, 0xFFFF_0000, 0xFFFF_FFFF, 0]);
}

#[test]
fn component_information_names_pixel_formats_and_codecs() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    let clsid = OUT + 0x200;
    memory.write_bytes(clsid, &FORMAT_24BPP_BGR).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateComponentInfo_Proxy", &[factory, clsid.into(), OUT.into()]), S_OK);
    let info = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICPixelFormatInfo_GetBitsPerPixel_Proxy", &[info, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 24);
    assert_eq!(wic(&ctx, &mut memory, "IWICPixelFormatInfo_GetChannelCount_Proxy", &[info, OUT.into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 3);
    assert_eq!(wic(&ctx, &mut memory, "IWICComponentInfo_GetCLSID_Proxy", &[info, OUT.into()]), S_OK);
    assert_eq!(memory.read_bytes(OUT, 16).unwrap(), FORMAT_24BPP_BGR);
    // A decoder by its CLSID, and something that is neither.
    memory.write_bytes(clsid, &guid("c61bfcdf-2e0f-4aad-a8d7-e06bafebcdfe")).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateComponentInfo_Proxy", &[factory, clsid.into(), OUT.into()]), S_OK);
    let ico = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "IWICComponentInfo_GetFriendlyName_Proxy", &[ico, 32, (OUT + 0x40).into(), OUT.into()]), S_OK);
    assert_eq!(read_wide(&mut memory, (OUT + 0x40).into()), "ICO Decoder");
    memory.write_bytes(clsid, &[0x55; 16]).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "IWICImagingFactory_CreateComponentInfo_Proxy", &[factory, clsid.into(), OUT.into()]), WINCODEC_ERR_COMPONENTNOTFOUND);
}

#[test]
fn query_interface_answers_each_objects_interfaces_and_the_factory_is_one() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    assert_eq!(super::factory(&ctx, &mut memory) as u64, factory, "one factory");
    let decoder = decoder_of(&ctx, &mut memory, &png());
    let frame = frame0(&ctx, &mut memory, decoder);
    let iid = OUT + 0x200;
    // A frame is an IWICBitmapSource, not an IWICBitmap.
    memory.write_bytes(iid, &guid("00000120-a8f2-4877-ba0a-fd2b6645fb94")).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "WIC_Frame_QueryInterface", &[frame, iid.into(), OUT.into()]), S_OK);
    assert_eq!(ptr(&mut memory, OUT), frame);
    memory.write_bytes(iid, &guid("00000121-a8f2-4877-ba0a-fd2b6645fb94")).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "WIC_Frame_QueryInterface", &[frame, iid.into(), OUT.into()]), E_NOINTERFACE);
    assert_eq!(ptr(&mut memory, OUT), 0);
    // The vtable methods are the flat exports' methods.
    assert_eq!(wic(&ctx, &mut memory, "WIC_Frame_GetSize", &[frame, OUT.into(), (OUT + 4).into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), 2);
    // Every vtable entry is a name the DLL answers.
    for name in entry_names() {
        assert_eq!(arg_count(&name), Some(10), "{name}");
    }
    assert!(entry_names().contains(&"WIC_Factory_CreateDecoderFromStream".to_owned()));
}

#[test]
fn pixels_convert_between_the_8_bit_formats() {
    let argb = [0x80FF_8000u32, 0xFF00_00FF];
    for format in [FORMAT_32BPP_BGRA, FORMAT_32BPP_BGR, FORMAT_24BPP_BGR, FORMAT_24BPP_RGB, format_32bpp_rgba(), format_32bpp_rgb()] {
        let p = Pixels::from_argb(2, 1, &argb, format).unwrap();
        let back = p.to_argb().unwrap();
        let opaque = format_info(&format).unwrap().1 == 3;
        let want: Vec<u32> = argb.iter().map(|&c| if opaque { c | 0xFF00_0000 } else { c }).collect();
        assert_eq!(back, want, "{format:02x?}");
    }
    // Premultiplied: half-transparent orange.
    let p = Pixels::from_argb(1, 1, &[0x80FF_8000], FORMAT_32BPP_PBGRA).unwrap();
    assert_eq!(p.data, [0x00, 0x40, 0x80, 0x80]);
    // Indexed, by the palette.
    let p = Pixels { width: 8, height: 1, format: FORMAT_1BPP_INDEXED, stride: 4, data: vec![0b1000_0001, 0, 0, 0], palette: vec![0xFF00_0000, 0xFFFF_0000] };
    assert_eq!(p.to_argb().unwrap(), [0xFFFF_0000, 0xFF00_0000, 0xFF00_0000, 0xFF00_0000, 0xFF00_0000, 0xFF00_0000, 0xFF00_0000, 0xFFFF_0000]);
}

#[test]
fn wic_is_a_system_dll_with_a_module_handle() {
    assert!(crate::win32::kernel32::system_module_handle("windowscodecs").is_some());
    assert!(crate::win32::dlls::builtin_dll("WindowsCodecs.dll"));
}

/// A 64-bit program's own bitmap source and IStream on its heap above
/// 4 GiB, their vtables too (#1666): their methods called through the
/// whole objects.
#[test]
fn a_64_bit_programs_source_and_stream_above_4_gib_are_called_whole() {
    use crate::win32::nt6::{testing::High, typeinfo::read_ptr};
    const SOURCE: u64 = 0x2_0000_1000;
    const STREAM: u64 = 0x2_0000_2000;
    const GET_SIZE: u64 = 0x3_0000_0030;
    const READ: u64 = 0x3_0000_0130;
    const SEEK: u64 = 0x3_0000_0150;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let wic = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap();
    m.object(SOURCE, 0x2_0000_1100, &[0x3_0000_0000, 0x3_0000_0010, 0x3_0000_0020, GET_SIZE]);
    assert_eq!(wic(&mut m, "IWICBitmapSource_GetSize_Proxy", &[SOURCE, OUT.into(), (OUT + 4).into()]), S_OK);
    assert_eq!(m.take_calls(), [(GET_SIZE, vec![SOURCE, OUT.into(), (OUT + 4).into()])]);
    // A decoder from the program's stream reads it from its start.
    m.object(STREAM, 0x2_0000_2100, &[0x3_0000_0100, 0x3_0000_0110, 0x3_0000_0120, READ, 0x3_0000_0140, SEEK]);
    assert_eq!(wic(&mut m, "WICCreateImagingFactory_Proxy", &[0x237, OUT.into()]), S_OK);
    let factory = read_ptr(&mut m, OUT.into());
    m.take_calls();
    assert_ne!(wic(&mut m, "IWICImagingFactory_CreateDecoderFromStream_Proxy", &[factory, STREAM, 0, 0, OUT.into()]), S_OK, "nothing in it");
    let calls: Vec<(u64, u64)> = m.take_calls().iter().map(|c| (c.0, c.1[0])).collect();
    assert_eq!(calls[..2], [(SEEK, STREAM), (READ, STREAM)]);
}

/// A 64-bit program's out pointers and buffers on its heap above 4 GiB
/// (#1690): interface pointers, scalars, GUIDs, DOUBLEs, strings, the
/// STATSTG, CopyPixels' rectangle and buffer, and the memory a bitmap is
/// made from, each written and read at its whole address.
#[test]
fn a_64_bit_programs_outs_and_buffers_above_4_gib_are_used_whole() {
    use crate::win32::nt6::{testing::High, typeinfo::read_ptr};
    const HEAP: u64 = 0x2_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let wic = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap();
    let dword = |m: &mut High, at: u64| u32::from_le_bytes(m.read_bytes_at(at, 4).unwrap().try_into().unwrap());
    // Interface pointers.
    assert_eq!(wic(&mut m, "WICCreateImagingFactory_Proxy", &[0x237, HEAP]), S_OK);
    let factory = read_ptr(&mut m, HEAP);
    assert!(matches!(object(&ctx, factory), Some(Object::Factory { outer: 0 })));
    assert_eq!(wic(&mut m, "IWICImagingFactory_CreateStream_Proxy", &[factory, HEAP + 8]), S_OK);
    let stream = read_ptr(&mut m, HEAP + 8);
    // The file in memory above 4 GiB, a decoder of it, its frame.
    let file = png();
    let _ = m.write_bytes_at(HEAP + 0x1000, &file);
    assert_eq!(wic(&mut m, "IWICStream_InitializeFromMemory_Proxy", &[stream, HEAP + 0x1000, file.len() as u64]), S_OK);
    // The STATSTG's type (at 8 for x64) and size (at 16), and a Seek's new position.
    assert_eq!(wic(&mut m, "IWICStream_Stat_Proxy", &[stream, HEAP + 0x100, 1]), S_OK);
    assert_eq!(dword(&mut m, HEAP + 0x108), 2, "STGTY_STREAM");
    assert_eq!(dword(&mut m, HEAP + 0x10C), 0, "padding before cbSize");
    assert_eq!(m.read_bytes_at(HEAP + 0x110, 8).unwrap(), (file.len() as u64).to_le_bytes());
    assert_eq!(wic(&mut m, "IWICStream_Seek_Proxy", &[stream, 4, 0, HEAP + 0x180]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x180, 8).unwrap(), 4u64.to_le_bytes());
    assert_eq!(wic(&mut m, "IWICImagingFactory_CreateDecoderFromStream_Proxy", &[factory, stream, HEAP + 0x200, 0, HEAP + 0x10]), S_OK);
    let decoder = read_ptr(&mut m, HEAP + 0x10);
    assert_eq!(wic(&mut m, "IWICBitmapDecoder_GetFrameCount_Proxy", &[decoder, HEAP + 0x18]), S_OK);
    assert_eq!(dword(&mut m, HEAP + 0x18), 1);
    assert_eq!(wic(&mut m, "IWICBitmapDecoder_GetFrame_Proxy", &[decoder, 0, HEAP + 0x20]), S_OK);
    let frame = read_ptr(&mut m, HEAP + 0x20);
    // Scalars, a GUID and DOUBLEs.
    assert_eq!(wic(&mut m, "IWICBitmapSource_GetSize_Proxy", &[frame, HEAP + 0x28, HEAP + 0x2C]), S_OK);
    assert_eq!((dword(&mut m, HEAP + 0x28), dword(&mut m, HEAP + 0x2C)), (2, 2));
    assert_eq!(wic(&mut m, "IWICBitmapSource_GetPixelFormat_Proxy", &[frame, HEAP + 0x300]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x300, 16).unwrap(), FORMAT_32BPP_BGRA);
    assert_eq!(wic(&mut m, "IWICBitmapSource_GetResolution_Proxy", &[frame, HEAP + 0x310, HEAP + 0x318]), S_OK);
    assert!(f64::from_le_bytes(m.read_bytes_at(HEAP + 0x310, 8).unwrap().try_into().unwrap()) > 0.0);
    // CopyPixels: the rectangle (the second row) and the buffer above 4 GiB.
    for (i, v) in [0u32, 1, 2, 1].iter().enumerate() {
        let _ = m.write_bytes_at(HEAP + 0x400 + 4 * i as u64, &v.to_le_bytes());
    }
    assert_eq!(wic(&mut m, "IWICBitmapSource_CopyPixels_Proxy", &[frame, HEAP + 0x400, 8, 8, HEAP + 0x500]), S_OK);
    assert_eq!((dword(&mut m, HEAP + 0x500), dword(&mut m, HEAP + 0x504)), (0x0000_0000, 0xFFFF_FFFF), "transparent, white");
    // A string, through the decoder's information.
    assert_eq!(wic(&mut m, "IWICBitmapDecoder_GetDecoderInfo_Proxy", &[decoder, HEAP + 0x30]), S_OK);
    let info = read_ptr(&mut m, HEAP + 0x30);
    assert_eq!(wic(&mut m, "IWICBitmapCodecInfo_GetMimeTypes_Proxy", &[info, 10, HEAP + 0x600, HEAP + 0x38]), S_OK);
    assert_eq!((read_wide(&mut m, HEAP + 0x600), dword(&mut m, HEAP + 0x38)), ("image/png".into(), 10));
    // A bitmap made from the program's memory above 4 GiB, locked: its
    // lock's pointer and size written whole.
    let _ = m.write_bytes_at(HEAP + 0x700, &0x8040_2010u32.to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x800, &FORMAT_32BPP_BGRA);
    assert_eq!(wic(&mut m, "IWICImagingFactory_CreateBitmapFromMemory_Proxy", &[factory, 1, 1, HEAP + 0x800, 4, 4, HEAP + 0x700, HEAP + 0x40]), S_OK);
    let bitmap = read_ptr(&mut m, HEAP + 0x40);
    assert_eq!(wic(&mut m, "IWICBitmap_Lock_Proxy", &[bitmap, 0, 1, HEAP + 0x48]), S_OK);
    let lock = read_ptr(&mut m, HEAP + 0x48);
    assert_eq!(wic(&mut m, "IWICBitmapLock_GetDataPointer_Proxy", &[lock, HEAP + 0x50, HEAP + 0x58]), S_OK);
    assert_eq!(dword(&mut m, HEAP + 0x50), 4);
    let data = read_ptr(&mut m, HEAP + 0x58);
    assert_eq!(m.read_bytes_at(data, 4).unwrap(), 0x8040_2010u32.to_le_bytes());
    // Nothing went to the outs' low halves.
    assert_eq!(m.low.read_bytes(0, 0x100), Some(vec![0; 0x100]));
}

/// A 32-bit program's IStream: Seek's LARGE_INTEGER move is two stack
/// slots (low half first), so Seek(0, STREAM_SEEK_SET, NULL) passes four
/// arguments after `this`, which the stdcall method removes all of; with
/// three it removed a slot of its caller's.
#[test]
fn a_32_bit_programs_stream_is_sought_with_its_move_in_two_slots() {
    use crate::win32::nt6::testing::Calls;
    const STREAM: u32 = 0x5000;
    const READ: u64 = 0x7030;
    const SEEK: u64 = 0x7050;
    let ctx = ApiContext::default();
    let mut m = Calls::new(Sparse::new(4));
    m.write_u32(STREAM, 0x5100).unwrap();
    for (slot, method) in [0x7000u32, 0x7010, 0x7020, READ as u32, 0x7040, SEEK as u32].iter().enumerate() {
        m.write_u32(0x5100 + 4 * slot as u32, *method).unwrap();
    }
    assert_eq!(stream_bytes(&ctx, &mut m, STREAM.into()).as_deref(), Some(&Vec::new()));
    assert_eq!(m.calls[0], (SEEK, vec![u64::from(STREAM), 0, 0, 0, 0]));
    assert_eq!(m.calls[1].0, READ);
    assert_eq!(m.calls[1].1.len(), 4, "Read(this, buffer, count, &read)");
    // A 64-bit program's: the move in one register.
    assert_eq!(seek_start_args(8), [0, 0, 0]);
}

#[test]
fn co_create_instance_of_the_imaging_factory_gives_the_factory() {
    // #1874: Double Commander makes CLSID_WICImagingFactory through COM at
    // start and stops on REGDB_E_CLASSNOTREG.
    use crate::win32::dlls::Dll;
    let (ctx, mut memory) = x64();
    let iid = OUT + 0x200;
    memory.write_bytes(iid, &guid("ec5ec8a9-c395-4314-9c77-54d7a935ff70")).unwrap();
    let clsid = guid(CLSID_IMAGING_FACTORY);
    assert_eq!(DLL.create_instance(&ctx, &mut memory, &clsid, 0, iid, OUT), Some(S_OK as u32));
    let made = ptr(&mut memory, OUT);
    assert_eq!(made, factory(&ctx, &mut memory), "the one factory");
    // Through its vtable, as the program goes on.
    assert_eq!(wic(&ctx, &mut memory, "WIC_Factory_CreateStream", &[made, OUT.into()]), S_OK);
    // An interface it has not: E_NOINTERFACE, NULL.
    memory.write_bytes(iid, &guid("00000121-a8f2-4877-ba0a-fd2b6645fb94")).unwrap();
    assert_eq!(DLL.create_instance(&ctx, &mut memory, &clsid, 0, iid, OUT), Some(E_NOINTERFACE as u32));
    assert_eq!(ptr(&mut memory, OUT), 0);
    // Aggregated with a non-IUnknown IID: CLASS_E_NOAGGREGATION. Another
    // class: not WIC's.
    assert_eq!(DLL.create_instance(&ctx, &mut memory, &clsid, 0x5000, iid, OUT), Some(0x8004_0110));
    assert_eq!(DLL.create_instance(&ctx, &mut memory, &guid("00000000-0000-0000-0000-000000000001"), 0, iid, OUT), None);
}

#[test]
fn an_outer_object_aggregates_both_imaging_factories() {
    use crate::win32::dlls::Dll;
    use crate::win32::nt6::testing::High;
    use crate::win32::nt6::typeinfo::read_ptr;
    const HIGH_OUTER: u64 = 0x2_0000_5000;
    const IID_AT: u64 = 0x2_0000_6000;
    const HIGH_OUT: u64 = 0x2_0000_7000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let outer_vt = [0x3_0000_0100u64, 0x3_0000_0110, 0x3_0000_0120];
    m.object(HIGH_OUTER, 0x2_0000_5100, &outer_vt);
    m.answers.push((outer_vt[0], 2, HIGH_OUTER));

    for clsid_text in [CLSID_IMAGING_FACTORY, CLSID_IMAGING_FACTORY2] {
        let clsid = guid(clsid_text);
        let iid = OUT + 0x200;
        let _ = m.write_bytes(iid, &guid("ec5ec8a9-c395-4314-9c77-54d7a935ff70"));
        assert_eq!(DLL.create_instance(&ctx, &mut m, &clsid, HIGH_OUTER, iid, OUT), Some(0x8004_0110));
        assert_eq!(read_ptr(&mut m, OUT.into()), 0);

        let _ = m.write_bytes(iid, &guid("00000000-0000-0000-c000-000000000046"));
        assert_eq!(DLL.create_instance(&ctx, &mut m, &clsid, HIGH_OUTER, iid, OUT), Some(S_OK as u32));
        let inner = read_ptr(&mut m, OUT.into());
        assert_ne!(inner, 0);
        assert!(m.take_calls().is_empty());

        let _ = m.write_bytes_at(IID_AT, &guid("00000000-0000-0000-c000-000000000046"));
        assert_eq!(call(&ctx, &mut m, "WIC_Inner_QueryInterface", &[inner, IID_AT, HIGH_OUT]).unwrap().wide, Some(S_OK));
        assert_eq!(read_ptr(&mut m, HIGH_OUT), inner);
        assert_eq!(call(&ctx, &mut m, "WIC_Inner_Release", &[inner]).unwrap().wide, Some(1));
        assert!(m.take_calls().is_empty());

        for secondary in ["ec5ec8a9-c395-4314-9c77-54d7a935ff70", "412d0c3a-9650-44fa-af5b-dd2a06c8e8fb"] {
            let _ = m.write_bytes_at(IID_AT, &guid(secondary));
            assert_eq!(call(&ctx, &mut m, "WIC_Inner_QueryInterface", &[inner, IID_AT, HIGH_OUT]).unwrap().wide, Some(S_OK));
            let face = read_ptr(&mut m, HIGH_OUT);
            assert!(face != 0 && face != inner);
            assert_eq!(m.take_calls(), [(outer_vt[1], vec![HIGH_OUTER])]);

            let _ = m.write_bytes_at(IID_AT, &guid("00000000-0000-0000-c000-000000000046"));
            assert_eq!(call(&ctx, &mut m, "WIC_Factory_QueryInterface", &[face, IID_AT, HIGH_OUT + 8]).unwrap().wide, Some(S_OK));
            assert_eq!(read_ptr(&mut m, HIGH_OUT + 8), HIGH_OUTER);
            assert_eq!(call(&ctx, &mut m, "WIC_Factory_AddRef", &[face]).unwrap().wide, Some(0));
            assert_eq!(call(&ctx, &mut m, "WIC_Factory_Release", &[face]).unwrap().wide, Some(0));
            assert_eq!(
                m.take_calls(),
                [(outer_vt[0], vec![HIGH_OUTER, IID_AT, HIGH_OUT + 8]), (outer_vt[1], vec![HIGH_OUTER]), (outer_vt[2], vec![HIGH_OUTER])]
            );
            assert_eq!(call(&ctx, &mut m, "WIC_Factory_CreateStream", &[face, HIGH_OUT + 16]).unwrap().wide, Some(S_OK));
            assert_ne!(read_ptr(&mut m, HIGH_OUT + 16), 0);
        }

        assert_eq!(call(&ctx, &mut m, "WIC_Inner_Release", &[inner]).unwrap().wide, Some(0));
        assert!(m.take_calls().is_empty());
        assert!(!ctx.shared.borrow().ext.get::<State>().objects.contains_key(&(inner as u32)));
    }
}

#[test]
fn the_component_enumerator_lists_the_decoders() {
    // #1874: Double Commander lists WIC's decoders (WICDecoder) at start,
    // each one's file extensions.
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Factory_CreateComponentEnumerator", &[factory, 1, 0, OUT.into()]), S_OK);
    let list = ptr(&mut memory, OUT);
    let items = OUT + 0x100;
    let fetched = OUT + 0x80;
    let mut extensions = Vec::new();
    loop {
        let result = wic(&ctx, &mut memory, "WIC_Enumerator_Next", &[list, 1, items.into(), fetched.into()]);
        if u32_at(&mut memory, fetched) == 0 {
            assert_eq!(result, S_FALSE, "the end");
            break;
        }
        assert_eq!(result, S_OK);
        let info = ptr(&mut memory, items);
        assert_eq!(wic(&ctx, &mut memory, "WIC_CodecInfo_GetComponentType", &[info, OUT.into()]), S_OK);
        assert_eq!(u32_at(&mut memory, OUT), 1, "WICDecoder");
        let text = OUT + 0x400;
        assert_eq!(wic(&ctx, &mut memory, "WIC_CodecInfo_GetFileExtensions", &[info, 64, text.into(), OUT.into()]), S_OK);
        let units: Vec<u16> = memory.read_bytes(text, 128).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        extensions.push(String::from_utf16_lossy(&units).to_ascii_lowercase());
    }
    assert_eq!(extensions.len(), CODECS.len());
    assert!(extensions.iter().any(|e| e.contains(".png")), "{extensions:?}");
    // Reset, Skip and Clone as IEnumUnknown's: all of them, fewer than asked.
    assert_eq!(wic(&ctx, &mut memory, "WIC_Enumerator_Reset", &[list]), S_OK);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Enumerator_Skip", &[list, 1]), S_OK);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Enumerator_Clone", &[list, OUT.into()]), S_OK);
    let copy = ptr(&mut memory, OUT);
    let many = CODECS.len() as u64 + 5;
    assert_eq!(wic(&ctx, &mut memory, "WIC_Enumerator_Next", &[copy, many, items.into(), fetched.into()]), S_FALSE);
    assert_eq!(u32_at(&mut memory, fetched) as usize, CODECS.len() - 1);
    // Encoders: none to list.
    assert_eq!(wic(&ctx, &mut memory, "WIC_Factory_CreateComponentEnumerator", &[factory, 2, 0, OUT.into()]), S_OK);
    let encoders = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Enumerator_Next", &[encoders, 1, items.into(), fetched.into()]), S_FALSE);
    assert_eq!(u32_at(&mut memory, fetched), 0);
}

/// #2003: cairo's aliased and grayscale glyphs go into 8bppAlpha bitmaps
/// (Windows' WIC makes them, `d2d2003.cpp`): a byte a pixel, copied out
/// in rows of the caller's stride. OTW made none (an unknown format).
#[test]
fn an_8bpp_alpha_bitmap_has_a_byte_a_pixel() {
    let (ctx, mut memory) = x64();
    let factory = factory(&ctx, &mut memory);
    let alpha = OUT + 0x200;
    memory.write_bytes(alpha, &format_8bpp_alpha()).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "WIC_Factory_CreateBitmap", &[factory, 5, 3, alpha.into(), 2, OUT.into()]), S_OK);
    let bitmap = ptr(&mut memory, OUT);
    assert_eq!(format(&ctx, &mut memory, bitmap), format_8bpp_alpha());
    assert_eq!(wic(&ctx, &mut memory, "WIC_Bitmap_Lock", &[bitmap, 0, 3, OUT.into()]), S_OK);
    let lock = ptr(&mut memory, OUT);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Lock_GetStride", &[lock, OUT.into()]), S_OK);
    let stride = u32_at(&mut memory, OUT);
    assert!(stride >= 5, "{stride}");
    assert_eq!(wic(&ctx, &mut memory, "WIC_Lock_GetDataPointer", &[lock, OUT.into(), (OUT + 8).into()]), S_OK);
    assert_eq!(u32_at(&mut memory, OUT), stride * 2 + 5, "the last row ends at its fifth byte");
    let data = ptr(&mut memory, OUT + 8) as u32;
    memory.write_bytes(data + stride, &[1, 2, 3, 4, 5]).unwrap();
    memory.write_bytes(PIXELS, &[0xEE; 16]).unwrap();
    assert_eq!(wic(&ctx, &mut memory, "WIC_Bitmap_CopyPixels", &[bitmap, 0, 5, 15, PIXELS.into()]), S_OK);
    assert_eq!(memory.read_bytes(PIXELS, 16).unwrap(), [0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 0, 0, 0, 0, 0, 0xEE]);
    assert_eq!(wic(&ctx, &mut memory, "WIC_Bitmap_CopyPixels", &[bitmap, 0, 5, 14, PIXELS.into()]), WINCODEC_ERR_INSUFFICIENTBUFFER);
}

#[test]
fn stream_stat_lays_statstg_out_for_the_pointer_size() {
    // #2898: STATSTG has pwcsName at 0, type right after it (4 in x86, 8 in
    // x64), 4 bytes of padding in x64, and 8-aligned cbSize at 8 or 16.
    for (ptr_size, kind_at, size_at, length) in [(4u32, 4usize, 8usize, 72usize), (8, 8, 16, 80)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut m = Sparse::new(ptr_size);
        let f = factory(&ctx, &mut m);
        assert_eq!(wic(&ctx, &mut m, "IWICImagingFactory_CreateStream_Proxy", &[f, OUT.into()]), S_OK);
        let stream = ptr(&mut m, OUT);
        m.write_bytes(DATA, &[0xAB; 0x123]).unwrap();
        assert_eq!(wic(&ctx, &mut m, "IWICStream_InitializeFromMemory_Proxy", &[stream, DATA.into(), 0x123]), S_OK);

        let stat = OUT + 0x200;
        m.write_bytes(stat, &[0xEE; 96]).unwrap();
        assert_eq!(wic(&ctx, &mut m, "WIC_Stream_Stat", &[stream, stat.into(), 1]), S_OK);
        let b = m.read_bytes(stat, 96).unwrap();
        assert!(b[..ptr_size as usize].iter().all(|&x| x == 0), "{ptr_size}: pwcsName");
        assert_eq!(u32::from_le_bytes(b[kind_at..kind_at + 4].try_into().unwrap()), 2, "{ptr_size}: STGTY_STREAM");
        assert!(b[kind_at + 4..size_at].iter().all(|&x| x == 0), "{ptr_size}: padding");
        assert_eq!(u64::from_le_bytes(b[size_at..size_at + 8].try_into().unwrap()), 0x123, "{ptr_size}: cbSize");
        assert!(b[size_at + 8..length].iter().all(|&x| x == 0), "{ptr_size}: tail");
        assert_eq!(b[length], 0xEE, "{ptr_size}: STATSTG length");
    }
}
