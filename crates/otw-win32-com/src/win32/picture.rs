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
//! The picture keeps what it was loaded from (#648): `SaveAsFile` and
//! `IPersistStream::Save` (behind a "lt\0\0" + length header) write
//! those bytes back while KeepOriginalFormat is set and the picture has
//! not changed, else the picture as Windows writes one of its type (a
//! BMP, 16 and 32-bit bitmaps as 24-bit ones; an icon file; an EMF's
//! bits; a placeable metafile). `PictureChanged` marks it changed and
//! tells the IPropertyNotifySink sinks advised on its connection point
//! (DISPID_PICT_HANDLE), as `set_hPal` (DISPID_PICT_HPAL) and
//! `IPersistStream::Load` (DISPID_PICT_TYPE) do. A GIF with transparent
//! pixels gets a mask and a colour bitmap black where it is transparent
//! (Wine's hbmMask, hbmXor): `Render` draws through them, and the picture
//! says PICTURE_TRANSPARENT (#649). `OleLoadPictureEx` makes an icon of
//! the size asked for from the image nearest it, of the colours its
//! flags want (LP_MONOCHROME, LP_VGACOLOR, LP_COLOR).
//!
//! One guest block: the vtable pointers of IPicture, IPictureDisp (the
//! object's IDispatch: Handle, hPal, Type, Width, Height and Render by
//! their stdole DISPIDs), IPersistStream, IConnectionPointContainer and
//! the one IConnectionPoint (IPropertyNotifySink's), then the fields and
//! the advised sinks.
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
const IID_IPERSIST: [u8; 16] = ole_guid(0x10C);
const IID_IPERSISTSTREAM: [u8; 16] = ole_guid(0x109);
/// IConnectionPointContainer {B196B284-BAB4-101A-B69C-00AA00341D07}.
const IID_ICONNECTIONPOINTCONTAINER: [u8; 16] = [0x84, 0xB2, 0x96, 0xB1, 0xB4, 0xBA, 0x1A, 0x10, 0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07];
/// IConnectionPoint {B196B286-BAB4-101A-B69C-00AA00341D07}.
const IID_ICONNECTIONPOINT: [u8; 16] = [0x86, 0xB2, 0x96, 0xB1, 0xB4, 0xBA, 0x1A, 0x10, 0xB6, 0x9C, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07];
/// IPropertyNotifySink {9BFBBC02-EFF1-101A-84ED-00AA00341D07}.
const IID_IPROPERTYNOTIFYSINK: [u8; 16] = [0x02, 0xBC, 0xFB, 0x9B, 0xF1, 0xEF, 0x1A, 0x10, 0x84, 0xED, 0x00, 0xAA, 0x00, 0x34, 0x1D, 0x07];
/// CLSID_StdPicture {0BE35204-8F91-11CE-9DE3-00AA004BB851}.
const CLSID_STDPICTURE: [u8; 16] = [0x04, 0x52, 0xE3, 0x0B, 0x91, 0x8F, 0xCE, 0x11, 0x9D, 0xE3, 0x00, 0xAA, 0x00, 0x4B, 0xB8, 0x51];
const CONNECT_E_NOCONNECTION: u64 = 0x8004_0200;
const CONNECT_E_ADVISELIMIT: u64 = 0x8004_0201;
const CONNECT_E_CANNOTCONNECT: u64 = 0x8004_0202;
/// "lt\0\0": the header IPersistStream::Save writes (VB6's).
const LT: [u8; 4] = *b"lt\0\0";
/// OleLoadPictureEx's flags.
const LP_MONOCHROME: u32 = 1;
const LP_VGACOLOR: u32 = 2;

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

/// IPersistStream's methods, in vtable order.
pub const PERSIST_METHODS: &[&str] =
    &["PicturePersist_QueryInterface", "PicturePersist_AddRef", "PicturePersist_Release", "PicturePersist_GetClassID", "PicturePersist_IsDirty", "PicturePersist_Load", "PicturePersist_Save", "PicturePersist_GetSizeMax"];

/// IConnectionPointContainer's methods, in vtable order.
pub const CPC_METHODS: &[&str] = &["PictureCPC_QueryInterface", "PictureCPC_AddRef", "PictureCPC_Release", "PictureCPC_EnumConnectionPoints", "PictureCPC_FindConnectionPoint"];

/// IConnectionPoint's methods, in vtable order.
pub const CP_METHODS: &[&str] = &[
    "PictureCP_QueryInterface",
    "PictureCP_AddRef",
    "PictureCP_Release",
    "PictureCP_GetConnectionInterface",
    "PictureCP_GetConnectionPointContainer",
    "PictureCP_Advise",
    "PictureCP_Unadvise",
    "PictureCP_EnumConnections",
];

/// The interfaces' vtables, in the object's order.
const VTABLES: [&[&str]; 5] = [METHODS, DISP_METHODS, PERSIST_METHODS, CPC_METHODS, CP_METHODS];
/// Their slots in the object.
const PICTURE: u64 = 0;
const DISP: u64 = 1;
const PERSIST: u64 = 2;
const CPC: u64 = 3;
const CP: u64 = 4;

/// Arguments (with `this`) of a method, or of OLEAUT32's functions here.
pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "OleLoadPicturePath" => return Some(6),
        "OleCreatePictureIndirect" => return Some(4),
        "OleLoadPicture" => return Some(5),
        "OleLoadPictureEx" => return Some(8),
        _ => {}
    }
    for (prefix, methods) in [("PicturePersist_", PERSIST_METHODS), ("PictureCPC_", CPC_METHODS), ("PictureCP_", CP_METHODS)] {
        if let Some(method) = name.strip_prefix(prefix).filter(|_| methods.contains(&name)) {
            return Some(match method {
                "AddRef" | "Release" | "IsDirty" => 1,
                "QueryInterface" | "Save" | "Advise" | "FindConnectionPoint" => 3,
                _ => 2,
            });
        }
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
    /// Changed since it was loaded or saved (PictureChanged).
    Dirty,
    /// The bytes it was loaded from (or last saved as): a heap block and
    /// its size.
    Data,
    DataLen,
    /// A loaded GIF's transparency: the colour bitmap (black where
    /// transparent) and the mask (white there).
    Xor,
    Mask,
}

const FIELDS: u32 = 16;
/// The IPropertyNotifySink sinks one picture takes (cookies 1 to 8).
const SINKS: u32 = 8;

fn field(ptr: u32, object: u64, which: Field) -> u64 {
    object + VTABLES.len() as u64 * u64::from(ptr) + 4 * which as u64
}

/// Where sink `index`'s pointer is (8 bytes each).
fn sink_at(ptr: u32, object: u64, index: u32) -> u64 {
    object + VTABLES.len() as u64 * u64::from(ptr) + 4 * u64::from(FIELDS) + 8 * u64::from(index)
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

/// Whether `this` (the interface in slot `slot` of the object) is a
/// picture's: the object.
fn picture_of(memory: &mut dyn GuestMemory, this: u64, slot: u64) -> Option<u64> {
    if this == 0 {
        return None;
    }
    let object = this.checked_sub(slot * u64::from(memory.ptr_size()))?;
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
    let bytes = VTABLES.len() as u32 * ptr + 4 * FIELDS + 8 * SINKS;
    let object = alloc(ctx, bytes);
    if object == 0 {
        return 0;
    }
    let _ = memory.write_bytes(object, &vec![0; bytes as usize]);
    for (slot, methods) in VTABLES.iter().enumerate() {
        crate::win32::set_vtable(ctx, memory, object + slot as u32 * ptr, methods);
    }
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
    let path = crate::win32::crt::wide_path(&unicode::read_wstr(memory, a[0] as u32));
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
/// is, owning its handle; KeepOriginalFormat is `!fRunmode`. `want`:
/// OleLoadPictureEx's (xSize, ySize, flags).
fn load_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, runmode: bool, iid: u64, out: u64, want: Option<(i32, i32, u32)>) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    if stream == 0 {
        return E_POINTER;
    }
    let object = new_picture(ctx, memory, PICTYPE_UNINITIALIZED, 0, 0, (0, 0), (0, 0), true);
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    let hr = load_into(ctx, memory, object, stream, want);
    if hr != S_OK {
        release(ctx, memory, object);
        return hr;
    }
    set(memory, object, Field::KeepOriginal, u32::from(!runmode));
    let iid = iid_at(memory, iid);
    let result = query_interface(memory, object, &iid, out);
    release(ctx, memory, object);
    result
}

