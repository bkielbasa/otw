//! Drawing a list's images (ImageList_Draw, DrawEx, DrawIndirect and the
//! controls that draw from a list), and the functions that make images
//! of others: ImageList_GetIcon, ReplaceIcon's icons with alpha,
//! ImageList_Merge, ImageList_Duplicate, ImageList_Copy and
//! ImageList_SetOverlayImage (measured: `scripts/windows-oracle/il2105.c`,
//! #2105).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_image::{self, drawn, ListImage, Look, ILD_OVERLAYMASK, ILD_TRANSPARENT};
use super::*;

const ILC_MASK: u32 = 0x1;

/// Draw `image` at (x, y) of DC `hdc` with `look`, `size` (nearest
/// neighbour) when given.
#[allow(clippy::too_many_arguments)]
pub fn draw_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, image: &ListImage, size: Option<(i32, i32)>, look: &Look) {
    let (w, h) = size.filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((image.width, image.height));
    gdi::with_dc_in(ctx, memory, hdc, |dctx| dctx.picture_reach(x, y, w, h), |target, dctx| {
        for dy in 0..h {
            for dx in 0..w {
                let (sx, sy) = (dx * image.width / w.max(1), dy * image.height / h.max(1));
                let (px, py) = dctx.pt(x + dx, y + dy);
                let Some(under) = target.surface.get(px, py) else { continue };
                if let Some(value) = drawn(image, (sy * image.width + sx) as usize, (dx, dy), under, look) {
                    target.plot(px, py, value, crate::win32::gfx::R2_COPYPEN);
                }
            }
        }
    });
}

/// Draw a list's image as a control does (ILD_NORMAL; `disabled`: greyed,
/// as OTW greys an image): one kept by its alpha blended by it.
#[allow(clippy::too_many_arguments)]
pub fn draw_list_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, image: &ListImage, disabled: bool) {
    if image.alpha.is_some() && !disabled && crate::win32::uxtheme::themed(ctx) {
        draw_with(ctx, memory, hdc, x, y, image, None, &Look::normal(true));
    } else {
        draw_image(ctx, memory, hdc, x, y, image, None, disabled);
    }
}

/// A COLORREF argument: None for CLR_NONE, `default` for CLR_DEFAULT.
fn colour(value: u32, default: Option<Rgb>) -> Option<Rgb> {
    match value {
        CLR_NONE => None,
        CLR_DEFAULT => default,
        other => Some(crate::win32::gfx::colorref_to_rgb(other)),
    }
}

/// ImageList_Draw(list, index, dc, x, y, style) or (`name`
/// "ImageList_DrawEx") ImageList_DrawEx(list, index, dc, x, y, dx, dy,
/// bk, fg, style), at the opacity `alpha` (255 opaque; ILS_ALPHA's Frame,
/// #1907): 1 drawn, 0 when the list has no such image.
///
/// rgbBk (CLR_DEFAULT: the list's own colour) is drawn under the image
/// unless it is CLR_NONE or the style has ILD_TRANSPARENT; rgbFg
/// (CLR_DEFAULT: the highlight colour) is ILD_BLEND25's and ILD_BLEND50's.
/// INDEXTOOVERLAYMASK(n) draws overlay n's image over it.
pub(super) fn draw_listed(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], alpha: u32) -> u32 {
    let ex = name == "ImageList_DrawEx";
    let style = if ex { args[9] } else { args[5] };
    let overlay = (style & ILD_OVERLAYMASK) >> 8;
    let found = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| {
        let image = l.images.get(args[1] as usize).cloned()?;
        let on_top = (1..=4).contains(&overlay).then(|| l.overlays[overlay as usize - 1]).filter(|&i| i >= 0).and_then(|i| l.images.get(i as usize).cloned());
        let zero = l.table.as_ref().and_then(|t| t.first().copied()).unwrap_or(0);
        Some((image, on_top, l.flags, l.background, zero))
    });
    let Some((mut image, mut on_top, flags, own_background, hidden_colour)) = found else { return 0 };
    // ILC_MIRROR: the images are drawn as they are on a mirrored DC, not
    // reflected (comctl32 5 on Windows Server 2022 and 2025; ILD_MIRROR
    // there changes nothing: the MIRROR guest's "leftovers", run
    // 50496433591, #845).
    if flags & ILC_MIRROR != 0 && ctx.shared.borrow().gdi.dcs.get(&args[2]).is_some_and(|dc| dc.attrs.mirrored()) {
        image = image.reflected();
        on_top = on_top.map(|image| image.reflected());
    }
    // ILD_MASK: a list with a mask (ILC_MASK) draws its mask as SRCAND
    // does, black where the image shows and the DC kept where it does
    // not; one without a mask draws its image (#1880:
    // scripts/windows-oracle/winscp1878.c's mask1880 lines, Server 2025
    // and 2022). The Delphi VCL draws an image so into a monochrome
    // bitmap to make the mask of the copy it puts on a button (WinSCP's
    // Login button). The mask of an image kept by its alpha is the one it
    // was added with (all 0 without one), its alpha alone making it
    // see-through (il2105.c).
    let (bk, fg) = if ex { (args[7], args[8]) } else { (CLR_DEFAULT, CLR_DEFAULT) };
    let own = (own_background != CLR_NONE).then(|| crate::win32::gfx::colorref_to_rgb(own_background));
    let look = Look {
        style: style & !ILD_OVERLAYMASK,
        background: colour(bk, own),
        foreground: colour(fg, Some(sys_color(13))),
        default_foreground: fg == CLR_DEFAULT,
        opacity: alpha.min(255),
        masked: flags & ILC_MASK != 0,
        deep: flags & 0xFE == 0x20,
        comctl6: crate::win32::uxtheme::themed(ctx),
        hidden_colour,
    };
    let size = if ex { Some((args[5] as i32, args[6] as i32)) } else { None };
    let (x, y) = (args[3] as i32, args[4] as i32);
    draw_with(ctx, memory, args[2], x, y, &image, size, &look);
    if let Some(on_top) = on_top {
        draw_with(ctx, memory, args[2], x, y, &on_top, size, &Look { style: look.style | ILD_TRANSPARENT, ..look });
    }
    1
}

