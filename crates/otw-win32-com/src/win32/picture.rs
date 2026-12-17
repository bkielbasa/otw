//! OLE pictures: `IPicture` and `IPictureDisp` over a bitmap, an icon or
//! a metafile, made by `OleCreatePictureIndirect` from a handle a program
//! has, or by `OleLoadPicturePath` from a picture file (BMP, JPEG).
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
//! last Release only when made with `fOwn` (a loaded file's always).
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
    if cx == 0 || cy == 0 {
        return E_INVALIDARG;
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
        // (A Windows metafile: OTW does not play one.)
        PICTYPE_METAFILE => E_NOTIMPL,
        _ => E_UNEXPECTED,
    }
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
        // (Windows gives stdole's description; OTW has none of
        // IPictureDisp to give.)
        "GetTypeInfoCount" => out32(memory, a[1], 0),
        "GetTypeInfo" => {
            if a[3] != 0 {
                write_ptr(memory, a[3], 0);
            }
            DISP_E_BADINDEX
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
            assert_eq!(u32_at(&mut m, VALUE), 0);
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
            assert_eq!(render(&mut m, 0, 0, 0, 4, [0, h, w, -h]), E_INVALIDARG, "an empty rectangle");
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
    }
}
