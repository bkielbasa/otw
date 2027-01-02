//! An image list as comctl32 6 has it (#1865): its HIMAGELIST is an
//! IImageList (and IImageList2) object, a pointer-sized vtable pointer
//! in guest memory, so a program may call its methods through the value
//! ImageList_Create, SHGetImageList or ImageList_ReadEx gave. Each method
//! is the ImageList_* function of the same work; QueryInterface,
//! HIMAGELIST_QueryInterface and ImageList_CoCreateInstance as Windows
//! answers them, and the references the object counts
//! (`scripts/windows-oracle/il1865.c`, run 51529322496).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::typeinfo::write_ptr;

#[cfg(test)]
mod tests;

const S_OK: u32 = 0;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
const REGDB_E_CLASSNOTREG: u32 = 0x8004_0154;

/// IID_IUnknown, IID_IImageList {46EB5926-582E-4017-9FDF-E8998DAA0950}
/// and IID_IImageList2 {192B9D83-50FC-457B-90A0-2B82A8B5DAE1}: the
/// interfaces the object is (one pointer for all three on Windows).
const INTERFACES: [[u8; 16]; 3] = [
    [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
    [0x26, 0x59, 0xEB, 0x46, 0x2E, 0x58, 0x17, 0x40, 0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50],
    [0x83, 0x9D, 0x2B, 0x19, 0xFC, 0x50, 0x7B, 0x45, 0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1],
];

/// CLSID_ImageList {7C476BA2-02B1-48F4-8048-B24619DDC058}.
const CLSID_IMAGE_LIST: [u8; 16] = [0xA2, 0x6B, 0x47, 0x7C, 0xB1, 0x02, 0xF4, 0x48, 0x80, 0x48, 0xB2, 0x46, 0x19, 0xDD, 0xC0, 0x58];

/// The methods, in the vtable's order (commoncontrols.idl: IUnknown,
/// IImageList, then IImageList2's), with their 32-bit stack arguments,
/// `this` included.
pub const METHODS: [(&str, usize); 44] = [
    ("OTW_IL_QueryInterface", 3),
    ("OTW_IL_AddRef", 1),
    ("OTW_IL_Release", 1),
    ("OTW_IL_Add", 4),
    ("OTW_IL_ReplaceIcon", 4),
    ("OTW_IL_SetOverlayImage", 3),
    ("OTW_IL_Replace", 4),
    ("OTW_IL_AddMasked", 4),
    ("OTW_IL_Draw", 2),
    ("OTW_IL_Remove", 2),
    ("OTW_IL_GetIcon", 4),
    ("OTW_IL_GetImageInfo", 3),
    ("OTW_IL_Copy", 5),
    ("OTW_IL_Merge", 8),
    ("OTW_IL_Clone", 3),
    ("OTW_IL_GetImageRect", 3),
    ("OTW_IL_GetIconSize", 3),
    ("OTW_IL_SetIconSize", 3),
    ("OTW_IL_GetImageCount", 2),
    ("OTW_IL_SetImageCount", 2),
    ("OTW_IL_SetBkColor", 3),
    ("OTW_IL_GetBkColor", 2),
    ("OTW_IL_BeginDrag", 4),
    ("OTW_IL_EndDrag", 1),
    ("OTW_IL_DragEnter", 4),
    ("OTW_IL_DragLeave", 2),
    ("OTW_IL_DragMove", 3),
    ("OTW_IL_SetDragCursorImage", 5),
    ("OTW_IL_DragShowNolock", 2),
    ("OTW_IL_GetDragImage", 5),
    ("OTW_IL_GetItemFlags", 3),
    ("OTW_IL_GetOverlayImage", 3),
    // IImageList2
    ("OTW_IL_Resize", 3),
    ("OTW_IL_GetOriginalSize", 5),
    ("OTW_IL_SetOriginalSize", 4),
    ("OTW_IL_SetCallback", 2),
    ("OTW_IL_GetCallback", 3),
    ("OTW_IL_ForceImagePresent", 3),
    ("OTW_IL_DiscardImages", 4),
    ("OTW_IL_PreloadImages", 2),
    ("OTW_IL_GetStatistics", 2),
    ("OTW_IL_Initialize", 6),
    ("OTW_IL_Replace2", 6),
    ("OTW_IL_ReplaceFromImageList", 6),
];

/// The functions beside the methods: HIMAGELIST_QueryInterface(himl,
/// riid, ppv) and ImageList_CoCreateInstance(rclsid, outer, riid, ppv).
pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "HIMAGELIST_QueryInterface" => Some(3),
        "ImageList_CoCreateInstance" => Some(4),
        _ => METHODS.iter().find(|(method, _)| *method == name).map(|&(_, count)| count),
    }
}

