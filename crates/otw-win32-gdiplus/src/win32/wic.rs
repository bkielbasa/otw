//! The Windows Imaging Component (WindowsCodecs.dll): the codecs and
//! bitmap objects WPF decodes and draws its images with (#58).
//!
//! WPF reaches WIC two ways: PresentationCore through the DLL's flat
//! `IWIC..._Proxy` exports (each the interface's method of its first
//! argument), and its native half (`wpfgfx_cor3`) through the objects'
//! vtables, from the factory `WICCreateImagingFactory_Proxy` gives. Both
//! land here. The objects are OTW's: a factory, streams, decoders and
//! their frames (decoded with GDI+'s codecs, `gdiplus::image::decode`),
//! bitmaps whose pixels are in guest memory (for Lock), and the
//! transforms over a source (format converter, scaler, clipper,
//! flip-rotator), which work out their pixels when asked for them. A
//! source that is not OTW's (a program's own IWICBitmapSource, a stream
//! the program implements) is read through its vtable.
//!
//! Frames come out as 32bppBGRA, as Windows' ICO and PNG decoders give
//! them; conversions cover the 8-bit-per-channel formats (BGRA, PBGRA,
//! BGR, RGB, RGBA, PRGBA, grey) and indexed ones with a palette.
//! Encoders and metadata are not there: they answer
//! WINCODEC_ERR_UNSUPPORTEDOPERATION, which WPF takes as "none". How a
//! 32-bit program's calls come is in [`abi`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use crate::kernel::pe::ImportName;
use crate::win32::dlls::Answer;
use crate::win32::nt6::classobj::Class;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_FAIL: u64 = 0x8000_4005;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const WINCODEC_ERR_NOTINITIALIZED: u64 = 0x8898_2F0C;
const WINCODEC_ERR_CODECNOTHUMBNAIL: u64 = 0x8898_2F44;
const WINCODEC_ERR_PALETTEUNAVAILABLE: u64 = 0x8898_2F45;
const WINCODEC_ERR_COMPONENTNOTFOUND: u64 = 0x8898_2F50;
const WINCODEC_ERR_FRAMEMISSING: u64 = 0x8898_2F62;
const WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT: u64 = 0x8898_2F80;
const WINCODEC_ERR_UNSUPPORTEDOPERATION: u64 = 0x8898_2F81;
const WINCODEC_ERR_INSUFFICIENTBUFFER: u64 = 0x8898_2F8C;
const WINCODEC_ERR_BADIMAGE: u64 = 0x8898_2F60;

/// WIC in the DLL registry.
pub struct Wic;

/// What `leaves` registers.
pub static DLL: Wic = Wic;

/// The DLL's name, as its module handle names it.
pub const DLL_NAME: &str = "WindowsCodecs.dll";

fn is_wic(dll: &str) -> bool {
    dll.eq_ignore_ascii_case(DLL_NAME) || dll.eq_ignore_ascii_case("windowscodecs")
}

impl crate::win32::dlls::Dll for Wic {
    fn name(&self) -> &'static str {
        "wic"
    }

    fn order(&self) -> u8 {
        21
    }

    fn wide32_arg_count(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        is_wic(dll).then(|| name.as_str().and_then(abi::arg_count32))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> Answer<ApiOutcome> {
        let text = name.as_str().filter(|_| is_wic(dll))?;
        let count = abi::arg_count32(text)?;
        Some(call(ctx, memory, text, &abi::widen32(text, args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        is_wic(dll).then(|| name.as_str().and_then(arg_count))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
        is_wic(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(entry_names().into_iter().map(|name| (DLL_NAME.to_owned(), name)));
    }

    fn classes(&self) -> Vec<Class> {
        [CLSID_IMAGING_FACTORY, CLSID_IMAGING_FACTORY2].map(|clsid| Class::new(guid(clsid), "windowscodecs.dll")).to_vec()
    }

    /// CoCreateInstance(CLSID_WICImagingFactory or ...Factory2): the
    /// factory WICCreateImagingFactory_Proxy gives. Double Commander's
    /// Free Pascal start makes one and stops on REGDB_E_CLASSNOTREG
    /// (#1874), as does the form of a 32-bit Delphi program with a
    /// TImageCollection (#2897).
    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u32, out: u32) -> Option<u32> {
        if ![CLSID_IMAGING_FACTORY, CLSID_IMAGING_FACTORY2].iter().any(|c| clsid == guid(c)) {
            return None;
        }
        if out == 0 {
            return Some(E_POINTER as u32);
        }
        if outer != 0 {
            let wanted = memory.read_bytes(iid, 16).unwrap_or_default();
            if wanted != guid("00000000-0000-0000-c000-000000000046") {
                put_ptr(memory, out.into(), 0);
                return Some(0x8004_0110); // CLASS_E_NOAGGREGATION
            }
            let delegating = new_object(ctx, memory, Object::Factory { outer });
            let inner = new_object(ctx, memory, Object::Inner { factory: delegating, outer });
            put_ptr(memory, out.into(), u64::from(inner));
            return Some(S_OK as u32);
        }
        let made = factory(ctx, memory);
        let result = method_call(ctx, memory, made.into(), Object::Factory { outer: 0 }, "QueryInterface", &[made.into(), iid.into(), out.into()]);
        method_call(ctx, memory, made.into(), Object::Factory { outer: 0 }, "Release", &[made.into()]);
        Some(result as u32)
    }
}

/// CLSID_WICImagingFactory (WIC 1, as `CLSID_WICImagingFactory1` too) and
/// CLSID_WICImagingFactory2.
const CLSID_IMAGING_FACTORY: &str = "cacaf262-9370-4615-a13b-9f5539da4c0a";
const CLSID_IMAGING_FACTORY2: &str = "317d06e8-5f24-433d-bdf7-79ce68d8abc2";

// ── Interfaces ──

const UNKNOWN: [&str; 3] = ["QueryInterface", "AddRef", "Release"];

const SOURCE: &[&str] = &["GetSize", "GetPixelFormat", "GetResolution", "CopyPalette", "CopyPixels"];

const FACTORY: &[&str] = &[
    "CreateDecoderFromFilename",
    "CreateDecoderFromStream",
    "CreateDecoderFromFileHandle",
    "CreateComponentInfo",
    "CreateDecoder",
    "CreateEncoder",
    "CreatePalette",
    "CreateFormatConverter",
    "CreateBitmapScaler",
    "CreateBitmapClipper",
    "CreateBitmapFlipRotator",
    "CreateStream",
    "CreateColorContext",
    "CreateColorTransformer",
    "CreateBitmap",
    "CreateBitmapFromSource",
    "CreateBitmapFromSourceRect",
    "CreateBitmapFromMemory",
    "CreateBitmapFromHBITMAP",
    "CreateBitmapFromHICON",
    "CreateComponentEnumerator",
    "CreateFastMetadataEncoderFromDecoder",
    "CreateFastMetadataEncoderFromFrameDecode",
    "CreateQueryWriter",
    "CreateQueryWriterFromReader",
    // IWICComponentFactory
    "CreateMetadataReader",
    "CreateMetadataReaderFromContainer",
    "CreateMetadataWriter",
    "CreateMetadataWriterFromReader",
    "CreateQueryReaderFromBlockReader",
    "CreateQueryWriterFromBlockWriter",
    "CreateEncoderPropertyBag",
];

const STREAM: &[&str] = &[
    "Read",
    "Write",
    "Seek",
    "SetSize",
    "CopyTo",
    "Commit",
    "Revert",
    "LockRegion",
    "UnlockRegion",
    "Stat",
    "Clone",
    "InitializeFromIStream",
    "InitializeFromFilename",
    "InitializeFromMemory",
    "InitializeFromIStreamRegion",
];

const DECODER: &[&str] = &[
    "QueryCapability",
    "Initialize",
    "GetContainerFormat",
    "GetDecoderInfo",
    "CopyPalette",
    "GetMetadataQueryReader",
    "GetPreview",
    "GetColorContexts",
    "GetThumbnail",
    "GetFrameCount",
    "GetFrame",
];

const FRAME_EXTRA: &[&str] = &["GetMetadataQueryReader", "GetColorContexts", "GetThumbnail"];
const BITMAP_EXTRA: &[&str] = &["Lock", "SetPalette", "SetResolution"];
const CONVERTER_EXTRA: &[&str] = &["Initialize", "CanConvert"];
const TRANSFORM_EXTRA: &[&str] = &["Initialize"];

const LOCK: &[&str] = &["GetSize", "GetStride", "GetDataPointer", "GetPixelFormat"];

const COMPONENT: &[&str] = &[
    "GetComponentType",
    "GetCLSID",
    "GetSigningStatus",
    "GetAuthor",
    "GetVendorGUID",
    "GetVersion",
    "GetSpecVersion",
    "GetFriendlyName",
];

const CODEC_EXTRA: &[&str] = &[
    "GetContainerFormat",
    "GetPixelFormats",
    "GetColorManagementVersion",
    "GetDeviceManufacturer",
    "GetDeviceModels",
    "GetMimeTypes",
    "GetFileExtensions",
    "DoesSupportAnimation",
    "DoesSupportChromakey",
    "DoesSupportLossless",
    "DoesSupportMultiframe",
    "MatchesMimeType",
    "GetPatterns",
    "MatchesPattern",
    "CreateInstance",
];

const PIXEL_EXTRA: &[&str] =
    &["GetFormatGUID", "GetColorContext", "GetBitsPerPixel", "GetChannelCount", "GetChannelMask", "SupportsTransparency", "GetNumericRepresentation"];

const PALETTE: &[&str] = &[
    "InitializePredefined",
    "InitializeCustom",
    "InitializeFromBitmap",
    "InitializeFromPalette",
    "GetType",
    "GetColorCount",
    "GetColors",
    "IsBlackWhite",
    "IsGrayscale",
    "HasAlpha",
];

const COLOR_CONTEXT: &[&str] =
    &["InitializeFromFilename", "InitializeFromMemory", "InitializeFromExifColorSpace", "GetType", "GetProfileBytes", "GetExifColorSpace"];

/// IEnumUnknown's: CreateComponentEnumerator's list.
const ENUMERATOR: &[&str] = &["Next", "Skip", "Reset", "Clone"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Inner,
    Factory,
    Stream,
    Decoder,
    Frame,
    Bitmap,
    Lock,
    Converter,
    Scaler,
    Clipper,
    FlipRotator,
    Palette,
    CodecInfo,
    PixelInfo,
    ColorContext,
    Enumerator,
}

const KINDS: [Kind; 16] = [
    Kind::Inner,
    Kind::Factory,
    Kind::Stream,
    Kind::Decoder,
    Kind::Frame,
    Kind::Bitmap,
    Kind::Lock,
    Kind::Converter,
    Kind::Scaler,
    Kind::Clipper,
    Kind::FlipRotator,
    Kind::Palette,
    Kind::CodecInfo,
    Kind::PixelInfo,
    Kind::ColorContext,
    Kind::Enumerator,
];

/// An interface's methods after IUnknown's, in vtable order.
fn methods(kind: Kind) -> Vec<&'static str> {
    let joined = |a: &[&'static str], b: &[&'static str]| a.iter().chain(b).copied().collect::<Vec<_>>();
    match kind {
        Kind::Inner => Vec::new(),
        Kind::Factory => FACTORY.to_vec(),
        Kind::Stream => STREAM.to_vec(),
        Kind::Decoder => DECODER.to_vec(),
        Kind::Frame => joined(SOURCE, FRAME_EXTRA),
        Kind::Bitmap => joined(SOURCE, BITMAP_EXTRA),
        Kind::Lock => LOCK.to_vec(),
        Kind::Converter => joined(SOURCE, CONVERTER_EXTRA),
        Kind::Scaler | Kind::Clipper | Kind::FlipRotator => joined(SOURCE, TRANSFORM_EXTRA),
        Kind::Palette => PALETTE.to_vec(),
        Kind::CodecInfo => joined(COMPONENT, CODEC_EXTRA),
        Kind::PixelInfo => joined(COMPONENT, PIXEL_EXTRA),
        Kind::ColorContext => COLOR_CONTEXT.to_vec(),
        Kind::Enumerator => ENUMERATOR.to_vec(),
    }
}

/// The methods of the interface a flat `I..._Proxy` export is of, for a
/// call on an object that is not OTW's.
fn interface_methods(interface: &str) -> Option<Vec<&'static str>> {
    Some(match interface {
        "IWICBitmapSource" => SOURCE.to_vec(),
        "IWICBitmapFrameDecode" => methods(Kind::Frame),
        "IWICBitmap" => methods(Kind::Bitmap),
        "IWICFormatConverter" => methods(Kind::Converter),
        "IWICBitmapScaler" | "IWICBitmapClipper" | "IWICBitmapFlipRotator" => methods(Kind::Scaler),
        "IWICBitmapLock" => LOCK.to_vec(),
        "IWICStream" => STREAM.to_vec(),
        "IWICBitmapDecoder" => DECODER.to_vec(),
        "IWICComponentInfo" => COMPONENT.to_vec(),
        "IWICBitmapCodecInfo" => methods(Kind::CodecInfo),
        "IWICPixelFormatInfo" => methods(Kind::PixelInfo),
        "IWICPalette" => PALETTE.to_vec(),
        "IWICColorContext" => COLOR_CONTEXT.to_vec(),
        "IWICImagingFactory" | "IWICComponentFactory" => FACTORY.to_vec(),
        _ => return None,
    })
}

/// The interfaces each object answers QueryInterface for (beyond
/// IUnknown).
fn interfaces(kind: Kind) -> &'static [&'static str] {
    const SOURCE_IID: &str = "00000120-a8f2-4877-ba0a-fd2b6645fb94";
    match kind {
        Kind::Inner => &[],
        Kind::Factory => &["ec5ec8a9-c395-4314-9c77-54d7a935ff70", "412d0c3a-9650-44fa-af5b-dd2a06c8e8fb"],
        Kind::Stream => &["135ff860-22b7-4ddf-b0f6-218f4f299a43", "0000000c-0000-0000-c000-000000000046", "0c733a30-2a1c-11ce-ade5-00aa0044773d"],
        Kind::Decoder => &["9edde9e7-8dee-47ea-99df-e6faf2ed44bf"],
        Kind::Frame => &[SOURCE_IID, "3b16811b-6a43-4ec9-a813-3d930c13b940"],
        Kind::Bitmap => &[SOURCE_IID, "00000121-a8f2-4877-ba0a-fd2b6645fb94"],
        Kind::Lock => &["00000123-a8f2-4877-ba0a-fd2b6645fb94"],
        Kind::Converter => &[SOURCE_IID, "00000301-a8f2-4877-ba0a-fd2b6645fb94"],
        Kind::Scaler => &[SOURCE_IID, "00000302-a8f2-4877-ba0a-fd2b6645fb94"],
        Kind::Clipper => &[SOURCE_IID, "e4fbcf03-223d-4e81-9333-d635556dd1b5"],
        Kind::FlipRotator => &[SOURCE_IID, "5009834f-2d6a-41ce-9e1b-17c5aff7a782"],
        Kind::Palette => &["00000040-a8f2-4877-ba0a-fd2b6645fb94"],
        Kind::CodecInfo => &["23bc3f0a-698b-4357-886b-f24d50671334", "e87a44c4-b76e-4c47-8b09-298eb12a2714", "d8cd007f-d08f-4191-9bfc-236ea7f0e4b5"],
        Kind::PixelInfo => &["23bc3f0a-698b-4357-886b-f24d50671334", "e8eda601-3d48-431a-ab44-69059be88bbe", "a9db33a2-af5f-43c7-b679-74f5984b5aa4"],
        Kind::ColorContext => &["3c613a02-34b2-44ea-9a7c-45aea9c6fd6d"],
        Kind::Enumerator => &["00000100-0000-0000-c000-000000000046"],
    }
}

