//! The STATIC class: text, bitmap and icon statics.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Static ───────────────────────────────────────────────────────────────

pub(super) fn static_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
                return 0;
            };
            let (cw, ch) = client_size(&window);
            let rect = Rect::new(0, 0, cw, ch);
            let kind = window.style & 0x1F;
            select_font(ctx, hwnd, hdc);
            match kind {
                0..=2 | 0xB | 0xC => {
                    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORSTATIC, hdc);
                    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
                        let device = dctx.rect(0, 0, cw, ch);
                        target.fill_rect(
                            device,
                            &fill,
                            gfx::R2_COPYPEN,
                            dctx.brush_origin(),
                            dctx.mono,
                        );
                    });
                    if window.disabled {
                        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                            dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(17));
                        }
                    }
                    let align = match kind {
                        1 => 0x1,
                        2 => 0x2,
                        _ => 0,
                    };
                    // SS_SIMPLE one line (DT_SINGLELINE), SS_LEFTNOWORDWRAP
                    // a line at each LF or CR LF and none broken at a word
                    // (a long one clipped), the rest broken at words too
                    // (DT_WORDBREAK). Windows Server 2022 and 2025,
                    // comctl32 5 and 6 alike (stat2004.c, run 51744336119;
                    // 7-Zip's Copy dialog's three lines, #2004).
                    let wrap = match kind {
                        0xB => 0x20,
                        0xC => 0,
                        _ => 0x10,
                    };
                    let prefix = if window.style & 0x80 != 0 { 0x800 } else { 0 };
                    // (UTF-16: a Unicode program's label whole, #677.)
                    let units = crate::win32::unicode::title_units(&window.title);
                    // SS_SIMPLE is TextOut's line, not kerned, with every
                    // "&" drawn as a character, in comctl32 version 6
                    // always and in user32's static with SS_NOPREFIX;
                    // user32's without it is DrawText's line with the
                    // prefix underlined, as the other statics (#866,
                    // LABELS guest; #890, run 50469340782: "AVATAR &To
                    // office" in DejaVu Sans 16 inks 147 pixels in
                    // version 6, TextOutW's of the whole text, and in
                    // version 5 127 with the underline, or 147 with
                    // SS_NOPREFIX; disabled the same).
                    let text_out = kind == 0xB && (crate::win32::uxtheme::themed(ctx) || prefix != 0);
                    if text_out && crate::win32::ttfont::is_truetype(ctx, hdc) {
                        let color = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.text_color);
                        crate::win32::ttfont::draw_text_in(ctx, memory, hdc, 0, 0, &units, color, Some(rect));
                    } else if text_out {
                        // (A bitmap face's two lines are one.)
                        control_text(ctx, memory, hdc, rect, &units, align | wrap | 0x800 | 0x40);
                    } else {
                        control_text(ctx, memory, hdc, rect, &units, align | wrap | prefix | 0x40);
                    }
                }
                4..=9 => {
                    let color = match kind {
                        4 | 7 => sys_color(6),
                        5 | 8 => sys_color(16),
                        _ => sys_color(20),
                    };
                    with_client(ctx, hwnd, |p| {
                        if kind <= 6 {
                            p.fill(rect, color);
                        } else {
                            p.hline(0, cw, 0, color);
                            p.hline(0, cw, ch - 1, color);
                            p.vline(0, 0, ch, color);
                            p.vline(cw - 1, 0, ch, color);
                        }
                    });
                }
                0x10..=0x12 => {
                    with_client(ctx, hwnd, |p| {
                        if kind != 0x11 {
                            p.hline(0, cw, 0, sys_color(16));
                            p.hline(0, cw, 1, sys_color(20));
                        }
                        if kind != 0x10 {
                            p.vline(0, 0, ch, sys_color(16));
                            p.vline(1, 0, ch, sys_color(20));
                        }
                        if kind == 0x12 {
                            p.sunken(rect);
                        }
                    });
                }
                0xD => {
                    send_draw_item(ctx, memory, window.parent, [5, window.id, 0, 1, 0, hwnd, hdc], (cw, ch));
                }
                0xE => paint_static_bitmap(ctx, memory, &window, hdc),
                3 => paint_static_icon(ctx, memory, &window, hdc),
                _ => {}
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => {
            if window_style(ctx, hwnd) & 0x100 != 0 {
                1
            } else {
                user::HTTRANSPARENT as u32
            }
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            redraw(ctx, hwnd);
            result
        }
        // A static of any kind made with SS_NOTIFY tells its parent
        // (ctl2261.c, #2261); one without says nothing.
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | user::WM_NCLBUTTONDBLCLK => {
            static_says(ctx, memory, hwnd, if msg == WM_LBUTTONDOWN { STN_CLICKED } else { STN_DBLCLK });
            0
        }
        WM_ENABLE => {
            static_says(ctx, memory, hwnd, if wparam != 0 { STN_ENABLE } else { STN_DISABLE });
            redraw(ctx, hwnd);
            0
        }
        WM_CREATE => {
            // SS_SUNKEN is the edge WS_EX_STATICEDGE draws.
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd).filter(|w| w.style & SS_SUNKEN != 0) {
                w.ex_style |= WS_EX_STATICEDGE;
            }
            load_static_image(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // STM_SETICON, and STM_SETIMAGE of a bitmap or an icon: keep the
        // image, answer the one it replaces.
        STM_SETICON | STM_SETIMAGE if msg == STM_SETICON || wparam <= 1 => {
            let image = if msg == STM_SETICON { wparam } else { lparam };
            let previous = ctx
                .shared
                .borrow_mut()
                .gui
                .window_mut(hwnd)
                .map(|w| std::mem::replace(&mut w.control.check, image))
                .unwrap_or(0);
            fit_to_image(ctx, memory, hwnd);
            redraw(ctx, hwnd);
            previous
        }
        // (An SS_BITMAP static has no icon to answer, nor an SS_ICON one a
        // bitmap.)
        STM_GETICON | STM_GETIMAGE if msg == STM_GETICON || wparam <= 1 => {
            let other = if msg == STM_GETICON || wparam == 1 { 0xE } else { 3 };
            ctx.shared.borrow().gui.window(hwnd).filter(|w| w.style & 0x1F != other).map_or(0, |w| w.control.check)
        }
        STM_SETIMAGE | STM_GETIMAGE => 0,
        WM_GETDLGCODE => 0x100,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// SS_NOTIFY: the static tells its parent of clicks and of being enabled.
const SS_NOTIFY: u32 = 0x100;
const SS_SUNKEN: u32 = 0x1000;
const WS_EX_STATICEDGE: u32 = 0x0002_0000;
const STN_CLICKED: u32 = 0;
const STN_DBLCLK: u32 = 1;
const STN_ENABLE: u32 = 2;
const STN_DISABLE: u32 = 3;

/// WM_COMMAND with `code` to the parent of a static that has SS_NOTIFY.
fn static_says(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    if window_style(ctx, hwnd) & SS_NOTIFY != 0 {
        notify_parent(ctx, memory, hwnd, code);
    }
}

/// The size an icon was made with (32 x 32 when it is not known).
fn icon_size(ctx: &ApiContext, icon: u32) -> (i32, i32) {
    crate::win32::user::icon_planes::icon_planes(ctx, icon).map_or((32, 32), |planes| (planes.width, planes.height))
}

/// An SS_BITMAP or SS_ICON static given an image takes its size, inside
/// its border, unless SS_CENTERIMAGE or SS_REALSIZECONTROL keep its own
/// (ctl2261.c, #2261: 60 x 30 given a bitmap 20 x 10 is 20 x 10, 22 x 12
/// with SS_SUNKEN).
fn fit_to_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else { return };
    let image = window.control.check;
    if window.style & 0x240 != 0 || image == 0 {
        return;
    }
    let size = match window.style & 0x1F {
        3 => {
            let known = ctx.shared.borrow().gui.icons.contains_key(&image);
            known.then(|| icon_size(ctx, image))
        }
        0xE => ctx.shared.borrow().gdi.bitmap_surface(image).map(|s| (s.width, s.height)),
        _ => None,
    };
    let Some((width, height)) = size else { return };
    let (cw, ch) = client_size(&window);
    if (width, height) != (cw, ch) {
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, window.width + width - cw, window.height + height - ch, 0x2 | 0x4 | 0x10);
    }
}

