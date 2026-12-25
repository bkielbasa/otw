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
        unicode, user, ApiContext, ApiOutcome, GuestMemory,
    },
};

mod imagelist;
pub mod imagelist_com;
mod subclass;
mod toolbar;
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
mod item_text_high_tests;
#[cfg(test)]
mod bars_high_tests;
#[cfg(test)]
mod icon_info_high_tests;
#[cfg(test)]
mod subclass_tests;
#[cfg(test)]
mod statusbar_tests;
#[cfg(test)]
mod statusbar_icon_tests;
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
mod system_lists_tests;
pub use self::{imagelist::*, subclass::*, toolbar::*, toolbar_proc::*, statusbar::*};
use self::toolbar_paint::*;

const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InitCommonControls" => 0,
        "ImageList_GetImageCount" | "ImageList_Destroy" | "ImageList_Read" | "ImageList_DrawIndirect" => 1,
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

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    if imagelist_com::arg_count(name).is_some() {
        return imagelist_com::dispatch(ctx, memory, name, args);
    }
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "InitCommonControls" => ok(0),
        "OTW_SubclassProc" => ok(subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_ToolbarProc" => ok(toolbar_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_StatusProc" => ok(status_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        // (hwnd, procedure, id, reference data): the id and the data
        // pointer-sized.
        "SetWindowSubclass" => {
            let (id, data) = (crate::win32::x64::whole(ctx, args[2]), crate::win32::x64::whole(ctx, args[3]));
            ok(set_subclass(ctx, args[0], args[1], id, data))
        }
        "RemoveWindowSubclass" => ok(remove_subclass(ctx, args[0], args[1], crate::win32::x64::whole(ctx, args[2]))),
        "GetWindowSubclass" => {
            let id = crate::win32::x64::whole(ctx, args[2]);
            let data = ctx
                .shared
                .borrow()
                .gui
                .ext
                .get::<crate::win32::comctl32::Controls>()
                .subclasses
                .get(&args[0])
                .and_then(|s| s.chain.iter().find(|(p, i, _)| *p == args[1] && *i == id).map(|e| e.2));
            if args[3] != 0 {
                let _ = memory.write_ptr(args[3], data.unwrap_or(0));
            }
            ok(u32::from(data.is_some()))
        }
        "DefSubclassProc" => ok(def_subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "ImageList_Write" | "ImageList_WriteEx" | "ImageList_Read" | "ImageList_ReadEx" => {
            crate::win32::imagelist_stream::dispatch(ctx, memory, name, args).and_then(|value| ok(value))
        }
        "ImageList_Create" => ok(add_image_list(ctx, memory, ImageList::new(args[0] as i32, args[1] as i32, args[2], args[3], args[4]))),
        "ImageList_Destroy" => ok(imagelist_com::destroy(ctx, args[0])),
        "ImageList_GetImageCount" => ok(ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| l.images.len() as u32).unwrap_or(0)),
        "ImageList_SetImageCount" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            if !images_fit(list.width, list.height, args[1] as usize) {
                return ok(0);
            }
            let blank = list.blank();
            list.images.resize(args[1] as usize, blank);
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
            let _ = memory.write_u32(args[1], w as u32);
            let _ = memory.write_u32(args[2], h as u32);
            ok(1)
        }
        "ImageList_SetIconSize" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            list.width = args[1] as i32;
            list.height = args[2] as i32;
            list.images.clear();
            list.max = list.initial + 1;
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
            let by_alpha = gdi::bitmap_argb(ctx, memory, colour_bitmap).and_then(|argb| split_by_alpha(&template, &argb, crate::win32::uxtheme::themed(ctx)));
            let images = if let Some(images) = by_alpha {
                images
            } else if name == "ImageList_AddMasked" {
                split(&template, &colour, None, Some(extra & 0xFF_FFFF))
            } else {
                let mask = if extra != 0 { gdi::bitmap_pixels(ctx, memory, extra) } else { None };
                split(&template, &colour, mask.as_ref(), None)
            };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&handle).expect("checked above");
            if name == "ImageList_Replace" {
                let index = args[1] as usize;
                match (images.into_iter().next(), list.images.get_mut(index)) {
                    (Some(image), Some(slot)) => {
                        *slot = image;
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
            let Some(width) = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| l.width) else { return ok(u32::MAX) };
            let Some(image) = icon_image(ctx, args[2], width) else { return ok(u32::MAX) };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]).expect("checked above");
            let index = args[1] as i32;
            if index < 0 || index as usize >= list.images.len() {
                ok(list.push(vec![image]) as u32)
            } else {
                list.images[index as usize] = image;
                ok(index as u32)
            }
        }
        "ImageList_GetIcon" => {
            // An icon handle made from the image.
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| l.images.get(args[1] as usize).cloned());
            let Some(image) = image else { return ok(0) };
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_user_handle();
            shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
            ok(handle)
        }
        "ImageList_GetImageInfo" => {
            // IMAGEINFO(hbmImage, hbmMask pointer-sized, two ints, the
            // rectangle): no separate bitmaps; the image's place in a
            // column of them, as Windows has it (image 1 of a 16 x 16
            // list at 0,16,16,32, run 51529322496). FALSE for no image.
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height, l.images.len()));
            let Some((w, h, _)) = size.filter(|s| (args[1] as usize) < s.2 && args[2] != 0) else { return ok(0) };
            let rect_at = 2 * memory.ptr_size() + 8;
            let _ = memory.write_bytes(args[2], &vec![0u8; rect_at as usize]);
            let top = h.saturating_mul(args[1] as i32);
            let _ = gdi::write_rect(memory, args[2] + rect_at, Rect::new(0, top, w, top.saturating_add(h)));
            ok(1)
        }
        "ImageList_DrawIndirect" => {
            // (&IMAGELISTDRAWPARAMS): DrawEx of its list, image, DC,
            // place, size, colours and style (WinSCP draws its toolbars
            // with it, #1850). The fields after cbSize: himl and hdcDst
            // pointer-sized, the rest 32 bits.
            if args[0] == 0 {
                return ok(0);
            }
            let p = memory.ptr_size();
            let at = args[0];
            let read = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(at + offset).unwrap_or(0);
            // cbSize, himl, i, hdcDst, x, y, cx, cy, xBitmap, yBitmap,
            // rgbBk, rgbFg, fStyle
            let list_at = p; // after cbSize, aligned to a pointer
            let index_at = list_at + p;
            let dc_at = (index_at + 4).next_multiple_of(p);
            let rest = dc_at + p;
            let field = |n: u32| rest + 4 * n;
            let draw = [
                read(memory, list_at),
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
            let alpha = if size >= field(12) && read(memory, field(10)) & ILS_ALPHA != 0 { read(memory, field(11)) & 0xFF } else { 255 };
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
            if args[3] != 0 {
                let block = user::scratch(ctx, 8);
                let _ = memory.write_u32(block, args[4]);
                let _ = memory.write_u32(block + 4, args[5]);
                toolbar_proc(ctx, memory, hwnd, 0x413, args[3], block);
                user::free_scratch(ctx, block);
            }
            if args[6] != 0 && args[7] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x414, args[7], args[6]);
            }
            auto_size(ctx, memory, hwnd);
            ok(hwnd)
        }
        _ => None,
    }
}