fn prefix(kind: Kind) -> String {
    format!("WIC_{kind:?}_")
}

/// The flat exports (beyond the `_Proxy` ones, which any name of that
/// shape is).
const FUNCTIONS: &[&str] = &[
    "WICCreateImagingFactory_Proxy",
    "WICConvertBitmapSource",
    "WICCreateBitmapFromSection",
    "WICCreateBitmapFromSectionEx",
    "WICCreateColorContext_Proxy",
    "WICCreateColorTransform_Proxy",
    "WICMapGuidToShortName",
    "WICMapShortNameToGuid",
    "WICMapSchemaToName",
    "WICSetEncoderFormat_Proxy",
    "WICGetMetadataContentSize",
    "WICMatchMetadataContent",
    "WICSerializeMetadataContent",
];

/// Every vtable method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    let mut names = Vec::new();
    for kind in KINDS {
        for method in UNKNOWN.iter().copied().chain(methods(kind)) {
            names.push(format!("{}{method}", prefix(kind)));
        }
    }
    names
}

/// Parameters of a function (64-bit: read whole, more than any takes).
pub fn arg_count(name: &str) -> Option<usize> {
    let known = FUNCTIONS.contains(&name)
        || name.starts_with("WIC_")
        || (name.ends_with("_Proxy") && name.starts_with('I'));
    known.then_some(10)
}

// ── GUIDs ──

pub type Guid = [u8; 16];

fn guid(text: &str) -> Guid {
    let hex: Vec<u8> = text.bytes().filter(|c| *c != b'-').collect();
    let byte = |i: usize| core::str::from_utf8(&hex[i * 2..i * 2 + 2]).ok().and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for (i, o) in out.iter_mut().enumerate().skip(8) {
        *o = byte(i);
    }
    out
}

/// The WIC pixel format `{6fddc324-4e03-4bfe-b185-3d77768dc9nn}`.
const fn native_format(last: u8) -> Guid {
    [0x24, 0xC3, 0xDD, 0x6F, 0x03, 0x4E, 0xFE, 0x4B, 0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, last]
}

pub const FORMAT_DONT_CARE: Guid = native_format(0x00);
pub const FORMAT_1BPP_INDEXED: Guid = native_format(0x01);
pub const FORMAT_2BPP_INDEXED: Guid = native_format(0x02);
pub const FORMAT_4BPP_INDEXED: Guid = native_format(0x03);
pub const FORMAT_8BPP_INDEXED: Guid = native_format(0x04);
pub const FORMAT_BLACK_WHITE: Guid = native_format(0x05);
pub const FORMAT_8BPP_GRAY: Guid = native_format(0x08);
pub const FORMAT_24BPP_BGR: Guid = native_format(0x0C);
pub const FORMAT_24BPP_RGB: Guid = native_format(0x0D);
pub const FORMAT_32BPP_BGR: Guid = native_format(0x0E);
pub const FORMAT_32BPP_BGRA: Guid = native_format(0x0F);
pub const FORMAT_32BPP_PBGRA: Guid = native_format(0x10);

fn format_32bpp_rgba() -> Guid {
    guid("f5c7ad2d-6a8d-43dd-a7a8-a29935261ae9")
}

fn format_32bpp_prgba() -> Guid {
    guid("3cc4a650-a527-4d37-a916-3142c7ebedba")
}

fn format_32bpp_rgb() -> Guid {
    guid("d98c6b95-3efe-47d6-bb25-eb1748ab0cf1")
}

/// Bits per pixel and channels of a pixel format, if WIC has it.
fn format_info(format: &Guid) -> Option<(u32, u32)> {
    if format[..15] == FORMAT_DONT_CARE[..15] {
        return Some(match format[15] {
            0x00 => (0, 0),
            0x01 | 0x05 => (1, 1),
            0x02 | 0x06 => (2, 1),
            0x03 | 0x07 => (4, 1),
            0x04 | 0x08 => (8, 1),
            0x09 | 0x0A => (16, 3),
            0x0B | 0x13 => (16, 1),
            0x0C | 0x0D => (24, 3),
            0x0E => (32, 3),
            0x0F | 0x10 => (32, 4),
            0x11 => (32, 1),
            0x12 => (16, 4),
            0x14 => (32, 3),
            0x15 => (48, 3),
            0x16 | 0x17 => (64, 4),
            0x18 => (96, 3),
            0x19 | 0x1A => (128, 4),
            0x1B => (128, 3),
            0x1C => (32, 4),
            0x1D => (64, 4),
            0x1E => (64, 4),
            0x1F => (64, 4),
            _ => return None,
        });
    }
    if *format == format_32bpp_rgba() || *format == format_32bpp_prgba() {
        return Some((32, 4));
    }
    if *format == format_32bpp_rgb() {
        return Some((32, 3));
    }
    // GUID_WICPixelFormat8bppAlpha: the bitmaps cairo draws aliased and
    // grayscale glyphs into through Direct2D (#2003).
    if *format == format_8bpp_alpha() {
        return Some((8, 1));
    }
    None
}

fn format_8bpp_alpha() -> Guid {
    guid("e6cd0116-eeba-4161-aa85-27dd9fb3a895")
}

fn bits_per_pixel(format: &Guid) -> u32 {
    format_info(format).map_or(32, |(bits, _)| bits)
}

