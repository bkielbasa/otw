//! More of COMCTL32: image lists, the toolbar (`ToolbarWindow32`), the
//! status bar (`msctls_statusbar32`), window subclassing
//! (`SetWindowSubclass`), and the icon drawing USER32 functions image lists
//! build on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{
        gdi::{self, sys_color},
        gfx::{Rect, Rgb, Surface},
        icon::{draw_image, icon_image, IconImage},
        unicode, user, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
    },
};

mod imagelist;
pub mod imagelist_com;
mod imagelist_draw;
pub mod list_image;
mod subclass;
mod toolbar;
mod toolbar_bitmaps;
#[cfg(test)]
mod toolbar_bitmaps_tests;
mod toolbar_paint;
mod toolbar_proc;
mod statusbar;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod imagelist_tests;
#[cfg(test)]
mod imagelist_alpha_tests;
#[cfg(test)]
mod imagelist_partial_alpha_tests;
#[cfg(test)]
mod imagelist_ddb_tests;
#[cfg(test)]
mod imagelist_colortable_tests;
#[cfg(test)]
mod item_text_high_tests;
#[cfg(test)]
pub(crate) mod bars_high_tests;
#[cfg(test)]
mod api_high_tests;
#[cfg(test)]
mod icon_info_high_tests;
#[cfg(test)]
mod subclass_tests;
#[cfg(test)]
mod statusbar_tests;
#[cfg(test)]
mod statusbar_icon_tests;
#[cfg(test)]
mod statusbar_icon_planes_tests;
#[cfg(test)]
mod statusbar_owner_tests;
#[cfg(test)]
mod statusbar_grip_tests;
#[cfg(test)]
mod toolbar_label_tests;
#[cfg(test)]
mod toolbar_draw_tests;
#[cfg(test)]
mod toolbar_size_tests;
#[cfg(test)]
mod toolbar_string_tests;
#[cfg(test)]
mod toolbar_width_tests;
#[cfg(test)]
mod toolbar_tests_2236;
#[cfg(test)]
mod toolbar_tests_2741;
#[cfg(test)]
mod toolbar_style_tests;
#[cfg(test)]
mod system_lists_tests;
// The bars as the three-way comparison found them (#2222).
mod toolbar_mouse;
mod statusbar_mouse;
#[cfg(test)]
mod bars_2222_tests;
pub use self::{imagelist::*, imagelist_draw::draw_list_image, list_image::ListImage, subclass::*, toolbar::*, toolbar_proc::*, statusbar::*};
use self::{imagelist_draw::draw_listed, toolbar_paint::*};

const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InitCommonControls" => 0,
        "ImageList_GetImageCount" | "ImageList_Destroy" | "ImageList_Read" | "ImageList_DrawIndirect" | "ImageList_Duplicate" => 1,
        "ImageList_SetOverlayImage" => 3,
        "ImageList_Copy" => 5,
        "ImageList_Merge" => 6,
        "ImageList_Write" => 2,
        "ImageList_WriteEx" => 3,
        "ImageList_ReadEx" => 4,
        "ImageList_SetImageCount" | "ImageList_Remove" | "ImageList_SetBkColor" => 2,
        "ImageList_GetBkColor" => 1,
        "ImageList_Add" | "ImageList_AddMasked" | "ImageList_ReplaceIcon" | "ImageList_GetIconSize"
        | "RemoveWindowSubclass" | "ImageList_GetIcon" | "ImageList_SetIconSize" | "ImageList_GetImageInfo" => 3,
        "ImageList_Replace" | "SetWindowSubclass" | "DefSubclassProc" | "CreateStatusWindowW"
        | "CreateStatusWindowA" | "DrawIcon" | "GetWindowSubclass" => 4,
        "ImageList_Create" => 5,
        "ImageList_Draw" => 6,
        "ImageList_LoadImageW" | "ImageList_LoadImageA" => 7,
        "DrawIconEx" => 9,
        "ImageList_DrawEx" => 10,
        "CreateToolbarEx" => 13,
        "CreateUpDownControl" => 12,
        "GetIconInfo" | "GetIconInfoExW" | "GetIconInfoExA" => 2,
        "OTW_SubclassProc" | "OTW_ToolbarProc" | "OTW_StatusProc" => 4,
        _ => return imagelist_com::arg_count(name),
    })
}

