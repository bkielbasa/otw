//! OLE pictures: `IPicture` and `IPictureDisp` over a bitmap, an icon or
//! a metafile, made by `OleCreatePictureIndirect` from a handle a program
//! has, by `OleLoadPicture`/`OleLoadPictureEx` from a stream (BMP, JPEG,
//! GIF, an icon or cursor, a placeable Windows metafile or an enhanced
//! one, after VB6's optional "lt\0\0" + length header: #625), or by
//! `OleLoadPicturePath` from a picture file (BMP, JPEG).
//!
//! Mozilla's NSIS installers scale their wizard pictures with
//! `OleLoadPicturePath` (`SetStretchedImageOLE`): load the picture, read
//! its size with GetObject, GetDIBits its pixels and StretchDIBits them
//! into a bitmap of the control's size. VLC's ActiveX control (axvlc.dll)
//! wraps the logo bitmap it loads in a picture with
//! `OleCreatePictureIndirect(PICTYPE_BITMAP, own)` when its class object
//! is made, and draws it with `Render` in design mode (#612).
//!
//! As on Windows (and Wine, whose behaviour is the reference here): the
//! size is kept in HIMETRIC (0.01 mm, the pixels at 96 dots per inch,
//! rounded as MulDiv does), a metafile's from the PICTDESC's extents and
//! an enhanced metafile's from its header's frame; `Render` takes its
//! source rectangle in HIMETRIC from the bottom (y up: a whole picture is
//! `0, height, width, -height`); the picture deletes its handle on its
//! last Release only when made with `fOwn` (a loaded file's always). A
//! Windows metafile renders by mapping the source rectangle onto the
//! destination (MM_ANISOTROPIC) and playing it; IPictureDisp describes
//! itself with stdole's `Picture` (GetTypeInfo).
//!
//! One guest block: the IPicture vtable pointer, the IPictureDisp one
//! (the object's IDispatch: Handle, hPal, Type, Width, Height and Render
//! by their stdole DISPIDs), then the fields.
//!
//! Arguments arrive in full width (`nt6`'s way, for 64-bit programs whose
//! IIDs are in a DLL placed above 4 GiB), for 32-bit programs too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{gdi, unicode, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_FAIL: u64 = 0x8000_4005;
const E_UNEXPECTED: u64 = 0x8000_FFFF;
const E_INVALIDARG: u64 = 0x8007_0057;
const CTL_E_PATHFILEACCESSERROR: u64 = 0x800A_004B;
const CTL_E_INVALIDPICTURE: u64 = 0x800A_01E1;
const CTL_E_INVALIDPROPERTYVALUE: u64 = 0x800A_017C;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const DISP_E_UNKNOWNINTERFACE: u64 = 0x8002_0001;
const DISP_E_MEMBERNOTFOUND: u64 = 0x8002_0003;
const DISP_E_TYPEMISMATCH: u64 = 0x8002_0005;
const DISP_E_UNKNOWNNAME: u64 = 0x8002_0006;
const DISP_E_BADPARAMCOUNT: u64 = 0x8002_000E;
const DISP_E_PARAMNOTOPTIONAL: u64 = 0x8002_000F;
const DISP_E_BADINDEX: u64 = 0x8002_000B;

/// PICTYPE_*.
pub const PICTYPE_UNINITIALIZED: i32 = -1;
pub const PICTYPE_NONE: i32 = 0;
pub const PICTYPE_BITMAP: i32 = 1;
pub const PICTYPE_METAFILE: i32 = 2;
pub const PICTYPE_ICON: i32 = 3;
pub const PICTYPE_ENHMETAFILE: i32 = 4;
/// PICTURE_SCALABLE, PICTURE_TRANSPARENT (get_Attributes).
const PICTURE_SCALABLE: u32 = 1;
const PICTURE_TRANSPARENT: u32 = 2;
/// The stdole DISPIDs of IPictureDisp's members.
pub const DISPID_PICT_HANDLE: i32 = 0;
pub const DISPID_PICT_HPAL: i32 = 2;
pub const DISPID_PICT_TYPE: i32 = 3;
pub const DISPID_PICT_WIDTH: i32 = 4;
pub const DISPID_PICT_HEIGHT: i32 = 5;
pub const DISPID_PICT_RENDER: i32 = 6;
const DISPATCH_METHOD: u32 = 1;
const DISPATCH_PROPERTYGET: u32 = 2;
const DISPATCH_PROPERTYPUT: u32 = 4;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
/// "OPIC": marks a block as a picture object.
const TAG: u32 = 0x4349_504F;

const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
const IID_IDISPATCH: [u8; 16] = ole_guid(0x2_0400);
/// IPicture {7BF80980-BF32-101A-8BBB-00AA00300CAB}.
pub const IID_IPICTURE: [u8; 16] = [0x80, 0x09, 0xF8, 0x7B, 0x32, 0xBF, 0x1A, 0x10, 0x8B, 0xBB, 0x00, 0xAA, 0x00, 0x30, 0x0C, 0xAB];
/// IPictureDisp {7BF80981-BF32-101A-8BBB-00AA00300CAB}.
pub const IID_IPICTUREDISP: [u8; 16] = [0x81, 0x09, 0xF8, 0x7B, 0x32, 0xBF, 0x1A, 0x10, 0x8B, 0xBB, 0x00, 0xAA, 0x00, 0x30, 0x0C, 0xAB];

/// IPicture's methods, in vtable order.
pub const METHODS: &[&str] = &[
    "Picture_QueryInterface",
    "Picture_AddRef",
    "Picture_Release",
    "Picture_get_Handle",
    "Picture_get_hPal",
    "Picture_get_Type",
    "Picture_get_Width",
    "Picture_get_Height",
    "Picture_Render",
    "Picture_set_hPal",
    "Picture_get_CurDC",
    "Picture_SelectPicture",
    "Picture_get_KeepOriginalFormat",
    "Picture_put_KeepOriginalFormat",
    "Picture_PictureChanged",
    "Picture_SaveAsFile",
    "Picture_get_Attributes",
];

/// IPictureDisp's (IDispatch's) methods, in vtable order.
pub const DISP_METHODS: &[&str] = &[
    "PictureDisp_QueryInterface",
    "PictureDisp_AddRef",
    "PictureDisp_Release",
    "PictureDisp_GetTypeInfoCount",
    "PictureDisp_GetTypeInfo",
    "PictureDisp_GetIDsOfNames",
    "PictureDisp_Invoke",
];

/// Arguments (with `this`) of a method, or of OLEAUT32's functions here.
pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "OleLoadPicturePath" => return Some(6),
        "OleCreatePictureIndirect" => return Some(4),
        "OleLoadPicture" => return Some(5),
        "OleLoadPictureEx" => return Some(8),
        _ => {}
    }
    if let Some(method) = name.strip_prefix("PictureDisp_") {
        return Some(match method {
            "AddRef" | "Release" => 1,
            "GetTypeInfoCount" => 2,
            "QueryInterface" => 3,
            "GetTypeInfo" => 4,
            "GetIDsOfNames" => 6,
            "Invoke" => 9,
            _ => return None,
        });
    }
    if !METHODS.contains(&name) {
        return None;
    }
    Some(match name.strip_prefix("Picture_")? {
        "AddRef" | "Release" | "PictureChanged" => 1,
        "QueryInterface" | "SelectPicture" => 3,
        "SaveAsFile" => 4,
        "Render" => 11,
        _ => 2,
    })
}

/// OLEAUT32's ordinals of the functions here, for programs that import
/// them by number.
pub fn ordinal_name(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        401 => "OleLoadPictureEx",
        418 => "OleLoadPicture",
        419 => "OleCreatePictureIndirect",
        424 => "OleLoadPicturePath",
        _ => return None,
    })
}

/// The fields after the two vtable pointers.
#[derive(Clone, Copy)]
enum Field {
    Refs,
    Mark,
    Type,
    Handle,
    Palette,
    /// The size in pixels (a metafile's: none).
    Width,
    Height,
    /// The size in HIMETRIC.
    HimetricWidth,
    HimetricHeight,
    /// fOwn: the handle deleted with the picture.
    Own,
    KeepOriginal,
}

const FIELDS: u32 = 11;

fn field(ptr: u32, object: u64, which: Field) -> u64 {
    object + 2 * u64::from(ptr) + 4 * which as u64
}

fn get(memory: &mut dyn GuestMemory, object: u64, which: Field) -> u32 {
    let at = field(memory.ptr_size(), object, which);
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn set(memory: &mut dyn GuestMemory, object: u64, which: Field, value: u32) {
    let at = field(memory.ptr_size(), object, which);
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
}

fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let size = memory.ptr_size() as usize;
    let _ = memory.write_bytes_at(at, &value.to_le_bytes()[..size]);
}

fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let bytes = memory.read_bytes_at(at, size).unwrap_or_default();
    let mut wide = [0u8; 8];
    wide[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    u64::from_le_bytes(wide)
}

fn read_u32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn out32(memory: &mut dyn GuestMemory, at: u64, value: u32) -> u64 {
    if at == 0 {
        return E_POINTER;
    }
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    S_OK
}

fn iid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    memory.read_bytes_at(at, 16).and_then(|b| b.try_into().ok()).unwrap_or([0xFF; 16])
}

/// `pixels` at 96 dots per inch in HIMETRIC: MulDiv(pixels, 2540, 96).
pub fn himetric(pixels: i32) -> i32 {
    mul_div(pixels, 2540, 96)
}

/// MulDiv: `a * b / c` rounded half away from zero.
fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let product = i64::from(a) * i64::from(b);
    let half = i64::from(c).abs() / 2;
    let (product, divisor) = if c < 0 { (-product, -i64::from(c)) } else { (product, i64::from(c)) };
    let rounded = if product >= 0 { (product + half) / divisor } else { (product - half) / divisor };
    rounded as i32
}