/// The names the vtable's entries are (`Dll::entry_points`).
pub fn entry_names() -> impl Iterator<Item = &'static str> {
    METHODS.iter().map(|&(name, _)| name)
}

/// The process's image list vtable and each object's references.
#[derive(Default)]
pub struct ListObjects {
    vtable: u32,
    refs: HashMap<u32, u32>,
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow_mut().ext.get_mut::<ListObjects>().vtable;
    if made != 0 {
        return made;
    }
    let size = memory.ptr_size();
    let names: Vec<&str> = entry_names().collect();
    let Some(table) = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32) else { return 0 };
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    ctx.shared.borrow_mut().ext.get_mut::<ListObjects>().vtable = table;
    table
}

/// A new image list object holding one reference: its address is the
/// HIMAGELIST (0: out of memory).
pub(super) fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let table = vtable(ctx, memory);
    let size = memory.ptr_size();
    let Some(va) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0 };
    let _ = memory.write_ptr(va, u64::from(table));
    let _ = memory.write_ptr(va + size, 0);
    ctx.shared.borrow_mut().ext.get_mut::<ListObjects>().refs.insert(va, 1);
    va
}

fn add_ref(ctx: &ApiContext, list: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let count = shared.ext.get_mut::<ListObjects>().refs.entry(list).or_insert(1);
    *count += 1;
    *count
}

/// Release a reference to `list`: at none the list and its object go.
/// A list without an object of its own (one put in the process's lists
/// as it is) holds one.
fn release(ctx: &ApiContext, list: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let objects = shared.ext.get_mut::<ListObjects>();
    let had = objects.refs.get(&list).copied();
    let left = had.unwrap_or(1).saturating_sub(1);
    if left > 0 {
        objects.refs.insert(list, left);
        return left;
    }
    objects.refs.remove(&list);
    shared.ext.get_mut::<ImageLists>().remove(&list);
    if had.is_some() {
        shared.heap.free(list);
    }
    0
}

/// ImageList_Destroy(himl): its images go and its reference is released
/// (a list with another reference stays, empty); a system image list
/// keeps its images. FALSE for no list.
pub(super) fn destroy(ctx: &ApiContext, list: u32) -> u32 {
    if !ctx.shared.borrow().ext.get::<ImageLists>().contains_key(&list) {
        return 0;
    }
    if !crate::win32::xp_user::is_system_image_list(ctx, list) {
        if let Some(images) = ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list) {
            images.images.clear();
        }
    }
    release(ctx, list);
    1
}

fn is_list(ctx: &ApiContext, list: u32) -> bool {
    list != 0 && ctx.shared.borrow().ext.get::<ImageLists>().contains_key(&list)
}

/// `list` as the interface `riid` names, a reference added: S_OK, else
/// E_NOINTERFACE with `out` NULL.
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, riid: u64, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let known = memory.read_bytes_at(riid, 16).is_some_and(|iid| INTERFACES.iter().any(|known| iid == known));
    if !known || !is_list(ctx, list) {
        write_ptr(memory, out, 0);
        return if known { E_POINTER } else { E_NOINTERFACE };
    }
    add_ref(ctx, list);
    write_ptr(memory, out, u64::from(list));
    S_OK
}

/// A 32-bit value written at an out pointer (whole): false when NULL.
fn put(memory: &mut dyn GuestMemory, out: u64, value: u32) -> bool {
    out != 0 && memory.write_bytes_at(out, &value.to_le_bytes()).is_some()
}

/// The ImageList_* function a method is the work of, with the method's own
/// arguments whole: a 64-bit program's pointers may be above 4 GiB (#2246).
fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    let narrow: Vec<u32> = args.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, args, || super::dispatch(ctx, memory, name, &narrow)).map_or(0, |outcome| outcome.value)
}

fn image_count(ctx: &ApiContext, list: u32) -> Option<usize> {
    ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| l.images.len())
}

/// Whether `index` is one of the list's images.
fn has_image(ctx: &ApiContext, list: u32, index: u32) -> bool {
    image_count(ctx, list).is_some_and(|count| (index as usize) < count)
}

/// An index written at `out` (S_OK), or E_FAIL for -1.
fn index_result(memory: &mut dyn GuestMemory, index: u32, out: u64) -> u32 {
    if index == u32::MAX {
        return E_FAIL;
    }
    put(memory, out, index);
    S_OK
}