/// The container formats OTW decodes, by what their data starts with:
/// (container format, decoder CLSID, MIME types, file extensions).
struct Codec {
    container: &'static str,
    clsid: &'static str,
    name: &'static str,
    mime: &'static str,
    extensions: &'static str,
}

const CODECS: &[Codec] = &[
    Codec { container: "1b7cfaf4-713f-473c-bbcd-6137425faeaf", clsid: "389ea17b-5078-4cde-b6ef-25c15175c751", name: "PNG Decoder", mime: "image/png", extensions: ".png" },
    Codec { container: "a3a860c4-338f-4c17-919a-fba4b5628f21", clsid: "c61bfcdf-2e0f-4aad-a8d7-e06bafebcdfe", name: "ICO Decoder", mime: "image/ico,image/x-icon", extensions: ".ico,.icon" },
    Codec { container: "0af1d87e-fcfe-4188-bdeb-a7906471cbe3", clsid: "6b462062-7cbf-400d-9fdb-813dd10f2778", name: "BMP Decoder", mime: "image/bmp", extensions: ".bmp,.dib,.rle" },
    Codec { container: "19e4a5aa-5662-4fc5-a0c0-1758028e1057", clsid: "9456a480-e88b-43ea-9e73-0b2d9b71b1ca", name: "JPEG Decoder", mime: "image/jpeg,image/jpe,image/jpg", extensions: ".jpeg,.jpe,.jpg,.jfif,.exif" },
    Codec { container: "1f8a5601-7d4d-4cbd-9c82-1bc8d4eeb9a5", clsid: "381dda3c-9ce9-4834-a23e-1f98f8fc52be", name: "GIF Decoder", mime: "image/gif", extensions: ".gif" },
    Codec { container: "163bcc30-e2e9-4f0b-961d-a3e9fdb788a3", clsid: "b54e85d9-fe23-499f-8b88-6acea713752b", name: "TIFF Decoder", mime: "image/tiff,image/tif", extensions: ".tiff,.tif" },
];

/// The codec of an image file's data.
fn codec_of(data: &[u8]) -> Option<usize> {
    if data.starts_with(b"\x89PNG") {
        Some(0)
    } else if data.starts_with(&[0, 0, 1, 0]) || data.starts_with(&[0, 0, 2, 0]) {
        Some(1)
    } else if data.starts_with(b"BM") {
        Some(2)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        Some(3)
    } else if data.starts_with(b"GIF8") {
        Some(4)
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        Some(5)
    } else {
        None
    }
}

// ── Objects ──

/// A decoded frame: BGRA pixels, top row first.
#[derive(Debug, PartialEq)]
struct Image {
    width: u32,
    height: u32,
    dpi: (f64, f64),
    bgra: Vec<u8>,
}

#[derive(Clone, Debug)]
enum Object {
    Inner { factory: u32, outer: u64 },
    Factory { outer: u64 },
    /// A stream's bytes and position.
    Stream { data: Rc<Vec<u8>>, position: u64 },
    Decoder { codec: usize, frames: Rc<Vec<Rc<Image>>> },
    Frame(Rc<Image>),
    /// Pixels in guest memory.
    Bitmap { width: u32, height: u32, format: Guid, buffer: u32, stride: u32, dpi: (f64, f64), palette: Vec<u32> },
    /// A lock of a bitmap: the rectangle's first byte, its size and stride.
    Lock { width: u32, height: u32, format: Guid, data: u32, stride: u32 },
    /// A source and the format to give its pixels in (none: not yet
    /// initialized).
    Converter { source: u64, format: Option<Guid> },
    Scaler { source: u64, width: u32, height: u32 },
    Clipper { source: u64, rect: (u32, u32, u32, u32) },
    FlipRotator { source: u64, options: u32 },
    Palette { colors: Vec<u32>, kind: u32 },
    CodecInfo(usize),
    PixelInfo(Guid),
    ColorContext,
    /// The codecs (indices into CODECS) a component enumerator lists, and
    /// how many it has given.
    Enumerator { codecs: Rc<Vec<usize>>, at: usize },
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Inner { .. } => Kind::Inner,
            Object::Factory { .. } => Kind::Factory,
            Object::Stream { .. } => Kind::Stream,
            Object::Decoder { .. } => Kind::Decoder,
            Object::Frame(_) => Kind::Frame,
            Object::Bitmap { .. } => Kind::Bitmap,
            Object::Lock { .. } => Kind::Lock,
            Object::Converter { .. } => Kind::Converter,
            Object::Scaler { .. } => Kind::Scaler,
            Object::Clipper { .. } => Kind::Clipper,
            Object::FlipRotator { .. } => Kind::FlipRotator,
            Object::Palette { .. } => Kind::Palette,
            Object::CodecInfo(_) => Kind::CodecInfo,
            Object::PixelInfo(_) => Kind::PixelInfo,
            Object::ColorContext => Kind::ColorContext,
            Object::Enumerator { .. } => Kind::Enumerator,
        }
    }
}

#[derive(Default)]
pub struct State {
    /// Each object and its references.
    objects: HashMap<u32, (Object, u32)>,
    vtables: HashMap<Kind, u32>,
    factory: Option<u32>,
}

impl core::fmt::Debug for State {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "wic::State({} objects)", self.objects.len())
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_WIC").is_some()
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = UNKNOWN.iter().copied().chain(methods(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let table = vtable(ctx, memory, object.kind());
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, &[0; 16]);
    let _ = memory.write_ptr(va, u64::from(table));
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, (object, 1));
    va
}

fn object(ctx: &ApiContext, va: u64) -> Option<Object> {
    let va = u32::try_from(va).ok()?;
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(o, _)| o.clone())
}

fn set_object(ctx: &ApiContext, va: u32, object: Object) {
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        entry.0 = object;
    }
}

/// One more reference to an object of OTW's (another's is the program's
/// to count).
fn add_ref(ctx: &ApiContext, va: u64) {
    let Ok(va) = u32::try_from(va) else { return };
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        entry.1 += 1;
    }
}

// The program's out pointers, buffers and in pointers at their whole
// addresses: a 64-bit program's heap and stack may be above 4 GiB (#1690).

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, at, value);
    }
}

fn put32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

fn put_f64(memory: &mut dyn GuestMemory, at: u64, value: f64) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

fn read32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_guid(memory: &mut dyn GuestMemory, at: u64) -> Option<Guid> {
    if at == 0 {
        return None;
    }
    memory.read_bytes_at(at, 16)?.try_into().ok()
}