/// Whether `object` (either interface of it) is a picture: the object.
fn picture_of(memory: &mut dyn GuestMemory, this: u64, disp: bool) -> Option<u64> {
    if this == 0 {
        return None;
    }
    let object = if disp { this.checked_sub(u64::from(memory.ptr_size()))? } else { this };
    (get(memory, object, Field::Mark) == TAG).then_some(object)
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

/// An API OTW serves, called as a program would.
fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<u32> {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map(|outcome| outcome.value)
}

/// What a picture of `kind` over `handle` is: its size in pixels and in
/// HIMETRIC. `extent` is a metafile's (xExt, yExt).
fn measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, handle: u32, extent: (i32, i32)) -> ((i32, i32), (i32, i32)) {
    let pixels = match kind {
        PICTYPE_BITMAP => ctx.shared.borrow().gdi.bitmap_surface(handle).map(|s| (s.width, s.height)),
        PICTYPE_ICON => icon_size(ctx, memory, handle),
        PICTYPE_METAFILE => return ((0, 0), extent),
        PICTYPE_ENHMETAFILE => {
            // ENHMETAHEADER: rclBounds (pixels) at 8, rclFrame
            // (HIMETRIC) at 24.
            let header = alloc(ctx, 108);
            let got = header != 0 && api(ctx, memory, "GDI32.dll", "GetEnhMetaFileHeader", &[handle, 108, header]).unwrap_or(0) != 0;
            let rect = |memory: &mut dyn GuestMemory, at: u32| {
                let v: Vec<i32> = (0..4).map(|i| read_u32(memory, u64::from(at + 4 * i)) as i32).collect();
                (v[2] - v[0], v[3] - v[1])
            };
            let sizes = if got { (rect(memory, header + 8), rect(memory, header + 24)) } else { ((0, 0), (0, 0)) };
            if header != 0 {
                ctx.shared.borrow_mut().heap.free(header);
            }
            return sizes;
        }
        _ => None,
    };
    let (width, height) = pixels.unwrap_or((0, 0));
    ((width, height), (himetric(width), himetric(height)))
}

/// An icon's size: its image's, as GetIconInfo's colour bitmap gives it.
fn icon_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, icon: u32) -> Option<(i32, i32)> {
    if let Some(image) = ctx.shared.borrow().gui.icons.get(&icon).map(|i| (i.large.width, i.large.height)) {
        return Some(image);
    }
    // ICONINFO: fIcon, hotspot, then the mask and colour bitmaps
    // (pointer-sized).
    let ptr = memory.ptr_size();
    let info = alloc(ctx, 32);
    if info == 0 {
        return None;
    }
    let got = api(ctx, memory, "USER32.dll", "GetIconInfo", &[icon, info]).unwrap_or(0) != 0;
    let mask_at = u64::from(info) + if ptr == 8 { 16 } else { 12 };
    let (mask, colour) = (read_ptr(memory, mask_at) as u32, read_ptr(memory, mask_at + u64::from(ptr)) as u32);
    ctx.shared.borrow_mut().heap.free(info);
    if !got {
        return None;
    }
    let size = {
        let shared = ctx.shared.borrow();
        match shared.gdi.bitmap_surface(colour) {
            Some(surface) => Some((surface.width, surface.height)),
            // A monochrome icon: the mask is twice its height.
            None => shared.gdi.bitmap_surface(mask).map(|s| (s.width, s.height / 2)),
        }
    };
    for bitmap in [mask, colour] {
        if bitmap != 0 {
            api(ctx, memory, "GDI32.dll", "DeleteObject", &[bitmap]);
        }
    }
    size
}

/// A new picture, counted once: 0 when out of memory.
#[allow(clippy::too_many_arguments)]
fn new_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, handle: u32, palette: u32, pixels: (i32, i32), size: (i32, i32), own: bool) -> u64 {
    let ptr = memory.ptr_size();
    let object = alloc(ctx, 2 * ptr + 4 * FIELDS);
    if object == 0 {
        return 0;
    }
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    crate::win32::set_vtable(ctx, memory, object + ptr, DISP_METHODS);
    let object = u64::from(object);
    for (which, value) in [
        (Field::Refs, 1),
        (Field::Mark, TAG),
        (Field::Type, kind as u32),
        (Field::Handle, handle),
        (Field::Palette, palette),
        (Field::Width, pixels.0 as u32),
        (Field::Height, pixels.1 as u32),
        (Field::HimetricWidth, size.0 as u32),
        (Field::HimetricHeight, size.1 as u32),
        (Field::Own, u32::from(own)),
        (Field::KeepOriginal, 1),
    ] {
        set(memory, object, which, value);
    }
    object
}

/// A picture of the bitmap `handle`, `width` x `height` pixels, which it
/// owns.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, width: i32, height: i32) -> u64 {
    new_picture(ctx, memory, PICTYPE_BITMAP, handle, 0, (width, height), (himetric(width), himetric(height)), true)
}

/// `OleCreatePictureIndirect(&desc, riid, fOwn, &object)`. PICTDESC:
/// cbSizeofstruct, picType, then the union at 8 (pointer-sized handles):
/// bmp {hbitmap, hpal}, wmf {hmeta, xExt, yExt}, icon {hicon}, emf {hemf}.
/// No description: an uninitialized picture.
fn create_indirect(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: u64, iid: u64, own: bool, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    let ptr = u64::from(memory.ptr_size());
    let (kind, handle, palette, extent) = if desc == 0 {
        (PICTYPE_UNINITIALIZED, 0, 0, (0, 0))
    } else {
        let kind = read_u32(memory, desc + 4) as i32;
        let handle = read_ptr(memory, desc + 8) as u32;
        let second = read_ptr(memory, desc + 8 + ptr) as u32;
        let extent = (read_u32(memory, desc + 8 + ptr) as i32, read_u32(memory, desc + 12 + ptr) as i32);
        match kind {
            PICTYPE_NONE => (kind, 0, 0, (0, 0)),
            PICTYPE_BITMAP => (kind, handle, second, (0, 0)),
            PICTYPE_METAFILE => (kind, handle, 0, extent),
            PICTYPE_ICON | PICTYPE_ENHMETAFILE => (kind, handle, 0, (0, 0)),
            // (PICTYPE_UNINITIALIZED given, or a type there is none of.)
            _ => return E_UNEXPECTED,
        }
    };
    let (pixels, size) = measure(ctx, memory, kind, handle, extent);
    let object = new_picture(ctx, memory, kind, handle, palette, pixels, size, own);
    if object == 0 {
        return 0x8007_000E;
    }
    // The interface asked for, then the creation's reference let go.
    let iid = iid_at(memory, iid);
    let result = query_interface(memory, object, &iid, out);
    release(ctx, memory, object);
    result
}

/// `OleLoadPicturePath(path, caller, reserved, color, iid, &object)`.
fn load_picture_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    if a[5] == 0 {
        return E_POINTER;
    }
    write_ptr(memory, a[5], 0);
    let iid = iid_at(memory, a[4]);
    if ![IID_IPICTURE, IID_IUNKNOWN, IID_IPICTUREDISP, IID_IDISPATCH].contains(&iid) {
        return E_NOINTERFACE;
    }
    let path = unicode::wide_to_ansi(&unicode::read_wstr(memory, a[0] as u32));
    let path = path.strip_prefix(b"file:///").unwrap_or(&path).to_vec();
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok()) else {
        return CTL_E_PATHFILEACCESSERROR;
    };
    let Some(surface) = decode(&bytes) else {
        return CTL_E_INVALIDPICTURE;
    };
    let (width, height) = (surface.width, surface.height);
    let handle = gdi::insert_bitmap(ctx, surface);
    let object = create(ctx, memory, handle, width, height);
    if object == 0 {
        return E_FAIL;
    }
    let result = query_interface(memory, object, &iid, a[5]);
    release(ctx, memory, object);
    result
}

/// The picture in a file's bytes, as a bitmap surface.
fn decode(bytes: &[u8]) -> Option<crate::win32::gfx::Surface> {
    if crate::win32::jpeg::is_jpeg(bytes) {
        return crate::win32::jpeg::decode(bytes);
    }
    gdi::surface_from_bmp_file(bytes)
}

/// `OleLoadPicture(Ex)`: a picture of what `stream` holds from where it
/// is, owning its handle; KeepOriginalFormat is `!fRunmode`.
fn load_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, runmode: bool, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    if stream == 0 {
        return E_POINTER;
    }
    let bytes = match read_picture_stream(ctx, memory, stream) {
        Ok(bytes) => bytes,
        Err(hr) => return hr,
    };
    let loaded = if bytes.is_empty() {
        // "lt\0\0" and a length of 0: VB6's empty picture.
        Ok((PICTYPE_NONE, 0, (0, 0), (0, 0)))
    } else {
        decode_picture(ctx, memory, &bytes)
    };
    let (kind, handle, pixels, size) = match loaded {
        Ok(loaded) => loaded,
        Err(hr) => return hr,
    };
    let object = new_picture(ctx, memory, kind, handle, 0, pixels, size, true);
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    set(memory, object, Field::KeepOriginal, u32::from(!runmode));
    let iid = iid_at(memory, iid);
    let result = query_interface(memory, object, &iid, out);
    release(ctx, memory, object);
    result
}

/// IStream::Read of up to `len` bytes (method 3): its HRESULT and the
/// bytes read. OTW's own streams are read directly.
fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, len: usize) -> (u64, Vec<u8>) {
    if let Some(bytes) = crate::win32::storage::own_stream_read(ctx, stream as u32, len) {
        return (S_OK, bytes);
    }
    let len = len.min(1 << 20);
    let buffer = alloc(ctx, len as u32 + 8);
    if buffer == 0 {
        return (E_OUTOFMEMORY, Vec::new());
    }
    let count_at = u64::from(buffer) + len as u64;
    let _ = memory.write_bytes_at(count_at, &[0; 4]);
    let hr = call_method(memory, stream, 3, &[u64::from(buffer), len as u64, count_at]).unwrap_or(E_FAIL);
    let got = (read_u32(memory, count_at) as usize).min(len);
    let bytes = memory.read_bytes_at(u64::from(buffer), got).unwrap_or_default();
    ctx.shared.borrow_mut().heap.free(buffer);
    (hr, bytes)
}