/// COMCTL32 functions exported only by ordinal.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("comctl32.dll") {
        return None;
    }
    Some(match ordinal {
        16 => "CreateUpDownControl",
        17 => "InitCommonControls",
        // (Version 6's task dialog, #887.)
        344 => "TaskDialog",
        345 => "TaskDialogIndirect",
        410 => "SetWindowSubclass",
        411 => "GetWindowSubclass",
        412 => "RemoveWindowSubclass",
        413 => "DefSubclassProc",
        _ => return None,
    })
}

// ── Functions ───────────────────────────────────────────────────────────

/// CreateWindowExA through the USER32 dispatcher, with an ANSI class name.
fn create_window(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    class: &str,
    text: &[u8],
    style: u32,
    parent: u32,
    id: u32,
) -> u32 {
    let strings = user::scratch(ctx, (class.len() + text.len() + 2) as u32);
    let _ = memory.write_bytes(strings, &[class.as_bytes(), b"\0", text, b"\0"].concat());
    let text_va = strings + class.len() as u32 + 1;
    let instance = ctx.image_base;
    let args = [0, strings, text_va, style, 0, 0, 0, 0, parent, id, instance, 0];
    let hwnd = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("CreateWindowExA".into()), &args, 0)
        .map(|o| o.value)
        .unwrap_or(0);
    user::free_scratch(ctx, strings);
    hwnd
}

/// The arguments of an ImageList_* call that are its HIMAGELISTs.
fn image_list_args(name: &str) -> &'static [usize] {
    match name {
        "ImageList_Copy" => &[0, 2],
        "ImageList_Merge" => &[0, 3],
        "ImageList_Destroy" | "ImageList_GetImageCount" | "ImageList_SetImageCount" | "ImageList_Remove"
        | "ImageList_GetIconSize" | "ImageList_SetIconSize" | "ImageList_GetBkColor" | "ImageList_SetBkColor"
        | "ImageList_Add" | "ImageList_AddMasked" | "ImageList_Replace" | "ImageList_ReplaceIcon"
        | "ImageList_GetIcon" | "ImageList_Duplicate" | "ImageList_SetOverlayImage" | "ImageList_GetImageInfo"
        | "ImageList_Draw" | "ImageList_DrawEx" | "ImageList_Write" | "ImageList_WriteEx" => &[0],
        _ => &[],
    }
}