/// ImageList_GetIcon of an image kept by its alpha: the icon's planes as
/// Windows makes them, its colour the image's own colours (rounded
/// down) with their alpha, its mask the list's (all 0 without ILC_MASK).
pub(super) fn icon_planes_of(image: &ListImage, masked: bool) -> Option<user::icon_planes::IconPlanes> {
    let alpha = image.alpha.as_ref()?;
    // (0 where the list's mask is 1.)
    let pixels: Vec<u32> = alpha.pixels.iter().zip(&alpha.mask).map(|(&p, &hidden)| if masked && hidden { 0 } else { list_image::unpremultiplied(p) }).collect();
    Some(user::icon_planes::IconPlanes {
        width: image.width,
        height: image.height,
        and: alpha.mask.iter().map(|&hidden| masked && hidden).collect(),
        alpha: pixels.iter().any(|p| p >> 24 != 0),
        image: pixels,
        // (Straight colours, multiplied by their alpha when drawn.)
        premultiplied: false,
        mono: false,
        hot: None,
    })
}

/// ImageList_ReplaceIcon's image of a program's icon with alpha (`planes`
/// a 32-bit colour bitmap with alpha), `width` by `height`: a 32-bit
/// list keeps it by its alpha (its colour premultiplied, its mask the
/// icon's AND mask); another as the icon draws over black, opaque
/// (rounded down: 0x7F204080 is 0x0F1F3F), see-through where the AND mask
/// is 1 in a list with a mask. None: not such an icon.
pub(super) fn icon_with_alpha(planes: &user::icon_planes::IconPlanes, width: i32, height: i32, deep: bool, masked: bool) -> Option<ListImage> {
    // (Any alpha in its colour: a 32-bit one's top byte.)
    if !planes.image.iter().any(|p| p >> 24 != 0) || width <= 0 || height <= 0 || planes.width <= 0 || planes.height <= 0 {
        return None;
    }
    let at = |x: i32, y: i32| ((y * planes.height / height) * planes.width + x * planes.width / width) as usize;
    let points = || (0..height).flat_map(move |y| (0..width).map(move |x| at(x, y)));
    let hidden = |i: usize| masked && planes.and.get(i).copied().unwrap_or(false);
    let colour = |i: usize| planes.image.get(i).copied().unwrap_or(0);
    if deep {
        let pixels = points().map(|i| list_image::premultiplied(colour(i))).collect();
        return Some(ListImage::with_alpha(width, height, pixels, points().map(hidden).collect()));
    }
    let flat = |p: u32| {
        let a = p >> 24;
        [16, 8, 0].iter().fold(0, |all, &shift| all | ((p >> shift & 0xFF) * a / 255) << shift)
    };
    let pixels = points().map(|i| (!hidden(i)).then(|| flat(colour(i)))).collect();
    Some(IconImage { width, height, pixels }.into())
}

