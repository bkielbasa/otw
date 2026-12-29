//! How a 32-bit program calls WIC (#2897): the stack slots each method
//! and flat export removes (`stdcall`), and its 64-bit arguments, which
//! take two of them. Delphi's TWICImage and TImageCollection make the
//! factory as a form loads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The arguments of an interface method after `this`, a 64-bit one
/// counted once.
fn method_args(kind: Kind, method: &str) -> Option<usize> {
    Some(match (kind, method) {
        (_, "QueryInterface") => 2,
        (_, "AddRef" | "Release") => 0,
        (Kind::Factory, name) => match name {
            "CreatePalette" | "CreateFormatConverter" | "CreateBitmapScaler" | "CreateBitmapClipper" | "CreateBitmapFlipRotator"
            | "CreateStream" | "CreateColorContext" | "CreateColorTransformer" => 1,
            "CreateComponentInfo" | "CreateBitmapFromHICON" | "CreateFastMetadataEncoderFromDecoder"
            | "CreateFastMetadataEncoderFromFrameDecode" | "CreateQueryReaderFromBlockReader" | "CreateQueryWriterFromBlockWriter" => 2,
            "CreateDecoder" | "CreateEncoder" | "CreateBitmapFromSource" | "CreateComponentEnumerator" | "CreateQueryWriter"
            | "CreateQueryWriterFromReader" | "CreateMetadataWriterFromReader" | "CreateEncoderPropertyBag" => 3,
            "CreateDecoderFromStream" | "CreateDecoderFromFileHandle" | "CreateBitmapFromHBITMAP" | "CreateMetadataWriter" => 4,
            "CreateDecoderFromFilename" | "CreateBitmap" | "CreateMetadataReader" | "CreateMetadataReaderFromContainer" => 5,
            "CreateBitmapFromSourceRect" => 6,
            "CreateBitmapFromMemory" => 7,
            _ => return None,
        },
        (Kind::Stream, name) => match name {
            "Revert" => 0,
            "SetSize" | "Commit" | "Clone" | "InitializeFromIStream" => 1,
            "Stat" | "InitializeFromFilename" | "InitializeFromMemory" => 2,
            "Read" | "Write" | "Seek" | "LockRegion" | "UnlockRegion" | "InitializeFromIStreamRegion" => 3,
            "CopyTo" => 4,
            _ => return None,
        },
        (Kind::Decoder, name) => match name {
            "GetContainerFormat" | "GetDecoderInfo" | "CopyPalette" | "GetMetadataQueryReader" | "GetPreview" | "GetThumbnail" | "GetFrameCount" => 1,
            "QueryCapability" | "Initialize" | "GetFrame" => 2,
            "GetColorContexts" => 3,
            _ => return None,
        },
        (Kind::Lock, name) => match name {
            "GetStride" | "GetPixelFormat" => 1,
            "GetSize" | "GetDataPointer" => 2,
            _ => return None,
        },
        (Kind::Frame | Kind::Bitmap | Kind::Converter | Kind::Scaler | Kind::Clipper | Kind::FlipRotator, name) => match (kind, name) {
            (_, "GetPixelFormat" | "CopyPalette") => 1,
            (_, "GetSize" | "GetResolution") => 2,
            (_, "CopyPixels") => 4,
            (Kind::Frame, "GetMetadataQueryReader" | "GetThumbnail") => 1,
            (Kind::Frame, "GetColorContexts") => 3,
            (Kind::Bitmap, "SetPalette") => 1,
            (Kind::Bitmap, "SetResolution") => 2,
            (Kind::Bitmap, "Lock") => 3,
            (Kind::Converter, "Initialize") => 6,
            (Kind::Converter, "CanConvert") => 3,
            (Kind::Scaler, "Initialize") => 4,
            (Kind::Clipper | Kind::FlipRotator, "Initialize") => 2,
            _ => return None,
        },
        (Kind::Palette, name) => match name {
            "InitializeFromPalette" | "GetType" | "GetColorCount" | "IsBlackWhite" | "IsGrayscale" | "HasAlpha" => 1,
            "InitializePredefined" | "InitializeCustom" => 2,
            "InitializeFromBitmap" | "GetColors" => 3,
            _ => return None,
        },
        (Kind::CodecInfo | Kind::PixelInfo, name) => match name {
            "GetComponentType" | "GetCLSID" | "GetSigningStatus" | "GetVendorGUID" | "GetContainerFormat" | "DoesSupportAnimation"
            | "DoesSupportChromakey" | "DoesSupportLossless" | "DoesSupportMultiframe" | "CreateInstance" | "GetFormatGUID"
            | "GetColorContext" | "GetBitsPerPixel" | "GetChannelCount" | "SupportsTransparency" | "GetNumericRepresentation" => 1,
            "MatchesMimeType" | "MatchesPattern" => 2,
            "GetAuthor" | "GetVersion" | "GetSpecVersion" | "GetFriendlyName" | "GetPixelFormats" | "GetColorManagementVersion"
            | "GetDeviceManufacturer" | "GetDeviceModels" | "GetMimeTypes" | "GetFileExtensions" => 3,
            "GetPatterns" | "GetChannelMask" => 4,
            _ => return None,
        },
        (Kind::ColorContext, name) => match name {
            "InitializeFromFilename" | "InitializeFromExifColorSpace" | "GetType" | "GetExifColorSpace" => 1,
            "InitializeFromMemory" => 2,
            "GetProfileBytes" => 3,
            _ => return None,
        },
        (Kind::Enumerator, name) => match name {
            "Reset" => 0,
            "Skip" | "Clone" => 1,
            "Next" => 3,
            _ => return None,
        },
        (Kind::Inner, _) => return None,
    })
}