/// IStream::Stat's cbSize (method 12, STATFLAG_NONAME): None when Stat
/// fails.
fn stream_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Option<u64> {
    if let Some(size) = crate::win32::storage::own_stream_size(ctx, stream as u32) {
        return Some(size);
    }
    let stat = alloc(ctx, 80);
    if stat == 0 {
        return None;
    }
    let _ = memory.write_bytes_at(u64::from(stat), &[0; 80]);
    let hr = call_method(memory, stream, 12, &[u64::from(stat), 1]);
    // STATSTG: pwcsName, type, then cbSize (8-aligned).
    let at = u64::from(stat) + if memory.ptr_size() == 8 { 16 } else { 8 };
    let size = memory.read_bytes_at(at, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
    ctx.shared.borrow_mut().heap.free(stat);
    size.filter(|_| hr == Some(S_OK))
}

/// A method of a COM object (its vtable's slot `slot`), called as the
/// program's code would call it: its HRESULT.
fn call_method(memory: &mut dyn GuestMemory, object: u64, slot: u64, args: &[u64]) -> Option<u64> {
    let vtable = read_ptr(memory, object);
    let width = u64::from(memory.ptr_size());
    let function = read_ptr(memory, vtable + slot * width);
    let mut all = vec![object];
    all.extend_from_slice(args);
    memory.call_guest_at(function, &all).map(|hr| hr & 0xFFFF_FFFF)
}

/// The picture's bytes in a stream, as Windows (and Wine's
/// OLEPictureImpl_Load) finds them: the stream's size from Stat (else
/// read to its end), any number of 8-byte "lt\0\0" + length headers
/// (VB6's), until a header that is the picture's own first bytes (a GIF,
/// BMP, JPEG, EMF, icon or cursor signature, or a length that cannot be
/// one). Empty: an empty picture.
fn read_picture_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<Vec<u8>, u64> {
    let size = stream_size(ctx, memory, stream);
    let mut stat_failed = size.is_none();
    let mut total = size.unwrap_or(8);
    let (mut toread, mut header_read) = (0u64, 0u64);
    let header = loop {
        let (hr, header) = stream_read(ctx, memory, stream, 8);
        if hr != S_OK || header.len() != 8 {
            return Err(if hr != S_OK { hr } else { E_FAIL });
        }
        header_read += 8;
        let first = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = u64::from(u32::from_le_bytes([header[4], header[5], header[6], header[7]]));
        if header.starts_with(b"lt\0\0") && (stat_failed || length + header_read <= total) {
            toread = length;
            if stat_failed {
                total = length + 8;
                stat_failed = false;
            }
            if toread == 0 {
                return Ok(Vec::new());
            }
        } else if header.starts_with(b"GIF8") || header.starts_with(b"BM") || header.starts_with(&[0xFF, 0xD8]) || matches!(first, 1 | 0x1_0000 | 0x2_0000) || length > total || length == 0 {
            toread = if toread == 0 { total.saturating_sub(8) } else { toread.saturating_sub(8) };
            break header;
        } else {
            // A header of a kind not known: its length taken.
            toread = length;
        }
    };
    let mut data = header;
    if stat_failed {
        // No size: everything to the end.
        loop {
            let (hr, chunk) = stream_read(ctx, memory, stream, 0x1_0000);
            data.extend_from_slice(&chunk);
            if hr != S_OK || chunk.is_empty() || data.len() > 256 << 20 {
                break;
            }
        }
    } else {
        let want = (toread + 8).min(256 << 20) as usize;
        while data.len() < want {
            let (hr, chunk) = stream_read(ctx, memory, stream, want - data.len());
            data.extend_from_slice(&chunk);
            if hr != S_OK || chunk.is_empty() {
                break;
            }
        }
    }
    Ok(data)
}

/// A loaded picture: its type, handle, size in pixels and in HIMETRIC.
type Loaded = (i32, u32, (i32, i32), (i32, i32));

/// What a picture's bytes are, by their first two (as Windows tells
/// them). A PNG and a plain Windows metafile (without the placeable
/// header) are not loaded, as on Windows: E_FAIL.
fn decode_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> Result<Loaded, u64> {
    let bitmap = |surface: Option<crate::win32::gfx::Surface>| -> Result<Loaded, u64> {
        let surface = surface.ok_or(E_FAIL)?;
        let (width, height) = (surface.width, surface.height);
        let handle = gdi::insert_bitmap(ctx, surface);
        Ok((PICTYPE_BITMAP, handle, (width, height), (himetric(width), himetric(height))))
    };
    match u16::from_le_bytes([bytes[0], bytes.get(1).copied().unwrap_or(0)]) {
        0x4947 => bitmap(crate::win32::gif::first_frame(bytes).map(|(surface, _)| surface)),
        0xD8FF => bitmap(crate::win32::jpeg::decode(bytes)),
        0x4D42 => bitmap(gdi::surface_from_bmp_file(bytes)),
        0xCDD7 => {
            let (bounds, inch) = crate::win32::wmf::placeable(bytes).ok_or(E_FAIL)?;
            let handle = crate::win32::wmf::from_bits(ctx, &bytes[crate::win32::wmf::APM_HEADER..]).ok_or(E_FAIL)?;
            let inch = i32::from(inch);
            let size = (mul_div(i32::from(bounds[2]) - i32::from(bounds[0]), 2540, inch), mul_div(i32::from(bounds[3]) - i32::from(bounds[1]), 2540, inch));
            Ok((PICTYPE_METAFILE, handle, (0, 0), size))
        }
        0x0000 => load_icon(ctx, memory, bytes),
        _ => {
            let handle = crate::win32::emfdc::from_bits(ctx, bytes).ok_or(E_FAIL)?;
            let (pixels, size) = measure(ctx, memory, PICTYPE_ENHMETAFILE, handle, (0, 0));
            Ok((PICTYPE_ENHMETAFILE, handle, pixels, size))
        }
    }
}

/// An icon or cursor file's picture: its 32-pixel-wide image if it has
/// one, else its first, made with CreateIconFromResourceEx (a cursor's
/// hotspot in front of its image).
fn load_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> Result<Loaded, u64> {
    let word = |at: usize| bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let dword = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let (kind, count) = (word(2), usize::from(word(4)));
    if count == 0 || 6 + 16 * count > bytes.len() {
        return Err(E_FAIL);
    }
    let entry = (0..count).find(|&i| bytes[6 + 16 * i] == 32).unwrap_or(0);
    let at = 6 + 16 * entry;
    let (width, height) = (i32::from(bytes[at]), i32::from(bytes[at + 1]));
    let (length, offset) = (dword(at + 8), dword(at + 12));
    let image = bytes.get(offset..offset.saturating_add(length)).ok_or(E_FAIL)?;
    let mut resource = Vec::with_capacity(length + 4);
    if kind == 2 {
        resource.extend_from_slice(&bytes[at + 4..at + 8]);
    }
    resource.extend_from_slice(image);
    let block = alloc(ctx, resource.len() as u32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let _ = memory.write_bytes_at(u64::from(block), &resource);
    let icon = api(ctx, memory, "USER32.dll", "CreateIconFromResourceEx", &[block, resource.len() as u32, u32::from(kind != 2), 0x0003_0000, width as u32, height as u32, 0]).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(block);
    if icon == 0 {
        return Err(E_FAIL);
    }
    // (A width or height of 0 in the directory is 256.)
    let (width, height) = (if width == 0 { 256 } else { width }, if height == 0 { 256 } else { height });
    Ok((PICTYPE_ICON, icon, (width, height), (himetric(width), himetric(height))))
}

fn add_ref(memory: &mut dyn GuestMemory, object: u64) -> u32 {
    let refs = get(memory, object, Field::Refs) + 1;
    set(memory, object, Field::Refs, refs);
    refs
}

/// One reference less; the last frees the picture, and its handle when
/// it owns it.
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u32 {
    let refs = get(memory, object, Field::Refs).saturating_sub(1);
    set(memory, object, Field::Refs, refs);
    if refs == 0 {
        let handle = get(memory, object, Field::Handle);
        if get(memory, object, Field::Own) != 0 && handle != 0 {
            match get(memory, object, Field::Type) as i32 {
                PICTYPE_BITMAP => {
                    ctx.shared.borrow_mut().gdi.objects.remove(&handle);
                }
                PICTYPE_ICON => {
                    api(ctx, memory, "USER32.dll", "DestroyIcon", &[handle]);
                }
                PICTYPE_METAFILE => {
                    api(ctx, memory, "GDI32.dll", "DeleteMetaFile", &[handle]);
                }
                PICTYPE_ENHMETAFILE => {
                    api(ctx, memory, "GDI32.dll", "DeleteEnhMetaFile", &[handle]);
                }
                _ => {}
            }
        }
        set(memory, object, Field::Mark, 0);
        ctx.shared.borrow_mut().heap.free(object as u32);
    }
    refs
}

/// QueryInterface of either interface: IUnknown and IPicture are the
/// first, IDispatch and IPictureDisp the second.
fn query_interface(memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16], out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let ptr = u64::from(memory.ptr_size());
    let interface = if *iid == IID_IUNKNOWN || *iid == IID_IPICTURE {
        object
    } else if *iid == IID_IDISPATCH || *iid == IID_IPICTUREDISP {
        object + ptr
    } else {
        write_ptr(memory, out, 0);
        return E_NOINTERFACE;
    };
    add_ref(memory, object);
    write_ptr(memory, out, interface);
    S_OK
}

/// `Render(dc, x, y, cx, cy, xSrc, ySrc, cxSrc, cySrc, &bounds)`: the
/// part of the picture at (xSrc, ySrc) HIMETRIC, from its bottom, of
/// (cxSrc, cySrc) HIMETRIC (cySrc negative: downwards), drawn into the
/// rectangle of `dc` at (x, y), (cx, cy) in its units.
#[allow(clippy::too_many_arguments)]
fn render(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, dc: u32, x: i32, y: i32, cx: i32, cy: i32, src: (i32, i32, i32, i32)) -> u64 {
    if cx == 0 || cy == 0 || src.2 == 0 || src.3 == 0 {
        return CTL_E_INVALIDPROPERTYVALUE;
    }
    let handle = get(memory, object, Field::Handle);
    let (width, height) = (get(memory, object, Field::Width) as i32, get(memory, object, Field::Height) as i32);
    let (hm_width, hm_height) = (get(memory, object, Field::HimetricWidth) as i32, get(memory, object, Field::HimetricHeight) as i32);
    match get(memory, object, Field::Type) as i32 {
        PICTYPE_BITMAP => {
            if hm_width == 0 || hm_height == 0 {
                return E_FAIL;
            }
            let (xs, ys, cxs, cys) = src;
            let sx = mul_div(xs, width, hm_width);
            let sy = height - mul_div(ys, height, hm_height);
            let sw = mul_div(cxs, width, hm_width);
            let sh = -mul_div(cys, height, hm_height);
            let Some(source) = api(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[dc]).filter(|&d| d != 0) else { return E_FAIL };
            let previous = api(ctx, memory, "GDI32.dll", "SelectObject", &[source, handle]).unwrap_or(0);
            let drawn = api(ctx, memory, "GDI32.dll", "StretchBlt", &[dc, x as u32, y as u32, cx as u32, cy as u32, source, sx as u32, sy as u32, sw as u32, sh as u32, 0x00CC_0020]).unwrap_or(0);
            api(ctx, memory, "GDI32.dll", "SelectObject", &[source, previous]);
            api(ctx, memory, "GDI32.dll", "DeleteDC", &[source]);
            if drawn != 0 { S_OK } else { E_FAIL }
        }
        // DI_NORMAL.
        PICTYPE_ICON => match api(ctx, memory, "USER32.dll", "DrawIconEx", &[dc, x as u32, y as u32, handle, cx as u32, cy as u32, 0, 0, 3]) {
            Some(drawn) if drawn != 0 => S_OK,
            _ => E_FAIL,
        },
        PICTYPE_ENHMETAFILE => {
            let rect = alloc(ctx, 16);
            if rect == 0 {
                return E_FAIL;
            }
            for (i, v) in [x, y, x + cx, y + cy].iter().enumerate() {
                let _ = memory.write_u32(rect + 4 * i as u32, *v as u32);
            }
            let drawn = api(ctx, memory, "GDI32.dll", "PlayEnhMetaFile", &[dc, handle, rect]).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(rect);
            if drawn != 0 { S_OK } else { E_FAIL }
        }
        PICTYPE_METAFILE => {
            render_metafile(ctx, memory, dc, handle, hm_height, (x, y, cx, cy), src);
            S_OK
        }
        // Nothing to draw.
        PICTYPE_UNINITIALIZED | PICTYPE_NONE => S_OK,
        _ => E_UNEXPECTED,
    }
}

/// A Windows metafile drawn as Windows (and Wine) draws one: the DC's
/// window the source rectangle in HIMETRIC (its y from the top, so upside
/// down), its viewport the destination, the metafile played (its own
/// window records then say where its drawing is), and the DC's mapping
/// put back.
fn render_metafile(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32, handle: u32, height: i32, (x, y, cx, cy): (i32, i32, i32, i32), (xs, ys, cxs, cys): (i32, i32, i32, i32)) {
    let saved = alloc(ctx, 32);
    if saved == 0 {
        return;
    }
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let u = |v: i32| v as u32;
    // MM_ANISOTROPIC.
    let mode = gdi(memory, "SetMapMode", &[dc, 8]);
    gdi(memory, "SetWindowOrgEx", &[dc, u(xs), u(height - ys), saved]);
    gdi(memory, "SetWindowExtEx", &[dc, u(cxs), u(-cys), saved + 8]);
    gdi(memory, "SetViewportOrgEx", &[dc, u(x), u(y), saved + 16]);
    gdi(memory, "SetViewportExtEx", &[dc, u(cx), u(cy), saved + 24]);
    gdi(memory, "PlayMetaFile", &[dc, handle]);
    let point = |memory: &mut dyn GuestMemory, at: u32| (read_u32(memory, u64::from(at)), read_u32(memory, u64::from(at) + 4));
    let (window_org, window_ext, viewport_org, viewport_ext) = (point(memory, saved), point(memory, saved + 8), point(memory, saved + 16), point(memory, saved + 24));
    gdi(memory, "SetWindowExtEx", &[dc, window_ext.0, window_ext.1, 0]);
    gdi(memory, "SetWindowOrgEx", &[dc, window_org.0, window_org.1, 0]);
    gdi(memory, "SetViewportExtEx", &[dc, viewport_ext.0, viewport_ext.1, 0]);
    gdi(memory, "SetViewportOrgEx", &[dc, viewport_org.0, viewport_org.1, 0]);
    gdi(memory, "SetMapMode", &[dc, mode]);
    ctx.shared.borrow_mut().heap.free(saved);
}


/// OLEAUT32's functions and the methods of both interfaces, with full
/// width arguments: the HRESULT (or count) returned.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let count = arg_count(name)?;
    let mut a = a.to_vec();
    a.resize(count.max(a.len()), 0);
    match name {
        "OleCreatePictureIndirect" => return Some(create_indirect(ctx, memory, a[0], a[1], a[2] as u32 != 0, a[3])),
        "OleLoadPicturePath" => return Some(load_picture_path(ctx, memory, &a)),
        // (stream, size, fRunmode, riid, &object); Ex: (stream, size,
        // fRunmode, riid, xSize, ySize, flags, &object). The size is not
        // what is read: the stream says (as on Windows).
        "OleLoadPicture" => return Some(load_picture(ctx, memory, a[0], a[2] as u32 != 0, a[3], a[4])),
        "OleLoadPictureEx" => return Some(load_picture(ctx, memory, a[0], a[2] as u32 != 0, a[3], a[7])),
        _ => {}
    }
    if let Some(method) = name.strip_prefix("PictureDisp_") {
        let Some(object) = picture_of(memory, a[0], true) else { return Some(E_UNEXPECTED) };
        return Some(disp_method(ctx, memory, object, method, &a));
    }
    let method = name.strip_prefix("Picture_")?;
    let Some(object) = picture_of(memory, a[0], false) else { return Some(E_UNEXPECTED) };
    let kind = get(memory, object, Field::Type) as i32;
    Some(match method {
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        // OLE_HANDLE is 32 bits in 64-bit processes too.
        "get_Handle" => {
            let handle = if kind == PICTYPE_UNINITIALIZED { 0 } else { get(memory, object, Field::Handle) };
            out32(memory, a[1], handle)
        }
        "get_hPal" => {
            if a[1] == 0 {
                return Some(E_POINTER);
            }
            match kind {
                PICTYPE_UNINITIALIZED | PICTYPE_NONE => {
                    out32(memory, a[1], 0);
                    S_FALSE
                }
                PICTYPE_BITMAP => {
                    let palette = get(memory, object, Field::Palette);
                    out32(memory, a[1], palette)
                }
                PICTYPE_METAFILE => E_FAIL,
                _ => E_NOTIMPL,
            }
        }
        "set_hPal" => {
            if kind != PICTYPE_BITMAP {
                return Some(E_FAIL);
            }
            set(memory, object, Field::Palette, a[1] as u32);
            S_OK
        }
        // SHORT.
        "get_Type" => {
            if a[1] == 0 {
                return Some(E_POINTER);
            }
            let _ = memory.write_bytes_at(a[1], &(kind as i16).to_le_bytes());
            S_OK
        }
        "get_Width" => {
            let width = get(memory, object, Field::HimetricWidth);
            out32(memory, a[1], width)
        }
        "get_Height" => {
            let height = get(memory, object, Field::HimetricHeight);
            out32(memory, a[1], height)
        }
        "Render" => {
            // (pRcWBounds, a metafile's bounds, is not needed here.)
            let i = |n: usize| a[n] as u32 as i32;
            render(ctx, memory, object, a[1] as u32, i(2), i(3), i(4), i(5), (i(6), i(7), i(8), i(9)))
        }
        "get_CurDC" => {
            if a[1] == 0 {
                return Some(E_POINTER);
            }
            write_ptr(memory, a[1], 0);
            S_OK
        }
        "get_KeepOriginalFormat" => {
            let keep = get(memory, object, Field::KeepOriginal);
            out32(memory, a[1], keep)
        }
        "put_KeepOriginalFormat" => {
            set(memory, object, Field::KeepOriginal, u32::from(a[1] as u32 != 0));
            S_OK
        }
        "PictureChanged" => S_OK,
        "get_Attributes" => {
            let attributes = match kind {
                PICTYPE_ICON => PICTURE_TRANSPARENT,
                PICTYPE_METAFILE | PICTYPE_ENHMETAFILE => PICTURE_SCALABLE | PICTURE_TRANSPARENT,
                _ => 0,
            };
            out32(memory, a[1], attributes)
        }
        // SelectPicture, SaveAsFile.
        _ => E_NOTIMPL,
    })
}