/// A premultiplied pixel and its alpha of image `image` at (x, y), as a
/// merge composes them: an image without alpha is opaque where it shows.
fn composed(image: Option<&ListImage>, x: i32, y: i32) -> (u32, u32) {
    let Some(image) = image.filter(|i| x >= 0 && y >= 0 && x < i.width && y < i.height) else { return (0, 0) };
    let at = (y * image.width + x) as usize;
    match &image.alpha {
        Some(alpha) => alpha.pixels.get(at).map_or((0, 0), |&p| (p & 0xFF_FFFF, p >> 24)),
        None => image.pixels.get(at).copied().flatten().map_or((0, 0), |c| (c & 0xFF_FFFF, 255)),
    }
}

/// ImageList_Merge(list1, image1, list2, image2, dx, dy): a new list of
/// one image, image2 drawn over image1 at (dx, dy), as large as both, with
/// a mask (measured: image 0 of il2105.c's over an opaque green one is
/// opaque, 0x80402010 as 0x207008). 0 if either image is not there.
pub(super) fn merge(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let (dx, dy) = (args[4] as i32, args[5] as i32);
    let found = {
        let shared = ctx.shared.borrow();
        let lists = shared.ext.get::<ImageLists>();
        let first = lists.get(&args[0]).and_then(|l| Some((l.images.get(args[1] as usize).cloned()?, l.flags)));
        let second = lists.get(&args[2]).and_then(|l| l.images.get(args[3] as usize).cloned());
        first.zip(second)
    };
    let Some(((first, flags), second)) = found else { return 0 };
    let (left, top) = (dx.min(0), dy.min(0));
    let (right, bottom) = (first.width.max(dx + second.width), first.height.max(dy + second.height));
    let (width, height) = (right - left, bottom - top);
    if !images_fit(width, height, 1) {
        return 0;
    }
    let points = || (0..height).flat_map(move |y| (0..width).map(move |x| (x + left, y + top)));
    let image = if crate::win32::uxtheme::themed(ctx) && (first.alpha.is_some() || second.alpha.is_some()) {
        let pixels = points()
            .map(|(x, y)| {
                let ((c1, a1), (c2, a2)) = (composed(Some(&first), x, y), composed(Some(&second), x - dx, y - dy));
                let a = a2 + (a1 * (255 - a2) + 127) / 255;
                a << 24 | list_image::over(c2, a2, c1)
            })
            .collect();
        let shows = |image: &ListImage, x: i32, y: i32| x >= 0 && y >= 0 && x < image.width && y < image.height && !image.hidden((y * image.width + x) as usize);
        let mask = points().map(|(x, y)| !shows(&first, x, y) && !shows(&second, x - dx, y - dy)).collect();
        ListImage::with_alpha(width, height, pixels, mask)
    } else {
        let pixel = |image: &ListImage, x: i32, y: i32| (x >= 0 && y >= 0 && x < image.width && y < image.height).then(|| image.pixels[(y * image.width + x) as usize]).flatten();
        let pixels = points().map(|(x, y)| pixel(&second, x - dx, y - dy).or_else(|| pixel(&first, x, y))).collect();
        IconImage { width, height, pixels }.into()
    };
    let mut list = ImageList::new(width, height, flags | ILC_MASK, 1, 1);
    list.push(vec![image]);
    add_image_list(ctx, memory, list)
}

/// ImageList_Duplicate(list): a new list of the same images.
pub(super) fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32) -> u32 {
    let comctl6 = crate::win32::uxtheme::themed(ctx);
    let copy = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| l.duplicated(comctl6));
    copy.map_or(0, |copy| add_image_list(ctx, memory, copy))
}

/// ImageList_Copy(destination, index, source, index, ILCF_MOVE 0 or
/// ILCF_SWAP 1): within the one list; FALSE otherwise.
pub(super) fn copy(ctx: &ApiContext, args: &[u32]) -> u32 {
    let (to, from, swap) = (args[1] as usize, args[3] as usize, args[4] & 1 != 0);
    let mut shared = ctx.shared.borrow_mut();
    let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return 0 };
    if args[2] != args[0] || to >= list.images.len() || from >= list.images.len() {
        return 0;
    }
    if swap {
        list.images.swap(to, from);
    } else {
        list.images[to] = list.images[from].clone();
    }
    1
}

/// ImageList_SetOverlayImage(list, image, overlay 1 to 4): FALSE for a
/// list without ILC_MASK (measured) or another overlay.
pub(super) fn set_overlay(ctx: &ApiContext, args: &[u32]) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]).filter(|l| l.flags & ILC_MASK != 0) else { return 0 };
    match list.overlays.get_mut((args[2] as usize).wrapping_sub(1)) {
        Some(slot) => {
            *slot = args[1] as i16;
            1
        }
        None => 0,
    }
}