fn read_wide(memory: &mut dyn GuestMemory, at: u64) -> String {
    let mut units = Vec::new();
    let mut va = at;
    while at != 0 && units.len() < 32768 {
        let Some(b) = memory.read_bytes_at(va, 2) else { break };
        let unit = u16::from_le_bytes([b[0], b[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
        va += 2;
    }
    String::from_utf16_lossy(&units)
}

/// A string out the WIC way: `(cch, buffer, &actual)`; with no buffer
/// the length it needs (its zero included).
fn give_string(memory: &mut dyn GuestMemory, text: &str, cch: u32, buffer: u64, actual: u64) -> u64 {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    put32(memory, actual, units.len() as u32);
    if cch == 0 || buffer == 0 {
        return S_OK;
    }
    if (cch as usize) < units.len() {
        return WINCODEC_ERR_INSUFFICIENTBUFFER;
    }
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(buffer, &bytes);
    S_OK
}

// ── Pixels ──

/// A source's pixels, whole: rows of `stride` bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub format: Guid,
    pub stride: usize,
    pub data: Vec<u8>,
    pub palette: Vec<u32>,
}

impl Pixels {
    fn row_bytes(&self) -> usize {
        (self.width as usize * bits_per_pixel(&self.format) as usize).div_ceil(8)
    }

    /// Each pixel as ARGB, not premultiplied.
    pub fn to_argb(&self) -> Option<Vec<u32>> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = Vec::with_capacity(w * h);
        let f = self.format;
        let bits = bits_per_pixel(&f) as usize;
        for y in 0..h {
            let row = self.data.get(y * self.stride..)?;
            for x in 0..w {
                let px = |n: usize| row.get(x * n..x * n + n);
                let argb = |a: u8, r: u8, g: u8, b: u8| u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
                let unpremultiply = |c: u8, a: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
                out.push(if f == FORMAT_32BPP_BGRA {
                    let p = px(4)?;
                    argb(p[3], p[2], p[1], p[0])
                } else if f == FORMAT_32BPP_PBGRA {
                    let p = px(4)?;
                    argb(p[3], unpremultiply(p[2], p[3]), unpremultiply(p[1], p[3]), unpremultiply(p[0], p[3]))
                } else if f == FORMAT_32BPP_BGR {
                    let p = px(4)?;
                    argb(255, p[2], p[1], p[0])
                } else if f == FORMAT_24BPP_BGR {
                    let p = px(3)?;
                    argb(255, p[2], p[1], p[0])
                } else if f == FORMAT_24BPP_RGB {
                    let p = px(3)?;
                    argb(255, p[0], p[1], p[2])
                } else if f == format_32bpp_rgba() {
                    let p = px(4)?;
                    argb(p[3], p[0], p[1], p[2])
                } else if f == format_32bpp_prgba() {
                    let p = px(4)?;
                    argb(p[3], unpremultiply(p[0], p[3]), unpremultiply(p[1], p[3]), unpremultiply(p[2], p[3]))
                } else if f == format_32bpp_rgb() {
                    let p = px(4)?;
                    argb(255, p[0], p[1], p[2])
                } else if f == FORMAT_8BPP_GRAY {
                    let g = *row.get(x)?;
                    argb(255, g, g, g)
                } else if f == FORMAT_BLACK_WHITE || (f[..15] == FORMAT_DONT_CARE[..15] && matches!(f[15], 0x01..=0x04)) {
                    let bit = x * bits;
                    let byte = *row.get(bit / 8)?;
                    let index = (byte >> (8 - bits - bit % 8)) & ((1u16 << bits) - 1) as u8;
                    if f == FORMAT_BLACK_WHITE {
                        if index == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF }
                    } else {
                        self.palette.get(usize::from(index)).copied().unwrap_or(0xFF00_0000)
                    }
                } else {
                    return None;
                });
            }
        }
        Some(out)
    }

    /// ARGB pixels in `format`.
    pub fn from_argb(width: u32, height: u32, argb: &[u32], format: Guid) -> Option<Pixels> {
        let bytes_per_pixel = match bits_per_pixel(&format) {
            32 => 4,
            24 => 3,
            8 if format == FORMAT_8BPP_GRAY => 1,
            _ => return None,
        };
        let stride = width as usize * bytes_per_pixel;
        let mut data = Vec::with_capacity(stride * height as usize);
        for &p in argb {
            let (a, r, g, b) = ((p >> 24) as u8, (p >> 16) as u8, (p >> 8) as u8, p as u8);
            let pm = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
            if format == FORMAT_32BPP_BGRA {
                data.extend_from_slice(&[b, g, r, a]);
            } else if format == FORMAT_32BPP_PBGRA {
                data.extend_from_slice(&[pm(b), pm(g), pm(r), a]);
            } else if format == FORMAT_32BPP_BGR {
                data.extend_from_slice(&[b, g, r, 255]);
            } else if format == FORMAT_24BPP_BGR {
                data.extend_from_slice(&[b, g, r]);
            } else if format == FORMAT_24BPP_RGB {
                data.extend_from_slice(&[r, g, b]);
            } else if format == format_32bpp_rgba() {
                data.extend_from_slice(&[r, g, b, a]);
            } else if format == format_32bpp_prgba() {
                data.extend_from_slice(&[pm(r), pm(g), pm(b), a]);
            } else if format == format_32bpp_rgb() {
                data.extend_from_slice(&[r, g, b, 255]);
            } else if format == FORMAT_8BPP_GRAY {
                data.push(((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8);
            } else {
                return None;
            }
        }
        Some(Pixels { width, height, format, stride, data, palette: Vec::new() })
    }

    /// These pixels in `format`.
    pub fn convert(&self, format: Guid) -> Option<Pixels> {
        if format == self.format || format == FORMAT_DONT_CARE {
            return Some(self.clone());
        }
        Pixels::from_argb(self.width, self.height, &self.to_argb()?, format)
    }

    /// The part `(x, y, w, h)` of these pixels.
    fn crop(&self, (x, y, w, h): (u32, u32, u32, u32)) -> Option<Pixels> {
        if x.checked_add(w)? > self.width || y.checked_add(h)? > self.height {
            return None;
        }
        let bits = bits_per_pixel(&self.format) as usize;
        if bits % 8 != 0 {
            let argb = self.to_argb()?;
            let part: Vec<u32> = (y..y + h).flat_map(|r| (x..x + w).map(move |c| (r, c))).map(|(r, c)| argb[(r * self.width + c) as usize]).collect();
            return Pixels::from_argb(w, h, &part, FORMAT_32BPP_BGRA);
        }
        let bpp = bits / 8;
        let stride = w as usize * bpp;
        let mut data = Vec::with_capacity(stride * h as usize);
        for row in y..y + h {
            let start = row as usize * self.stride + x as usize * bpp;
            data.extend_from_slice(self.data.get(start..start + stride)?);
        }
        Some(Pixels { width: w, height: h, format: self.format, stride, data, palette: self.palette.clone() })
    }

    /// These pixels at `w` by `h` (each the nearest's).
    fn scale(&self, w: u32, h: u32) -> Option<Pixels> {
        let source = if bits_per_pixel(&self.format) % 8 == 0 { self.clone() } else { self.convert(FORMAT_32BPP_BGRA)? };
        let bpp = bits_per_pixel(&source.format) as usize / 8;
        let stride = w as usize * bpp;
        let mut data = Vec::with_capacity(stride * h as usize);
        for y in 0..h as u64 {
            let sy = (y * 2 + 1) * u64::from(source.height) / (2 * u64::from(h.max(1)));
            for x in 0..w as u64 {
                let sx = (x * 2 + 1) * u64::from(source.width) / (2 * u64::from(w.max(1)));
                let at = sy as usize * source.stride + sx as usize * bpp;
                data.extend_from_slice(source.data.get(at..at + bpp)?);
            }
        }
        Some(Pixels { width: w, height: h, format: source.format, stride, data, palette: source.palette })
    }

    /// These pixels rotated (WICBitmapTransformOptions: 1, 2, 3 quarter
    /// turns clockwise) and flipped (8 horizontally, 16 vertically).
    fn transform(&self, options: u32) -> Option<Pixels> {
        let argb = self.to_argb()?;
        let (w, h) = (self.width, self.height);
        let turns = options & 3;
        let (ow, oh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = vec![0u32; (ow * oh) as usize];
        for y in 0..oh {
            for x in 0..ow {
                let (mut dx, mut dy) = (x, y);
                if options & 8 != 0 {
                    dx = ow - 1 - dx;
                }
                if options & 16 != 0 {
                    dy = oh - 1 - dy;
                }
                // The source pixel this output pixel shows.
                let (sx, sy) = match turns {
                    1 => (dy, h - 1 - dx),
                    2 => (w - 1 - dx, h - 1 - dy),
                    3 => (w - 1 - dy, dx),
                    _ => (dx, dy),
                };
                out[(y * ow + x) as usize] = argb[(sy * w + sx) as usize];
            }
        }
        let format = if self.format == FORMAT_32BPP_PBGRA || self.format == FORMAT_32BPP_BGRA { self.format } else { FORMAT_32BPP_BGRA };
        Pixels::from_argb(ow, oh, &out, format)
    }
}

impl Image {
    fn pixels(&self) -> Pixels {
        Pixels { width: self.width, height: self.height, format: FORMAT_32BPP_BGRA, stride: self.width as usize * 4, data: self.bgra.clone(), palette: Vec::new() }
    }
}

/// An image file's frames.
fn decode(data: &[u8]) -> Option<Vec<Rc<Image>>> {
    let bitmap = crate::win32::gdiplus::image::decode(data)?;
    let image = |b: &crate::win32::gdiplus::image::Bitmap| {
        let dpi = if b.dpi.0 > 0.0 && b.dpi.1 > 0.0 { (f64::from(b.dpi.0), f64::from(b.dpi.1)) } else { (96.0, 96.0) };
        Rc::new(Image { width: b.width, height: b.height, dpi, bgra: b.pixels.iter().flat_map(|p| p.to_le_bytes()).collect() })
    };
    if bitmap.frames.len() > 1 {
        return Some(bitmap.frames.iter().map(image).collect());
    }
    Some(vec![image(&bitmap)])
}

/// A guest buffer of `size` bytes, for a call into the program's code.
fn scratch(ctx: &ApiContext, size: u32) -> Option<u32> {
    ctx.shared.borrow_mut().heap.alloc(size)
}

fn release_scratch(ctx: &ApiContext, va: u32) {
    ctx.shared.borrow_mut().heap.free(va);
}

/// Method `slot` (IUnknown's included) of the program's object `this`:
/// the object, its vtable and the method at their whole addresses (a
/// 64-bit program's may be above 4 GiB, #1666); None with none there.
fn call_method(memory: &mut dyn GuestMemory, this: u64, slot: u32, args: &[u64]) -> Option<u64> {
    use crate::win32::nt6::typeinfo::{call_method, read_ptr};
    let size = u64::from(memory.ptr_size());
    let table = if this == 0 { 0 } else { read_ptr(memory, this) };
    if table == 0 || read_ptr(memory, table + u64::from(slot) * size) == 0 {
        return None;
    }
    call_method(memory, this, slot, args)
}

/// The pixels of a source that is not OTW's, through its vtable.
fn foreign_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64) -> Option<Pixels> {
    let out = scratch(ctx, 32)?;
    let result = (|| {
        let _ = memory.write_bytes(out, &[0; 32]);
        if call_method(memory, source, 3, &[u64::from(out), u64::from(out + 4)])? as u32 != 0 {
            return None;
        }
        let (width, height) = (memory.read_u32(out)?, memory.read_u32(out + 4)?);
        if call_method(memory, source, 4, &[u64::from(out + 8)])? as u32 != 0 {
            return None;
        }
        let format = read_guid(memory, u64::from(out + 8))?;
        Some((width, height, format))
    })();
    release_scratch(ctx, out);
    let (width, height, format) = result?;
    let stride = (width as usize * bits_per_pixel(&format) as usize).div_ceil(8).next_multiple_of(4);
    let size = u32::try_from(stride * height as usize).ok()?;
    let buffer = scratch(ctx, size.max(4))?;
    let copied = call_method(memory, source, 7, &[0, stride as u64, u64::from(size), u64::from(buffer)]);
    let data = memory.read_bytes(buffer, size as usize);
    release_scratch(ctx, buffer);
    if copied? as u32 != 0 {
        return None;
    }
    Some(Pixels { width, height, format, stride, data: data?, palette: Vec::new() })
}

/// A source's pixels, whole.
fn pixels_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, depth: u32) -> Result<Pixels, u64> {
    if depth > 16 {
        return Err(E_FAIL);
    }
    match object(ctx, source) {
        Some(Object::Frame(image)) => Ok(image.pixels()),
        Some(Object::Bitmap { width, height, format, buffer, stride, palette, .. }) => {
            let data = memory.read_bytes(buffer, stride as usize * height as usize).ok_or(E_FAIL)?;
            Ok(Pixels { width, height, format, stride: stride as usize, data, palette })
        }
        Some(Object::Converter { source, format }) => {
            let format = format.ok_or(WINCODEC_ERR_NOTINITIALIZED)?;
            pixels_of(ctx, memory, source, depth + 1)?.convert(format).ok_or(WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT)
        }
        Some(Object::Scaler { source, width, height }) => {
            if source == 0 {
                return Err(WINCODEC_ERR_NOTINITIALIZED);
            }
            pixels_of(ctx, memory, source, depth + 1)?.scale(width, height).ok_or(E_FAIL)
        }
        Some(Object::Clipper { source, rect }) => {
            if source == 0 {
                return Err(WINCODEC_ERR_NOTINITIALIZED);
            }
            pixels_of(ctx, memory, source, depth + 1)?.crop(rect).ok_or(E_INVALIDARG)
        }
        Some(Object::FlipRotator { source, options }) => {
            if source == 0 {
                return Err(WINCODEC_ERR_NOTINITIALIZED);
            }
            pixels_of(ctx, memory, source, depth + 1)?.transform(options).ok_or(WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT)
        }
        Some(_) => Err(E_NOINTERFACE),
        None if source == 0 => Err(E_INVALIDARG),
        None => foreign_pixels(ctx, memory, source).ok_or(E_FAIL),
    }
}

/// A source's size and pixel format, without working out its pixels
/// where that is known.
fn shape_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, depth: u32) -> Result<(u32, u32, Guid), u64> {
    if depth > 16 {
        return Err(E_FAIL);
    }
    match object(ctx, source) {
        Some(Object::Frame(image)) => Ok((image.width, image.height, FORMAT_32BPP_BGRA)),
        Some(Object::Bitmap { width, height, format, .. }) => Ok((width, height, format)),
        Some(Object::Converter { source, format }) => {
            let format = format.ok_or(WINCODEC_ERR_NOTINITIALIZED)?;
            let (w, h, inner) = shape_of(ctx, memory, source, depth + 1)?;
            Ok((w, h, if format == FORMAT_DONT_CARE { inner } else { format }))
        }
        Some(Object::Scaler { source, width, height }) => {
            let (_, _, format) = shape_of(ctx, memory, source, depth + 1)?;
            Ok((width, height, if bits_per_pixel(&format) % 8 == 0 { format } else { FORMAT_32BPP_BGRA }))
        }
        Some(Object::Clipper { source, rect }) => {
            let (_, _, format) = shape_of(ctx, memory, source, depth + 1)?;
            Ok((rect.2, rect.3, if bits_per_pixel(&format) % 8 == 0 { format } else { FORMAT_32BPP_BGRA }))
        }
        Some(Object::FlipRotator { source, options }) => {
            let (w, h, format) = shape_of(ctx, memory, source, depth + 1)?;
            let (w, h) = if options & 1 == 1 { (h, w) } else { (w, h) };
            Ok((w, h, if format == FORMAT_32BPP_PBGRA || format == FORMAT_32BPP_BGRA { format } else { FORMAT_32BPP_BGRA }))
        }
        Some(_) => Err(E_NOINTERFACE),
        None => {
            let p = pixels_of(ctx, memory, source, depth + 1)?;
            Ok((p.width, p.height, p.format))
        }
    }
}