/// IPictureDisp's members by name: (name, DISPID).
const MEMBERS: [(&str, i32); 6] =
    [("Handle", DISPID_PICT_HANDLE), ("hPal", DISPID_PICT_HPAL), ("Type", DISPID_PICT_TYPE), ("Width", DISPID_PICT_WIDTH), ("Height", DISPID_PICT_HEIGHT), ("Render", DISPID_PICT_RENDER)];
/// Render's parameters, by position.
const RENDER_PARAMS: [&str; 10] = ["hdc", "x", "y", "cx", "cy", "xSrc", "ySrc", "cxSrc", "cySrc", "prcWBounds"];

fn disp_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, method: &str, a: &[u64]) -> u64 {
    match method {
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        // stdole2's description of IPictureDisp (its `Picture`
        // dispinterface), as Windows gives it.
        "GetTypeInfoCount" => out32(memory, a[1], 1),
        // (this, index, lcid, &typeinfo)
        "GetTypeInfo" => {
            if a[3] == 0 {
                return E_POINTER;
            }
            write_ptr(memory, a[3], 0);
            if a[1] as u32 != 0 {
                return DISP_E_BADINDEX;
            }
            match crate::win32::nt6::typeinfo::stdole_type(ctx, memory, &IID_IPICTUREDISP) {
                0 => E_OUTOFMEMORY,
                info => {
                    write_ptr(memory, a[3], u64::from(info));
                    S_OK
                }
            }
        }
        // (this, riid, names, count, lcid, ids)
        "GetIDsOfNames" => {
            let (names, count, ids) = (a[2], a[3] as u32, a[5]);
            if names == 0 || ids == 0 || count == 0 {
                return E_INVALIDARG;
            }
            let ptr = u64::from(memory.ptr_size());
            let name_at = |memory: &mut dyn GuestMemory, n: u32| {
                let at = read_ptr(memory, names + u64::from(n) * ptr);
                String::from_utf16_lossy(&unicode::read_wstr(memory, at as u32))
            };
            let first = name_at(memory, 0);
            let member = MEMBERS.iter().find(|(member, _)| member.eq_ignore_ascii_case(&first)).map(|&(_, id)| id);
            let mut result = S_OK;
            let _ = memory.write_bytes_at(ids, &member.unwrap_or(-1).to_le_bytes());
            if member.is_none() {
                result = DISP_E_UNKNOWNNAME;
            }
            // The other names: the member's parameters (Render's).
            for n in 1..count.min(64) {
                let param = name_at(memory, n);
                let index = (member == Some(DISPID_PICT_RENDER)).then(|| RENDER_PARAMS.iter().position(|p| p.eq_ignore_ascii_case(&param))).flatten();
                let _ = memory.write_bytes_at(ids + 4 * u64::from(n), &index.map_or(-1, |i| i as i32).to_le_bytes());
                if index.is_none() {
                    result = DISP_E_UNKNOWNNAME;
                }
            }
            result
        }
        // (this, dispid, riid, lcid, flags, params, result, excepinfo, argerr)
        "Invoke" => invoke(ctx, memory, object, a[1] as u32 as i32, a[2], a[4] as u32 & 0xFFFF, a[5], a[6]),
        _ => E_NOTIMPL,
    }
}

