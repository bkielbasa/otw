//! Drag images: CLSID_DragDropHelper (#666).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Drag images: CLSID_DragDropHelper (#666) ─────────────────────────────

/// A GUID's bytes from its parts, as Windows keeps one.
const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

/// CLSID_DragDropHelper: the shell's drag image helper, one object with
/// IDragSourceHelper(2) and IDropTargetHelper.
pub const CLSID_DRAG_DROP_HELPER: [u8; 16] = guid(0x4657_278A, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
pub(super) const IID_IDRAGSOURCEHELPER: [u8; 16] = guid(0xDE5B_F786, 0x477A, 0x11D2, [0x83, 0x9D, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
pub(super) const IID_IDRAGSOURCEHELPER2: [u8; 16] = guid(0x83E0_7D0D, 0x0C5F, 0x4163, [0xBF, 0x1A, 0x60, 0xB2, 0x74, 0x05, 0x1E, 0x40]);
pub(super) const IID_IDROPTARGETHELPER: [u8; 16] = guid(0x4657_278B, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
pub(super) const E_FAIL: u32 = 0x8000_4005;
pub(super) const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;

/// IDragSourceHelper2's methods, then IDropTargetHelper's: the helper is
/// one object with a vtable pointer for each (the second right after the
/// first), and its reference count after them.
pub const HELPER_METHODS: &[&str] = &[
    "DragSrcHelper_QueryInterface",
    "DragSrcHelper_AddRef",
    "DragSrcHelper_Release",
    "DragSrcHelper_InitializeFromBitmap",
    "DragSrcHelper_InitializeFromWindow",
    "DragSrcHelper_SetFlags",
    "DropTgtHelper_QueryInterface",
    "DropTgtHelper_AddRef",
    "DropTgtHelper_Release",
    "DropTgtHelper_DragEnter",
    "DropTgtHelper_DragLeave",
    "DropTgtHelper_DragOver",
    "DropTgtHelper_Drop",
    "DropTgtHelper_Show",
];
const SOURCE_HELPER_COUNT: u32 = 6;

/// Their argument counts, `this` included.
pub fn helper_arg_count(name: &str) -> Option<usize> {
    let method = name.strip_prefix("DragSrcHelper_").or_else(|| name.strip_prefix("DropTgtHelper_"))?;
    Some(match method {
        "AddRef" | "Release" | "DragLeave" => 1,
        "SetFlags" | "Show" => 2,
        "QueryInterface" | "InitializeFromBitmap" | "DragOver" => 3,
        "InitializeFromWindow" | "Drop" => 4,
        "DragEnter" => 5,
        _ => return None,
    })
}

/// The drag images the source helper was given, by data object: shown
/// under the pointer while the data object is dragged. (By the object's
/// whole address: a 64-bit program's may be above 4 GiB, #1652.)
#[derive(Default)]
pub(super) struct DragImages(pub(super) std::collections::HashMap<u64, std::sync::Arc<crate::win32::cursor::PointerImage>>);

/// IDragSourceHelper2::SetFlags' flags.
#[derive(Default)]
struct HelperFlags(u32);

const DSH_ALLOWDROPDESCRIPTIONTEXT: u32 = 1;

/// The data objects whose drags show drop descriptions (#710).
#[derive(Default)]
pub(super) struct Describable(pub(super) std::collections::HashSet<u64>);

/// The source helper was given an image for `data`: its drag shows drop
/// descriptions if the helper's flags let it.
fn describable(ctx: &ApiContext, data: u64) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.get_mut::<HelperFlags>().0 & DSH_ALLOWDROPDESCRIPTIONTEXT != 0 {
        shared.ext.get_mut::<Describable>().0.insert(data);
    }
}

/// The drag a target's data object `data` is of: the source's drag in
/// another program (a copy of its data object), or this program's own.
pub(super) fn drag_session_of(ctx: &ApiContext, data: impl Into<u64>) -> Option<u64> {
    // (A copy is OTW's own object, below 4 GiB.)
    let data = u32::try_from(data.into()).ok();
    let live = data.and_then(|data| ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&data).map(|s| s.live));
    match live {
        Some(live) => live,
        None => {
            let me = ctx.shared.borrow().pid;
            with_asks(|asks| asks.live.iter().rev().find(|l| l.1 == me).map(|l| l.0))
        }
    }
}

/// The drag image of data object `data`, if the source helper was given
/// one for it.
pub fn drag_image_of(ctx: &ApiContext, data: impl Into<u64>) -> Option<std::sync::Arc<crate::win32::cursor::PointerImage>> {
    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.get(&data.into()).cloned()
}

/// CoCreateInstance(CLSID_DragDropHelper, outer, ..., iid, out): the
/// helper, as the interface `iid` (at that address) asks.
/// The program's outer unknown, IID and out pointer whole (a 64-bit
/// program's may be above 4 GiB, #1653).
pub fn create_helper(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, iid: u64, out: u64) -> u32 {
    crate::win32::nt6::typeinfo::write_ptr(memory, out, 0);
    if outer != 0 {
        return CLASS_E_NOAGGREGATION;
    }
    let size = memory.ptr_size();
    let count = HELPER_METHODS.len() as u32;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(2 * size + 8 + count * size) else { return E_OUTOFMEMORY };
    let vtables = block + 2 * size + 8;
    let _ = memory.write_ptr(block, u64::from(vtables));
    let _ = memory.write_ptr(block + size, u64::from(vtables + SOURCE_HELPER_COUNT * size));
    let _ = memory.write_u32(block + 2 * size, 0);
    for (index, name) in HELPER_METHODS.iter().enumerate() {
        let _ = memory.write_ptr(vtables + index as u32 * size, u64::from(ctx.builtin_proc(name)));
    }
    let hr = helper_method_wide(ctx, memory, "DragSrcHelper_QueryInterface", &[u64::from(block), iid, out]);
    if hr != S_OK {
        ctx.shared.borrow_mut().heap.free(block);
    }
    hr
}

/// Read a SHDRAGIMAGE at `at` { SIZE size; POINT offset; HBITMAP bitmap;
/// COLORREF key }: its image, the bitmap let go of (the helper owns it,
/// as Windows' does).
fn read_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> Option<crate::win32::cursor::PointerImage> {
    let size = u64::from(memory.ptr_size());
    let word = |memory: &mut dyn GuestMemory, offset: u64| memory.read_bytes_at(at + offset, 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (width, height) = (word(memory, 0), word(memory, 4));
    let offset = (word(memory, 8), word(memory, 12));
    let bitmap = crate::win32::nt6::typeinfo::read_ptr(memory, at + 16) as u32;
    let key = word(memory, 16 + size) as u32;
    let surface = crate::win32::gdi::bitmap_argb(ctx, memory, bitmap)?;
    let (width, height) = (width.min(surface.width), height.min(surface.height));
    let pixels: Vec<u32> = (0..height).flat_map(|y| surface.pixels[(y * surface.width) as usize..][..width as usize].iter().copied()).collect();
    // COLORREF is 0x00BBGGRR; the pixels 0x00RRGGBB.
    let key = (key & 0xFF) << 16 | (key & 0xFF00) | (key >> 16 & 0xFF);
    let image = crate::win32::cursor::PointerImage::drag_image(width, height, &pixels, surface.alpha && surface.bits_per_pixel == 32, key, offset);
    if image.is_some() {
        let _ = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", crate::kernel::pe::ImportName::named("DeleteObject"), &[bitmap], 0);
    }
    image
}

/// A method of the drag image helper, `args[0]` the interface it was
/// called through: the program's call, its pointers taken whole.
pub fn helper_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let whole = crate::win32::x64::whole_args(ctx, args);
    helper_method_wide(ctx, memory, name, &whole)
}

/// [`helper_method`] with the arguments whole: a 64-bit program's IIDs,
/// out pointers, SHDRAGIMAGEs and data objects may be above 4 GiB (#1652,
/// #1653). The helper itself is OTW's, below 4 GiB.
pub(super) fn helper_method_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, wide: &[u64]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    let args: Vec<u32> = wide.iter().map(|&arg| arg as u32).collect();
    let size = memory.ptr_size();
    let target_side = name.starts_with("DropTgtHelper_");
    let this = if target_side { args[0].wrapping_sub(size) } else { args[0] };
    let refs_at = this + 2 * size;
    let method = name.split_once('_').map_or(name, |(_, m)| m);
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(wide[1], 16).unwrap_or_default();
            let found = if iid == IID_IUNKNOWN || iid == IID_IDRAGSOURCEHELPER || iid == IID_IDRAGSOURCEHELPER2 {
                Some(this)
            } else if iid == IID_IDROPTARGETHELPER {
                Some(this + size)
            } else {
                None
            };
            if wide[2] != 0 {
                write_ptr(memory, wide[2], u64::from(found.unwrap_or(0)));
            }
            match found {
                Some(_) => {
                    let refs = memory.read_u32(refs_at).unwrap_or(0) + 1;
                    let _ = memory.write_u32(refs_at, refs);
                    S_OK
                }
                None => E_NOINTERFACE,
            }
        }
        "AddRef" => {
            let refs = memory.read_u32(refs_at).unwrap_or(0) + 1;
            let _ = memory.write_u32(refs_at, refs);
            refs
        }
        "Release" => {
            let refs = memory.read_u32(refs_at).unwrap_or(1).saturating_sub(1);
            let _ = memory.write_u32(refs_at, refs);
            if refs == 0 {
                ctx.shared.borrow_mut().heap.free(this);
            }
            refs
        }
        // InitializeFromBitmap(SHDRAGIMAGE*, data object): the image is
        // the data object's, shown under the pointer while it is dragged.
        "InitializeFromBitmap" => {
            if wide[1] == 0 || wide[2] == 0 {
                return E_INVALIDARG;
            }
            let Some(image) = read_drag_image(ctx, memory, wide[1]) else { return E_FAIL };
            if trace() {
                let see_through = image.pixels.iter().filter(|p| *p >> 24 != 0xFF).count();
                eprintln!("[dragdrop] drag image {}x{} at {:?} for {:#x}, {see_through} pixels not opaque, the middle one {:#010x}", image.width, image.height, image.hot, wide[2], image.pixels[image.pixels.len() / 2]);
            }
            ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(wide[2], std::sync::Arc::new(image));
            describable(ctx, wide[2]);
            S_OK
        }
        // InitializeFromWindow(window, &point, data object): the window
        // draws its image when sent DI_GETDRAGIMAGE ("ShellGetDragImage")
        // with a SHDRAGIMAGE to fill.
        "InitializeFromWindow" => {
            if args[1] == 0 || wide[3] == 0 || !crate::win32::user::is_window(ctx, args[1]) {
                return E_FAIL;
            }
            let message = crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, "ShellGetDragImage");
            let Some(info) = ctx.shared.borrow_mut().heap.alloc(32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(info, &[0; 32]);
            let answered = crate::win32::user::send(ctx, memory, args[1], message, 0, info) != 0;
            let image = if answered { read_drag_image(ctx, memory, info.into()) } else { None };
            ctx.shared.borrow_mut().heap.free(info);
            // A window that draws none: the default image of what is
            // dragged (#710).
            let image = image.or_else(|| default_image(&clipboard::read_object(ctx, memory, wide[3])));
            match image {
                Some(image) => {
                    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(wide[3], std::sync::Arc::new(image));
                    describable(ctx, wide[3]);
                    S_OK
                }
                None => E_FAIL,
            }
        }
        // SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT): the drags of the data
        // objects it is given images for next show the drop descriptions
        // their targets set (#710).
        "SetFlags" => {
            if trace() {
                eprintln!("[dragdrop] the source helper's flags {:#x}", args[1]);
            }
            ctx.shared.borrow_mut().ext.get_mut::<HelperFlags>().0 = args[1];
            S_OK
        }
        // The target's side: the image is drawn by the dragging program
        // wherever the pointer is, so a target has nothing to do but hide
        // it while it draws (Show(FALSE)) and show it again. Its DragEnter
        // (window, data object, point, effect) asks for an image: a drag
        // whose source gave none shows the default one (#710).
        "DragEnter" => {
            if let Some(session) = drag_session_of(ctx, wide[2]) {
                want_image(session);
            }
            S_OK
        }
        "DragLeave" | "DragOver" | "Drop" => S_OK,
        "Show" => {
            let shared = ctx.shared.borrow();
            if shared.gui.shown.in_drag() {
                shared.gui.shown.show_drag_image(args[1] != 0);
            }
            S_OK
        }
        _ => E_NOINTERFACE,
    }
}