fn resolution_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u64, depth: u32) -> (f64, f64) {
    if depth > 16 {
        return (96.0, 96.0);
    }
    match object(ctx, source) {
        Some(Object::Frame(image)) => image.dpi,
        Some(Object::Bitmap { dpi, .. }) => dpi,
        Some(Object::Converter { source, .. } | Object::Scaler { source, .. } | Object::Clipper { source, .. } | Object::FlipRotator { source, .. }) => {
            resolution_of(ctx, memory, source, depth + 1)
        }
        Some(_) => (96.0, 96.0),
        None => {
            let Some(out) = scratch(ctx, 16) else { return (96.0, 96.0) };
            let ok = call_method(memory, source, 5, &[u64::from(out), u64::from(out + 8)]).is_some_and(|hr| hr as u32 == 0);
            let read = |m: &mut dyn GuestMemory, at: u32| m.read_bytes(at, 8).and_then(|b| b.try_into().ok()).map(f64::from_le_bytes);
            let dpi = if ok { (read(memory, out).unwrap_or(96.0), read(memory, out + 8).unwrap_or(96.0)) } else { (96.0, 96.0) };
            release_scratch(ctx, out);
            dpi
        }
    }
}

/// CopyPixels(prc, stride, size, buffer) of whole pixels `p`.
fn copy_pixels(memory: &mut dyn GuestMemory, p: &Pixels, rect: u64, stride: u32, size: u32, buffer: u64) -> u64 {
    let (x, y, w, h) = if rect == 0 {
        (0, 0, p.width, p.height)
    } else {
        // A WICRect: four INTs.
        let read = |m: &mut dyn GuestMemory, at: u64| read32(m, at) as i32;
        let r = [read(memory, rect), read(memory, rect + 4), read(memory, rect + 8), read(memory, rect + 12)];
        if r.iter().any(|&v| v < 0) {
            return E_INVALIDARG;
        }
        (r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32)
    };
    if x.saturating_add(w) > p.width || y.saturating_add(h) > p.height {
        return E_INVALIDARG;
    }
    if buffer == 0 {
        return E_POINTER;
    }
    let bits = bits_per_pixel(&p.format) as usize;
    let row = (w as usize * bits).div_ceil(8);
    if (stride as usize) < row {
        return E_INVALIDARG;
    }
    if h > 0 && (size as usize) < stride as usize * (h as usize - 1) + row {
        return WINCODEC_ERR_INSUFFICIENTBUFFER;
    }
    if bits % 8 != 0 && x != 0 {
        // Sub-byte pixels from a column other than the first.
        let Some(part) = p.crop((x, y, w, h)) else { return E_INVALIDARG };
        return copy_pixels(memory, &part, 0, stride, size, buffer);
    }
    let first = x as usize * bits / 8;
    for r in 0..h as usize {
        let start = (y as usize + r) * p.stride + first;
        let Some(bytes) = p.data.get(start..start + row) else { return E_FAIL };
        let _ = memory.write_bytes_at(buffer + (r * stride as usize) as u64, bytes);
    }
    S_OK
}

/// The bytes of a stream object or the program's IStream, from its start.
fn stream_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Option<Rc<Vec<u8>>> {
    if let Some(Object::Stream { data, .. }) = object(ctx, stream) {
        return Some(data);
    }
    if stream == 0 || object(ctx, stream).is_some() {
        return None;
    }
    const CHUNK: u32 = 0x1_0000;
    let buffer = scratch(ctx, CHUNK + 16)?;
    // Seek(0, STREAM_SEEK_SET, NULL), then Read until it gives less. The
    // LARGE_INTEGER move is one register for 64-bit code, two stack slots
    // (low half first) for 32-bit code.
    let seek = seek_start_args(memory.ptr_size());
    let _ = call_method(memory, stream, 5, seek);
    let mut data = Vec::new();
    loop {
        let _ = memory.write_u32(buffer + CHUNK, 0);
        let hr = call_method(memory, stream, 3, &[u64::from(buffer), u64::from(CHUNK), u64::from(buffer + CHUNK)]);
        let read = memory.read_u32(buffer + CHUNK).unwrap_or(0).min(CHUNK);
        if let Some(bytes) = memory.read_bytes(buffer, read as usize) {
            data.extend_from_slice(&bytes);
        }
        if hr.is_none_or(|hr| (hr as u32) & 0x8000_0000 != 0) || read < CHUNK || data.len() > 256 << 20 {
            break;
        }
    }
    release_scratch(ctx, buffer);
    Some(Rc::new(data))
}

/// IStream::Seek(0, STREAM_SEEK_SET, NULL)'s arguments after `this`, as a
/// caller of `ptr_size` passes them.
fn seek_start_args(ptr_size: u32) -> &'static [u64] {
    if ptr_size == 4 {
        &[0, 0, 0, 0]
    } else {
        &[0, 0, 0]
    }
}

fn new_decoder(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: &[u8], out: u64) -> u64 {
    put_ptr(memory, out, 0);
    let Some(codec) = codec_of(data) else { return WINCODEC_ERR_COMPONENTNOTFOUND };
    let Some(frames) = decode(data) else { return WINCODEC_ERR_BADIMAGE };
    let decoder = new_object(ctx, memory, Object::Decoder { codec, frames: Rc::new(frames) });
    put_ptr(memory, out, u64::from(decoder));
    S_OK
}

/// A new bitmap of `width` by `height` in `format`, its pixels zero.
fn new_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, width: u32, height: u32, format: Guid, dpi: (f64, f64)) -> Result<u32, u64> {
    if format_info(&format).is_none_or(|(bits, _)| bits == 0) {
        return Err(WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT);
    }
    let stride = (width as u64 * u64::from(bits_per_pixel(&format))).div_ceil(8).next_multiple_of(4);
    let size = stride.checked_mul(u64::from(height)).filter(|&s| s < 1 << 30).ok_or(E_OUTOFMEMORY)? as u32;
    let buffer = ctx.shared.borrow_mut().heap.alloc(size.max(4)).ok_or(E_OUTOFMEMORY)?;
    let _ = memory.write_bytes(buffer, &vec![0; size as usize]);
    Ok(new_object(ctx, memory, Object::Bitmap { width, height, format, buffer, stride: stride as u32, dpi, palette: Vec::new() }))
}

/// A bitmap holding `p`.
fn bitmap_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Pixels, dpi: (f64, f64)) -> Result<u32, u64> {
    let bitmap = new_bitmap(ctx, memory, p.width, p.height, p.format, dpi)?;
    let Some(Object::Bitmap { buffer, stride, .. }) = object(ctx, bitmap.into()) else { return Err(E_FAIL) };
    let row = p.row_bytes();
    for y in 0..p.height as usize {
        if let Some(bytes) = p.data.get(y * p.stride..y * p.stride + row) {
            let _ = memory.write_bytes(buffer + (y * stride as usize) as u32, bytes);
        }
    }
    if !p.palette.is_empty() {
        if let Some(Object::Bitmap { width, height, format, buffer, stride, dpi, .. }) = object(ctx, bitmap.into()) {
            set_object(ctx, bitmap, Object::Bitmap { width, height, format, buffer, stride, dpi, palette: p.palette.clone() });
        }
    }
    Ok(bitmap)
}

fn factory(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow().ext.get::<State>().factory;
    if let Some(factory) = made {
        add_ref(ctx, factory.into());
        return factory;
    }
    let factory = new_object(ctx, memory, Object::Factory { outer: 0 });
    ctx.shared.borrow_mut().ext.get_mut::<State>().factory = Some(factory);
    factory
}

// ── Calls ──

/// A call: a flat export, or a method through a vtable.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, 10));
    if trace() {
        eprintln!("[wic] {name}");
    }
    match name {
        "WICCreateImagingFactory_Proxy" => {
            // (SDK version, &factory)
            let f = factory(ctx, memory);
            put_ptr(memory, arg(1), u64::from(f));
            return ok(S_OK);
        }
        "WICConvertBitmapSource" => {
            // (&format, source, &destination)
            let Some(format) = read_guid(memory, arg(0)) else { return ok(E_INVALIDARG) };
            add_ref(ctx, arg(1));
            let converter = new_object(ctx, memory, Object::Converter { source: arg(1), format: Some(format) });
            put_ptr(memory, arg(2), u64::from(converter));
            return ok(S_OK);
        }
        "WICCreateColorContext_Proxy" => {
            let context = new_object(ctx, memory, Object::ColorContext);
            put_ptr(memory, arg(1), u64::from(context));
            return ok(S_OK);
        }
        _ if FUNCTIONS.contains(&name) => {
            if trace() {
                eprintln!("[wic] {name}: not there");
            }
            return ok(E_NOTIMPL);
        }
        _ => {}
    }
    // A vtable entry `WIC_{Kind}_{Method}`, or a flat `I{Interface}_{Method}_Proxy`.
    let (method, interface) = if let Some(rest) = name.strip_prefix("WIC_") {
        (rest.split_once('_')?.1, None)
    } else {
        let rest = name.strip_suffix("_Proxy")?;
        let rest = rest.strip_suffix("_STA").or_else(|| rest.strip_suffix("_WIC")).unwrap_or(rest);
        let (interface, method) = rest.split_once('_')?;
        (method, Some(interface))
    };
    let this = arg(0);
    let Some(here) = object(ctx, this) else {
        // Not OTW's object: its own method, through its vtable.
        let Some(slot) = interface.and_then(interface_methods).and_then(|m| m.iter().position(|n| *n == method)) else {
            if trace() {
                eprintln!("[wic] {name}: {this:#x} is not an object");
            }
            return ok(if interface.is_some_and(|i| i.starts_with("IEnum") || i.starts_with("IPropertyBag")) { E_NOTIMPL } else { E_INVALIDARG });
        };
        let rest = if memory.ptr_size() == 4 { abi::slots32(name, a) } else { a.get(1..a.len().min(10)).unwrap_or(&[]).to_vec() };
        let result = call_method(memory, this, 3 + slot as u32, &rest).unwrap_or(E_FAIL);
        return ok(result);
    };
    let result = method_call(ctx, memory, this, here, method, a);
    if trace() && result != S_OK {
        eprintln!("[wic] {name} -> {result:#x}");
    }
    ok(result)
}