/// The arguments (`this` is 0) passed by value that are 64 bits wide: an
/// IStream's LARGE_INTEGERs, a DOUBLE. Two slots each, low half first.
fn joined(kind: Kind, method: &str) -> &'static [usize] {
    match (kind, method) {
        (Kind::Stream, "Seek" | "SetSize") => &[1],
        (Kind::Stream, "CopyTo") => &[2],
        (Kind::Stream, "LockRegion" | "UnlockRegion") => &[1, 2],
        (Kind::Stream, "InitializeFromIStreamRegion") => &[2, 3],
        // (dpi x, dpi y)
        (Kind::Bitmap, "SetResolution") => &[1, 2],
        // (source, &format, dither, palette, alpha threshold, translate)
        (Kind::Converter, "Initialize") => &[5],
        _ => &[],
    }
}

/// The parameters of a flat export that is no method.
fn function_args(name: &str) -> Option<usize> {
    Some(match name {
        "WICCreateColorTransform_Proxy" => 1,
        "WICCreateImagingFactory_Proxy" | "WICCreateColorContext_Proxy" | "WICMapShortNameToGuid" => 2,
        "WICConvertBitmapSource" | "WICGetMetadataContentSize" => 3,
        "WICMapGuidToShortName" | "WICSetEncoderFormat_Proxy" | "WICMatchMetadataContent" | "WICSerializeMetadataContent" => 4,
        "WICMapSchemaToName" => 5,
        "WICCreateBitmapFromSection" => 7,
        "WICCreateBitmapFromSectionEx" => 8,
        _ => return None,
    })
}

/// The kind of object a flat `I{Interface}_{Method}_Proxy` export's
/// method is counted by.
fn interface_kind(interface: &str) -> Option<Kind> {
    Some(match interface {
        "IWICImagingFactory" | "IWICComponentFactory" => Kind::Factory,
        "IWICStream" => Kind::Stream,
        "IWICBitmapDecoder" => Kind::Decoder,
        "IWICBitmapSource" | "IWICBitmapFrameDecode" => Kind::Frame,
        "IWICBitmap" => Kind::Bitmap,
        "IWICBitmapLock" => Kind::Lock,
        "IWICFormatConverter" => Kind::Converter,
        "IWICBitmapScaler" => Kind::Scaler,
        "IWICBitmapClipper" => Kind::Clipper,
        "IWICBitmapFlipRotator" => Kind::FlipRotator,
        "IWICPalette" => Kind::Palette,
        "IWICComponentInfo" | "IWICBitmapCodecInfo" => Kind::CodecInfo,
        "IWICPixelFormatInfo" => Kind::PixelInfo,
        "IWICColorContext" => Kind::ColorContext,
        "IEnumUnknown" => Kind::Enumerator,
        _ => return None,
    })
}

/// The object kind and method a vtable entry or flat method export names.
fn method_of(name: &str) -> Option<(Kind, &str)> {
    if let Some(rest) = name.strip_prefix("WIC_") {
        let (kind, method) = rest.split_once('_')?;
        return Some((KINDS.into_iter().find(|k| format!("{k:?}") == kind)?, method));
    }
    let rest = name.strip_suffix("_Proxy")?;
    let rest = rest.strip_suffix("_STA").or_else(|| rest.strip_suffix("_WIC")).unwrap_or(rest);
    let (interface, method) = rest.split_once('_')?;
    Some((interface_kind(interface)?, method))
}

/// The stack slots a 32-bit program's call of `name` pushes (`this`
/// included), which the callee removes. None for the exports whose
/// interface OTW has no object of (encoders, metadata).
pub(super) fn arg_count32(name: &str) -> Option<usize> {
    if let Some(count) = function_args(name) {
        return Some(count);
    }
    let (kind, method) = method_of(name)?;
    Some(1 + method_args(kind, method)? + joined(kind, method).len())
}

/// A 32-bit caller's stack slots as one argument each, as the shared code
/// reads them.
pub(super) fn widen32(name: &str, slots: &[u32]) -> Vec<u64> {
    let joined = method_of(name).map_or(&[][..], |(kind, method)| joined(kind, method));
    let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
    let (mut wide, mut at) = (Vec::with_capacity(slots.len()), 0);
    while at < slots.len() {
        if joined.contains(&wide.len()) {
            wide.push(slot(at) | slot(at + 1) << 32);
            at += 2;
        } else {
            wide.push(slot(at));
            at += 1;
        }
    }
    wide
}

/// The other way about: the slots after `this` for a 32-bit program's own
/// method, which a flat export hands its call on to.
pub(super) fn slots32(name: &str, a: &[u64]) -> Vec<u64> {
    let joined = method_of(name).map_or(&[][..], |(kind, method)| joined(kind, method));
    let mut slots = Vec::new();
    for (index, &value) in a.iter().enumerate().skip(1) {
        slots.push(value & 0xFFFF_FFFF);
        if joined.contains(&index) {
            slots.push(value >> 32);
        }
    }
    slots
}