/// Where image `index` is in the list's bitmap: one column of images
/// (image 1 of a 16 x 16 list at 0,16,16,32 on Windows).
fn image_rect(ctx: &ApiContext, list: u32, index: u32) -> Option<Rect> {
    let (w, h) = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height))?;
    let top = h.saturating_mul(index as i32);
    Some(Rect::new(0, top, w, top.saturating_add(h)))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The pointers whole: a 64-bit program's may be above 4 GiB.
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let this = args[0];
    match name {
        "HIMAGELIST_QueryInterface" => {
            if !is_list(ctx, this) {
                if w[2] != 0 {
                    write_ptr(memory, w[2], 0);
                }
                return ok(E_POINTER);
            }
            return ok(query(ctx, memory, this, w[1], w[2]));
        }
        "ImageList_CoCreateInstance" => {
            let (clsid, riid, out) = (w[0], w[2], w[3]);
            if out == 0 {
                return ok(E_POINTER);
            }
            if memory.read_bytes_at(clsid, 16).as_deref() != Some(&CLSID_IMAGE_LIST[..]) {
                write_ptr(memory, out, 0);
                return ok(REGDB_E_CLASSNOTREG);
            }
            let list = add_image_list(ctx, memory, ImageList::new(0, 0, 0, 0, 4));
            if list == 0 {
                write_ptr(memory, out, 0);
                return ok(0x8007_000E); // E_OUTOFMEMORY
            }
            let hr = query(ctx, memory, list, riid, out);
            release(ctx, list);
            return ok(hr);
        }
        _ => {}
    }
    if !is_list(ctx, this) {
        return ok(E_INVALIDARG);
    }
    let a = |i: usize| args[i];
    let hr = match name {
        "OTW_IL_QueryInterface" => query(ctx, memory, this, w[1], w[2]),
        "OTW_IL_AddRef" => add_ref(ctx, this),
        "OTW_IL_Release" => release(ctx, this),
        // Add(bitmap, mask, &index), AddMasked(bitmap, key, &index)
        "OTW_IL_Add" | "OTW_IL_AddMasked" => {
            let function = if name == "OTW_IL_Add" { "ImageList_Add" } else { "ImageList_AddMasked" };
            let index = api(ctx, memory, function, &w[..3]);
            index_result(memory, index, w[3])
        }
        // ReplaceIcon(index or -1, icon, &index)
        "OTW_IL_ReplaceIcon" => {
            let index = api(ctx, memory, "ImageList_ReplaceIcon", &w[..3]);
            index_result(memory, index, w[3])
        }
        "OTW_IL_Replace" => {
            if !has_image(ctx, this, a(1)) {
                E_INVALIDARG
            } else if api(ctx, memory, "ImageList_Replace", &w[..4]) != 0 {
                S_OK
            } else {
                E_FAIL
            }
        }
        // SetOverlayImage(image, overlay 1 to 4)
        "OTW_IL_SetOverlayImage" => {
            let (image, overlay) = (a(1) as i32, a(2) as usize);
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&this).expect("a list");
            match list.overlays.get_mut(overlay.wrapping_sub(1)) {
                Some(slot) => {
                    *slot = image as i16;
                    S_OK
                }
                None => E_INVALIDARG,
            }
        }
        "OTW_IL_GetOverlayImage" => {
            let overlay = a(1) as usize;
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&this).and_then(|l| l.overlays.get(overlay.wrapping_sub(1)).copied());
            match image {
                Some(image) => {
                    put(memory, w[2], i32::from(image) as u32);
                    S_OK
                }
                None => E_INVALIDARG,
            }
        }
        // Draw(&IMAGELISTDRAWPARAMS)
        "OTW_IL_Draw" => {
            if api(ctx, memory, "ImageList_DrawIndirect", &w[1..2]) != 0 {
                S_OK
            } else {
                E_INVALIDARG
            }
        }
        // Remove(index or -1 for all)
        "OTW_IL_Remove" => {
            if a(1) != u32::MAX && !has_image(ctx, this, a(1)) {
                E_INVALIDARG
            } else {
                api(ctx, memory, "ImageList_Remove", &w[..2]);
                S_OK
            }
        }
        // GetIcon(index, flags, &icon)
        "OTW_IL_GetIcon" => {
            let icon = if has_image(ctx, this, a(1)) { api(ctx, memory, "ImageList_GetIcon", &w[..3]) } else { 0 };
            if icon == 0 {
                E_INVALIDARG
            } else {
                write_ptr(memory, w[3], u64::from(icon));
                S_OK
            }
        }
        // GetImageInfo(index, &IMAGEINFO)
        "OTW_IL_GetImageInfo" => {
            if w[2] != 0 && has_image(ctx, this, a(1)) && api(ctx, memory, "ImageList_GetImageInfo", &w[..3]) != 0 {
                S_OK
            } else {
                E_POINTER
            }
        }
        // GetImageRect(index, &RECT)
        "OTW_IL_GetImageRect" => match image_rect(ctx, this, a(1)).filter(|_| has_image(ctx, this, a(1)) && w[2] != 0) {
            Some(rect) => {
                let bytes: Vec<u8> = [rect.left, rect.top, rect.right, rect.bottom].iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(w[2], &bytes);
                S_OK
            }
            None => E_FAIL,
        },
        // Copy(destination index, source list, source index, ILCF_MOVE 0
        // or ILCF_SWAP 1): within the one list.
        "OTW_IL_Copy" => {
            let (to, from, swap) = (a(1) as usize, a(3) as usize, a(4) & 1 != 0);
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&this).expect("a list");
            if a(2) != this || to >= list.images.len() || from >= list.images.len() {
                E_INVALIDARG
            } else {
                if swap {
                    list.images.swap(to, from);
                } else {
                    list.images[to] = list.images[from].clone();
                }
                S_OK
            }
        }
        // Clone(riid, &out): a new list of the same images.
        "OTW_IL_Clone" => {
            let comctl6 = crate::win32::uxtheme::themed(ctx);
            let copy = ctx.shared.borrow().ext.get::<ImageLists>().get(&this).map(|l| l.duplicated(comctl6)).expect("a list");
            let list = add_image_list(ctx, memory, copy);
            if list == 0 {
                if w[2] != 0 {
                    write_ptr(memory, w[2], 0);
                }
                E_FAIL
            } else {
                let hr = query(ctx, memory, list, w[1], w[2]);
                release(ctx, list);
                hr
            }
        }
        "OTW_IL_GetIconSize" => {
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&this).map(|l| (l.width, l.height)).expect("a list");
            if w[1] == 0 || w[2] == 0 {
                E_POINTER
            } else {
                put(memory, w[1], size.0 as u32);
                put(memory, w[2], size.1 as u32);
                S_OK
            }
        }
        "OTW_IL_SetIconSize" => {
            api(ctx, memory, "ImageList_SetIconSize", &w[..3]);
            S_OK
        }
        "OTW_IL_GetImageCount" => {
            let count = image_count(ctx, this).unwrap_or(0) as u32;
            if put(memory, w[1], count) { S_OK } else { E_POINTER }
        }
        "OTW_IL_SetImageCount" => {
            if api(ctx, memory, "ImageList_SetImageCount", &w[..2]) != 0 {
                S_OK
            } else {
                E_FAIL
            }
        }
        // SetBkColor(colour, &previous)
        "OTW_IL_SetBkColor" => {
            let previous = api(ctx, memory, "ImageList_SetBkColor", &w[..2]);
            put(memory, w[2], previous);
            S_OK
        }
        "OTW_IL_GetBkColor" => {
            let colour = api(ctx, memory, "ImageList_GetBkColor", &w[..1]);
            if put(memory, w[1], colour) { S_OK } else { E_POINTER }
        }
        // GetItemFlags(index, &flags): ILIF_ALPHA for a 32-bit list's
        // images (Windows gave it for one).
        "OTW_IL_GetItemFlags" => {
            let flags = ctx.shared.borrow().ext.get::<ImageLists>().get(&this).map_or(0, |l| l.flags);
            put(memory, w[2], u32::from(flags & 0xFE == 0x20));
            S_OK
        }
        // IImageList2::Initialize(cx, cy, flags, initial, grow): the list
        // made anew (ImageList_CoCreateInstance's is 0 x 0 until then).
        "OTW_IL_Initialize" => {
            let (cx, cy, flags) = (a(1) as i32, a(2) as i32, a(3));
            if cx <= 0 || cy <= 0 || (flags & !0xFE & !0x0007_A901) != 0 {
                E_INVALIDARG
            } else if !valid_depth(flags) {
                0x8007_000E // E_OUTOFMEMORY
            } else {
                let made = ImageList::new(cx, cy, flags, a(4), a(5));
                ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(this, made);
                S_OK
            }
        }
        // Merging, dragging and IImageList2's callbacks, original sizes
        // and statistics are not served.
        _ => E_NOTIMPL,
    };
    ok(hr)
}