/// ImageList_Draw(list, index, dc, x, y, style) or (`name`
/// "ImageList_DrawEx") ImageList_DrawEx(list, index, dc, x, y, dx, dy,
/// bk, fg, style), at the opacity `alpha` (255 opaque; ILS_ALPHA's Frame,
/// #1907): 1 drawn, 0 when the list has no such image.
fn draw_listed(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], alpha: u32) -> u32 {
    let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| Some((l.images.get(args[1] as usize).cloned()?, l.flags)));
    let Some((mut image, flags)) = image else { return 0 };
    // ILC_MIRROR: the images are drawn as they are on a mirrored
    // DC, not reflected (comctl32 5 on Windows Server 2022 and
    // 2025; ILD_MIRROR there changes nothing: the MIRROR guest's
    // "leftovers", run 50496433591, #845).
    if flags & ILC_MIRROR != 0 && ctx.shared.borrow().gdi.dcs.get(&args[2]).is_some_and(|dc| dc.attrs.mirrored()) {
        image = reflected(&image);
    }
    // ILD_MASK: a list with a mask (ILC_MASK) draws its mask as
    // SRCAND does, black where the image shows and the DC kept
    // where it does not; one without a mask draws its image (#1880:
    // scripts/windows-oracle/winscp1878.c's mask1880 lines, Server
    // 2025 and 2022). The Delphi VCL draws an image so into a
    // monochrome bitmap to make the mask of the copy it puts on a
    // button (WinSCP's Login button), which was drawn whole into
    // it: the copy showed only the image's darkest pixels. (Windows'
    // mask of alpha images added without one is all black, their
    // alpha alone making them see-through, which the copy keeps;
    // OTW keeps no alpha in a list, its see-through pixels are the
    // mask here, and the copy is see-through where Windows' is.)
    const ILD_MASK: u32 = 0x10;
    const ILC_MASK: u32 = 0x1;
    let ex = name == "ImageList_DrawEx";
    let style = if ex { args[9] } else { args[5] };
    if style & ILD_MASK != 0 && flags & ILC_MASK != 0 {
        image.pixels.iter_mut().for_each(|pixel| *pixel = pixel.map(|_| 0));
    }
    let size = if ex { Some((args[5] as i32, args[6] as i32)) } else { None };
    crate::win32::icon::draw_image_at(ctx, memory, args[2], args[3] as i32, args[4] as i32, &image, size, false, alpha);
    1
}
