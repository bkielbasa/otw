//! Pictures made from handles (OleCreatePictureIndirect) and their sizes in HIMETRIC.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a picture of `kind` over `handle` is: its size in pixels and in
/// HIMETRIC. `extent` is a metafile's (xExt, yExt).
pub(super) fn measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, handle: u32, extent: (i32, i32)) -> ((i32, i32), (i32, i32)) {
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
pub(super) fn new_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, handle: u32, palette: u32, pixels: (i32, i32), size: (i32, i32), own: bool) -> u64 {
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
pub(super) fn create_indirect(ctx: &ApiContext, memory: &mut dyn GuestMemory, desc: u64, iid: u64, own: bool, out: u64) -> u64 {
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