pub(super) const STM_SETICON: u32 = 0x0170;
pub(super) const STM_GETICON: u32 = 0x0171;
pub(super) const STM_SETIMAGE: u32 = 0x0172;
pub(super) const STM_GETIMAGE: u32 = 0x0173;

/// An SS_BITMAP static: its bitmap at the top left, stretched over the
/// control with SS_REALSIZECONTROL, centred on the colour of its top-left
/// pixel with SS_CENTERIMAGE.
pub(super) fn paint_static_bitmap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    window: &crate::win32::GuestWindow,
    hdc: u32,
) {
    let Some(source) = ctx
        .shared
        .borrow()
        .gdi
        .bitmap_surface(window.control.check)
        .cloned()
    else {
        return;
    };
    let (cw, ch) = client_size(window);
    let (bw, bh) = (source.width, source.height);
    let (x, y, w, h) = if window.style & 0x40 != 0 {
        (0, 0, cw, ch)
    } else if window.style & 0x200 != 0 {
        ((cw - bw) / 2, (ch - bh) / 2, bw, bh)
    } else {
        (0, 0, bw, bh)
    };
    let backdrop = (window.style & 0x240 == 0x200).then(|| source.get(0, 0)).flatten();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        if let Some(color) = backdrop {
            target.fill_rect(
                dctx.rect(0, 0, cw, ch),
                &gfx::Fill::Solid(color),
                gfx::R2_COPYPEN,
                dctx.brush_origin(),
                dctx.mono,
            );
        }
        let params = gfx::BlitParams {
            dest: dctx.rect(x, y, x + w, y + h),
            src_x: 0,
            src_y: 0,
            src_width: bw,
            src_height: bh,
            rop: 0xCC,
            fill: &dctx.fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    });
}