/// What `stream` holds, from where it is, made the picture's (as
/// IPersistStream::Load does it, and OleLoadPicture with it): the bytes
/// kept, the handle owned, the old one let go, sinks told the type
/// changed.
fn load_into(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, stream: u64, want: Option<(i32, i32, u32)>) -> u64 {
    let bytes = match read_picture_stream(ctx, memory, stream) {
        Ok(bytes) => bytes,
        Err(hr) => return hr,
    };
    let loaded = if bytes.is_empty() {
        // "lt\0\0" and a length of 0: VB6's empty picture.
        Ok(Loaded { kind: PICTYPE_NONE, handle: 0, pixels: (0, 0), size: (0, 0), xor: 0, mask: 0 })
    } else {
        decode_picture(ctx, memory, &bytes, want)
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(hr) => return hr,
    };
    free_contents(ctx, memory, object);
    for (which, value) in [
        (Field::Type, loaded.kind as u32),
        (Field::Handle, loaded.handle),
        (Field::Palette, 0),
        (Field::Width, loaded.pixels.0 as u32),
        (Field::Height, loaded.pixels.1 as u32),
        (Field::HimetricWidth, loaded.size.0 as u32),
        (Field::HimetricHeight, loaded.size.1 as u32),
        (Field::Own, 1),
        (Field::Dirty, 0),
        (Field::Xor, loaded.xor),
        (Field::Mask, loaded.mask),
    ] {
        set(memory, object, which, value);
    }
    set_data(ctx, memory, object, &bytes);
    notify(memory, object, DISPID_PICT_TYPE);
    S_OK
}

/// The bytes the picture keeps (loaded from, or last saved as).
fn data(memory: &mut dyn GuestMemory, object: u64) -> Option<Vec<u8>> {
    let (at, len) = (get(memory, object, Field::Data), get(memory, object, Field::DataLen));
    (at != 0).then(|| memory.read_bytes_at(u64::from(at), len as usize)).flatten()
}

fn set_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, bytes: &[u8]) {
    let old = get(memory, object, Field::Data);
    if old != 0 {
        ctx.shared.borrow_mut().heap.free(old);
    }
    let at = if bytes.is_empty() { 0 } else { alloc(ctx, bytes.len() as u32) };
    if at != 0 {
        let _ = memory.write_bytes_at(u64::from(at), bytes);
    }
    set(memory, object, Field::Data, at);
    set(memory, object, Field::DataLen, if at != 0 { bytes.len() as u32 } else { 0 });
}

/// IStream::Read of up to `len` bytes (method 3): its HRESULT and the
/// bytes read. OTW's own streams are read directly.
fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, len: usize) -> (u64, Vec<u8>) {
    if let Some(bytes) = crate::win32::storage::own_stream_read(ctx, memory, stream as u32, len) {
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

/// A loaded picture: its type, handle, size in pixels and in HIMETRIC,
/// and a transparent bitmap's colour bitmap and mask.
struct Loaded {
    kind: i32,
    handle: u32,
    pixels: (i32, i32),
    size: (i32, i32),
    xor: u32,
    mask: u32,
}

/// What a picture's bytes are, by their first two (as Windows tells
/// them). A PNG and a plain Windows metafile (without the placeable
/// header) are not loaded, as on Windows: E_FAIL.
fn decode_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], want: Option<(i32, i32, u32)>) -> Result<Loaded, u64> {
    let bitmap = |surface: Option<crate::win32::gfx::Surface>| -> Result<Loaded, u64> {
        let surface = surface.ok_or(E_FAIL)?;
        let (width, height) = (surface.width, surface.height);
        let handle = gdi::insert_bitmap(ctx, surface);
        Ok(Loaded { kind: PICTYPE_BITMAP, handle, pixels: (width, height), size: (himetric(width), himetric(height)), xor: 0, mask: 0 })
    };
    match u16::from_le_bytes([bytes[0], bytes.get(1).copied().unwrap_or(0)]) {
        0x4947 => {
            let (surface, transparent) = crate::win32::gif::first_frame(bytes).ok_or(E_FAIL)?;
            let masks = transparent.iter().any(|&t| t).then(|| transparency(&surface, &transparent));
            let mut loaded = bitmap(Some(surface))?;
            if let Some((xor, mask)) = masks {
                loaded.xor = gdi::insert_bitmap(ctx, xor);
                loaded.mask = gdi::insert_bitmap(ctx, mask);
            }
            Ok(loaded)
        }
        0xD8FF => bitmap(crate::win32::jpeg::decode(bytes)),
        0x4D42 => bitmap(gdi::surface_from_bmp_file(bytes)),
        0xCDD7 => {
            let (bounds, inch) = crate::win32::wmf::placeable(bytes).ok_or(E_FAIL)?;
            let handle = crate::win32::wmf::from_bits(ctx, &bytes[crate::win32::wmf::APM_HEADER..]).ok_or(E_FAIL)?;
            let inch = i32::from(inch);
            let size = (mul_div(i32::from(bounds[2]) - i32::from(bounds[0]), 2540, inch), mul_div(i32::from(bounds[3]) - i32::from(bounds[1]), 2540, inch));
            Ok(Loaded { kind: PICTYPE_METAFILE, handle, pixels: (0, 0), size, xor: 0, mask: 0 })
        }
        0x0000 => load_icon(ctx, memory, bytes, want),
        _ => {
            let handle = crate::win32::emfdc::from_bits(ctx, bytes).ok_or(E_FAIL)?;
            let (pixels, size) = measure(ctx, memory, PICTYPE_ENHMETAFILE, handle, (0, 0));
            Ok(Loaded { kind: PICTYPE_ENHMETAFILE, handle, pixels, size, xor: 0, mask: 0 })
        }
    }
}

/// A transparent picture's colour bitmap (black where it is transparent)
/// and monochrome mask (white there, black elsewhere), as Windows (and
/// Wine) makes them for Render to draw through.
fn transparency(surface: &crate::win32::gfx::Surface, transparent: &[bool]) -> (crate::win32::gfx::Surface, crate::win32::gfx::Surface) {
    let mut xor = surface.clone();
    let mut mask = crate::win32::gfx::Surface::new(surface.width, surface.height, 1);
    for y in 0..surface.height {
        for x in 0..surface.width {
            let clear = transparent.get((y * surface.width + x) as usize).copied().unwrap_or(false);
            if clear {
                xor.put(x, y, 0);
            }
            mask.put(x, y, if clear { 0xFF_FFFF } else { 0 });
        }
    }
    (xor, mask)
}

/// An icon file's entries: (width, height, colour bits, image bytes'
/// length and offset), 0 in the directory being 256.
fn icon_entries(bytes: &[u8]) -> Vec<(i32, i32, u16, usize, usize)> {
    let word = |at: usize| bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let dword = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let count = usize::from(word(4));
    if count == 0 || 6 + 16 * count > bytes.len() {
        return Vec::new();
    }
    (0..count)
        .map(|i| {
            let at = 6 + 16 * i;
            let size = |b: u8| if b == 0 { 256 } else { i32::from(b) };
            let (length, offset) = (dword(at + 8), dword(at + 12));
            // The bits: the image's own header's (a PNG's: 32), else the
            // directory's, else from its colour count.
            let bits = match bytes.get(offset..offset + 16) {
                Some(head) if head.starts_with(b"\x89PNG") => 32,
                Some(head) if u32::from_le_bytes([head[0], head[1], head[2], head[3]]) == 40 => u16::from_le_bytes([head[14], head[15]]),
                _ if word(at + 6) != 0 => word(at + 6),
                _ => match bytes[at + 2] {
                    2 => 1,
                    0 => 8,
                    n if n <= 16 => 4,
                    _ => 8,
                },
            };
            (size(bytes[at]), size(bytes[at + 1]), bits, length, offset)
        })
        .collect()
}