/// `args` with each HIMAGELIST of the call that is above 4 GiB as 0, or
/// None when there is none such.
fn foreign_image_lists(ctx: &ApiContext, name: &str, args: &[u32]) -> Option<Vec<u32>> {
    let positions = image_list_args(name);
    let high: Vec<usize> = positions.iter().copied().filter(|&i| crate::win32::x64::whole_arg(ctx, args, i) > u64::from(u32::MAX)).collect();
    if high.is_empty() {
        return None;
    }
    let mut own = args.to_vec();
    for i in high {
        own[i] = 0;
    }
    Some(own)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    if imagelist_com::arg_count(name).is_some() {
        return imagelist_com::dispatch(ctx, memory, name, args);
    }
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // A 64-bit program's HIMAGELIST above 4 GiB is none of OTW's lists
    // (they are below): the call goes on with no list (0), answered as for
    // one it does not know, not with the list at its low half (Round 20 of
    // #2028).
    let foreign;
    let args = match foreign_image_lists(ctx, name, args) {
        Some(own) => {
            foreign = own;
            &foreign[..]
        }
        None => args,
    };
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "InitCommonControls" => ok(0),
        "OTW_SubclassProc" => ok(subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_ToolbarProc" => ok(toolbar_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_StatusProc" => ok(status_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        // (hwnd, procedure, id, reference data): the id and the data
        // pointer-sized.
        "SetWindowSubclass" => {
            let (id, data) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 3));
            ok(set_subclass(ctx, args[0], args[1], id, data))
        }
        "RemoveWindowSubclass" => ok(remove_subclass(ctx, args[0], args[1], crate::win32::x64::whole_arg(ctx, args, 2))),
        "GetWindowSubclass" => {
            let id = crate::win32::x64::whole_arg(ctx, args, 2);
            let data = ctx
                .shared
                .borrow()
                .gui
                .ext
                .get::<crate::win32::comctl32::Controls>()
                .subclasses
                .get(&args[0])
                .and_then(|s| s.chain.iter().find(|(p, i, _)| *p == args[1] && *i == id).map(|e| e.2));
            // (The out whole, #2028.)
            let out = crate::win32::x64::whole_arg(ctx, args, 3);
            if out != 0 {
                let _ = memory.write_ptr_at(out, data.unwrap_or(0));
            }
            ok(u32::from(data.is_some()))
        }
        "DefSubclassProc" => ok(def_subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "ImageList_Write" | "ImageList_WriteEx" | "ImageList_Read" | "ImageList_ReadEx" => {
            crate::win32::imagelist_stream::dispatch(ctx, memory, name, args).and_then(|value| ok(value))
        }
        "ImageList_Create" => {
            let (cx, cy, flags) = (args[0] as i32, args[1] as i32, args[2]);
            if cx <= 0 || cy <= 0 || !valid_flags(flags, crate::win32::uxtheme::themed(ctx)) {
                return ok(0);
            }
            ok(add_image_list(ctx, memory, ImageList::new(cx, cy, flags, args[3], args[4])))
        }
        "ImageList_Destroy" => ok(imagelist_com::destroy(ctx, args[0])),
        "ImageList_GetImageCount" => ok(ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| l.images.len() as u32).unwrap_or(0)),
        "ImageList_SetImageCount" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            if !images_fit(list.width, list.height, args[1] as usize) {
                return ok(0);
            }
            let fill = if list.flags & ILC_MASK == 0 && !list.deep() { list.opaque_zero() } else { list.blank() };
            list.images.resize(args[1] as usize, fill);
            list.max = args[1] + 1;
            ok(1)
        }
        "ImageList_Remove" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            if args[1] as i32 == -1 {
                list.clear();
            } else if (args[1] as usize) < list.images.len() {
                list.images.remove(args[1] as usize);
            }
            ok(1)
        }
        "ImageList_GetIconSize" => {
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height));
            let Some((w, h)) = size else { return ok(0) };
            // (The two outs whole, #2028.)
            let _ = memory.write_u32_at(crate::win32::x64::whole_arg(ctx, args, 1), w as u32);
            let _ = memory.write_u32_at(crate::win32::x64::whole_arg(ctx, args, 2), h as u32);
            ok(1)
        }
        "ImageList_SetIconSize" => {
            let comctl6 = crate::win32::uxtheme::themed(ctx);
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            list.set_icon_size(args[1] as i32, args[2] as i32, comctl6);
            ok(1)
        }
        "ImageList_GetBkColor" => ok(ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map_or(CLR_NONE, |l| l.background)),
        "ImageList_SetBkColor" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(CLR_NONE) };
            ok(std::mem::replace(&mut list.background, args[1]))
        }
        "ImageList_Add" | "ImageList_AddMasked" | "ImageList_Replace" => {
            // Add(list, colour, mask), AddMasked(list, colour, key colour),
            // Replace(list, index, colour, mask)
            let (handle, colour_bitmap, extra) = if name == "ImageList_Replace" { (args[0], args[2], args[3]) } else { (args[0], args[1], args[2]) };
            let Some(template) = ctx.shared.borrow().ext.get::<ImageLists>().get(&handle).cloned() else { return ok(u32::MAX) };
            let Some(colour) = gdi::bitmap_pixels(ctx, memory, colour_bitmap) else { return ok(u32::MAX) };
            let dib_palette = (name != "ImageList_Replace").then(|| {
                let shared = ctx.shared.borrow();
                match shared.gdi.objects.get(&colour_bitmap) {
                    Some(gdi::GdiObject::Bitmap(bmp)) => bmp.dib.as_ref().filter(|dib| dib.bpp <= 8).map(|dib| dib.colors.clone()),
                    _ => None,
                }
            }).flatten();
            let (mask, key) = if name == "ImageList_AddMasked" {
                (None, Some(crate::win32::gfx::colorref_to_rgb(extra)))
            } else {
                (if extra != 0 { gdi::bitmap_pixels(ctx, memory, extra) } else { None }, None)
            };
            let themed = crate::win32::uxtheme::themed(ctx);
            let argb = gdi::bitmap_argb(ctx, memory, colour_bitmap);
            let by_alpha = argb.as_ref().and_then(|argb| split_by_alpha(&template, argb, themed, mask.as_ref(), key));
            let images: Vec<ListImage> = if let Some(images) = by_alpha {
                images
            } else {
                let images = split(&template, &colour, mask.as_ref(), key);
                match argb.as_ref().and_then(|argb| over_white(&template, argb, themed)) {
                    Some(flat) => repainted(&template, images, &flat).into_iter().map(Into::into).collect(),
                    None => images.into_iter().map(Into::into).collect(),
                }
            };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&handle).expect("checked above");
            if let Some(colors) = &dib_palette {
                list.adopt_dib_table(colors);
            }
            if name == "ImageList_Replace" {
                let index = args[1] as usize;
                match images.into_iter().next() {
                    Some(image) if index < list.images.len() => {
                        list.put(index, image);
                        ok(1)
                    }
                    _ => ok(0),
                }
            } else {
                ok(list.push(images) as u32)
            }
        }
        "ImageList_LoadImageW" | "ImageList_LoadImageA" => ok(load_image_list(ctx, memory, name.ends_with('W'), args)),
        "ImageList_ReplaceIcon" => {
            // ReplaceIcon(list, index or -1 to add, icon)
            let Some((width, height, deep, masked)) = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height, l.deep(), l.flags & 1 != 0)) else { return ok(u32::MAX) };
            // A program's icon with alpha, with comctl32 6: by its alpha.
            let planes = user::icon_planes::icon_planes(ctx, args[2]).filter(|_| crate::win32::uxtheme::themed(ctx));
            let by_alpha = planes.and_then(|planes| imagelist_draw::icon_with_alpha(&planes, width, height, deep, masked));
            let Some(image) = by_alpha.or_else(|| icon_image(ctx, args[2], width).map(ListImage::from)) else { return ok(u32::MAX) };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]).expect("checked above");
            let index = args[1] as i32;
            if index < 0 || index as usize >= list.images.len() {
                ok(list.push(vec![image]) as u32)
            } else {
                list.put(index as usize, image);
                ok(index as u32)
            }
        }
        "ImageList_GetIcon" => {
            // An icon handle made from the image; one kept by its alpha
            // gets its planes too, drawn by its alpha.
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| Some((l.images.get(args[1] as usize).cloned()?, l.flags & 1 != 0)));
            let Some((image, masked)) = image else { return ok(0) };
            let planes = imagelist_draw::icon_planes_of(&image, masked);
            let handle = {
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.alloc_user_handle();
                shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: image.image.clone(), small: image.image });
                handle
            };
            if let Some(planes) = planes {
                user::icon_planes::remember_icon_planes(ctx, handle, planes);
            }
            ok(handle)
        }
        "ImageList_Duplicate" => ok(imagelist_draw::duplicate(ctx, memory, args[0])),
        "ImageList_Copy" => ok(imagelist_draw::copy(ctx, args)),
        "ImageList_Merge" => ok(imagelist_draw::merge(ctx, memory, args)),
        "ImageList_SetOverlayImage" => ok(imagelist_draw::set_overlay(ctx, args)),
        "ImageList_GetImageInfo" => {
            // IMAGEINFO(hbmImage, hbmMask pointer-sized, two ints, the
            // rectangle): no separate bitmaps; the image's place in a
            // column of them, as Windows has it (image 1 of a 16 x 16
            // list at 0,16,16,32, run 51529322496). FALSE for no image.
            // (The IMAGEINFO whole, #2028.)
            let info = crate::win32::x64::whole_arg(ctx, args, 2);
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height, l.images.len()));
            let Some((w, h, _)) = size.filter(|s| (args[1] as usize) < s.2 && info != 0) else { return ok(0) };
            let rect_at = 2 * memory.ptr_size() + 8;
            let _ = memory.write_bytes_at(info, &vec![0u8; rect_at as usize]);
            let top = h.saturating_mul(args[1] as i32);
            let _ = gdi::write_rect_at(memory, info + u64::from(rect_at), Rect::new(0, top, w, top.saturating_add(h)));
            ok(1)
        }
        "ImageList_DrawIndirect" => {
            // (&IMAGELISTDRAWPARAMS): DrawEx of its list, image, DC,
            // place, size, colours and style (WinSCP draws its toolbars
            // with it, #1850). The fields after cbSize: himl and hdcDst
            // pointer-sized, the rest 32 bits. (The structure whole,
            // #2028.)
            let at = crate::win32::x64::whole_arg(ctx, args, 0);
            if at == 0 {
                return ok(0);
            }
            let p = memory.ptr_size();
            let read = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32_at(at + u64::from(offset)).unwrap_or(0);
            // cbSize, himl, i, hdcDst, x, y, cx, cy, xBitmap, yBitmap,
            // rgbBk, rgbFg, fStyle
            let list_at = p; // after cbSize, aligned to a pointer
            let index_at = list_at + p;
            let dc_at = (index_at + 4).next_multiple_of(p);
            let rest = dc_at + p;
            let field = |n: u32| rest + 4 * n;
            // (A himl above 4 GiB is none of OTW's lists: no list, not
            // the one at its low half, Round 20 of #2028.)
            let list = if p == 8 && read(memory, list_at + 4) != 0 { 0 } else { read(memory, list_at) };
            let draw = [
                list,
                read(memory, index_at),
                read(memory, dc_at),
                read(memory, field(0)),
                read(memory, field(1)),
                read(memory, field(2)),
                read(memory, field(3)),
                read(memory, field(6)),
                read(memory, field(7)),
                read(memory, field(8)),
            ];
            // fState and Frame (comctl32 6's, after dwRop; not in an
            // older, shorter structure): ILS_ALPHA draws the image at
            // Frame's opacity (#1907).
            const ILS_ALPHA: u32 = 0x8;
            let size = read(memory, 0);
            // (comctl32 5 leaves it out: il2105.c's indirect-alpha80.)
            let themed = crate::win32::uxtheme::themed(ctx);
            let alpha = if themed && size >= field(12) && read(memory, field(10)) & ILS_ALPHA != 0 { read(memory, field(11)) & 0xFF } else { 255 };
            ok(draw_listed(ctx, memory, "ImageList_DrawEx", &draw, alpha))
        }
        "ImageList_Draw" | "ImageList_DrawEx" => ok(draw_listed(ctx, memory, name, args, 255)),
        "DrawIcon" => {
            // An icon or cursor with planes (made or loaded): AND, then
            // XOR, at the system's icon size (#2081, #2106).
            let drawn = user::icon_planes::draw_icon(ctx, memory, args[0], args[1] as i32, args[2] as i32, args[3], (32, 32), user::icon_planes::DI_NORMAL);
            if let Some(image) = icon_image(ctx, args[3], 32).filter(|_| !drawn) {
                draw_image(ctx, memory, args[0], args[1] as i32, args[2] as i32, &image, None, false);
            }
            ok(1)
        }
        "DrawIconEx" => {
            // DrawIconEx(dc, x, y, icon, cx, cy, step, background brush, flags)
            // A 0 width or height: the system's icon size with
            // DI_DEFAULTSIZE (8), else the icon's own (a 16 x 16 handle,
            // as ExtractIconEx's small ones, stays 16 x 16).
            const DI_DEFAULTSIZE: u32 = 0x0008;
            let (cx, cy) = (args[4] as i32, args[5] as i32);
            let default = args[8] & DI_DEFAULTSIZE != 0;
            let side = |given: i32, own: i32| if given > 0 { given } else if default { 32 } else { own };
            // An icon or cursor with planes (made or loaded): by DI_MASK
            // and DI_IMAGE (#2081, #2106).
            if user::icon_planes::draw_icon(ctx, memory, args[0], args[1] as i32, args[2] as i32, args[3], (cx, cy), args[8]) {
                return ok(1);
            }
            let image = match (cx > 0, default) {
                (true, _) => icon_image(ctx, args[3], cx),
                (false, true) => icon_image(ctx, args[3], 32),
                (false, false) => ctx.shared.borrow().gui.icons.get(&args[3]).map(|icon| icon.large.clone()),
            };
            if let Some(image) = image {
                let size = (side(cx, image.width), side(cy, image.height));
                draw_image(ctx, memory, args[0], args[1] as i32, args[2] as i32, &image, Some(size), false);
            }
            ok(1)
        }
        "GetIconInfoExW" | "GetIconInfoExA" => {
            // ICONINFOEX: of an icon or cursor with planes (#2106).
            let out = crate::win32::x64::whole_arg(ctx, args, 1);
            ok(user::icon_planes::icon_info(ctx, memory, args[0], out, Some(name.ends_with('W'))) as u32)
        }
        "GetIconInfo" => {
            // ICONINFO: fIcon, hotspot, mask and colour bitmaps (64-bit:
            // the bitmaps pointer-sized, at 16 and 24). Of an icon or
            // cursor with planes, them as it was made or loaded with
            // (#2106); else the icon's own (large) image, not its small
            // one. (The ICONINFO whole.)
            let out = crate::win32::x64::whole_arg(ctx, args, 1);
            if user::icon_planes::icon_info(ctx, memory, args[0], out, None) {
                return ok(1);
            }
            let large = ctx.shared.borrow().gui.icons.get(&args[0]).map(|icon| icon.large.clone());
            let Some(image) = large.or_else(|| icon_image(ctx, args[0], 0)) else { return ok(0) };
            let mut colour = Surface::new(image.width, image.height, 24);
            let mut mask = Surface::new(image.width, image.height, 1);
            for y in 0..image.height {
                for x in 0..image.width {
                    match image.pixels[(y * image.width + x) as usize] {
                        Some(value) => colour.put(x, y, value),
                        None => mask.put(x, y, 0xFF_FFFF),
                    }
                }
            }
            let mask = gdi::insert_bitmap(ctx, mask);
            let colour = gdi::insert_bitmap(ctx, colour);
            let (x, y) = ((image.width / 2) as u32, (image.height / 2) as u32);
            let bytes: Vec<u8> = if memory.ptr_size() == 8 {
                [1, x, y, 0].iter().flat_map(|v| v.to_le_bytes()).chain([u64::from(mask), u64::from(colour)].iter().flat_map(|v| v.to_le_bytes())).collect()
            } else {
                [1, x, y, mask, colour].iter().flat_map(|v| v.to_le_bytes()).collect()
            };
            let _ = memory.write_bytes_at(out, &bytes);
            ok(1)
        }
        "CreateStatusWindowW" | "CreateStatusWindowA" => {
            // CreateStatusWindow(style, text, parent, id)
            let text = read_units(memory, crate::win32::x64::whole_arg(ctx, args, 1), name.ends_with('W'));
            let hwnd = create_window(ctx, memory, "msctls_statusbar32", &[], args[0], args[2], args[3]);
            if hwnd != 0 && !text.is_empty() {
                with_status(ctx, hwnd, |s| s.texts.insert(0, (text, 0)));
            }
            ok(hwnd)
        }
        "CreateUpDownControl" => ok(crate::win32::updown::create_updown_control(ctx, memory, args)),
        "CreateToolbarEx" => {
            // CreateToolbarEx(parent, style, id, bitmaps, bitmap instance,
            // bitmap id, buttons, button count, button cx, cy, bitmap cx, cy, struct size)
            let hwnd = create_window(ctx, memory, "ToolbarWindow32", &[], args[1], args[0], args[2]);
            if hwnd == 0 {
                return ok(0);
            }
            if args[10] != 0 || args[11] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x420, 0, (args[10] & 0xFFFF) | (args[11] << 16));
            }
            if args[8] != 0 || args[9] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x41F, 0, (args[8] & 0xFFFF) | (args[9] << 16));
            }
            // The TBADDBITMAP of OTW's: hInst and nID pointer-sized, whole
            // (a 64-bit program's HINST_COMMCTRL is -1 in all 64 bits:
            // written as two 32-bit halves, TB_ADDBITMAP read neither,
            // #2028).
            let buttons = crate::win32::x64::whole_arg(ctx, args, 6);
            let (instance, id) = (crate::win32::x64::whole_arg(ctx, args, 4), crate::win32::x64::whole_arg(ctx, args, 5));
            if args[3] != 0 {
                let block = user::scratch(ctx, 16);
                let size = memory.ptr_size();
                let _ = memory.write_ptr(block, instance);
                let _ = memory.write_ptr(block + size, id);
                crate::win32::x64::with_whole(ctx, &[], || toolbar_proc(ctx, memory, hwnd, 0x413, args[3], block));
                user::free_scratch(ctx, block);
            }
            // The program's TBBUTTONs whole, as TB_ADDBUTTONS takes them
            // from a call relaying them.
            if buttons != 0 && args[7] != 0 {
                crate::win32::x64::with_whole(ctx, &[0x414, u64::from(args[7]), buttons], || toolbar_proc(ctx, memory, hwnd, 0x414, args[7], buttons as u32));
            }
            auto_size(ctx, memory, hwnd);
            ok(hwnd)
        }
        _ => None,
    }
}

