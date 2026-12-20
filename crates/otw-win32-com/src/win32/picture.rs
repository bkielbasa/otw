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

mod handles;
mod load;
mod connect;
mod render;
mod save;
mod dispatch;
#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod handles_tests;
#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
mod connect_tests;

pub use self::handles::*;
use self::{load::*, connect::*, render::*, save::*, dispatch::*};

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