/// An icon or cursor file's picture, made with CreateIconFromResourceEx
/// (a cursor's hotspot in front of its image). OleLoadPicture: its
/// 32-pixel-wide image if it has one, else its first, at its own size.
/// OleLoadPictureEx (`want`: xSize, ySize, flags): the image nearest the
/// size asked for (0: 32), of the most colours the flags take (two for
/// LP_MONOCHROME, 16 for LP_VGACOLOR, any for LP_COLOR and LP_DEFAULT),
/// made that size and its colours reduced to those.
fn load_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], want: Option<(i32, i32, u32)>) -> Result<Loaded, u64> {
    let kind = bytes.get(2..4).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let entries = icon_entries(bytes);
    if entries.is_empty() {
        return Err(E_FAIL);
    }
    let entry = match want {
        None => (0..entries.len()).find(|&i| entries[i].0 == 32).unwrap_or(0),
        Some((cx, cy, flags)) => {
            let (cx, cy) = (if cx <= 0 { 32 } else { cx }, if cy <= 0 { 32 } else { cy });
            let most = if flags & LP_MONOCHROME != 0 { 1 } else if flags & LP_VGACOLOR != 0 { 4 } else { 32 };
            // Nearest in size; then the most colours up to `most`, else
            // the fewest above it.
            (0..entries.len())
                .min_by_key(|&i| {
                    let (w, h, bits, ..) = entries[i];
                    let colours = if bits <= most { i32::from(most - bits) } else { 100 + i32::from(bits) };
                    ((w - cx).abs() + (h - cy).abs(), colours)
                })
                .unwrap_or(0)
        }
    };
    let (width, height, _, length, offset) = entries[entry];
    let image = bytes.get(offset..offset.saturating_add(length)).ok_or(E_FAIL)?;
    let mut resource = Vec::with_capacity(length + 4);
    if kind == 2 {
        let at = 6 + 16 * entry;
        resource.extend_from_slice(&bytes[at + 4..at + 8]);
    }
    resource.extend_from_slice(image);
    let block = alloc(ctx, resource.len() as u32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let _ = memory.write_bytes_at(u64::from(block), &resource);
    let (cx, cy) = match want {
        Some((cx, cy, _)) => (if cx <= 0 { 32 } else { cx }, if cy <= 0 { 32 } else { cy }),
        None => (width, height),
    };
    let icon = api(ctx, memory, "USER32.dll", "CreateIconFromResourceEx", &[block, resource.len() as u32, u32::from(kind != 2), 0x0003_0000, cx as u32, cy as u32, 0]).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(block);
    if icon == 0 {
        return Err(E_FAIL);
    }
    if let Some((_, _, flags)) = want {
        reduce_colours(ctx, icon, flags);
    }
    Ok(Loaded { kind: PICTYPE_ICON, handle: icon, pixels: (cx, cy), size: (himetric(cx), himetric(cy)), xor: 0, mask: 0 })
}

/// The 16 colours of the VGA palette (the system palette's static ones).
const VGA: [u32; 16] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// The colour of `palette` nearest `rgb` (0xRRGGBB, by the distance of
/// their channels).
fn nearest(palette: &[u32], rgb: u32) -> u32 {
    let channels = |c: u32| [(c >> 16) as i32 & 0xFF, (c >> 8) as i32 & 0xFF, c as i32 & 0xFF];
    let want = channels(rgb);
    *palette.iter().min_by_key(|&&c| channels(c).iter().zip(want).map(|(a, b)| (a - b) * (a - b)).sum::<i32>()).unwrap_or(&rgb)
}

/// An icon's colours made black and white (LP_MONOCHROME) or the VGA
/// palette's (LP_VGACOLOR).
fn reduce_colours(ctx: &ApiContext, icon: u32, flags: u32) {
    let palette: &[u32] = if flags & LP_MONOCHROME != 0 {
        &[0, 0xFF_FFFF]
    } else if flags & LP_VGACOLOR != 0 {
        &VGA
    } else {
        return;
    };
    let mut shared = ctx.shared.borrow_mut();
    if let Some(icon) = shared.gui.icons.get_mut(&icon) {
        for image in [&mut icon.large, &mut icon.small] {
            for pixel in image.pixels.iter_mut().flatten() {
                *pixel = nearest(palette, *pixel);
            }
        }
    }
}

fn add_ref(memory: &mut dyn GuestMemory, object: u64) -> u32 {
    let refs = get(memory, object, Field::Refs) + 1;
    set(memory, object, Field::Refs, refs);
    refs
}

/// One reference less; the last frees the picture, its handle when it
/// owns it, and lets its sinks go.
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u32 {
    let refs = get(memory, object, Field::Refs).saturating_sub(1);
    set(memory, object, Field::Refs, refs);
    if refs == 0 {
        free_contents(ctx, memory, object);
        set_data(ctx, memory, object, &[]);
        let ptr = memory.ptr_size();
        for index in 0..SINKS {
            let sink = read_u64(memory, sink_at(ptr, object, index));
            if sink != 0 {
                let _ = memory.write_bytes_at(sink_at(ptr, object, index), &[0; 8]);
                call_method(memory, sink, 2, &[]);
            }
        }
        set(memory, object, Field::Mark, 0);
        ctx.shared.borrow_mut().heap.free(object as u32);
    }
    refs
}

fn read_u64(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    memory.read_bytes_at(at, 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
}

/// The picture's handle deleted when it owns it, and a transparent
/// bitmap's two.
fn free_contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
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
    for which in [Field::Xor, Field::Mask] {
        let bitmap = get(memory, object, which);
        if bitmap != 0 {
            ctx.shared.borrow_mut().gdi.objects.remove(&bitmap);
            set(memory, object, which, 0);
        }
    }
    set(memory, object, Field::Handle, 0);
}

/// QueryInterface of any of the object's interfaces: IUnknown and
/// IPicture are the first, IDispatch and IPictureDisp the second,
/// IPersist and IPersistStream the third, IConnectionPointContainer the
/// fourth (as Wine's olepicture.c answers).
fn query_interface(memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16], out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let slot = if *iid == IID_IUNKNOWN || *iid == IID_IPICTURE {
        PICTURE
    } else if *iid == IID_IDISPATCH || *iid == IID_IPICTUREDISP {
        DISP
    } else if *iid == IID_IPERSIST || *iid == IID_IPERSISTSTREAM {
        PERSIST
    } else if *iid == IID_ICONNECTIONPOINTCONTAINER {
        CPC
    } else {
        write_ptr(memory, out, 0);
        return E_NOINTERFACE;
    };
    interface_out(memory, object, slot, out)
}

/// The interface in `slot`, counted, written to `out`.
fn interface_out(memory: &mut dyn GuestMemory, object: u64, slot: u64, out: u64) -> u64 {
    add_ref(memory, object);
    let ptr = u64::from(memory.ptr_size());
    write_ptr(memory, out, object + slot * ptr);
    S_OK
}

/// IPropertyNotifySink::OnChanged(`dispid`) (its method 3) of every sink
/// advised.
fn notify(memory: &mut dyn GuestMemory, object: u64, dispid: i32) {
    let ptr = memory.ptr_size();
    for index in 0..SINKS {
        let sink = read_u64(memory, sink_at(ptr, object, index));
        if sink != 0 {
            call_method(memory, sink, 3, &[u64::from(dispid as u32)]);
        }
    }
}

/// IConnectionPointContainer's and IConnectionPoint's methods (this,
/// ...): the one connection point, IPropertyNotifySink's.
fn connection_method(memory: &mut dyn GuestMemory, ctx: &ApiContext, object: u64, method: &str, a: &[u64], point: bool) -> u64 {
    match method {
        "QueryInterface" if point => {
            let iid = iid_at(memory, a[1]);
            if a[2] == 0 {
                return E_POINTER;
            }
            if iid == IID_IUNKNOWN || iid == IID_ICONNECTIONPOINT {
                return interface_out(memory, object, CP, a[2]);
            }
            write_ptr(memory, a[2], 0);
            E_NOINTERFACE
        }
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        // (this, riid, &point)
        "FindConnectionPoint" => {
            if a[2] == 0 {
                return E_POINTER;
            }
            write_ptr(memory, a[2], 0);
            if iid_at(memory, a[1]) != IID_IPROPERTYNOTIFYSINK {
                return CONNECT_E_NOCONNECTION;
            }
            interface_out(memory, object, CP, a[2])
        }
        "GetConnectionInterface" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[1], &IID_IPROPERTYNOTIFYSINK);
            S_OK
        }
        "GetConnectionPointContainer" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            interface_out(memory, object, CPC, a[1])
        }
        // (this, sink, &cookie): the sink's IPropertyNotifySink kept.
        "Advise" => {
            if a[1] == 0 || a[2] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[2], &0u32.to_le_bytes());
            let ptr = memory.ptr_size();
            let Some(index) = (0..SINKS).find(|&i| read_u64(memory, sink_at(ptr, object, i)) == 0) else { return CONNECT_E_ADVISELIMIT };
            let scratch = alloc(ctx, 32);
            if scratch == 0 {
                return E_OUTOFMEMORY;
            }
            let (iid, out) = (u64::from(scratch), u64::from(scratch) + 16);
            let _ = memory.write_bytes_at(iid, &IID_IPROPERTYNOTIFYSINK);
            write_ptr(memory, out, 0);
            let hr = call_method(memory, a[1], 0, &[iid, out]);
            let sink = read_ptr(memory, out);
            ctx.shared.borrow_mut().heap.free(scratch);
            if hr != Some(S_OK) || sink == 0 {
                return CONNECT_E_CANNOTCONNECT;
            }
            let _ = memory.write_bytes_at(sink_at(ptr, object, index), &sink.to_le_bytes());
            let _ = memory.write_bytes_at(a[2], &(index + 1).to_le_bytes());
            S_OK
        }
        // (this, cookie)
        "Unadvise" => {
            let cookie = a[1] as u32;
            let ptr = memory.ptr_size();
            let sink = if (1..=SINKS).contains(&cookie) { read_u64(memory, sink_at(ptr, object, cookie - 1)) } else { 0 };
            if sink == 0 {
                return CONNECT_E_NOCONNECTION;
            }
            let _ = memory.write_bytes_at(sink_at(ptr, object, cookie - 1), &[0; 8]);
            call_method(memory, sink, 2, &[]);
            S_OK
        }
        // EnumConnectionPoints, EnumConnections (Wine's too).
        _ => E_NOTIMPL,
    }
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
            let (xor, mask) = (get(memory, object, Field::Xor), get(memory, object, Field::Mask));
            let blit = |memory: &mut dyn GuestMemory, bitmap: u32, rop: u32| {
                api(ctx, memory, "GDI32.dll", "SelectObject", &[source, bitmap]);
                api(ctx, memory, "GDI32.dll", "StretchBlt", &[dc, x as u32, y as u32, cx as u32, cy as u32, source, sx as u32, sy as u32, sw as u32, sh as u32, rop]).unwrap_or(0)
            };
            let previous = api(ctx, memory, "GDI32.dll", "GetCurrentObject", &[source, 7]).unwrap_or(0);
            let drawn = if mask != 0 {
                // A transparent one (Wine's render_masked_bitmap): the mask
                // ANDed (its white the DC's background colour, white), then
                // the colours ORed.
                api(ctx, memory, "GDI32.dll", "SetBkColor", &[dc, 0xFF_FFFF]);
                api(ctx, memory, "GDI32.dll", "SetTextColor", &[dc, 0]);
                blit(memory, mask, 0x0088_00C6) & blit(memory, xor, 0x00EE_0086)
            } else {
                blit(memory, handle, 0x00CC_0020)
            };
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
        "OleLoadPicture" => return Some(load_picture(ctx, memory, a[0], a[2] as u32 != 0, a[3], a[4], None)),
        "OleLoadPictureEx" => {
            let want = (a[4] as u32 as i32, a[5] as u32 as i32, a[6] as u32);
            return Some(load_picture(ctx, memory, a[0], a[2] as u32 != 0, a[3], a[7], Some(want)));
        }
        _ => {}
    }
    if let Some(method) = name.strip_prefix("PictureDisp_") {
        let Some(object) = picture_of(memory, a[0], DISP) else { return Some(E_UNEXPECTED) };
        return Some(disp_method(ctx, memory, object, method, &a));
    }
    if let Some(method) = name.strip_prefix("PicturePersist_") {
        let Some(object) = picture_of(memory, a[0], PERSIST) else { return Some(E_UNEXPECTED) };
        return Some(persist_method(ctx, memory, object, method, &a));
    }
    for (prefix, slot) in [("PictureCPC_", CPC), ("PictureCP_", CP)] {
        if let Some(method) = name.strip_prefix(prefix) {
            let Some(object) = picture_of(memory, a[0], slot) else { return Some(E_UNEXPECTED) };
            return Some(connection_method(memory, ctx, object, method, &a, slot == CP));
        }
    }
    let method = name.strip_prefix("Picture_")?;
    let Some(object) = picture_of(memory, a[0], PICTURE) else { return Some(E_UNEXPECTED) };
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
            notify(memory, object, DISPID_PICT_HPAL);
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
        // The handle's picture changed: the kept bytes no longer it.
        "PictureChanged" => {
            notify(memory, object, DISPID_PICT_HANDLE);
            set(memory, object, Field::Dirty, 1);
            S_OK
        }
        // (this, stream, fSaveMemCopy, &size)
        "SaveAsFile" => save_as_file(ctx, memory, object, a[1], a[2] as u32 != 0, a[3]),
        "get_Attributes" => {
            let attributes = match kind {
                PICTYPE_BITMAP if get(memory, object, Field::Mask) != 0 => PICTURE_TRANSPARENT,
                PICTYPE_ICON => PICTURE_TRANSPARENT,
                PICTYPE_METAFILE | PICTYPE_ENHMETAFILE => PICTURE_SCALABLE | PICTURE_TRANSPARENT,
                _ => 0,
            };
            out32(memory, a[1], attributes)
        }
        // SelectPicture.
        _ => E_NOTIMPL,
    })
}

