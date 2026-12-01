//! OLE pictures: `OleLoadPicturePath` loads a picture file (BMP, JPEG) into
//! an `IPicture` whose bitmap handle (`get_Handle`) programs draw with.
//!
//! Mozilla's NSIS installers scale their wizard pictures this way
//! (`SetStretchedImageOLE`): load the picture, read its size with
//! GetObject, GetDIBits its pixels and StretchDIBits them into a bitmap of
//! the control's size, which they give the control with STM_SETIMAGE.
//! Without the picture they stretch nothing into a black bitmap.
//!
//! The object is one guest block: the vtable pointer, then the bitmap
//! handle, its size in pixels, the reference count and a tag.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gdi, unicode, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const CTL_E_PATHFILEACCESSERROR: u32 = 0x800A_004B;
const CTL_E_INVALIDPICTURE: u32 = 0x800A_01E1;

/// PICTYPE_BITMAP.
const PICTYPE_BITMAP: u32 = 1;
/// "OPIC": marks a block as a picture object.
const TAG: u32 = 0x4349_504F;

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// IPicture {7BF80980-BF32-101A-8BBB-00AA00300CAB}.
const IID_IPICTURE: [u8; 16] = [0x80, 0x09, 0xF8, 0x7B, 0x32, 0xBF, 0x1A, 0x10, 0x8B, 0xBB, 0x00, 0xAA, 0x00, 0x30, 0x0C, 0xAB];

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

/// Arguments (with `this`) of a method, or of OLEAUT32's functions here.
pub fn arg_count(name: &str) -> Option<usize> {
    if name == "OleLoadPicturePath" {
        return Some(6);
    }
    if !METHODS.contains(&name) {
        return None;
    }
    Some(match name.strip_prefix("Picture_")? {
        "AddRef" | "Release" | "PictureChanged" => 1,
        "QueryInterface" => 3,
        "SelectPicture" | "SaveAsFile" => 4,
        "Render" => 11,
        _ => 2,
    })
}

/// Where field `index` of `object` is: after the vtable pointer.
fn field(ptr_size: u32, object: u32, index: u32) -> u32 {
    object + ptr_size + index * 4
}

const HANDLE: u32 = 0;
const WIDTH: u32 = 1;
const HEIGHT: u32 = 2;
const REFS: u32 = 3;
const MARK: u32 = 4;

/// The picture in a file's bytes, as a bitmap surface.
fn decode(bytes: &[u8]) -> Option<crate::win32::gfx::Surface> {
    if crate::win32::jpeg::is_jpeg(bytes) {
        return crate::win32::jpeg::decode(bytes);
    }
    gdi::surface_from_bmp_file(bytes)
}

/// A picture object holding the bitmap `handle` of `width` x `height`.
pub fn create<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, handle: u32, width: i32, height: i32) -> u32 {
    let size = memory.ptr_size() + 5 * 4;
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(size) else {
        return 0;
    };
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    let ptr_size = memory.ptr_size();
    for (index, value) in [(HANDLE, handle), (WIDTH, width as u32), (HEIGHT, height as u32), (REFS, 1), (MARK, TAG)] {
        let _ = memory.write_u32(field(ptr_size, object, index), value);
    }
    object
}

/// `OleLoadPicturePath(path, caller, reserved, color, iid, &object)`.
fn load_picture_path<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, args: &[u32]) -> u32 {
    if args[5] == 0 {
        return E_POINTER;
    }
    let _ = memory.write_ptr(args[5], 0);
    let iid = memory.read_bytes(args[4], 16).unwrap_or_default();
    if iid != IID_IPICTURE && iid != IID_IUNKNOWN {
        return E_NOINTERFACE;
    }
    let path = unicode::wide_to_ansi(&unicode::read_wstr(memory, args[0]));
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
    let _ = memory.write_ptr(args[5], u64::from(object));
    S_OK
}