/// `IPictureDisp::Invoke`: the properties got (hPal put too) and Render.
#[allow(clippy::too_many_arguments)]
fn invoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, dispid: i32, riid: u64, flags: u32, params: u64, result: u64) -> u64 {
    if riid != 0 && iid_at(memory, riid) != [0; 16] {
        return DISP_E_UNKNOWNINTERFACE;
    }
    if params == 0 {
        return E_POINTER;
    }
    let ptr = u64::from(memory.ptr_size());
    let variant = if ptr == 8 { 24 } else { 16 };
    let rgvarg = read_ptr(memory, params);
    let count = read_u32(memory, params + 2 * ptr) as u64;
    // A VARIANT's value as an integer (VT_I2, I4, INT, UI4, ... and
    // pointers).
    let argument = |memory: &mut dyn GuestMemory, n: u64| -> Option<i64> {
        let at = rgvarg + n * variant;
        let kind = memory.read_bytes_at(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
        let data = memory.read_bytes_at(at + 8, 8)?;
        let raw = i64::from_le_bytes(data.try_into().ok()?);
        Some(match kind {
            2 => i64::from(raw as i16),
            3 | 22 | 10 => i64::from(raw as i32),
            16 => i64::from(raw as i8),
            17 => i64::from(raw as u8),
            18 => i64::from(raw as u16),
            19 | 23 => i64::from(raw as u32),
            20 | 21 => raw,
            _ => return None,
        })
    };
    let put_result = |memory: &mut dyn GuestMemory, kind: u16, value: i64| {
        let mut bytes = vec![0u8; variant as usize];
        bytes[..2].copy_from_slice(&kind.to_le_bytes());
        bytes[8..16].copy_from_slice(&value.to_le_bytes());
        let _ = memory.write_bytes_at(result, &bytes);
    };
    let kind = get(memory, object, Field::Type) as i32;
    let got = match dispid {
        DISPID_PICT_HANDLE => Some(Field::Handle),
        DISPID_PICT_HPAL => Some(Field::Palette),
        DISPID_PICT_TYPE => Some(Field::Type),
        DISPID_PICT_WIDTH => Some(Field::HimetricWidth),
        DISPID_PICT_HEIGHT => Some(Field::HimetricHeight),
        DISPID_PICT_RENDER => None,
        _ => return DISP_E_MEMBERNOTFOUND,
    };
    match got {
        Some(which) if flags & DISPATCH_PROPERTYGET != 0 => {
            if count != 0 {
                return DISP_E_BADPARAMCOUNT;
            }
            if result == 0 {
                return DISP_E_PARAMNOTOPTIONAL;
            }
            let value = match which {
                Field::Handle if kind == PICTYPE_UNINITIALIZED => 0,
                Field::Type => i64::from(kind),
                _ => i64::from(get(memory, object, which) as i32),
            };
            put_result(memory, if matches!(which, Field::Type) { VT_I2 } else { VT_I4 }, value);
            S_OK
        }
        Some(Field::Palette) if flags & DISPATCH_PROPERTYPUT != 0 => {
            if count != 1 {
                return DISP_E_BADPARAMCOUNT;
            }
            let Some(value) = argument(memory, 0) else { return DISP_E_TYPEMISMATCH };
            if kind != PICTYPE_BITMAP {
                return E_FAIL;
            }
            set(memory, object, Field::Palette, value as u32);
            S_OK
        }
        None if flags & DISPATCH_METHOD != 0 => {
            if count != 10 {
                return DISP_E_BADPARAMCOUNT;
            }
            // The VARIANTs last to first: rgvarg[9] is hdc.
            let mut values = [0i64; 10];
            for (j, value) in values.iter_mut().enumerate() {
                let Some(v) = argument(memory, 9 - j as u64) else { return DISP_E_TYPEMISMATCH };
                *value = v;
            }
            let i = |n: usize| values[n] as i32;
            render(ctx, memory, object, values[0] as u32, i(1), i(2), i(3), i(4), (i(5), i(6), i(7), i(8)))
        }
        _ => DISP_E_MEMBERNOTFOUND,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::gfx::Surface;
    use crate::win32::nt6::testing::{wide, Sparse};

    fn setup(ptr: u32) -> (ApiContext, Sparse) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        (ctx, Sparse::new(ptr))
    }

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}"))
    }

    fn u32_at(memory: &mut Sparse, at: u64) -> u32 {
        memory.read_u32(at as u32).unwrap()
    }

    const DESC: u64 = 0x1000;
    const IID: u64 = 0x1100;
    const OUT: u64 = 0x1200;
    const VALUE: u64 = 0x1300;

    /// PICTDESC as Windows lays it out for the pointer size: the union
    /// at 8, its handles pointer-sized.
    fn pictdesc(memory: &mut Sparse, kind: i32, handle: u64, second: u64, extent: (i32, i32)) {
        let ptr = memory.ptr_size();
        let size = match (kind, ptr) {
            (PICTYPE_BITMAP | PICTYPE_METAFILE, 8) => 24,
            (_, 8) => 16,
            (PICTYPE_BITMAP, _) => 16,
            (PICTYPE_METAFILE, _) => 20,
            _ => 12,
        };
        memory.write_bytes(DESC as u32, &[0; 24]).unwrap();
        memory.write_u32(DESC as u32, size).unwrap();
        memory.write_u32(DESC as u32 + 4, kind as u32).unwrap();
        memory.write_ptr(DESC as u32 + 8, handle).unwrap();
        if kind == PICTYPE_METAFILE {
            memory.write_u32(DESC as u32 + 8 + ptr, extent.0 as u32).unwrap();
            memory.write_u32(DESC as u32 + 12 + ptr, extent.1 as u32).unwrap();
        } else {
            memory.write_ptr(DESC as u32 + 8 + ptr, second).unwrap();
        }
    }

    /// OleCreatePictureIndirect(DESC, iid, own, OUT): its HRESULT and the
    /// interface.
    fn create(ctx: &ApiContext, memory: &mut Sparse, desc: u64, iid: [u8; 16], own: bool) -> (u64, u64) {
        memory.write_bytes(IID as u32, &iid).unwrap();
        memory.write_ptr(OUT as u32, 0xDEAD).unwrap();
        let hr = call(ctx, memory, "OleCreatePictureIndirect", &[desc, IID, u64::from(own), OUT]);
        (hr, memory.read_ptr(OUT as u32).unwrap())
    }

    #[test]
    fn a_bitmap_picture_tells_its_handle_type_and_size_in_himetric() {
        // VLC's axvlc.dll: its logo bitmap, PICTYPE_BITMAP, owned (#612).
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            let bitmap = gdi::insert_bitmap(&ctx, Surface::new(32, 16, 24));
            pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0x77, (0, 0));
            let (hr, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            assert_eq!(hr, S_OK);
            assert_ne!(picture, 0);
            assert_eq!(call(&ctx, &mut m, "Picture_get_Handle", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), bitmap);
            m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
            assert_eq!(call(&ctx, &mut m, "Picture_get_Type", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0xFFFF_0001, "a SHORT: two bytes written");
            // 32 x 16 pixels at 96 dpi: MulDiv(32, 2540, 96) = 847, 423.
            assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 847);
            assert_eq!(call(&ctx, &mut m, "Picture_get_Height", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 423);
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0x77);
            assert_eq!(call(&ctx, &mut m, "Picture_get_Attributes", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0);
            assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[picture, 0]), E_POINTER);
            // Not owned: the bitmap stays when the picture goes.
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_some());
            // Owned: deleted with it.
            let (hr, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
            assert_eq!(hr, S_OK);
            assert_eq!(call(&ctx, &mut m, "Picture_AddRef", &[picture]), 2);
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 1);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_some());
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_none());
        }
    }

    #[test]
    fn icons_metafiles_and_empty_pictures_as_windows_makes_them() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // An icon: its image's size, transparent.
            let image = |size: i32| crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
            ctx.shared.borrow_mut().gui.icons.insert(0x0050_0010, crate::win32::icon::Icon { large: image(32), small: image(16) });
            pictdesc(&mut m, PICTYPE_ICON, 0x0050_0010, 0, (0, 0));
            let (hr, icon) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            assert_eq!(hr, S_OK);
            for (method, value) in [("Picture_get_Type", PICTYPE_ICON as u32 | 0xFFFF_0000), ("Picture_get_Width", 847), ("Picture_get_Height", 847), ("Picture_get_Attributes", PICTURE_TRANSPARENT), ("Picture_get_Handle", 0x0050_0010)] {
                m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
                assert_eq!(call(&ctx, &mut m, method, &[icon, VALUE]), S_OK, "{method}");
                assert_eq!(u32_at(&mut m, VALUE), value, "{method}");
            }
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[icon, VALUE]), E_NOTIMPL);
            call(&ctx, &mut m, "Picture_Release", &[icon]);
            // A Windows metafile: the extents given, scalable.
            pictdesc(&mut m, PICTYPE_METAFILE, 0x99, 0, (2000, 1000));
            let (hr, meta) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            assert_eq!(hr, S_OK);
            for (method, value) in [("Picture_get_Width", 2000), ("Picture_get_Height", 1000), ("Picture_get_Attributes", PICTURE_SCALABLE | PICTURE_TRANSPARENT)] {
                assert_eq!(call(&ctx, &mut m, method, &[meta, VALUE]), S_OK);
                assert_eq!(u32_at(&mut m, VALUE), value, "{method}");
            }
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[meta, VALUE]), E_FAIL);
            // PICTYPE_NONE: nothing, sized 0.
            pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
            let (hr, none) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            assert_eq!(hr, S_OK);
            assert_eq!(call(&ctx, &mut m, "Picture_get_Width", &[none, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0);
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[none, VALUE]), S_FALSE);
            // No description: an uninitialized picture.
            let (hr, empty) = create(&ctx, &mut m, 0, IID_IPICTURE, false);
            assert_eq!(hr, S_OK);
            m.write_u32(VALUE as u32, 0x1234).unwrap();
            assert_eq!(call(&ctx, &mut m, "Picture_get_Type", &[empty, VALUE]), S_OK);
            assert_eq!(m.read_bytes(VALUE as u32, 2).unwrap(), [0xFF, 0xFF], "PICTYPE_UNINITIALIZED");
            assert_eq!(call(&ctx, &mut m, "Picture_get_Handle", &[empty, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0);
            // PICTYPE_UNINITIALIZED given, or no such type: E_UNEXPECTED,
            // nothing made. No place for it: E_POINTER.
            for kind in [PICTYPE_UNINITIALIZED, 7] {
                pictdesc(&mut m, kind, 0x99, 0, (0, 0));
                assert_eq!(create(&ctx, &mut m, DESC, IID_IPICTURE, false), (E_UNEXPECTED, 0));
            }
            assert_eq!(call(&ctx, &mut m, "OleCreatePictureIndirect", &[0, IID, 0, 0]), E_POINTER);
            // An interface it does not have.
            pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
            assert_eq!(create(&ctx, &mut m, DESC, [0x42; 16], false), (E_NOINTERFACE, 0));
        }
    }

    #[test]
    fn ipicturedisp_is_the_same_picture_seen_through_idispatch() {
        for ptr in [4u32, 8] {
            let (ctx, mut m) = setup(ptr);
            let mut grey = Surface::new(96, 48, 24);
            for y in 0..48 {
                for x in 0..96 {
                    grey.put(x, y, 0x808080);
                }
            }
            let bitmap = gdi::insert_bitmap(&ctx, grey);
            pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
            let (hr, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
            assert_eq!(hr, S_OK);
            // Its other interface: QueryInterface both ways, one object.
            m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
            assert_eq!(call(&ctx, &mut m, "PictureDisp_QueryInterface", &[disp, IID, OUT]), S_OK);
            let picture = m.read_ptr(OUT as u32).unwrap();
            assert_eq!(disp, picture + u64::from(ptr));
            m.write_bytes(IID as u32, &IID_IDISPATCH).unwrap();
            assert_eq!(call(&ctx, &mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
            assert_eq!(m.read_ptr(OUT as u32), Some(disp));
            assert_eq!(call(&ctx, &mut m, "PictureDisp_Release", &[disp]), 2);
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 1);
            // Names: stdole's DISPIDs, case aside; Render's parameters.
            let (names, ids) = (0x2000u64, 0x2100u64);
            let mut at = 0x2200u32;
            let mut ask = |m: &mut Sparse, list: &[&str]| {
                for (n, name) in list.iter().enumerate() {
                    m.write_bytes(at, &wide(name)).unwrap();
                    m.write_ptr(names as u32 + n as u32 * ptr, u64::from(at)).unwrap();
                    at += 64;
                }
                call(&ctx, m, "PictureDisp_GetIDsOfNames", &[disp, 0, names, list.len() as u64, 0x409, ids])
            };
            assert_eq!(ask(&mut m, &["width"]), S_OK);
            assert_eq!(u32_at(&mut m, ids), DISPID_PICT_WIDTH as u32);
            assert_eq!(ask(&mut m, &["Render", "ySrc"]), S_OK);
            assert_eq!((u32_at(&mut m, ids), u32_at(&mut m, ids + 4)), (6, 6));
            assert_eq!(ask(&mut m, &["Picture"]), DISP_E_UNKNOWNNAME);
            assert_eq!(u32_at(&mut m, ids), u32::MAX);
            // Invoke: the properties, as VARIANTs (Type a VT_I2, the rest
            // VT_I4).
            let variant = if ptr == 8 { 24u64 } else { 16 };
            let (params, args, result) = (0x3000u64, 0x3100u64, 0x3800u64);
            let set_params = |m: &mut Sparse, values: &[i32]| {
                for (n, value) in values.iter().enumerate() {
                    let at = (args + n as u64 * variant) as u32;
                    m.write_bytes(at, &vec![0u8; variant as usize]).unwrap();
                    m.write_bytes(at, &VT_I4.to_le_bytes()).unwrap();
                    m.write_u32(at + 8, *value as u32).unwrap();
                }
                m.write_ptr(params as u32, args).unwrap();
                m.write_ptr(params as u32 + ptr, 0).unwrap();
                m.write_u32(params as u32 + 2 * ptr, values.len() as u32).unwrap();
                m.write_u32(params as u32 + 2 * ptr + 4, 0).unwrap();
            };
            let invoke = |m: &mut Sparse, id: i32, flags: u64, result: u64| call(&ctx, m, "PictureDisp_Invoke", &[disp, id as u32 as u64, 0, 0x409, flags, params, result, 0, 0]);
            let got = |m: &mut Sparse| {
                let b = m.read_bytes(result as u32, 16).unwrap();
                (u16::from_le_bytes([b[0], b[1]]), i64::from_le_bytes(b[8..16].try_into().unwrap()))
            };
            set_params(&mut m, &[]);
            assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 2, result), S_OK);
            assert_eq!(got(&mut m), (VT_I4, 2540));
            assert_eq!(invoke(&mut m, DISPID_PICT_HEIGHT, 2, result), S_OK);
            assert_eq!(got(&mut m), (VT_I4, 1270));
            assert_eq!(invoke(&mut m, DISPID_PICT_TYPE, 2, result), S_OK);
            assert_eq!(got(&mut m), (VT_I2, 1));
            assert_eq!(invoke(&mut m, DISPID_PICT_HANDLE, 2, result), S_OK);
            assert_eq!(got(&mut m), (VT_I4, i64::from(bitmap)));
            // No place for a property's value; a member it does not have;
            // an interface other than IID_NULL.
            assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 2, 0), DISP_E_PARAMNOTOPTIONAL);
            assert_eq!(invoke(&mut m, 99, 2, result), DISP_E_MEMBERNOTFOUND);
            assert_eq!(invoke(&mut m, DISPID_PICT_WIDTH, 4, result), DISP_E_MEMBERNOTFOUND, "Width cannot be put");
            m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
            assert_eq!(call(&ctx, &mut m, "PictureDisp_Invoke", &[disp, 4, IID, 0x409, 2, params, result, 0, 0]), DISP_E_UNKNOWNINTERFACE);
            // hPal put: one argument.
            set_params(&mut m, &[0x55]);
            assert_eq!(invoke(&mut m, DISPID_PICT_HPAL, 4, 0), S_OK);
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[picture, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 0x55);
            // Render through Invoke: ten arguments, last to first (the
            // picture is all grey; the DC's bitmap black).
            let dc = gdi::dispatch(&ctx, &mut m, &ImportName::ByName("CreateCompatibleDC".into()), &[0]).unwrap().value;
            let target = gdi::insert_bitmap(&ctx, Surface::new(8, 8, 24));
            gdi::dispatch(&ctx, &mut m, &ImportName::ByName("SelectObject".into()), &[dc, target]).unwrap();
            set_params(&mut m, &[0, -1270, 2540, 1270, 0, 4, 4, 1, 1, dc as i32]);
            assert_eq!(invoke(&mut m, DISPID_PICT_RENDER, 1, 0), S_OK);
            {
                let shared = ctx.shared.borrow();
                let s = shared.gdi.bitmap_surface(target).unwrap();
                assert_eq!((s.get(0, 0), s.get(1, 1), s.get(4, 4), s.get(5, 5)), (Some(0), Some(0x808080), Some(0x808080), Some(0)));
            }
            set_params(&mut m, &[0, 0]);
            assert_eq!(invoke(&mut m, DISPID_PICT_RENDER, 1, 0), DISP_E_BADPARAMCOUNT);
            assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfoCount", &[disp, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 1, "stdole's description");
            assert_eq!(call(&ctx, &mut m, "PictureDisp_Release", &[disp]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).is_none(), "owned");
        }
    }

    #[test]
    fn render_draws_the_part_asked_for_scaled_into_the_rectangle() {
        // As VLC's onDraw renders its logo: the whole picture,
        // Render(dc, x, y, cx, cy, 0, height, width, -height, bounds).
        for ptr in [4u32, 8] {
            let (ctx, mut m) = setup(ptr);
            let mut logo = Surface::new(2, 2, 24);
            logo.put(0, 0, 0xFF0000);
            logo.put(1, 0, 0x00FF00);
            logo.put(0, 1, 0x0000FF);
            logo.put(1, 1, 0xFFFFFF);
            let bitmap = gdi::insert_bitmap(&ctx, logo);
            pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
            let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
            let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
            let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
            let target = gdi::insert_bitmap(&ctx, Surface::new(8, 8, 24));
            gdi_call(&mut m, "SelectObject", &[dc, target]);
            let (w, h) = (i64::from(himetric(2)), i64::from(himetric(2)));
            let render = |m: &mut Sparse, x: i64, y: i64, cx: i64, cy: i64, src: [i64; 4]| {
                call(&ctx, m, "Picture_Render", &[picture, u64::from(dc), x as u64, y as u64, cx as u64, cy as u64, src[0] as u64, src[1] as u64, src[2] as u64, src[3] as u64, 0])
            };
            assert_eq!(render(&mut m, 2, 2, 4, 4, [0, h, w, -h]), S_OK);
            {
                let shared = ctx.shared.borrow();
                let s = shared.gdi.bitmap_surface(target).unwrap();
                assert_eq!((s.get(2, 2), s.get(5, 2), s.get(2, 5), s.get(5, 5)), (Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF)));
                assert_eq!((s.get(1, 1), s.get(6, 6)), (Some(0), Some(0)), "nothing outside the rectangle");
            }
            // The bottom half only (y counts up from the bottom): blue
            // and white, into one row.
            assert_eq!(render(&mut m, 0, 0, 2, 1, [0, h / 2, w, -h / 2]), S_OK);
            {
                let shared = ctx.shared.borrow();
                let s = shared.gdi.bitmap_surface(target).unwrap();
                assert_eq!((s.get(0, 0), s.get(1, 0)), (Some(0x0000FF), Some(0xFFFFFF)));
            }
            // An empty rectangle, either one: CTL_E_INVALIDPROPERTYVALUE.
            for (cx, cy, src) in [(0, 4, [0, h, w, -h]), (4, 0, [0, h, w, -h]), (4, 4, [0, h, 0, -h]), (4, 4, [0, h, w, 0])] {
                assert_eq!(render(&mut m, 0, 0, cx, cy, src), CTL_E_INVALIDPROPERTYVALUE);
            }
            call(&ctx, &mut m, "Picture_Release", &[picture]);
        }
    }

    /// A 2x1 24-bit `.bmp`: red, then green.
    fn bmp() -> Vec<u8> {
        let mut file = b"BM".to_vec();
        file.extend((14u32 + 40 + 8).to_le_bytes());
        file.extend([0u8; 4]);
        file.extend(54u32.to_le_bytes());
        for value in [40u32, 2, 1] {
            file.extend(value.to_le_bytes());
        }
        file.extend(1u16.to_le_bytes());
        file.extend(24u16.to_le_bytes());
        file.extend([0u8; 24]);
        file.extend([0, 0, 0xFF, 0, 0xFF, 0, 0, 0]); // BGR BGR, padded to 8
        file
    }

    #[test]
    fn a_bitmap_file_loads_as_a_picture_with_its_handle_and_size() {
        let drive = crate::win32::crt::TestDir::drive("picture").kept();
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("wizard.bmp"), bmp()).unwrap();
        for ptr_size in [4, 8] {
            let (ctx, mut memory) = setup(ptr_size);
            let (path, iid, out) = (0x1000u64, 0x1200u64, 0x1300u64);
            memory.write_bytes(path as u32, &wide("C:\\wizard.bmp"));
            memory.write_bytes(iid as u32, &IID_IPICTURE);
            assert_eq!(call(&ctx, &mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), S_OK);
            let picture = memory.read_ptr(out as u32).unwrap();
            assert_ne!(picture, 0);
            // get_Handle: a bitmap GetObject and GetDIBits can read.
            let value = 0x1400;
            assert_eq!(call(&ctx, &mut memory, "Picture_get_Handle", &[picture, value]), S_OK);
            let handle = memory.read_u32(value as u32).unwrap();
            let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().expect("a bitmap");
            assert_eq!((surface.width, surface.height), (2, 1));
            assert_eq!((surface.get(0, 0), surface.get(1, 0)), (Some(0xFF0000), Some(0x00FF00)));
            if ptr_size == 4 {
                stretch_as_mozilla_does(&ctx, &mut memory, handle);
            }
            assert_eq!(call(&ctx, &mut memory, "Picture_get_Type", &[picture, value]), S_OK);
            assert_eq!(memory.read_bytes(value as u32, 2).unwrap(), [1, 0]);
            assert_eq!(call(&ctx, &mut memory, "Picture_get_Width", &[picture, value]), S_OK);
            assert_eq!(memory.read_u32(value as u32), Some(53)); // 2 pixels in HIMETRIC: MulDiv(2, 2540, 96)
            // The last Release frees the bitmap with the picture.
            assert_eq!(call(&ctx, &mut memory, "Picture_AddRef", &[picture]), 2);
            assert_eq!(call(&ctx, &mut memory, "Picture_Release", &[picture]), 1);
            assert_eq!(call(&ctx, &mut memory, "Picture_Release", &[picture]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none());
            // A file that is not there, or not a picture.
            memory.write_bytes(path as u32, &wide("C:\\none.bmp"));
            assert_eq!(call(&ctx, &mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), CTL_E_PATHFILEACCESSERROR);
            assert_eq!(memory.read_ptr(out as u32), Some(0));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    /// What Mozilla's `SetStretchedImageOLE` does with the picture's
    /// bitmap: its size from GetObject, its pixels from GetDIBits (the
    /// header first), stretched with StretchDIBits into a bitmap of the
    /// control's size.
    fn stretch_as_mozilla_does(ctx: &ApiContext, memory: &mut Sparse, picture: u32) {
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value;
        let (bitmap, info, bits) = (0x2000, 0x2100, 0x2200);
        assert_eq!(call(memory, "GetObjectA", &[picture, 24, bitmap]), 24);
        assert_eq!((memory.read_u32(bitmap + 4), memory.read_u32(bitmap + 8)), (Some(2), Some(1)));
        let dc = call(memory, "CreateCompatibleDC", &[0]);
        // A colour bitmap, as CreateCompatibleBitmap of the screen's DC makes.
        let control = gdi::insert_bitmap(ctx, Surface::new(4, 2, 24));
        let previous = call(memory, "SelectObject", &[dc, control]);
        memory.write_bytes(info, &[0u8; 44]);
        memory.write_u32(info, 40);
        call(memory, "GetDIBits", &[dc, picture, 0, 0, 0, info, 0]);
        assert_eq!((memory.read_u32(info + 4), memory.read_u32(info + 8)), (Some(2), Some(1)));
        assert_ne!(call(memory, "GetDIBits", &[dc, picture, 0, 1, bits, info, 0]), 0);
        assert_ne!(call(memory, "StretchDIBits", &[dc, 0, 0, 4, 2, 0, 0, 2, 1, bits, info, 0, 0x00CC_0020]), 0);
        call(memory, "SelectObject", &[dc, previous]);
        let shared = ctx.shared.borrow();
        let stretched = shared.gdi.bitmap_surface(control).unwrap();
        assert_eq!((stretched.get(0, 0), stretched.get(1, 1), stretched.get(3, 0)), (Some(0xFF0000), Some(0xFF0000), Some(0x00FF00)));
    }

    #[test]
    fn himetric_rounds_as_muldiv() {
        assert_eq!((himetric(1), himetric(2), himetric(16), himetric(32), himetric(96)), (26, 53, 423, 847, 2540));
        assert_eq!((mul_div(-5, 1, 2), mul_div(5, 1, -2), mul_div(1, 1, 0)), (-3, -3, -1));
    }

    #[test]
    fn every_method_has_an_argument_count() {
        for name in METHODS.iter().chain(DISP_METHODS) {
            assert!(arg_count(name).is_some(), "{name}");
        }
        assert_eq!((METHODS.len(), DISP_METHODS.len()), (17, 7));
        assert_eq!((arg_count("Picture_Render"), arg_count("PictureDisp_Invoke"), arg_count("OleCreatePictureIndirect")), (Some(11), Some(9), Some(4)));
        assert_eq!((ordinal_name(419), ordinal_name(424)), (Some("OleCreatePictureIndirect"), Some("OleLoadPicturePath")));
        assert_eq!((ordinal_name(418), ordinal_name(401)), (Some("OleLoadPicture"), Some("OleLoadPictureEx")));
        assert_eq!((arg_count("OleLoadPicture"), arg_count("OleLoadPictureEx")), (Some(5), Some(8)));
    }

    // ── OleLoadPicture (#625): Wine's olepicture tests' pictures ──

    /// Wine's 2 x 2 GIF (palette black, #3962FC, #FF1AE5, white).
    const GIF4: [u8; 42] = [
        0x47, 0x49, 0x46, 0x38, 0x37, 0x61, 0x02, 0x00, 0x02, 0x00, 0xa1, 0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x62, 0xfc, 0xff, 0x1a, 0xe5, 0xff, 0xff, 0xff, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x02,
        0x00, 0x02, 0x00, 0x00, 0x02, 0x03, 0x14, 0x16, 0x05, 0x00, 0x3b,
    ];

    /// Wine's placeable metafile: an empty metafile, its box 750 x 945
    /// at 1440 a inch.
    const APM: [u8; 60] = [
        0xd7, 0xcd, 0xc6, 0x9a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xee, 0x02, 0xb1, 0x03, 0xa0, 0x05, 0x00, 0x00, 0x00, 0x00, 0xee, 0x53, 0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x13, 0x00, 0x00,
        0x00, 0x01, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    /// Wine's plain metafile (MF_TEXTOUT_ON_PATH_BITS): Windows does not
    /// load one without the placeable header.
    const WMF: [u8; 50] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x19, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x32, 0x0a, 0x16, 0x00, 0x0b, 0x00, 0x04, 0x00, 0x00,
        0x00, 0x54, 0x65, 0x73, 0x74, 0x03, 0x00, 0x05, 0x00, 0x08, 0x00, 0x0c, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    /// The start of Wine's enhanced metafile (EMF_TEXTOUT_ON_PATH_BITS):
    /// its header, the frame (0, 0) - (-25, -23).
    fn emf() -> Vec<u8> {
        let mut file = vec![0u8; 108];
        file[0] = 1;
        file[4] = 0x6c;
        file[16..24].fill(0xFF);
        file[32..40].copy_from_slice(&[0xe7, 0xff, 0xff, 0xff, 0xe9, 0xff, 0xff, 0xff]);
        file[40..44].copy_from_slice(b" EMF");
        file[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        file[48..52].copy_from_slice(&0x6cu32.to_le_bytes());
        file[52] = 1;
        file
    }

    /// A placeable metafile of a 100 x 100 window (box 0, 0 - 100, 100 at
    /// 1440 a inch): a red square over its top-left quarter, no border.
    fn red_quarter() -> Vec<u8> {
        let records: [(u16, &[u16]); 7] = [
            (0x020B, &[0, 0]),
            (0x020C, &[100, 100]),
            (0x02FC, &[0, 0x00FF, 0, 0]),
            (0x012D, &[0]),
            (0x02FA, &[5, 0, 0, 0, 0]),
            (0x012D, &[1]),
            (0x041B, &[50, 50, 0, 0]),
        ];
        let mut body = Vec::new();
        for (function, params) in records.iter().chain([(0u16, &[][..])].iter()) {
            body.extend(((3 + params.len()) as u32).to_le_bytes());
            body.extend(function.to_le_bytes());
            for word in params.iter() {
                body.extend(word.to_le_bytes());
            }
        }
        let mut file = vec![0xd7, 0xcd, 0xc6, 0x9a, 0, 0];
        for word in [0u16, 0, 100, 100, 1440, 0, 0, 0] {
            file.extend(word.to_le_bytes());
        }
        for word in [1u16, 9, 0x300] {
            file.extend(word.to_le_bytes());
        }
        file.extend(((18 + body.len()) as u32 / 2).to_le_bytes());
        file.extend(2u16.to_le_bytes());
        file.extend(8u32.to_le_bytes());
        file.extend(0u16.to_le_bytes());
        file.extend(body);
        file
    }

    /// A 2 x 2 32-bit icon file: red, green / blue, white (top to bottom),
    /// all opaque.
    fn icon_file() -> Vec<u8> {
        let mut dib = Vec::new();
        for v in [40u32, 2, 4] {
            dib.extend(v.to_le_bytes());
        }
        dib.extend(1u16.to_le_bytes());
        dib.extend(32u16.to_le_bytes());
        dib.extend([0u8; 24]);
        // Bottom row first (BGRA): blue, white; then red, green.
        dib.extend([0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0xFF, 0, 0xFF]);
        dib.extend([0u8; 8]); // the AND mask: two rows of 4 bytes, all shown
        let mut file = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
        file.extend((dib.len() as u32).to_le_bytes());
        file.extend(22u32.to_le_bytes());
        file.extend(dib);
        file
    }

    /// OleLoadPicture of an OTW stream over `bytes` (from `at`): its
    /// HRESULT and the IPicture.
    fn load(ctx: &ApiContext, m: &mut Sparse, bytes: &[u8], at: u64, runmode: bool) -> (u64, u64) {
        let stream = crate::win32::storage::stream_on_bytes(ctx, m, bytes.to_vec());
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::storage::StorageState>().streams.get_mut(&stream).unwrap().pos = at;
        m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
        m.write_ptr(OUT as u32, 0xDEAD).unwrap();
        let hr = call(ctx, m, "OleLoadPicture", &[u64::from(stream), bytes.len() as u64, u64::from(runmode), IID, OUT]);
        (hr, m.read_ptr(OUT as u32).unwrap())
    }

    fn value(ctx: &ApiContext, m: &mut Sparse, picture: u64, method: &str) -> (u64, u32) {
        m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
        let hr = call(ctx, m, method, &[picture, VALUE]);
        (hr, if method == "Picture_get_Type" { u32::from(m.read_bytes(VALUE as u32, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))) } else { u32_at(m, VALUE) })
    }

    #[test]
    fn a_picture_loads_from_a_stream_with_or_without_vb6_headers() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // A BMP, as it is and after one to three "lt\0\0" + length
            // headers (a VB6 form's .frx): a bitmap, 2 x 1.
            for headers in 0..4 {
                let mut bytes = Vec::new();
                for _ in 0..headers {
                    bytes.extend(b"lt\0\0");
                    bytes.extend((bmp().len() as u32).to_le_bytes());
                }
                bytes.extend(bmp());
                let (hr, picture) = load(&ctx, &mut m, &bytes, 0, true);
                assert_eq!(hr, S_OK, "{headers} headers");
                assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
                assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Width"), (S_OK, 53));
                assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Height"), (S_OK, 26));
                assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Attributes"), (S_OK, 0));
                assert_eq!(value(&ctx, &mut m, picture, "Picture_get_KeepOriginalFormat"), (S_OK, 0), "fRunmode TRUE");
                let (_, handle) = value(&ctx, &mut m, picture, "Picture_get_Handle");
                let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().unwrap();
                assert_eq!((surface.get(0, 0), surface.get(1, 0)), (Some(0xFF0000), Some(0x00FF00)));
                assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
                assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none(), "the picture owns it");
            }
            // VB6's empty picture: "lt\0\0" and 0, here 42 bytes into the
            // stream: PICTYPE_NONE, no handle.
            let mut bytes = vec![0u8; 42];
            bytes.extend(b"lt\0\0\0\0\0\0");
            bytes.resize(200, 0);
            let (hr, none) = load(&ctx, &mut m, &bytes, 42, false);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, none, "Picture_get_Type"), (S_OK, PICTYPE_NONE as u32));
            assert_eq!(value(&ctx, &mut m, none, "Picture_get_Handle"), (S_OK, 0));
            assert_eq!(value(&ctx, &mut m, none, "Picture_get_KeepOriginalFormat"), (S_OK, 1), "fRunmode FALSE");
            call(&ctx, &mut m, "Picture_Release", &[none]);
            // A GIF: its first frame, as a bitmap.
            let (hr, gif) = load(&ctx, &mut m, &GIF4, 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, gif, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
            let (_, handle) = value(&ctx, &mut m, gif, "Picture_get_Handle");
            let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().unwrap();
            assert_eq!(surface.pixels, [0xFF1AE5, 0, 0xFFFFFF, 0x3962FC]);
            call(&ctx, &mut m, "Picture_Release", &[gif]);
            // Not pictures Windows loads: a plain metafile, a PNG, nothing.
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.resize(64, 0);
            for bytes in [&WMF[..], &png, b"BM"] {
                let (hr, picture) = load(&ctx, &mut m, bytes, 0, true);
                assert_eq!((hr, picture), (E_FAIL, 0), "{:x?}", &bytes[..2]);
            }
        }
    }

    #[test]
    fn metafiles_and_icons_load_from_a_stream_as_windows_measures_them() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // Wine's test_apm: a Windows metafile, MulDiv(750, 2540, 1440)
            // x MulDiv(945, 2540, 1440) HIMETRIC; no palette.
            let (hr, apm) = load(&ctx, &mut m, &APM, 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Type"), (S_OK, PICTYPE_METAFILE as u32));
            assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Width"), (S_OK, 1323));
            assert_eq!(value(&ctx, &mut m, apm, "Picture_get_Height"), (S_OK, 1667));
            assert_ne!(value(&ctx, &mut m, apm, "Picture_get_Handle").1, 0);
            assert_eq!(call(&ctx, &mut m, "Picture_get_hPal", &[apm, VALUE]), E_FAIL);
            call(&ctx, &mut m, "Picture_Release", &[apm]);
            // Wine's test_enhmetafile: its frame's size, negative as it is.
            let (hr, emf) = load(&ctx, &mut m, &emf(), 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Type"), (S_OK, PICTYPE_ENHMETAFILE as u32));
            assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Width"), (S_OK, -25i32 as u32));
            assert_eq!(value(&ctx, &mut m, emf, "Picture_get_Height"), (S_OK, -23i32 as u32));
            call(&ctx, &mut m, "Picture_Release", &[emf]);
            // An icon file: an icon of its image's size.
            let (hr, icon) = load(&ctx, &mut m, &icon_file(), 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Type"), (S_OK, PICTYPE_ICON as u32));
            assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Width"), (S_OK, 53));
            assert_eq!(value(&ctx, &mut m, icon, "Picture_get_Attributes"), (S_OK, PICTURE_TRANSPARENT));
            // Its image: the four colours, top to bottom, all shown (DrawIconEx,
            // which renders it, is comctl32's, outside this crate: the
            // guest test renders it).
            let (_, handle) = value(&ctx, &mut m, icon, "Picture_get_Handle");
            {
                let shared = ctx.shared.borrow();
                let image = &shared.gui.icons[&handle].large;
                assert_eq!((image.width, image.height), (2, 2));
                assert_eq!(image.pixels.iter().map(|p| p.map(|c| c & 0xFF_FFFF)).collect::<Vec<_>>(), [Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF)]);
            }
            call(&ctx, &mut m, "Picture_Release", &[icon]);
        }
    }

    #[test]
    fn a_windows_metafile_renders_its_window_onto_the_rectangle() {
        // IPicture::Render of a placeable metafile (Windows' and Wine's
        // way): the DC mapped MM_ANISOTROPIC from the source rectangle in
        // HIMETRIC to the destination, the metafile's own window records
        // taking over the window; the DC's mapping put back after.
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            let (hr, picture) = load(&ctx, &mut m, &red_quarter(), 0, true);
            assert_eq!(hr, S_OK);
            let (_, w) = value(&ctx, &mut m, picture, "Picture_get_Width");
            let (_, h) = value(&ctx, &mut m, picture, "Picture_get_Height");
            assert_eq!((w, h), (176, 176), "100 units at 1440 a inch");
            let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
            let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
            let target = gdi::insert_bitmap(&ctx, Surface::new(48, 48, 24));
            gdi_call(&mut m, "SelectObject", &[dc, target]);
            let (w, h) = (i64::from(w), i64::from(h));
            let args = |x: i64, y: i64, cx: i64, cy: i64| [picture, u64::from(dc), x as u64, y as u64, cx as u64, cy as u64, 0, h as u64, w as u64, (-h) as u64, 0];
            assert_eq!(call(&ctx, &mut m, "Picture_Render", &args(4, 4, 40, 40)), S_OK);
            {
                let shared = ctx.shared.borrow();
                let s = shared.gdi.bitmap_surface(target).unwrap();
                assert_eq!((s.get(5, 5), s.get(22, 22), s.get(3, 3), s.get(26, 26), s.get(40, 10)), (Some(0xFF0000), Some(0xFF0000), Some(0), Some(0), Some(0)));
            }
            assert_eq!(gdi_call(&mut m, "GetMapMode", &[dc]), 1, "MM_TEXT again");
            assert_eq!(ctx.shared.borrow().gdi.dcs[&dc].attrs.viewport_org, (0, 0));
            // Through IPictureDisp too.
            call(&ctx, &mut m, "Picture_Release", &[picture]);
        }
    }

    #[test]
    fn ipicturedisp_describes_itself_with_stdoles_picture() {
        // GetTypeInfo(0): stdole2's dispinterface Picture (IPictureDisp's
        // IID), its five properties and Render; another index:
        // DISP_E_BADINDEX.
        for ptr in [4u32, 8] {
            let (ctx, mut m) = setup(ptr);
            pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
            let (_, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
            assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 1, 0, OUT]), DISP_E_BADINDEX);
            assert_eq!(m.read_ptr(OUT as u32), Some(0));
            assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 0, 0x409, OUT]), S_OK);
            let info = m.read_ptr(OUT as u32).unwrap();
            assert_ne!(info, 0);
            let typeinfo = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::nt6::typeinfo::call(&ctx, m, name, args).unwrap();
            assert_eq!(typeinfo(&mut m, "TypeInfo_GetTypeAttr", &[info, VALUE]), S_OK);
            let attr = m.read_ptr(VALUE as u32).unwrap() as u32;
            assert_eq!(m.read_bytes(attr, 16).unwrap(), IID_IPICTUREDISP);
            let kind_at = if ptr == 8 { 44 } else { 40 };
            assert_eq!(m.read_u32(attr + kind_at), Some(4), "TKIND_DISPATCH");
            assert_eq!(m.read_bytes(attr + kind_at + 4, 4).unwrap(), [1, 0, 5, 0], "one function, five properties");
            // Names to DISPIDs, as a script host asks.
            m.write_bytes(0x5100, &wide("Height")).unwrap();
            m.write_ptr(0x5200, 0x5100).unwrap();
            assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
            assert_eq!(m.read_u32(0x5300), Some(5));
            m.write_bytes(0x5100, &wide("render")).unwrap();
            assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
            assert_eq!(m.read_u32(0x5300), Some(6));
            typeinfo(&mut m, "TypeInfo_ReleaseTypeAttr", &[info, u64::from(attr)]);
            typeinfo(&mut m, "TypeInfo_Release", &[info]);
            call(&ctx, &mut m, "PictureDisp_Release", &[disp]);
        }
    }
}