/// An SS_ICON or SS_BITMAP static made with a resource name for a title
/// ("#103" from a dialog template) loads that icon or bitmap from its
/// module and, unless SS_CENTERIMAGE or SS_REALSIZECONTROL keep its size,
/// takes the image's size.
fn load_static_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let kind = window.style & 0x1F;
    if (kind != 3 && kind != 0xE) || window.title.is_empty() {
        return;
    }
    let name = match window.title.strip_prefix('#').map(str::parse::<u32>) {
        Some(Ok(id)) => user::ResName::Id(id),
        _ => user::ResName::Name(window.title.to_ascii_uppercase()),
    };
    let (image, size) = if kind == 3 {
        match user::load_icon_named(ctx, memory, window.instance, &name) {
            Some(icon) => (icon, Some((32, 32))),
            None => return,
        }
    } else {
        let bitmap = user::load_bitmap_named(ctx, memory, window.instance, &name);
        let size = ctx.shared.borrow().gdi.bitmap_surface(bitmap).map(|s| (s.width, s.height));
        (bitmap, size)
    };
    if image == 0 {
        return;
    }
    let keep_size = window.style & 0x240 != 0;
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.check = image;
        if let (Some((width, height)), false) = (size, keep_size) {
            // The client area takes the image's size; borders stay.
            let (cw, ch) = client_size(w);
            w.width += width - cw;
            w.height += height - ch;
        }
    }
}

/// An SS_ICON static: on its WM_CTLCOLORSTATIC background, the icon at its
/// own size at the top left, stretched over the control with
/// SS_REALSIZECONTROL, centred with SS_CENTERIMAGE.
pub(super) fn paint_static_icon(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    window: &crate::win32::GuestWindow,
    hdc: u32,
) {
    let (cw, ch) = client_size(window);
    let (_, _, fill) = control_colors(ctx, memory, window.hwnd, WM_CTLCOLORSTATIC, hdc);
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        target.fill_rect(dctx.rect(0, 0, cw, ch), &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
    });
    let stretch = window.style & 0x40 != 0;
    let want = if stretch { cw.max(1) } else { icon_size(ctx, window.control.check).0 };
    let Some(image) = crate::win32::icon::icon_image(ctx, window.control.check, want) else {
        return;
    };
    let (w, h) = if stretch { (cw, ch) } else { (image.width, image.height) };
    let (x, y) = if window.style & 0x200 != 0 && !stretch {
        ((cw - w) / 2, (ch - h) / 2)
    } else {
        (0, 0)
    };
    // By its planes where it has them: XOR pixels and alpha (#2111).
    if crate::win32::user::icon_shown::draw_by_planes(ctx, memory, hdc, x, y, window.control.check, (w, h), window.disabled) {
        return;
    }
    crate::win32::icon::draw_image(ctx, memory, hdc, x, y, &image, Some((w, h)), window.disabled);
}