fn method_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, here: Object, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let kind = here.kind();
    if let Object::Factory { outer } = here {
        if outer != 0 && matches!(method, "QueryInterface" | "AddRef" | "Release") {
            return match method {
                "QueryInterface" => match call_method(memory, outer, 0, &[arg(1), arg(2)]) {
                    Some(hr) => hr & 0xFFFF_FFFF,
                    None => {
                        put_ptr(memory, arg(2), 0);
                        E_NOINTERFACE
                    }
                },
                "AddRef" => call_method(memory, outer, 1, &[]).map_or(0, |v| v & 0xFFFF_FFFF),
                _ => call_method(memory, outer, 2, &[]).map_or(0, |v| v & 0xFFFF_FFFF),
            };
        }
    }
    match method {
        "QueryInterface" => {
            if arg(2) == 0 {
                return E_POINTER;
            }
            let iid = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            if let Object::Inner { factory, outer } = here {
                if iid == guid("00000000-0000-0000-c000-000000000046") {
                    add_ref(ctx, this);
                    put_ptr(memory, arg(2), this);
                    return S_OK;
                }
                if interfaces(Kind::Factory).iter().any(|g| iid == guid(g)) {
                    put_ptr(memory, arg(2), u64::from(factory));
                    let _ = call_method(memory, outer, 1, &[]);
                    return S_OK;
                }
                put_ptr(memory, arg(2), 0);
                return E_NOINTERFACE;
            }
            let known = iid == guid("00000000-0000-0000-c000-000000000046") || interfaces(kind).iter().any(|g| iid == guid(g));
            if known {
                add_ref(ctx, this);
                put_ptr(memory, arg(2), this);
                return S_OK;
            }
            if trace() {
                eprintln!("[wic] {kind:?}.QueryInterface: no {iid:02x?}");
            }
            put_ptr(memory, arg(2), 0);
            return E_NOINTERFACE;
        }
        "AddRef" | "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<State>();
            let Some(entry) = state.objects.get_mut(&(this as u32)) else { return 0 };
            if method == "AddRef" {
                entry.1 += 1;
            } else {
                entry.1 = entry.1.saturating_sub(1);
            }
            let refs = entry.1;
            // The standalone factory and the objects that hand out guest
            // memory (a bitmap's pixels a lock points into) stay.
            if refs == 0 && !matches!(entry.0, Object::Factory { outer: 0 } | Object::Bitmap { .. } | Object::Lock { .. }) {
                let paired = match entry.0 {
                    Object::Inner { factory, .. } => Some(factory),
                    _ => None,
                };
                state.objects.remove(&(this as u32));
                if let Some(factory) = paired {
                    state.objects.remove(&factory);
                }
                shared.heap.free(this as u32);
                if let Some(factory) = paired {
                    shared.heap.free(factory);
                }
            }
            return u64::from(refs);
        }
        _ => {}
    }
    match (here, method) {
        // ── Factory ──
        (Object::Factory { .. }, "CreateDecoderFromStream") => {
            // (stream, &vendor, options, &decoder)
            let Some(data) = stream_bytes(ctx, memory, arg(1)) else { return E_INVALIDARG };
            new_decoder(ctx, memory, &data, arg(4))
        }
        (Object::Factory { .. }, "CreateDecoderFromFilename") => {
            // (name, &vendor, access, options, &decoder)
            let path = read_wide(memory, arg(1));
            let Some(data) = read_file(ctx, &path) else { return 0x8007_0002 };
            new_decoder(ctx, memory, &data, arg(5))
        }
        (Object::Factory { .. }, "CreateDecoderFromFileHandle") => {
            // (handle, &vendor, options, &decoder)
            let Some(data) = read_handle(ctx, arg(1)) else { return E_INVALIDARG };
            new_decoder(ctx, memory, &data, arg(4))
        }
        (Object::Factory { .. }, "CreateComponentInfo") => {
            let Some(clsid) = read_guid(memory, arg(1)) else { return E_INVALIDARG };
            put_ptr(memory, arg(2), 0);
            let info = if format_info(&clsid).is_some() {
                Object::PixelInfo(clsid)
            } else if let Some(codec) = CODECS.iter().position(|c| guid(c.clsid) == clsid) {
                Object::CodecInfo(codec)
            } else {
                return WINCODEC_ERR_COMPONENTNOTFOUND;
            };
            let info = new_object(ctx, memory, info);
            put_ptr(memory, arg(2), u64::from(info));
            S_OK
        }
        // (component types, options, &enumerator): the decoders' infos
        // for WICDecoder (1); OTW has no encoders, converters or metadata
        // handlers to list. Double Commander lists the decoders at start
        // and stops without (#1874).
        (Object::Factory { .. }, "CreateComponentEnumerator") => {
            let codecs = if arg(1) & 1 != 0 { (0..CODECS.len()).collect() } else { Vec::new() };
            let list = new_object(ctx, memory, Object::Enumerator { codecs: Rc::new(codecs), at: 0 });
            put_ptr(memory, arg(3), u64::from(list));
            S_OK
        }
        (Object::Factory { .. }, "CreatePalette") => {
            let palette = new_object(ctx, memory, Object::Palette { colors: Vec::new(), kind: 0 });
            put_ptr(memory, arg(1), u64::from(palette));
            S_OK
        }
        (Object::Factory { .. }, "CreateFormatConverter") => {
            let converter = new_object(ctx, memory, Object::Converter { source: 0, format: None });
            put_ptr(memory, arg(1), u64::from(converter));
            S_OK
        }
        (Object::Factory { .. }, "CreateBitmapScaler") => {
            let scaler = new_object(ctx, memory, Object::Scaler { source: 0, width: 0, height: 0 });
            put_ptr(memory, arg(1), u64::from(scaler));
            S_OK
        }
        (Object::Factory { .. }, "CreateBitmapClipper") => {
            let clipper = new_object(ctx, memory, Object::Clipper { source: 0, rect: (0, 0, 0, 0) });
            put_ptr(memory, arg(1), u64::from(clipper));
            S_OK
        }
        (Object::Factory { .. }, "CreateBitmapFlipRotator") => {
            let rotator = new_object(ctx, memory, Object::FlipRotator { source: 0, options: 0 });
            put_ptr(memory, arg(1), u64::from(rotator));
            S_OK
        }
        (Object::Factory { .. }, "CreateStream") => {
            let stream = new_object(ctx, memory, Object::Stream { data: Rc::new(Vec::new()), position: 0 });
            put_ptr(memory, arg(1), u64::from(stream));
            S_OK
        }
        (Object::Factory { .. }, "CreateColorContext") => {
            let context = new_object(ctx, memory, Object::ColorContext);
            put_ptr(memory, arg(1), u64::from(context));
            S_OK
        }
        (Object::Factory { .. }, "CreateBitmap") => {
            // (width, height, &format, option, &bitmap)
            let Some(format) = read_guid(memory, arg(3)) else { return E_INVALIDARG };
            match new_bitmap(ctx, memory, p(1), p(2), format, (96.0, 96.0)) {
                Ok(bitmap) => {
                    put_ptr(memory, arg(5), u64::from(bitmap));
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        (Object::Factory { .. }, "CreateBitmapFromSource" | "CreateBitmapFromSourceRect") => {
            // (source, option, &bitmap) or (source, x, y, w, h, &bitmap)
            let pixels = match pixels_of(ctx, memory, arg(1), 0) {
                Ok(pixels) => pixels,
                Err(hr) => return hr,
            };
            let (pixels, out) = if method == "CreateBitmapFromSourceRect" {
                match pixels.crop((p(2), p(3), p(4), p(5))) {
                    Some(part) => (part, arg(6)),
                    None => return E_INVALIDARG,
                }
            } else {
                (pixels, arg(3))
            };
            let dpi = resolution_of(ctx, memory, arg(1), 0);
            match bitmap_of(ctx, memory, &pixels, dpi) {
                Ok(bitmap) => {
                    put_ptr(memory, out, u64::from(bitmap));
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        (Object::Factory { .. }, "CreateBitmapFromMemory") => {
            // (width, height, &format, stride, size, buffer, &bitmap)
            let Some(format) = read_guid(memory, arg(3)) else { return E_INVALIDARG };
            let (width, height, stride, size, buffer) = (p(1), p(2), p(4), p(5), arg(6));
            if (stride as u64) * u64::from(height) > u64::from(size) + u64::from(stride) || buffer == 0 {
                return E_INVALIDARG;
            }
            let data = memory.read_bytes_at(buffer, (stride as usize * height as usize).min(size as usize)).unwrap_or_default();
            let pixels = Pixels { width, height, format, stride: stride as usize, data, palette: Vec::new() };
            match bitmap_of(ctx, memory, &pixels, (96.0, 96.0)) {
                Ok(bitmap) => {
                    put_ptr(memory, arg(7), u64::from(bitmap));
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        (Object::Factory { .. }, _) => {
            if trace() {
                eprintln!("[wic] Factory.{method}: not there");
            }
            WINCODEC_ERR_UNSUPPORTEDOPERATION
        }

        // ── Stream ──
        (Object::Stream { data, .. }, "InitializeFromMemory") => {
            let _ = data;
            let bytes = memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default();
            set_object(ctx, this as u32, Object::Stream { data: Rc::new(bytes), position: 0 });
            S_OK
        }
        (Object::Stream { .. }, "InitializeFromIStream" | "InitializeFromIStreamRegion") => {
            let Some(mut bytes) = stream_bytes(ctx, memory, arg(1)) else { return E_INVALIDARG };
            if method == "InitializeFromIStreamRegion" {
                let (offset, size) = (arg(2) as usize, arg(3) as usize);
                let part = bytes.get(offset.min(bytes.len())..offset.saturating_add(size).min(bytes.len())).unwrap_or_default().to_vec();
                bytes = Rc::new(part);
            }
            set_object(ctx, this as u32, Object::Stream { data: bytes, position: 0 });
            S_OK
        }
        (Object::Stream { .. }, "InitializeFromFilename") => {
            let path = read_wide(memory, arg(1));
            let Some(bytes) = read_file(ctx, &path) else { return 0x8007_0002 };
            set_object(ctx, this as u32, Object::Stream { data: Rc::new(bytes), position: 0 });
            S_OK
        }
        (Object::Stream { data, position }, "Read") => {
            // (buffer, count, &read)
            let start = (position as usize).min(data.len());
            let end = start.saturating_add(p(2) as usize).min(data.len());
            let _ = memory.write_bytes_at(arg(1), &data[start..end]);
            put32(memory, arg(3), (end - start) as u32);
            set_object(ctx, this as u32, Object::Stream { data, position: end as u64 });
            if end - start < p(2) as usize { S_FALSE } else { S_OK }
        }
        (Object::Stream { data, position }, "Seek") => {
            // (LARGE_INTEGER move, origin, &new position)
            let base = match p(2) {
                0 => 0,
                1 => position as i64,
                2 => data.len() as i64,
                _ => return E_INVALIDARG,
            };
            let to = base + arg(1) as i64;
            if to < 0 {
                return E_INVALIDARG;
            }
            if arg(3) != 0 {
                let _ = memory.write_bytes_at(arg(3), &(to as u64).to_le_bytes());
            }
            set_object(ctx, this as u32, Object::Stream { data, position: to as u64 });
            S_OK
        }
        (Object::Stream { data, .. }, "Stat") => {
            // STATSTG: pwcsName, type, cbSize at 8 (x86) or 16 (x64).
            let size = if memory.ptr_size() == 8 { 80 } else { 72 };
            let _ = memory.write_bytes_at(arg(1), &vec![0; size]);
            let at = if memory.ptr_size() == 8 { 16 } else { 8 };
            put32(memory, arg(1) + at - 4, 2); // STGTY_STREAM
            let _ = memory.write_bytes_at(arg(1) + at, &(data.len() as u64).to_le_bytes());
            S_OK
        }
        (Object::Stream { .. }, "Commit" | "Revert") => S_OK,
        (Object::Stream { .. }, _) => E_NOTIMPL,

        // ── Decoder ──
        (Object::Decoder { codec, .. }, "GetContainerFormat") => {
            let _ = memory.write_bytes_at(arg(1), &guid(CODECS[codec].container));
            S_OK
        }
        (Object::Decoder { codec, .. }, "GetDecoderInfo") => {
            let info = new_object(ctx, memory, Object::CodecInfo(codec));
            put_ptr(memory, arg(1), u64::from(info));
            S_OK
        }
        (Object::Decoder { frames, .. }, "GetFrameCount") => {
            put32(memory, arg(1), frames.len() as u32);
            S_OK
        }
        (Object::Decoder { frames, .. }, "GetFrame") => {
            put_ptr(memory, arg(2), 0);
            let Some(image) = frames.get(p(1) as usize) else { return WINCODEC_ERR_FRAMEMISSING };
            let frame = new_object(ctx, memory, Object::Frame(image.clone()));
            put_ptr(memory, arg(2), u64::from(frame));
            S_OK
        }
        (Object::Decoder { .. }, "QueryCapability") => {
            put32(memory, arg(2), 0x1 | 0x4); // can decode all images, some
            S_OK
        }
        (Object::Decoder { .. }, "Initialize") => S_OK,
        (Object::Decoder { .. }, "GetColorContexts") => {
            put32(memory, arg(3), 0);
            S_OK
        }
        (Object::Decoder { .. }, "CopyPalette") => WINCODEC_ERR_PALETTEUNAVAILABLE,
        (Object::Decoder { .. }, "GetThumbnail" | "GetPreview") => {
            put_ptr(memory, arg(1), 0);
            WINCODEC_ERR_CODECNOTHUMBNAIL
        }
        (Object::Decoder { .. }, _) => {
            put_ptr(memory, arg(1), 0);
            WINCODEC_ERR_UNSUPPORTEDOPERATION
        }

        // ── Bitmap sources ──
        (_, "GetSize") if matches!(kind, Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator) => {
            match shape_of(ctx, memory, this, 0) {
                Ok((w, h, _)) => {
                    put32(memory, arg(1), w);
                    put32(memory, arg(2), h);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        (_, "GetPixelFormat") if matches!(kind, Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator) => {
            match shape_of(ctx, memory, this, 0) {
                Ok((_, _, format)) => {
                    let _ = memory.write_bytes_at(arg(1), &format);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        (_, "GetResolution") if matches!(kind, Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator) => {
            let (x, y) = resolution_of(ctx, memory, this, 0);
            put_f64(memory, arg(1), x);
            put_f64(memory, arg(2), y);
            S_OK
        }
        (_, "CopyPixels") if matches!(kind, Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator) => {
            match pixels_of(ctx, memory, this, 0) {
                Ok(pixels) => copy_pixels(memory, &pixels, arg(1), p(2), p(3), arg(4)),
                Err(hr) => hr,
            }
        }
        (Object::Bitmap { palette, .. }, "CopyPalette") if !palette.is_empty() => {
            set_palette(ctx, p(1), palette, 0);
            S_OK
        }
        (_, "CopyPalette") if matches!(kind, Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator) => {
            WINCODEC_ERR_PALETTEUNAVAILABLE
        }
        (Object::Frame(_), "GetColorContexts") => {
            put32(memory, arg(3), 0);
            S_OK
        }
        (Object::Frame(_), "GetThumbnail") => {
            put_ptr(memory, arg(1), 0);
            WINCODEC_ERR_CODECNOTHUMBNAIL
        }
        (Object::Frame(_), _) => {
            put_ptr(memory, arg(1), 0);
            WINCODEC_ERR_UNSUPPORTEDOPERATION
        }
        (Object::Bitmap { width, height, format, buffer, stride, .. }, "Lock") => {
            // (&rect or NULL, flags, &lock)
            let (x, y, w, h) = if arg(1) == 0 {
                (0, 0, width, height)
            } else {
                let r = |m: &mut dyn GuestMemory, i: u64| read32(m, arg(1) + i * 4);
                (r(memory, 0), r(memory, 1), r(memory, 2), r(memory, 3))
            };
            if x.saturating_add(w) > width || y.saturating_add(h) > height {
                return E_INVALIDARG;
            }
            let data = buffer + y * stride + x * bits_per_pixel(&format) / 8;
            let lock = new_object(ctx, memory, Object::Lock { width: w, height: h, format, data, stride });
            put_ptr(memory, arg(3), u64::from(lock));
            S_OK
        }
        (Object::Bitmap { width, height, format, buffer, stride, palette, .. }, "SetResolution") => {
            // Two DOUBLEs: XMM1 and XMM2 for x64 code (D1, D2... D0, D1 for
            // ARM64), on the stack for 32-bit code.
            let (x, y) = if memory.ptr_size() == 4 {
                (arg(1), arg(2))
            } else if memory.is_arm64() {
                (memory.xmm(0), memory.xmm(1))
            } else {
                (memory.xmm(1), memory.xmm(2))
            };
            let dpi = (f64::from_bits(x), f64::from_bits(y));
            set_object(ctx, this as u32, Object::Bitmap { width, height, format, buffer, stride, dpi, palette });
            S_OK
        }
        (Object::Bitmap { width, height, format, buffer, stride, dpi, .. }, "SetPalette") => {
            let colors = match object(ctx, arg(1)) {
                Some(Object::Palette { colors, .. }) => colors,
                _ => return E_INVALIDARG,
            };
            set_object(ctx, this as u32, Object::Bitmap { width, height, format, buffer, stride, dpi, palette: colors });
            S_OK
        }

        // ── Lock ──
        (Object::Lock { width, height, .. }, "GetSize") => {
            put32(memory, arg(1), width);
            put32(memory, arg(2), height);
            S_OK
        }
        (Object::Lock { stride, .. }, "GetStride") => {
            put32(memory, arg(1), stride);
            S_OK
        }
        (Object::Lock { width, height, format, data, stride }, "GetDataPointer") => {
            let row = (width * bits_per_pixel(&format)).div_ceil(8);
            put32(memory, arg(1), if height == 0 { 0 } else { stride * (height - 1) + row });
            put_ptr(memory, arg(2), u64::from(data));
            S_OK
        }
        (Object::Lock { format, .. }, "GetPixelFormat") => {
            let _ = memory.write_bytes_at(arg(1), &format);
            S_OK
        }

        // ── Transforms ──
        (Object::Converter { .. }, "Initialize") => {
            // (source, &format, dither, palette, alpha threshold, palette translate)
            let Some(format) = read_guid(memory, arg(2)) else { return E_INVALIDARG };
            if format != FORMAT_DONT_CARE && Pixels::from_argb(1, 1, &[0], format).is_none() {
                return WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT;
            }
            add_ref(ctx, arg(1));
            set_object(ctx, this as u32, Object::Converter { source: arg(1), format: Some(format) });
            S_OK
        }
        (Object::Converter { .. }, "CanConvert") => {
            // (&from, &to, &can)
            let to = read_guid(memory, arg(2)).unwrap_or(FORMAT_DONT_CARE);
            let from = read_guid(memory, arg(1)).unwrap_or(FORMAT_DONT_CARE);
            let probe = Pixels { width: 1, height: 1, format: from, stride: 4, data: vec![0; 4], palette: vec![0] };
            put32(memory, arg(3), u32::from(probe.to_argb().is_some() && (to == from || Pixels::from_argb(1, 1, &[0], to).is_some())));
            S_OK
        }
        (Object::Scaler { .. }, "Initialize") => {
            // (source, width, height, mode)
            if p(2) == 0 || p(3) == 0 {
                return E_INVALIDARG;
            }
            add_ref(ctx, arg(1));
            set_object(ctx, this as u32, Object::Scaler { source: arg(1), width: p(2), height: p(3) });
            S_OK
        }
        (Object::Clipper { .. }, "Initialize") => {
            // (source, &rect)
            let r = |m: &mut dyn GuestMemory, i: u64| read32(m, arg(2) + i * 4);
            let rect = (r(memory, 0), r(memory, 1), r(memory, 2), r(memory, 3));
            match shape_of(ctx, memory, arg(1), 0) {
                Ok((w, h, _)) if rect.0.saturating_add(rect.2) <= w && rect.1.saturating_add(rect.3) <= h => {}
                Ok(_) => return E_INVALIDARG,
                Err(hr) => return hr,
            }
            add_ref(ctx, arg(1));
            set_object(ctx, this as u32, Object::Clipper { source: arg(1), rect });
            S_OK
        }
        (Object::FlipRotator { .. }, "Initialize") => {
            add_ref(ctx, arg(1));
            set_object(ctx, this as u32, Object::FlipRotator { source: arg(1), options: p(2) });
            S_OK
        }

        // ── Palette ──
        (Object::Palette { .. }, "InitializeCustom") => {
            let count = p(2).min(256);
            let colors = (0..u64::from(count)).map(|i| read32(memory, arg(1) + i * 4)).collect();
            set_object(ctx, this as u32, Object::Palette { colors, kind: 0 });
            S_OK
        }
        (Object::Palette { .. }, "InitializePredefined") => {
            let colors = predefined_palette(p(1), p(2) != 0);
            if colors.is_empty() {
                return E_INVALIDARG;
            }
            set_object(ctx, this as u32, Object::Palette { colors, kind: p(1) });
            S_OK
        }
        (Object::Palette { .. }, "InitializeFromPalette") => match object(ctx, arg(1)) {
            Some(Object::Palette { colors, kind }) => {
                set_object(ctx, this as u32, Object::Palette { colors, kind });
                S_OK
            }
            _ => E_INVALIDARG,
        },
        (Object::Palette { kind, .. }, "GetType") => {
            put32(memory, arg(1), kind);
            S_OK
        }
        (Object::Palette { colors, .. }, "GetColorCount") => {
            put32(memory, arg(1), colors.len() as u32);
            S_OK
        }
        (Object::Palette { colors, .. }, "GetColors") => {
            // (count, colors, &actual)
            let n = (p(1) as usize).min(colors.len());
            let bytes: Vec<u8> = colors[..n].iter().flat_map(|c| c.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(2), &bytes);
            put32(memory, arg(3), n as u32);
            S_OK
        }
        (Object::Palette { colors, .. }, "IsBlackWhite" | "IsGrayscale" | "HasAlpha") => {
            let gray = |c: &u32| (c >> 16) as u8 == (c >> 8) as u8 && (c >> 8) as u8 == *c as u8;
            let answer = match method {
                "HasAlpha" => colors.iter().any(|c| c >> 24 != 0xFF),
                "IsGrayscale" => colors.iter().all(gray),
                _ => colors.len() == 2 && colors.iter().all(|c| c & 0xFF_FFFF == 0 || c & 0xFF_FFFF == 0xFF_FFFF),
            };
            put32(memory, arg(1), u32::from(answer));
            S_OK
        }
        (Object::Palette { .. }, _) => E_NOTIMPL,

        // ── Component information ──
        (Object::CodecInfo(_) | Object::PixelInfo(_), "GetComponentType") => {
            put32(memory, arg(1), if kind == Kind::CodecInfo { 1 } else { 0x20 });
            S_OK
        }
        (Object::CodecInfo(codec), "GetCLSID") => {
            let _ = memory.write_bytes_at(arg(1), &guid(CODECS[codec].clsid));
            S_OK
        }
        (Object::PixelInfo(format), "GetCLSID" | "GetFormatGUID") => {
            let _ = memory.write_bytes_at(arg(1), &format);
            S_OK
        }
        (Object::CodecInfo(_) | Object::PixelInfo(_), "GetVendorGUID") => {
            let _ = memory.write_bytes_at(arg(1), &guid("f0e749ca-edef-4589-a73a-ee0e626a2a2b"));
            S_OK
        }
        (Object::CodecInfo(_) | Object::PixelInfo(_), "GetSigningStatus") => {
            put32(memory, arg(1), 1); // WICComponentSigned
            S_OK
        }
        (Object::CodecInfo(_) | Object::PixelInfo(_), "GetAuthor") => give_string(memory, "Microsoft", p(1), arg(2), arg(3)),
        (Object::CodecInfo(_) | Object::PixelInfo(_), "GetVersion" | "GetSpecVersion" | "GetColorManagementVersion") => give_string(memory, "1.0.0.0", p(1), arg(2), arg(3)),
        (Object::CodecInfo(codec), "GetFriendlyName") => give_string(memory, CODECS[codec].name, p(1), arg(2), arg(3)),
        (Object::PixelInfo(_), "GetFriendlyName") => give_string(memory, "Pixel format", p(1), arg(2), arg(3)),
        (Object::CodecInfo(codec), "GetContainerFormat") => {
            let _ = memory.write_bytes_at(arg(1), &guid(CODECS[codec].container));
            S_OK
        }
        (Object::CodecInfo(codec), "GetMimeTypes") => give_string(memory, CODECS[codec].mime, p(1), arg(2), arg(3)),
        (Object::CodecInfo(codec), "GetFileExtensions") => give_string(memory, CODECS[codec].extensions, p(1), arg(2), arg(3)),
        (Object::CodecInfo(_), "GetDeviceManufacturer" | "GetDeviceModels") => give_string(memory, "", p(1), arg(2), arg(3)),
        (Object::CodecInfo(_), "GetPixelFormats") => {
            // (count, formats, &actual)
            put32(memory, arg(3), 1);
            if p(1) >= 1 {
                let _ = memory.write_bytes_at(arg(2), &FORMAT_32BPP_BGRA);
            }
            S_OK
        }
        (Object::CodecInfo(codec), "DoesSupportAnimation" | "DoesSupportMultiframe" | "DoesSupportLossless" | "DoesSupportChromakey") => {
            let yes = match method {
                "DoesSupportAnimation" => codec == 4,
                "DoesSupportMultiframe" => matches!(codec, 1 | 4 | 5),
                "DoesSupportLossless" => codec != 3,
                _ => false,
            };
            put32(memory, arg(1), u32::from(yes));
            S_OK
        }
        (Object::CodecInfo(codec), "MatchesMimeType") => {
            let asked = read_wide(memory, arg(1)).to_ascii_lowercase();
            put32(memory, arg(2), u32::from(CODECS[codec].mime.split(',').any(|m| m == asked)));
            S_OK
        }
        (Object::PixelInfo(format), "GetBitsPerPixel") => {
            put32(memory, arg(1), format_info(&format).map_or(0, |i| i.0));
            S_OK
        }
        (Object::PixelInfo(format), "GetChannelCount") => {
            put32(memory, arg(1), format_info(&format).map_or(0, |i| i.1));
            S_OK
        }
        (Object::PixelInfo(format), "SupportsTransparency") => {
            let alpha = format_info(&format).is_some_and(|i| i.1 == 4) || matches!(format[15], 0x01..=0x04) && format[..15] == FORMAT_DONT_CARE[..15];
            put32(memory, arg(1), u32::from(alpha));
            S_OK
        }
        (Object::PixelInfo(_), "GetNumericRepresentation") => {
            put32(memory, arg(1), 3); // unsigned integer
            S_OK
        }
        (Object::CodecInfo(_) | Object::PixelInfo(_), _) => {
            if trace() {
                eprintln!("[wic] {kind:?}.{method}: not there");
            }
            E_NOTIMPL
        }

        // ── Color context ──
        (Object::ColorContext, "GetType") => {
            put32(memory, arg(1), 0); // WICColorContextUninitialized
            S_OK
        }
        (Object::ColorContext, _) => E_NOTIMPL,
        // IEnumUnknown: (count, &items, &fetched); S_FALSE when fewer.
        (Object::Enumerator { codecs, at }, "Next") => {
            let wanted = arg(1) as usize;
            let given: Vec<usize> = codecs.iter().skip(at).take(wanted).copied().collect();
            for (i, &codec) in given.iter().enumerate() {
                let info = new_object(ctx, memory, Object::CodecInfo(codec));
                let size = u64::from(memory.ptr_size());
                put_ptr(memory, arg(2) + size * i as u64, u64::from(info));
            }
            if arg(3) != 0 {
                put32(memory, arg(3), given.len() as u32);
            }
            set_object(ctx, this as u32, Object::Enumerator { codecs: codecs.clone(), at: at + given.len() });
            if given.len() == wanted { S_OK } else { S_FALSE }
        }
        (Object::Enumerator { codecs, at }, "Skip") => {
            let to = (at + arg(1) as usize).min(codecs.len());
            set_object(ctx, this as u32, Object::Enumerator { codecs: codecs.clone(), at: to });
            if to - at == arg(1) as usize { S_OK } else { S_FALSE }
        }
        (Object::Enumerator { codecs, .. }, "Reset") => {
            set_object(ctx, this as u32, Object::Enumerator { codecs, at: 0 });
            S_OK
        }
        (Object::Enumerator { codecs, at }, "Clone") => {
            let copy = new_object(ctx, memory, Object::Enumerator { codecs, at });
            put_ptr(memory, arg(1), u64::from(copy));
            S_OK
        }

        (_, _) => {
            if trace() {
                eprintln!("[wic] {kind:?}.{method}: not there");
            }
            E_NOTIMPL
        }
    }
}

/// Copy `colors` into the palette object at `palette`.
fn set_palette(ctx: &ApiContext, palette: u32, colors: Vec<u32>, kind: u32) {
    if matches!(object(ctx, palette.into()), Some(Object::Palette { .. })) {
        set_object(ctx, palette, Object::Palette { colors, kind });
    }
}

/// A WICBitmapPaletteType's colours (the fixed black-and-white and grey
/// ones; the halftone ones not).
fn predefined_palette(kind: u32, transparent: bool) -> Vec<u32> {
    let grays = |n: u32| (0..n).map(|i| 0xFF00_0000 | (i * 255 / (n - 1)) * 0x01_0101).collect::<Vec<u32>>();
    let mut colors = match kind {
        2 => vec![0xFF00_0000, 0xFFFF_FFFF],
        10 => grays(4),
        11 => grays(16),
        12 => grays(256),
        _ => return Vec::new(),
    };
    if transparent && colors.len() < 256 {
        colors.push(0);
    }
    colors
}

/// A file the program names, whole.
fn read_file(ctx: &ApiContext, path: &str) -> Option<Vec<u8>> {
    let host = crate::win32::crt::host_path_in(ctx, path.as_bytes())?;
    std::fs::read(host).ok()
}

/// The file a handle has open, whole (CreateDecoderFromFileHandle).
fn read_handle(ctx: &ApiContext, handle: u64) -> Option<Vec<u8>> {
    let path = ctx.shared.borrow().file_paths.get(&(handle as u32)).cloned()?;
    read_file(ctx, &String::from_utf8_lossy(&path))
}

mod abi;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wide32_tests;