/// Size in HIMETRIC (0.01 mm) of `pixels` at 96 dots per inch.
fn himetric(pixels: u32) -> u32 {
    (pixels as u64 * 2540 / 96) as u32
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    if name == "OleLoadPicturePath" {
        return ok(load_picture_path(ctx, memory, args));
    }
    let this = args[0];
    let ptr_size = memory.ptr_size();
    if this == 0 || memory.read_u32(field(ptr_size, this, MARK)) != Some(TAG) {
        return ok(E_FAIL);
    }
    let get = |memory: &mut M, index: u32| memory.read_u32(field(ptr_size, this, index)).unwrap_or(0);
    let out = |memory: &mut M, va: u32, value: u32| {
        if va == 0 {
            return E_POINTER;
        }
        let _ = memory.write_u32(va, value);
        S_OK
    };
    let value = match name.strip_prefix("Picture_")? {
        "QueryInterface" => {
            let iid = memory.read_bytes(args[1], 16).unwrap_or_default();
            if iid == IID_IPICTURE || iid == IID_IUNKNOWN {
                let refs = get(memory, REFS) + 1;
                let _ = memory.write_u32(field(ptr_size, this, REFS), refs);
                let _ = memory.write_ptr(args[2], u64::from(this));
                S_OK
            } else {
                let _ = memory.write_ptr(args[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let refs = get(memory, REFS) + 1;
            let _ = memory.write_u32(field(ptr_size, this, REFS), refs);
            refs
        }
        "Release" => {
            let refs = get(memory, REFS).saturating_sub(1);
            let _ = memory.write_u32(field(ptr_size, this, REFS), refs);
            if refs == 0 {
                // The picture owns its bitmap.
                let handle = get(memory, HANDLE);
                ctx.shared.borrow_mut().gdi.objects.remove(&handle);
                let _ = memory.write_u32(field(ptr_size, this, MARK), 0);
                ctx.shared.borrow_mut().heap.free(this);
            }
            refs
        }
        // OLE_HANDLE is 32 bits in 64-bit processes too.
        "get_Handle" => {
            let handle = get(memory, HANDLE);
            out(memory, args[1], handle)
        }
        "get_hPal" => out(memory, args[1], 0),
        "get_Type" => out(memory, args[1], PICTYPE_BITMAP),
        "get_Width" => {
            let width = himetric(get(memory, WIDTH));
            out(memory, args[1], width)
        }
        "get_Height" => {
            let height = himetric(get(memory, HEIGHT));
            out(memory, args[1], height)
        }
        "get_CurDC" => out(memory, args[1], 0),
        "get_KeepOriginalFormat" => out(memory, args[1], 0),
        "put_KeepOriginalFormat" | "PictureChanged" | "set_hPal" => S_OK,
        "get_Attributes" => out(memory, args[1], 0),
        _ => E_NOTIMPL,
    };
    ok(value)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{wide, Sparse};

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
        let drive = std::env::temp_dir().join(format!("otw-picture-{}", std::process::id()));
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("wizard.bmp"), bmp()).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive.clone()));
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr_size == 8;
            let mut memory = Sparse::new(ptr_size);
            let (path, iid, out) = (0x1000, 0x1200, 0x1300);
            memory.write_bytes(path, &wide("C:\\wizard.bmp"));
            memory.write_bytes(iid, &IID_IPICTURE);
            let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
            assert_eq!(call(&mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), S_OK);
            let picture = memory.read_ptr(out).unwrap() as u32;
            assert_ne!(picture, 0);
            // get_Handle: a bitmap GetObject and GetDIBits can read.
            let value = 0x1400;
            assert_eq!(call(&mut memory, "Picture_get_Handle", &[picture, value]), S_OK);
            let handle = memory.read_u32(value).unwrap();
            let surface = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned().expect("a bitmap");
            assert_eq!((surface.width, surface.height), (2, 1));
            assert_eq!((surface.get(0, 0), surface.get(1, 0)), (Some(0xFF0000), Some(0x00FF00)));
            if ptr_size == 4 {
                stretch_as_mozilla_does(&ctx, &mut memory, handle);
            }
            assert_eq!(call(&mut memory, "Picture_get_Type", &[picture, value]), S_OK);
            assert_eq!(memory.read_u32(value), Some(PICTYPE_BITMAP));
            assert_eq!(call(&mut memory, "Picture_get_Width", &[picture, value]), S_OK);
            assert_eq!(memory.read_u32(value), Some(52)); // 2 pixels in HIMETRIC
            // The last Release frees the bitmap with the picture.
            assert_eq!(call(&mut memory, "Picture_AddRef", &[picture]), 2);
            assert_eq!(call(&mut memory, "Picture_Release", &[picture]), 1);
            assert_eq!(call(&mut memory, "Picture_Release", &[picture]), 0);
            assert!(ctx.shared.borrow().gdi.bitmap_surface(handle).is_none());
            // A file that is not there, or not a picture.
            memory.write_bytes(path, &wide("C:\\none.bmp"));
            assert_eq!(call(&mut memory, "OleLoadPicturePath", &[path, 0, 0, 0, iid, out]), CTL_E_PATHFILEACCESSERROR);
            assert_eq!(memory.read_ptr(out), Some(0));
        }
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&drive);
    }

    /// What Mozilla's `SetStretchedImageOLE` does with the picture's
    /// bitmap: its size from GetObject, its pixels from GetDIBits (the
    /// header first), stretched with StretchDIBits into a bitmap of the
    /// control's size.
    fn stretch_as_mozilla_does(ctx: &ApiContext, memory: &mut Sparse, picture: u32) {
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
            gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
        };
        let (bitmap, info, bits) = (0x2000, 0x2100, 0x2200);
        assert_eq!(call(memory, "GetObjectA", &[picture, 24, bitmap]), 24);
        assert_eq!((memory.read_u32(bitmap + 4), memory.read_u32(bitmap + 8)), (Some(2), Some(1)));
        let dc = call(memory, "CreateCompatibleDC", &[0]);
        // A colour bitmap, as CreateCompatibleBitmap of the screen's DC makes.
        let control = gdi::insert_bitmap(ctx, crate::win32::gfx::Surface::new(4, 2, 24));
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
    fn every_method_has_an_argument_count() {
        for name in METHODS {
            assert!(arg_count(name).is_some(), "{name}");
        }
        assert_eq!(METHODS.len(), 17);
    }
}