/// IStream::Write of `bytes` (method 4): its HRESULT and the count
/// written. OTW's own streams are written directly.
fn stream_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> (u64, u32) {
    if let Some(written) = crate::win32::storage::own_stream_write(ctx, memory, stream as u32, bytes) {
        return (if written == bytes.len() { S_OK } else { 0x8003_0070 }, written as u32);
    }
    let buffer = alloc(ctx, bytes.len() as u32 + 8);
    if buffer == 0 {
        return (E_OUTOFMEMORY, 0);
    }
    let count_at = u64::from(buffer) + bytes.len() as u64;
    let _ = memory.write_bytes_at(u64::from(buffer), bytes);
    let _ = memory.write_bytes_at(count_at, &[0; 4]);
    let hr = call_method(memory, stream, 4, &[u64::from(buffer), bytes.len() as u64, count_at]).unwrap_or(E_FAIL);
    let written = read_u32(memory, count_at);
    ctx.shared.borrow_mut().heap.free(buffer);
    (hr, written)
}

/// The bytes the picture is saved as: those it was loaded from while
/// KeepOriginalFormat is set and it has not changed, else the picture
/// written as Windows writes its type. None for an empty picture.
fn picture_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Result<Option<Vec<u8>>, u64> {
    let kind = get(memory, object, Field::Type) as i32;
    if matches!(kind, PICTYPE_NONE | PICTYPE_UNINITIALIZED) {
        return Ok(None);
    }
    if get(memory, object, Field::KeepOriginal) != 0 && get(memory, object, Field::Dirty) == 0 {
        if let Some(bytes) = data(memory, object) {
            return Ok(Some(bytes));
        }
    }
    let handle = get(memory, object, Field::Handle);
    let bytes = match kind {
        PICTYPE_BITMAP => serialize_bmp(ctx, memory, handle)?,
        PICTYPE_ICON => serialize_icon(ctx, memory, handle)?,
        PICTYPE_ENHMETAFILE => {
            let size = api(ctx, memory, "GDI32.dll", "GetEnhMetaFileBits", &[handle, 0, 0]).unwrap_or(0);
            guest_bytes(ctx, memory, size, |memory, at| api(ctx, memory, "GDI32.dll", "GetEnhMetaFileBits", &[handle, size, at]).unwrap_or(0))?
        }
        PICTYPE_METAFILE => {
            // A placeable metafile: its box the picture's size at 1440 a
            // inch.
            let size = api(ctx, memory, "GDI32.dll", "GetMetaFileBitsEx", &[handle, 0, 0]).unwrap_or(0);
            let bits = guest_bytes(ctx, memory, size, |memory, at| api(ctx, memory, "GDI32.dll", "GetMetaFileBitsEx", &[handle, size, at]).unwrap_or(0))?;
            let twips = |himetric: u32| mul_div(himetric as i32, 1440, 2540).clamp(0, 0x7FFF) as i16;
            let bounds = [0, 0, twips(get(memory, object, Field::HimetricWidth)), twips(get(memory, object, Field::HimetricHeight))];
            let mut file = crate::win32::wmf::placeable_header(bounds, 1440);
            file.extend(bits);
            file
        }
        _ => return Err(E_NOTIMPL),
    };
    Ok(Some(bytes))
}

/// `size` bytes a GDI call writes at a guest address (`fill`: the count
/// it wrote): E_FAIL when there are none.
fn guest_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32) -> u32) -> Result<Vec<u8>, u64> {
    if size == 0 {
        return Err(E_FAIL);
    }
    let at = alloc(ctx, size);
    if at == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let got = fill(memory, at);
    let bytes = memory.read_bytes_at(u64::from(at), size as usize);
    ctx.shared.borrow_mut().heap.free(at);
    match bytes {
        Some(bytes) if got == size => Ok(bytes),
        _ => Err(E_FAIL),
    }
}

/// A bitmap as a .bmp file, as Windows (and Wine's serializeBMP) writes
/// it: a BITMAPINFOHEADER, the colour table and the rows GetDIBits gives
/// in the bitmap's own depth, a 16 or 32-bit bitmap as a 24-bit one.
fn serialize_bmp(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u32) -> Result<Vec<u8>, u64> {
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let block = alloc(ctx, 40 + 1024 + 32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let (info, bm) = (block, block + 40 + 1024);
    let _ = memory.write_bytes_at(u64::from(block), &[0; 40 + 1024 + 32]);
    let size = if memory.ptr_size() == 8 { 32 } else { 24 };
    let result = (|| {
        if gdi(memory, "GetObjectW", &[bitmap, size, bm]) == 0 {
            return Err(E_INVALIDARG);
        }
        let (width, height) = (read_u32(memory, u64::from(bm) + 4), read_u32(memory, u64::from(bm) + 8) as i32);
        let bits = memory.read_bytes_at(u64::from(bm) + 18, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let bits = match bits {
            1 | 4 | 8 | 24 => bits,
            _ => 24,
        };
        let entries = if bits <= 8 { 1usize << bits } else { 0 };
        let stride = (width * u32::from(bits)).div_ceil(32) * 4;
        let image = stride * height.unsigned_abs();
        let mut header = Vec::with_capacity(40);
        for v in [40, width, height as u32] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&bits.to_le_bytes());
        for v in [0, image, 0, 0, 0, 0] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        let _ = memory.write_bytes_at(u64::from(info), &header);
        let rows = guest_bytes(ctx, memory, image, |memory, at| if gdi(memory, "GetDIBits", &[0, bitmap, 0, height.unsigned_abs(), at, info, 0]) != 0 { image } else { 0 })?;
        let table = memory.read_bytes_at(u64::from(info) + 40, 4 * entries).unwrap_or_default();
        let offset = 14 + 40 + table.len() as u32;
        let mut file = Vec::with_capacity(offset as usize + rows.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(offset + rows.len() as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&offset.to_le_bytes());
        file.extend_from_slice(&header);
        file.extend_from_slice(&table);
        file.extend_from_slice(&rows);
        Ok(file)
    })();
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// One of OTW's icons as a .ico file of its image: 32 bits a pixel, a
/// transparent pixel black in the colours and set in the mask.
fn icon_image_file(image: &crate::win32::icon::IconImage) -> Vec<u8> {
    let (width, height) = (image.width as u32, image.height as u32);
    let mask_line = width.div_ceil(32) * 4;
    let (colours, mask) = (width * height * 4, mask_line * height);
    let mut file = vec![0, 0, 1, 0, 1, 0, width as u8, height as u8, 0, 0];
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    file.extend_from_slice(&(40 + colours + mask).to_le_bytes());
    file.extend_from_slice(&22u32.to_le_bytes());
    for v in [40, width, 2 * height] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    for v in [0, colours + mask, 0, 0, 0, 0] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    let pixel = |x: u32, y: u32| image.pixels.get((y * width + x) as usize).copied().flatten();
    for y in (0..height).rev() {
        for x in 0..width {
            let rgb = pixel(x, y);
            let c = rgb.unwrap_or(0);
            file.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8, if rgb.is_some() { 0xFF } else { 0 }]);
        }
    }
    for y in (0..height).rev() {
        let mut line = vec![0u8; mask_line as usize];
        for x in 0..width {
            if pixel(x, y).is_none() {
                line[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        file.extend_from_slice(&line);
    }
    file
}

/// An icon as a .ico file of one image: OTW's own icons from their
/// image, others as Wine's serializeIcon writes
/// it: the directory, the colour bitmap's header (its height doubled),
/// colour table, rows, then the mask's rows.
fn serialize_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, icon: u32) -> Result<Vec<u8>, u64> {
    if let Some(image) = ctx.shared.borrow().gui.icons.get(&icon).map(|i| i.large.clone()) {
        return Ok(icon_image_file(&image));
    }
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let ptr = memory.ptr_size();
    let block = alloc(ctx, 40 + 1024 + 32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let (info, icon_info) = (block, block + 40 + 1024);
    let _ = memory.write_bytes_at(u64::from(block), &[0; 40 + 1024 + 32]);
    let result = (|| {
        if api(ctx, memory, "USER32.dll", "GetIconInfo", &[icon, icon_info]).unwrap_or(0) == 0 {
            return Err(E_FAIL);
        }
        let mask_at = u64::from(icon_info) + if ptr == 8 { 16 } else { 12 };
        let (mask, colour) = (read_ptr(memory, mask_at) as u32, read_ptr(memory, mask_at + u64::from(ptr)) as u32);
        let file = (|| {
            if colour == 0 {
                return Err(E_FAIL);
            }
            let _ = memory.write_bytes_at(u64::from(info), &40u32.to_le_bytes());
            if gdi(memory, "GetDIBits", &[0, colour, 0, 0, 0, info, 0]) == 0 {
                return Err(E_FAIL);
            }
            let mut header = memory.read_bytes_at(u64::from(info), 40).unwrap_or_default();
            let field = |h: &[u8], at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
            let (width, height) = (field(&header, 4), (field(&header, 8) as i32).unsigned_abs());
            let bits = u16::from_le_bytes([header[14], header[15]]);
            let compression = field(&header, 16);
            let entries = match bits {
                16 | 32 if compression == 3 => 3,
                24 | 16 | 32 => (field(&header, 32) as usize).min(256),
                b if b <= 8 => 1usize << b,
                _ => 0,
            };
            let stride = (width * u32::from(bits)).div_ceil(32) * 4;
            let image = match field(&header, 20) {
                0 => stride * height,
                n => n,
            };
            let mask_line = width.div_ceil(32) * 4;
            let rows = guest_bytes(ctx, memory, image, |memory, at| if gdi(memory, "GetDIBits", &[0, colour, 0, height, at, info, 0]) != 0 { image } else { 0 })?;
            let table = memory.read_bytes_at(u64::from(info) + 40, 4 * entries).unwrap_or_default();
            // The mask, one bit a pixel.
            let _ = memory.write_bytes_at(u64::from(info), &[0; 40 + 1024]);
            let _ = memory.write_bytes_at(u64::from(info), &40u32.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 4, &width.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 8, &height.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 12, &[1, 0, 1, 0]);
            let _ = memory.write_bytes_at(u64::from(info) + 16, &[0; 24]);
            let size = mask_line * height;
            let mask_rows = guest_bytes(ctx, memory, size, |memory, at| if gdi(memory, "GetDIBits", &[0, mask, 0, height, at, info, 0]) != 0 { size } else { 0 }).unwrap_or_else(|_| vec![0; size as usize]);
            // The header as the icon's image has it.
            header[20..24].copy_from_slice(&(image + size).to_le_bytes());
            header[8..12].copy_from_slice(&(2 * height).to_le_bytes());
            let dib = 40 + table.len() + rows.len() + mask_rows.len();
            let mut file = Vec::with_capacity(22 + dib);
            file.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
            file.push(width as u8);
            file.push(height as u8);
            file.push(if bits < 8 { 1u8 << bits } else { 0 });
            file.push(0);
            file.extend_from_slice(&1u16.to_le_bytes());
            file.extend_from_slice(&bits.to_le_bytes());
            file.extend_from_slice(&(dib as u32).to_le_bytes());
            file.extend_from_slice(&22u32.to_le_bytes());
            file.extend_from_slice(&header);
            file.extend_from_slice(&table);
            file.extend_from_slice(&rows);
            file.extend_from_slice(&mask_rows);
            Ok(file)
        })();
        for bitmap in [mask, colour] {
            if bitmap != 0 {
                gdi(memory, "DeleteObject", &[bitmap]);
            }
        }
        file
    })();
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// `IPicture::SaveAsFile(stream, fSaveMemCopy, &size)`: the picture's
/// bytes written as they are (no header), as Windows does: nothing for
/// an empty picture; without fSaveMemCopy, only the bytes it was loaded
/// from (E_FAIL for a picture made from a handle, as Wine's tests find
/// on Windows).
fn save_as_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, stream: u64, mem_copy: bool, size: u64) -> u64 {
    let kind = get(memory, object, Field::Type) as i32;
    if matches!(kind, PICTYPE_NONE | PICTYPE_UNINITIALIZED) {
        return S_OK;
    }
    if stream == 0 {
        return E_POINTER;
    }
    let bytes = if mem_copy {
        match picture_bytes(ctx, memory, object) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return S_OK,
            Err(hr) => return hr,
        }
    } else {
        match data(memory, object).filter(|_| get(memory, object, Field::Dirty) == 0) {
            Some(bytes) => bytes,
            None => return E_FAIL,
        }
    };
    let (hr, written) = stream_write(ctx, memory, stream, &bytes);
    if hr == S_OK && size != 0 {
        let _ = memory.write_bytes_at(size, &written.to_le_bytes());
    }
    hr
}

/// IPersistStream's methods.
fn persist_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, method: &str, a: &[u64]) -> u64 {
    match method {
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        "GetClassID" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[1], &CLSID_STDPICTURE);
            S_OK
        }
        "IsDirty" => {
            if get(memory, object, Field::Dirty) != 0 {
                S_OK
            } else {
                S_FALSE
            }
        }
        // (this, stream)
        "Load" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            load_into(ctx, memory, object, a[1], None)
        }
        // (this, stream, fClearDirty): "lt\0\0", the length, the bytes.
        "Save" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let bytes = match picture_bytes(ctx, memory, object) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(hr) => return hr,
            };
            let mut out = LT.to_vec();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&bytes);
            let (hr, _) = stream_write(ctx, memory, a[1], &out);
            if hr == S_OK && a[2] as u32 != 0 {
                set(memory, object, Field::Dirty, 0);
            }
            hr
        }
        // (this, &size): the bytes Save writes.
        "GetSizeMax" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            let size = match picture_bytes(ctx, memory, object) {
                Ok(bytes) => bytes.map_or(0, |b| b.len()),
                Err(hr) => return hr,
            };
            let _ = memory.write_bytes_at(a[1], &(size as u64 + 8).to_le_bytes());
            S_OK
        }
        _ => E_NOTIMPL,
    }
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
            // which renders it, is comctl32's, outside this crate:
            // an_icon_picture_renders_through_draw_icon_ex in the otw-vm
            // crate's src/leaves/tests.rs renders it).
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

    /// What OLEPIC.EXE printed of IPictureDisp's type (#625, #893):
    /// "Picture, kind 4, 1 functions, 5 properties, Width 4,
    /// IID_IPictureDisp yes" (the kind, counts and IID are
    /// ipicturedisp_describes_itself_with_stdoles_picture's).
    #[test]
    fn stdoles_picture_is_named_picture_and_its_width_is_dispid_4() {
        for ptr in [4u32, 8] {
            let (ctx, mut m) = setup(ptr);
            pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
            let (_, disp) = create(&ctx, &mut m, DESC, IID_IPICTUREDISP, true);
            m.write_u32(VALUE as u32, 7).unwrap();
            assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfoCount", &[disp, VALUE]), S_OK);
            assert_eq!(u32_at(&mut m, VALUE), 1);
            assert_eq!(call(&ctx, &mut m, "PictureDisp_GetTypeInfo", &[disp, 0, 0x400, OUT]), S_OK);
            let info = m.read_ptr(OUT as u32).unwrap();
            let typeinfo = |m: &mut Sparse, name: &str, args: &[u64]| crate::win32::nt6::typeinfo::call(&ctx, m, name, args).unwrap();
            // MEMBERID_NIL: the type's own name.
            assert_eq!(typeinfo(&mut m, "TypeInfo_GetDocumentation", &[info, u64::from(u32::MAX), 0x5400, 0, 0, 0]), S_OK);
            let name = m.read_ptr(0x5400).unwrap() as u32;
            assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, name), "Picture");
            m.write_bytes(0x5100, &wide("Width")).unwrap();
            m.write_ptr(0x5200, 0x5100).unwrap();
            assert_eq!(typeinfo(&mut m, "TypeInfo_GetIDsOfNames", &[info, 0x5200, 1, 0x5300]), S_OK);
            assert_eq!(m.read_u32(0x5300), Some(4), "DISPID_PICT_WIDTH");
            typeinfo(&mut m, "TypeInfo_Release", &[info]);
            call(&ctx, &mut m, "PictureDisp_Release", &[disp]);
        }
    }

    // ── Saving (#648), transparency and OleLoadPictureEx (#649) ──

    /// An OTW stream over nothing: what is written goes in it.
    fn sink_stream(ctx: &ApiContext, m: &mut Sparse) -> u64 {
        u64::from(crate::win32::storage::stream_on_bytes(ctx, m, Vec::new()))
    }

    fn stream_data(ctx: &ApiContext, m: &mut Sparse, stream: u64) -> Vec<u8> {
        crate::win32::storage::stream_bytes(ctx, m, stream as u32).unwrap()
    }

    /// SaveAsFile(stream, mem_copy, &size): its HRESULT, the size given
    /// back (-1 untouched) and the stream's bytes.
    fn save_as_file(ctx: &ApiContext, m: &mut Sparse, picture: u64, mem_copy: bool) -> (u64, i32, Vec<u8>) {
        let stream = sink_stream(ctx, m);
        m.write_u32(VALUE as u32, u32::MAX).unwrap();
        let hr = call(ctx, m, "Picture_SaveAsFile", &[picture, stream, u64::from(mem_copy), VALUE]);
        (hr, u32_at(m, VALUE) as i32, stream_data(ctx, m, stream))
    }

    /// The IPersistStream of `picture`.
    fn persist(ctx: &ApiContext, m: &mut Sparse, picture: u64) -> u64 {
        m.write_bytes(IID as u32, &IID_IPERSISTSTREAM).unwrap();
        assert_eq!(call(ctx, m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
        m.read_ptr(OUT as u32).unwrap()
    }

    /// GetSizeMax: its HRESULT and the size.
    fn size_max(ctx: &ApiContext, m: &mut Sparse, persist: u64) -> (u64, u64) {
        m.write_bytes(VALUE as u32, &[0xEE; 8]).unwrap();
        let hr = call(ctx, m, "PicturePersist_GetSizeMax", &[persist, VALUE]);
        (hr, u64::from_le_bytes(m.read_bytes(VALUE as u32, 8).unwrap().try_into().unwrap()))
    }

    /// IPersistStream::Save into a new stream: its HRESULT and bytes.
    fn save(ctx: &ApiContext, m: &mut Sparse, persist: u64) -> (u64, Vec<u8>) {
        let stream = sink_stream(ctx, m);
        let hr = call(ctx, m, "PicturePersist_Save", &[persist, stream, 1]);
        (hr, stream_data(ctx, m, stream))
    }

    #[test]
    fn a_picture_made_from_a_handle_saves_as_windows_writes_its_type() {
        // Wine's test_load_save_bmp, _dib, _emf and _empty_picture.
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // A 1 x 1 monochrome bitmap: a 66-byte BMP (14 + 40 + two
            // colours + one row), 74 with the "lt" header.
            let bitmap = gdi::insert_bitmap(&ctx, Surface::new(1, 1, 1));
            pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
            let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
            assert_eq!((hr, size, bytes.len()), (S_OK, 66, 66));
            assert_eq!((&bytes[..2], u32::from_le_bytes(bytes[2..6].try_into().unwrap()), u32::from_le_bytes(bytes[10..14].try_into().unwrap())), (&b"BM"[..], 66, 62));
            assert_eq!(save_as_file(&ctx, &mut m, picture, false), (E_FAIL, -1, Vec::new()), "no memory copy: none to write");
            let stream = persist(&ctx, &mut m, picture);
            assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, 74));
            let (hr, saved) = save(&ctx, &mut m, stream);
            assert_eq!(hr, S_OK);
            assert_eq!((&saved[..4], u32::from_le_bytes(saved[4..8].try_into().unwrap()), &saved[8..]), (&b"lt\0\0"[..], 66, &bytes[..]));
            assert_eq!(call(&ctx, &mut m, "PicturePersist_GetSizeMax", &[stream, 0]), E_INVALIDARG);
            m.write_bytes(VALUE as u32, &[0; 16]).unwrap();
            assert_eq!(call(&ctx, &mut m, "PicturePersist_GetClassID", &[stream, VALUE]), S_OK);
            assert_eq!(m.read_bytes(VALUE as u32, 16).unwrap(), CLSID_STDPICTURE);
            call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
            call(&ctx, &mut m, "Picture_Release", &[picture]);
            // DIB sections of 4 to 32 bits: 16 and 32 written as 24
            // (test_load_save_dib).
            for bits in [4u16, 8, 16, 24, 32] {
                // (Wine's: a 1 x 1 section, its colours 0xAA.)
                let mut info = Vec::new();
                for v in [40u32, 1, 1] {
                    info.extend(v.to_le_bytes());
                }
                info.extend(1u16.to_le_bytes());
                info.extend(bits.to_le_bytes());
                info.extend([0u8; 24]);
                info.extend([0xAA; 1024]);
                m.write_bytes(0x3000, &info).unwrap();
                let bitmap = gdi::dispatch(&ctx, &mut m, &ImportName::ByName("CreateDIBSection".into()), &[0, 0x3000, 0, 0x3800, 0, 0]).unwrap().value;
                assert_ne!(bitmap, 0);
                pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
                let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
                let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
                let colours = if bits <= 8 { 4 << bits } else { 0 };
                assert_eq!((hr, size), (S_OK, 14 + 40 + colours + 4), "{bits} bits");
                assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), if bits <= 8 { bits } else { 24 }, "{bits} bits");
                call(&ctx, &mut m, "Picture_Release", &[picture]);
            }
            // An empty enhanced metafile: its 128 bytes as they are.
            let dc = crate::win32::dispatch_with_memory(&ctx, &mut m, "GDI32.dll", &ImportName::ByName("CreateEnhMetaFileA".into()), &[0, 0, 0, 0], 0).unwrap().value;
            let emf = crate::win32::dispatch_with_memory(&ctx, &mut m, "GDI32.dll", &ImportName::ByName("CloseEnhMetaFile".into()), &[dc], 0).unwrap().value;
            pictdesc(&mut m, PICTYPE_ENHMETAFILE, u64::from(emf), 0, (0, 0));
            let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
            let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
            assert_eq!((hr, size), (S_OK, 128));
            assert_eq!((bytes[0], &bytes[40..44]), (1, &b" EMF"[..]));
            assert_eq!(save_as_file(&ctx, &mut m, picture, false).0, E_FAIL);
            call(&ctx, &mut m, "Picture_Release", &[picture]);
            // PICTYPE_NONE: nothing written; Save an "lt" header of 0.
            pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
            let (_, none) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            assert_eq!(save_as_file(&ctx, &mut m, none, true), (S_OK, -1, Vec::new()));
            assert_eq!(save_as_file(&ctx, &mut m, none, false), (S_OK, -1, Vec::new()));
            let stream = persist(&ctx, &mut m, none);
            assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, 8));
            assert_eq!(save(&ctx, &mut m, stream), (S_OK, b"lt\0\0\0\0\0\0".to_vec()));
            call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
            call(&ctx, &mut m, "Picture_Release", &[none]);
        }
    }

    #[test]
    fn a_loaded_picture_saves_its_own_bytes_until_it_changes() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // A GIF loaded with KeepOriginalFormat (fRunmode FALSE): the
            // GIF back, with or without a memory copy.
            let (_, gif) = load(&ctx, &mut m, &GIF4, 0, false);
            assert_eq!(save_as_file(&ctx, &mut m, gif, true), (S_OK, GIF4.len() as i32, GIF4.to_vec()));
            assert_eq!(save_as_file(&ctx, &mut m, gif, false), (S_OK, GIF4.len() as i32, GIF4.to_vec()));
            let stream = persist(&ctx, &mut m, gif);
            assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, GIF4.len() as u64 + 8));
            assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_FALSE);
            // Changed: the bitmap written as a BMP; no memory copy fails.
            assert_eq!(call(&ctx, &mut m, "Picture_PictureChanged", &[gif]), S_OK);
            assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_OK);
            let (hr, size, bytes) = save_as_file(&ctx, &mut m, gif, true);
            assert_eq!((hr, size, &bytes[..2]), (S_OK, 14 + 40 + 16, &b"BM"[..]), "2 x 2, 24-bit");
            assert_eq!(save_as_file(&ctx, &mut m, gif, false).0, E_FAIL);
            assert_eq!(save(&ctx, &mut m, stream).0, S_OK);
            assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_FALSE, "Save with fClearDirty");
            call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
            call(&ctx, &mut m, "Picture_Release", &[gif]);
            // fRunmode TRUE: no KeepOriginalFormat, a BMP.
            let (_, gif) = load(&ctx, &mut m, &GIF4, 0, true);
            assert_eq!(&save_as_file(&ctx, &mut m, gif, true).2[..2], b"BM");
            call(&ctx, &mut m, "Picture_Release", &[gif]);
            // A placeable metafile and an icon file: back as they were.
            for bytes in [APM.to_vec(), icon_file()] {
                let (_, picture) = load(&ctx, &mut m, &bytes, 0, false);
                assert_eq!(save_as_file(&ctx, &mut m, picture, true).2, bytes);
                call(&ctx, &mut m, "Picture_Release", &[picture]);
            }
        }
    }

    #[test]
    fn icons_and_metafiles_made_from_handles_save_as_files_that_load_again() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // An icon: an .ico of one image (Wine's serializeIcon).
            let (_, loaded) = load(&ctx, &mut m, &icon_file(), 0, true);
            let (_, handle) = value(&ctx, &mut m, loaded, "Picture_get_Handle");
            pictdesc(&mut m, PICTYPE_ICON, u64::from(handle), 0, (0, 0));
            let (_, icon) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            let (hr, _, ico) = save_as_file(&ctx, &mut m, icon, true);
            assert_eq!(hr, S_OK);
            assert_eq!(&ico[..8], [0, 0, 1, 0, 1, 0, 2, 2], "one 2 x 2 icon");
            let (hr, again) = load(&ctx, &mut m, &ico, 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, again, "Picture_get_Type"), (S_OK, PICTYPE_ICON as u32));
            let (_, copy) = value(&ctx, &mut m, again, "Picture_get_Handle");
            {
                let shared = ctx.shared.borrow();
                assert_eq!(shared.gui.icons.get(&copy).unwrap().large.pixels, shared.gui.icons.get(&handle).unwrap().large.pixels, "the same pixels");
            }
            for p in [again, icon, loaded] {
                call(&ctx, &mut m, "Picture_Release", &[p]);
            }
            // A Windows metafile: a placeable one, its box the picture's
            // size at 1440 a inch.
            let (_, apm) = load(&ctx, &mut m, &APM, 0, true);
            let (_, handle) = value(&ctx, &mut m, apm, "Picture_get_Handle");
            pictdesc(&mut m, PICTYPE_METAFILE, u64::from(handle), 0, (1323, 1667));
            let (_, meta) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
            let (hr, _, file) = save_as_file(&ctx, &mut m, meta, true);
            assert_eq!(hr, S_OK);
            assert_eq!(crate::win32::wmf::placeable(&file), Some(([0, 0, 750, 945], 1440)));
            assert_eq!(&file[22..], &APM[22..]);
            let (hr, again) = load(&ctx, &mut m, &file, 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!((value(&ctx, &mut m, again, "Picture_get_Width").1, value(&ctx, &mut m, again, "Picture_get_Height").1), (1323, 1667));
            for p in [again, meta, apm] {
                call(&ctx, &mut m, "Picture_Release", &[p]);
            }
        }
    }

    #[test]
    fn ipersiststream_load_makes_a_picture_of_a_stream() {
        // Wine's OleLoadPicture is IPersistStream::Load into an empty
        // picture: the same here, the old handle let go.
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            let (_, picture) = create(&ctx, &mut m, 0, IID_IPICTURE, true);
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_UNINITIALIZED as u16 as u32));
            let stream = persist(&ctx, &mut m, picture);
            let source = crate::win32::storage::stream_on_bytes(&ctx, &mut m, bmp());
            assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, u64::from(source)]), S_OK);
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
            let (_, first) = value(&ctx, &mut m, picture, "Picture_get_Handle");
            let source = crate::win32::storage::stream_on_bytes(&ctx, &mut m, GIF4.to_vec());
            assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, u64::from(source)]), S_OK);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(first).is_none(), "the BMP's bitmap deleted");
            assert_eq!(save_as_file(&ctx, &mut m, picture, true).2, GIF4.to_vec());
            assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, 0]), E_POINTER);
            call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
            assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
        }
    }

    // A program's IPropertyNotifySink, called through its vtable.
    const SINK: u64 = 0x5000;
    const SINK_VTABLE: u64 = 0x5100;
    const SINK_CODE: u64 = 0x5200;

    /// Memory whose guest code is one IPropertyNotifySink (QueryInterface
    /// gives itself, OnChanged's DISPIDs are kept).
    struct Program {
        memory: Sparse,
        calls: Vec<(u64, Vec<u64>)>,
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            if func == SINK_CODE {
                // QueryInterface(this, riid, out)
                let ptr = self.memory.ptr_size();
                let _ = self.memory.write_bytes(args[2] as u32, &args[0].to_le_bytes()[..ptr as usize]);
            }
            Some(0)
        }
    }

    #[test]
    fn sinks_advised_on_the_connection_point_hear_of_changes() {
        // PictureChanged: DISPID_PICT_HANDLE; set_hPal: DISPID_PICT_HPAL;
        // a Load: DISPID_PICT_TYPE (Wine's OLEPicture_SendNotify).
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut m = Program { memory: Sparse::new(ptr), calls: Vec::new() };
            for slot in 0..5u64 {
                m.memory.write_ptr(SINK_VTABLE as u32 + slot as u32 * ptr, SINK_CODE + slot * 0x10).unwrap();
            }
            m.memory.write_ptr(SINK as u32, SINK_VTABLE).unwrap();
            let bitmap = gdi::insert_bitmap(&ctx, Surface::new(2, 2, 24));
            pictdesc(&mut m.memory, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
            m.memory.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
            assert_eq!(super::call(&ctx, &mut m, "OleCreatePictureIndirect", &[DESC, IID, 1, OUT]), Some(S_OK));
            let picture = m.memory.read_ptr(OUT as u32).unwrap();
            let call = |m: &mut Program, name: &str, args: &[u64]| super::call(&ctx, m, name, args).unwrap();
            // The container, its one connection point.
            m.memory.write_bytes(IID as u32, &IID_ICONNECTIONPOINTCONTAINER).unwrap();
            assert_eq!(call(&mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
            let container = m.memory.read_ptr(OUT as u32).unwrap();
            assert_eq!(call(&mut m, "PictureCPC_FindConnectionPoint", &[container, IID, OUT]), CONNECT_E_NOCONNECTION);
            assert_eq!(m.memory.read_ptr(OUT as u32).unwrap(), 0);
            m.memory.write_bytes(IID as u32, &IID_IPROPERTYNOTIFYSINK).unwrap();
            assert_eq!(call(&mut m, "PictureCPC_FindConnectionPoint", &[container, IID, OUT]), S_OK);
            let point = m.memory.read_ptr(OUT as u32).unwrap();
            assert_eq!(call(&mut m, "PictureCP_GetConnectionInterface", &[point, VALUE]), S_OK);
            assert_eq!(m.memory.read_bytes(VALUE as u32, 16).unwrap(), IID_IPROPERTYNOTIFYSINK);
            assert_eq!(call(&mut m, "PictureCP_Advise", &[point, SINK, VALUE]), S_OK);
            let cookie = m.memory.read_u32(VALUE as u32).unwrap();
            assert_eq!(cookie, 1);
            m.calls.clear();
            assert_eq!(call(&mut m, "Picture_PictureChanged", &[picture]), S_OK);
            assert_eq!(call(&mut m, "Picture_set_hPal", &[picture, 0x77]), S_OK);
            let stream = crate::win32::storage::stream_on_bytes(&ctx, &mut m, GIF4.to_vec());
            m.memory.write_bytes(IID as u32, &IID_IPERSISTSTREAM).unwrap();
            assert_eq!(call(&mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
            let persist = m.memory.read_ptr(OUT as u32).unwrap();
            assert_eq!(call(&mut m, "PicturePersist_Load", &[persist, u64::from(stream)]), S_OK);
            let changed: Vec<(u64, u64)> = m.calls.iter().map(|(f, a)| (*f, a[1])).collect();
            assert_eq!(changed, [(SINK_CODE + 0x30, 0), (SINK_CODE + 0x30, 2), (SINK_CODE + 0x30, 3)], "OnChanged(HANDLE), (HPAL), (TYPE)");
            // Unadvised: told nothing more, the sink released.
            assert_eq!(call(&mut m, "PictureCP_Unadvise", &[point, 2]), CONNECT_E_NOCONNECTION);
            m.calls.clear();
            assert_eq!(call(&mut m, "PictureCP_Unadvise", &[point, u64::from(cookie)]), S_OK);
            assert_eq!(m.calls, [(SINK_CODE + 0x20, vec![SINK])], "Release");
            m.calls.clear();
            call(&mut m, "Picture_PictureChanged", &[picture]);
            assert!(m.calls.is_empty());
            for interface in [(point, "PictureCP_Release"), (container, "PictureCPC_Release"), (persist, "PicturePersist_Release")] {
                call(&mut m, interface.1, &[interface.0]);
            }
            assert_eq!(call(&mut m, "Picture_Release", &[picture]), 0);
        }
    }

    /// Wine's 2 x 2 GIF with its black (index 0) transparent: a GIF89a
    /// with a graphic control extension.
    fn transparent_gif() -> Vec<u8> {
        let mut gif = GIF4.to_vec();
        gif[4] = b'9';
        let image = gif.split_off(25);
        gif.extend([0x21, 0xF9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00]);
        gif.extend(image);
        gif
    }

    #[test]
    fn a_transparent_gif_renders_through_its_mask() {
        // Wine's test_himetric-era GIF: pixel (1, 0) black, transparent:
        // the background shows there; PICTURE_TRANSPARENT.
        for ptr in [4u32, 8] {
            let (ctx, mut m) = setup(ptr);
            let (hr, gif) = load(&ctx, &mut m, &transparent_gif(), 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, gif, "Picture_get_Attributes"), (S_OK, PICTURE_TRANSPARENT));
            let gdi_call = |m: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, m, &ImportName::ByName(name.into()), args).unwrap().value;
            let dc = gdi_call(&mut m, "CreateCompatibleDC", &[0]);
            let mut green = Surface::new(8, 8, 24);
            green.pixels.fill(0x00FF00);
            let target = gdi::insert_bitmap(&ctx, green);
            gdi_call(&mut m, "SelectObject", &[dc, target]);
            let (w, h) = (u64::from(himetric(2) as u32), himetric(2));
            let hr = call(&ctx, &mut m, "Picture_Render", &[gif, u64::from(dc), 0, 0, 8, 8, 0, h as u64, w, (-h) as u32 as u64, 0]);
            assert_eq!(hr, S_OK);
            {
                let shared = ctx.shared.borrow();
                let s = shared.gdi.bitmap_surface(target).unwrap();
                assert_eq!((s.get(1, 1), s.get(6, 1), s.get(1, 6), s.get(6, 6)), (Some(0xFF1AE5), Some(0x00FF00), Some(0xFFFFFF), Some(0x3962FC)));
            }
            // The handle is the picture as decoded; the masks go with it.
            let (_, handle) = value(&ctx, &mut m, gif, "Picture_get_Handle");
            let objects = ctx.shared.borrow().gdi.objects.len();
            call(&ctx, &mut m, "Picture_Release", &[gif]);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none());
            assert_eq!(ctx.shared.borrow().gdi.objects.len(), objects - 3, "the bitmap, its colours and mask");
            // No transparent colour: no mask, not transparent.
            let (_, plain) = load(&ctx, &mut m, &GIF4, 0, true);
            assert_eq!(value(&ctx, &mut m, plain, "Picture_get_Attributes"), (S_OK, 0));
            call(&ctx, &mut m, "Picture_Release", &[plain]);
        }
    }

    /// An icon file of images (width, bits, colour 0xRRGGBB), square,
    /// 32-bit or 4-bit (its colour the palette's second entry).
    fn icons(images: &[(u8, u16, u32)]) -> Vec<u8> {
        let mut dibs = Vec::new();
        for &(size, bits, colour) in images {
            let n = u32::from(size);
            let mut dib = Vec::new();
            for v in [40, n, 2 * n] {
                dib.extend(v.to_le_bytes());
            }
            dib.extend(1u16.to_le_bytes());
            dib.extend(bits.to_le_bytes());
            dib.extend([0u8; 24]);
            let bgr = [colour as u8, (colour >> 8) as u8, (colour >> 16) as u8];
            let stride = (n * u32::from(bits)).div_ceil(32) * 4;
            if bits == 4 {
                dib.extend([0u8; 4]);
                dib.extend([bgr[0], bgr[1], bgr[2], 0]);
                dib.extend([0u8; 14 * 4]);
                for _ in 0..n {
                    let mut row = vec![0x11u8; (n as usize).div_ceil(2)];
                    row.resize(stride as usize, 0);
                    dib.extend(row);
                }
            } else {
                for _ in 0..n * n {
                    dib.extend([bgr[0], bgr[1], bgr[2], 0xFF]);
                }
            }
            dib.extend(vec![0u8; (n.div_ceil(32) * 4 * n) as usize]);
            dibs.push((size, bits, dib));
        }
        let mut file = vec![0, 0, 1, 0, images.len() as u8, 0];
        let mut offset = 6 + 16 * images.len() as u32;
        for (size, bits, dib) in &dibs {
            file.extend([*size, *size, if *bits == 4 { 16 } else { 0 }, 0, 1, 0]);
            file.extend(bits.to_le_bytes());
            file.extend((dib.len() as u32).to_le_bytes());
            file.extend(offset.to_le_bytes());
            offset += dib.len() as u32;
        }
        for (_, _, dib) in dibs {
            file.extend(dib);
        }
        file
    }

    /// OleLoadPictureEx(stream, size, FALSE, IID_IPicture, cx, cy,
    /// flags): the picture's size in pixels and its icon's first pixel.
    fn load_ex(ctx: &ApiContext, m: &mut Sparse, bytes: &[u8], cx: u32, cy: u32, flags: u32) -> ((u32, u32), u32) {
        let stream = crate::win32::storage::stream_on_bytes(ctx, m, bytes.to_vec());
        m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
        let hr = call(ctx, m, "OleLoadPictureEx", &[u64::from(stream), bytes.len() as u64, 0, IID, u64::from(cx), u64::from(cy), u64::from(flags), OUT]);
        assert_eq!(hr, S_OK);
        let picture = m.read_ptr(OUT as u32).unwrap();
        let (_, handle) = value(ctx, m, picture, "Picture_get_Handle");
        let (_, width) = value(ctx, m, picture, "Picture_get_Width");
        let (_, height) = value(ctx, m, picture, "Picture_get_Height");
        let image = ctx.shared.borrow().gui.icons.get(&handle).unwrap().large.clone();
        call(ctx, m, "Picture_Release", &[picture]);
        assert_eq!((width, height), (himetric(image.width) as u32, himetric(image.height) as u32), "HIMETRIC of the size made");
        ((image.width as u32, image.height as u32), image.pixels[0].unwrap_or(0xDEAD) & 0xFF_FFFF)
    }

    #[test]
    fn ole_load_picture_ex_makes_the_icon_of_the_size_and_colours_asked_for() {
        for ptr in [4, 8] {
            let (ctx, mut m) = setup(ptr);
            // 2 x 2 red; 4 x 4 green (32-bit); 4 x 4 blue (16 colours).
            let file = icons(&[(2, 32, 0xFF0000), (4, 32, 0x00FF00), (4, 4, 0x0000FF)]);
            assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, 0), ((4, 4), 0x00FF00), "LP_DEFAULT: the most colours");
            assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, 4), ((4, 4), 0x00FF00), "LP_COLOR");
            assert_eq!(load_ex(&ctx, &mut m, &file, 4, 4, LP_VGACOLOR), ((4, 4), 0x0000FF), "LP_VGACOLOR: the 16-colour one");
            assert_eq!(load_ex(&ctx, &mut m, &file, 2, 2, 0), ((2, 2), 0xFF0000), "the size nearest");
            assert_eq!(load_ex(&ctx, &mut m, &file, 3, 3, 0).0, (3, 3), "made the size asked for");
            assert_eq!(load_ex(&ctx, &mut m, &file, 0, 0, 0), ((32, 32), 0x00FF00), "no size: 32 x 32");
            assert_eq!(load_ex(&ctx, &mut m, &file, 2, 2, LP_MONOCHROME), ((2, 2), 0), "LP_MONOCHROME: red is nearer black");
            // Colours reduced to the 16 of the VGA palette.
            let odd = icons(&[(2, 32, 0x7F1010)]);
            assert_eq!(load_ex(&ctx, &mut m, &odd, 2, 2, LP_VGACOLOR).1, 0x800000);
            assert_eq!(load_ex(&ctx, &mut m, &odd, 2, 2, 0).1, 0x7F1010);
            // OleLoadPicture: the 32-wide image, else the first, as it is.
            let (hr, picture) = load(&ctx, &mut m, &file, 0, true);
            assert_eq!(hr, S_OK);
            assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Width"), (S_OK, himetric(2) as u32));
            call(&ctx, &mut m, "Picture_Release", &[picture]);
        }
    }

    #[test]
    fn the_new_interfaces_methods_have_argument_counts() {
        for name in PERSIST_METHODS.iter().chain(CPC_METHODS).chain(CP_METHODS) {
            assert!(arg_count(name).is_some(), "{name}");
        }
        assert_eq!((arg_count("PicturePersist_Save"), arg_count("PicturePersist_IsDirty"), arg_count("PictureCP_Advise"), arg_count("PictureCP_Unadvise")), (Some(3), Some(1), Some(3), Some(2)));
        assert_eq!(arg_count("PictureCP_Bogus"), None);
    }
}
