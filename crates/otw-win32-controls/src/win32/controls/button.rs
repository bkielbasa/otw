//! The BUTTON class: push buttons, check boxes, radio buttons, group boxes and command links.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;

// ── Button ───────────────────────────────────────────────────────────────

/// Draw a button's image (`button_image`) with its top left at (x, y):
/// BM_SETIMAGE's icon or bitmap, or its image list's image for the
/// button's state (the first, when the list has one).
fn draw_button_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, window: &crate::win32::GuestWindow, x: i32, y: i32, disabled: bool) {
    let extras = &window.control.button;
    if let Some(list) = extras.list.filter(|l| l.list != 0) {
        let call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
        let count = call(memory, "ImageList_GetImageCount", &[list.list]);
        let Some((index, alpha)) = list_image_for(count, disabled) else { return };
        if alpha == 255 {
            call(memory, "ImageList_Draw", &[list.list, index, hdc, x as u32, y as u32, 0]);
            return;
        }
        // IMAGELISTDRAWPARAMS (comctl32 6's): cbSize, himl, i, hdcDst
        // (the list and the DC pointer-sized), x, y, cx, cy, xBitmap,
        // yBitmap, rgbBk, rgbFg, fStyle, dwRop, fState, Frame, crEffect.
        let p = memory.ptr_size();
        let dc_at = (2 * p + 4).next_multiple_of(p);
        let rest = dc_at + p;
        let size = (rest + 13 * 4).next_multiple_of(p);
        let block = crate::win32::user::scratch(ctx, size);
        let _ = memory.write_bytes(block, &vec![0; size as usize]);
        let _ = memory.write_u32(block, size);
        let _ = memory.write_u32(block + p, list.list);
        let _ = memory.write_u32(block + 2 * p, index);
        let _ = memory.write_u32(block + dc_at, hdc);
        let _ = memory.write_u32(block + rest, x as u32);
        let _ = memory.write_u32(block + rest + 4, y as u32);
        // ILS_ALPHA, at the opacity in Frame.
        let _ = memory.write_u32(block + rest + 40, 0x8);
        let _ = memory.write_u32(block + rest + 44, alpha);
        call(memory, "ImageList_DrawIndirect", &[block]);
        crate::win32::user::free_scratch(ctx, block);
        return;
    }
    let (kind, handle) = extras.image;
    if kind == IMAGE_ICON {
        let image = ctx.shared.borrow().gui.icons.get(&handle).map(|i| i.large.clone());
        if let Some(image) = image {
            // By its planes where it has them (#2111).
            if !crate::win32::user::icon_shown::draw_by_planes(ctx, memory, hdc, x, y, handle, (image.width, image.height), disabled) {
                crate::win32::icon::draw_image(ctx, memory, hdc, x, y, &image, None, disabled);
            }
        }
        return;
    }
    let Some(source) = gdi::bitmap_argb(ctx, memory, handle) else { return };
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let params = gfx::BlitParams {
            dest: dctx.rect(x, y, x + source.width, y + source.height),
            src_x: 0,
            src_y: 0,
            src_width: source.width,
            src_height: source.height,
            rop: 0xCC,
            fill: &dctx.fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    });
}

/// Which image of a BCM_SETIMAGELIST list of `count` images a button
/// draws, and at what opacity (255 opaque), or none (#1907;
/// `split1867.c` round 3, Server 2025 and 2022): enabled the first;
/// disabled, with one image that one at 128 (half the face shows
/// through: red on #F9F9F9 is #FC7C7C), with four or more the
/// PBS_DISABLED one (the fourth) as it is, with two or three none (there
/// is no fourth to draw).
pub(super) fn list_image_for(count: u32, disabled: bool) -> Option<(u32, u32)> {
    match (disabled, count) {
        (_, 0) => None,
        (false, _) => Some((0, 255)),
        (true, 1) => Some((0, 128)),
        (true, 2 | 3) => None,
        (true, _) => Some((3, 255)),
    }
}

/// Where BUTTON_IMAGELIST_ALIGN_CENTER puts an image `size` in `rect`
/// with margins `m` (left, top, right, bottom): `split1867.c` round 2.
pub(super) fn centered_image_at(rect: Rect, size: (i32, i32), m: [i32; 4]) -> (i32, i32) {
    let x = rect.left + (rect.right - rect.left - size.0 + m[0] - m[2]).div_euclid(2);
    let y = rect.top + m[1] + (rect.bottom - rect.top - m[1] - m[3] - size.1 + 1).div_euclid(2);
    (x, y)
}

/// A push button's face with an image or the shield (#959; `taskdlg.c`
/// round 959, run 50496667160, where the ink fell): with BS_ICON or
/// BS_BITMAP the image alone in the middle; else the image (or the
/// shield, 16 pixels) and the label after it, the two centred together
/// (an image list's margins round its image, its alignment putting it
/// to the right, above or below instead). False when the button has
/// neither, to draw its label alone.
fn paint_push_content(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, window: &crate::win32::GuestWindow, rect: Rect, units: &[u16], offset: i32) -> bool {
    let image = button_image(ctx, window);
    let shield = window.control.button.shield;
    if image.is_none() && !shield {
        return false;
    }
    let disabled = window.disabled;
    let label = without_mnemonic(units);
    let alone = window.style & (BS_ICON | BS_BITMAP) != 0;
    let (lw, lh) = if alone || label.is_empty() {
        (0, 0)
    } else {
        (gdi::draw_text_line_width(ctx, hdc, &label), label_extent(ctx, hdc, &label).1)
    };
    let (cx, cy) = ((rect.left + rect.right) / 2 + offset, (rect.top + rect.bottom) / 2 + offset);
    if let Some(((iw, ih), m, align)) = image {
        let (aw, ah) = (iw + m[0] + m[2], ih + m[1] + m[3]);
        let (ix, iy, label_rect) = match align {
            // BUTTON_IMAGELIST_ALIGN_RIGHT, _TOP, _BOTTOM, _CENTER.
            1 => {
                let left = cx - (lw + aw) / 2;
                (left + lw + m[0], cy - ih / 2, Rect::new(left, rect.top, left + lw, rect.bottom))
            }
            2 => {
                let top = cy - (ah + lh) / 2;
                (cx - iw / 2, top + m[1], Rect::new(rect.left, top + ah, rect.right, top + ah + lh))
            }
            3 => {
                let top = cy - (ah + lh) / 2;
                (cx - iw / 2, top + lh + m[1], Rect::new(rect.left, top, rect.right, top + lh))
            }
            // Centred, its margins moving it (half each, the box's width
            // being the image's and the margins'), the label centred as if
            // there were no image (#1867: WinSCP's Login button, a left
            // margin of -35 and seven blanks before "Login"; `split1867.c`
            // round 2: x = left + (width - image + left margin - right
            // margin) / 2, y alike from the top margin, rounded up).
            4 => {
                let (x, y) = centered_image_at(rect, (iw, ih), m);
                (x + offset, y + offset, rect.offset(offset, offset))
            }
            _ => {
                let left = cx - (lw + aw) / 2;
                (left + m[0], cy - ih / 2, Rect::new(left + aw, rect.top, left + aw + lw, rect.bottom))
            }
        };
        draw_button_image(ctx, memory, hdc, window, ix, iy, disabled);
        if lw > 0 {
            let format = match align {
                2 | 3 => 0x1 | 0x20,
                4 => 0x1 | 0x4 | 0x20,
                _ => 0x4 | 0x20,
            };
            control_text(ctx, memory, hdc, label_rect, units, format);
        }
        return true;
    }
    // The shield, 16 pixels, before the label.
    let left = cx - (LINK_SHIELD + lw) / 2;
    if let Some(icon) = crate::win32::icon::system_icon(32518) {
        crate::win32::icon::draw_image(ctx, memory, hdc, left, cy - LINK_SHIELD / 2, &icon.small, None, disabled);
    }
    if lw > 0 {
        control_text(ctx, memory, hdc, Rect::new(left + LINK_SHIELD, rect.top, left + LINK_SHIELD + lw, rect.bottom), units, 0x4 | 0x20);
    }
    true
}

/// A command link (BS_COMMANDLINK, BS_DEFCOMMANDLINK; #959), as the
/// theme draws one (`taskdlg.c` round 959, run 50496667160): no face
/// until pressed, hot or focused (then the theme's push button's); its
/// arrow (or the shield) 7 from the left, 10 from the top; the title
/// after it in "Segoe UI" 16 pixels in the theme's blue (#0078D7; grey
/// #7E859C disabled), the note below in "Segoe UI" 12 in the button's
/// text colour, both broken into the room left as `command_link_ideal`.
fn paint_command_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, window: &crate::win32::GuestWindow) {
    let (cw, ch) = client_size(window);
    let rect = Rect::new(0, 0, cw, ch);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = window.disabled;
    let pressed = window.control.pressed;
    let extras = window.control.button.clone();
    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
    let hot = window.control.hot;
    let face = (pressed || focused || hot || window.style & 0xF == 0xF)
        .then(|| crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Button, 1, themed_push_state(disabled, pressed, true, hot)))
        .flatten();
    with_client(ctx, hwnd, |p| {
        if let gfx::Fill::Solid(color) = fill {
            p.fill(rect, color);
        }
        if let Some(look) = &face {
            crate::win32::uxtheme::draw::draw(p, look, rect);
        }
    });
    let (glyph, left) = match (extras.no_glyph, extras.shield) {
        (true, _) => (0, LINK_MARGIN),
        (false, true) => (LINK_SHIELD, LINK_MARGIN + LINK_SHIELD + LINK_GAP),
        (false, false) => (LINK_GLYPH, LINK_MARGIN + LINK_GLYPH + LINK_GAP),
    };
    if extras.shield && glyph > 0 {
        if let Some(icon) = crate::win32::icon::system_icon(32518) {
            crate::win32::icon::draw_image(ctx, memory, hdc, LINK_MARGIN, LINK_TOP + 2, &icon.small, None, disabled);
        }
    } else if glyph > 0 {
        // The arrow: a shaft and a head pointing right, in the title's blue.
        let blue = if disabled { 0x7E859C } else { 0x0078D7 };
        with_client(ctx, hwnd, |p| {
            let (x, y) = (LINK_MARGIN, LINK_TOP);
            p.fill(Rect::new(x + 3, y + 9, x + 15, y + 11), blue);
            for d in 0..7 {
                p.fill(Rect::new(x + 9 + d, y + 3 + d, x + 11 + d, y + 5 + d), blue);
                p.fill(Rect::new(x + 9 + d, y + 15 - d, x + 11 + d, y + 17 - d), blue);
            }
        });
    }
    let title = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let (title_font, note_font) = command_link_fonts(ctx);
    let room = (cw - left - LINK_MARGIN).max(1);
    let saved = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| (dc.attrs.font, dc.attrs.text_color));
    let set = |font: u32, color: u32| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
            dc.attrs.text_color = gfx::rgb_to_colorref(color);
        }
    };
    let offset = i32::from(pressed);
    set(title_font, if disabled { 0x7E859C } else { 0x0078D7 });
    let (_, title_lines) = word_wrapped_extent(&|piece: &[u16]| label_extent(ctx, hdc, piece).0, &title, room);
    // DT_WORDBREAK | DT_NOPREFIX | DT_LEFT.
    control_text(ctx, memory, hdc, Rect::new(left + offset, LINK_TOP + offset, cw - LINK_MARGIN + offset, ch), &title, 0x10 | 0x800);
    if !extras.note.is_empty() {
        set(note_font, if disabled { sys_color(17) } else { sys_color(18) });
        let top = LINK_TOP + title_lines * LINK_TITLE_LINE + 1;
        control_text(ctx, memory, hdc, Rect::new(left + offset, top + offset, cw - LINK_MARGIN + offset, ch), &extras.note, 0x10 | 0x800);
    }
    if let (Some((font, color)), Some(dc)) = (saved, ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc)) {
        dc.attrs.font = font;
        dc.attrs.text_color = color;
    }
    if focused {
        with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-3, -3)));
    }
}

pub(super) fn paint_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let kind = window.style & 0xF;
    let (cw, ch) = client_size(&window);
    let rect = Rect::new(0, 0, cw, ch);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = window.disabled;
    // Its label as UTF-16 (the TrueType font draws it whole, #677) and in
    // the code page (the bitmap faces').
    let units = crate::win32::unicode::title_units(&window.title);
    let text = crate::win32::unicode::ansi_per_unit(&units);
    select_font(ctx, hwnd, hdc);
    match kind {
        0xE | 0xF => paint_command_link(ctx, memory, hwnd, hdc, &window),
        0 | 1 | 0xC | 0xD if ctx.shared.borrow().uxtheme.window_themed(hwnd) => {
            // A themed program (comctl32 6): the theme's push button (not
            // in high contrast, nor themed off, #1051); a split button's
            // separator and arrow over it, its label left of them (#1867).
            let split = split_button::is_split(&window).then(|| split_button::layout(&window, true, rect));
            let content = split.map_or(rect, |s| s.content);
            let pressed = window.control.pressed || window.control.check & 0x4 != 0;
            let state = themed_push_state(disabled, pressed, matches!(kind, 1 | 0xD) || focused, window.control.hot);
            let look = crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Button, 1, state);
            let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
            with_client(ctx, hwnd, |p| {
                // The corners show the parent's background.
                if let gfx::Fill::Solid(color) = fill {
                    p.fill(rect, color);
                }
                if let Some(look) = &look {
                    crate::win32::uxtheme::draw::draw(p, look, rect);
                }
                if let Some(split) = &split {
                    split_button::paint_parts(p, split, true, rect, ch, disabled);
                }
            });
            let color = look.map_or(sys_color(18), |look| look.text);
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(color);
            }
            if !paint_push_content(ctx, memory, hdc, &window, content, &units, 0) {
                button_lines::paint_push_label(ctx, memory, hdc, &window, content.inflate(-3, -3), &units, true);
            }
            if focused {
                with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-3, -3)));
            }
        }
        0 | 1 | 0xC | 0xD => {
            let pressed = window.control.pressed || window.control.check & 0x4 != 0;
            let default = matches!(kind, 1 | 0xD);
            let split = split_button::is_split(&window).then(|| split_button::layout(&window, false, split_button::classic_face(cw, ch, default || focused)));
            let content = split.map_or(rect, |s| s.content);
            with_client(ctx, hwnd, |p| {
                p.fill(rect, sys_color(15));
                let mut face = rect;
                if default || focused {
                    p.hline(0, cw, 0, 0);
                    p.hline(0, cw, ch - 1, 0);
                    p.vline(0, 0, ch, 0);
                    p.vline(cw - 1, 0, ch, 0);
                    face = rect.inflate(-1, -1);
                }
                if pressed {
                    p.hline(face.left, face.right, face.top, sys_color(16));
                    p.hline(face.left, face.right, face.bottom - 1, sys_color(16));
                    p.vline(face.left, face.top, face.bottom, sys_color(16));
                    p.vline(face.right - 1, face.top, face.bottom, sys_color(16));
                } else {
                    p.raised_button(face);
                }
                if let Some(split) = &split {
                    split_button::paint_parts(p, split, false, face, ch, disabled);
                }
            });
            let offset = if pressed { 1 } else { 0 };
            let color = if disabled {
                sys_color(16)
            } else {
                sys_color(18)
            };
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(color);
            }
            if !paint_push_content(ctx, memory, hdc, &window, content, &units, offset) {
                let span = split.map_or(rect, |s| Rect::new(if s.part.left == 0 { s.content.left } else { 0 }, 0, if s.part.left == 0 { cw } else { s.content.right }, ch));
                let area = Rect::new(span.left + 4, 3, span.right - 4, ch - 4).offset(offset, offset);
                button_lines::paint_push_label(ctx, memory, hdc, &window, area, &units, false);
            }
            if focused {
                with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-4, -4)));
            }
        }
        7 => {
            // A group box asks WM_CTLCOLORSTATIC, as check boxes and
            // radio buttons do, with comctl32 5 and 6 (tex2219.c, #2219).
            let (text_color, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORSTATIC, hdc);
            let _ = text_color;
            let truetype = control_truetype(ctx, hwnd);
            let face = control_face(ctx, hwnd);
            // The caption's size: in the control's TrueType font, else in
            // its bitmap face.
            let (label_width, label_height) = if truetype {
                label_extent(ctx, hdc, &without_mnemonic(&units))
            } else {
                (user::text_width_in(face, &text), face.height)
            };
            let top = label_height / 2;
            // (The label's background: the brush the parent answered, a
            // dialog's tab-page texture among them, #2219.)
            let label_back = match fill {
                gfx::Fill::Solid(color) => color,
                _ => sys_color(15),
            };
            with_client(ctx, hwnd, |p| {
                // Group boxes are transparent: only the frame and caption.
                let frame = Rect::new(0, top, cw, ch);
                p.hline(frame.left, frame.right - 1, frame.top, sys_color(16));
                p.vline(frame.left, frame.top, frame.bottom - 1, sys_color(16));
                p.hline(frame.left, frame.right - 1, frame.bottom - 2, sys_color(16));
                p.vline(frame.right - 2, frame.top, frame.bottom - 1, sys_color(16));
                p.hline(
                    frame.left + 1,
                    frame.right - 2,
                    frame.top + 1,
                    sys_color(20),
                );
                p.vline(
                    frame.left + 1,
                    frame.top + 1,
                    frame.bottom - 2,
                    sys_color(20),
                );
                p.hline(frame.left, frame.right, frame.bottom - 1, sys_color(20));
                p.vline(frame.right - 1, frame.top, frame.bottom, sys_color(20));
                let width = label_width;
                if width > 0 {
                    p.fill(Rect::new(7, 0, 9 + width + 2, label_height), label_back);
                    if truetype {
                        return;
                    }
                    if disabled {
                        p.disabled_text_in(face, 9, 0, &text);
                    } else {
                        p.mnemonic_text_in(face, 9, 0, &text, sys_color(18));
                    }
                }
            });
            if truetype && label_width > 0 {
                truetype_label(ctx, memory, hdc, Rect::new(9, 0, cw, label_height), &units, 0x20, disabled);
            }
        }
        2 | 3 | 4 | 5 | 6 | 9 => {
            // Check boxes and radio buttons ask WM_CTLCOLORSTATIC, with
            // comctl32 5 and 6 (tex2219.c's sends, #2219).
            let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORSTATIC, hdc);
            let radio = kind == 4 || kind == 9;
            let check = window.control.check & 0x3;
            let pressed = window.control.pressed;
            let lines = button_lines::lines_of(ctx, hdc, &window, &units);
            let box_y = lines.box_y;
            // A themed program (comctl32 6): the theme's box.
            let themed_box = ctx.shared.borrow().uxtheme.window_themed(hwnd).then(|| {
                use crate::win32::uxtheme::look::{look, Class};
                look(Class::Button, if radio { 2 } else { 3 }, themed_check_state(check, pressed, disabled, radio, window.control.hot))
            }).flatten();
            with_client(ctx, hwnd, |p| {
                if let gfx::Fill::Solid(color) = fill {
                    p.fill(rect, color);
                }
                let b = Rect::sized(0, box_y, 13, 13);
                if let Some(look) = &themed_box {
                    crate::win32::uxtheme::draw::draw(p, look, b);
                } else if radio {
                    let face = if pressed || disabled {
                        sys_color(15)
                    } else {
                        sys_color(5)
                    };
                    let rows = [
                        (4, 8),
                        (2, 10),
                        (1, 11),
                        (1, 11),
                        (0, 12),
                        (0, 12),
                        (0, 12),
                        (0, 12),
                        (1, 11),
                        (1, 11),
                        (2, 10),
                        (4, 8),
                    ];
                    for (dy, (x0, x1)) in rows.iter().enumerate() {
                        p.hline(b.left + x0, b.left + x1, b.top + dy as i32, face);
                    }
                    p.hline(b.left + 4, b.left + 8, b.top, sys_color(16));
                    p.hline(b.left + 2, b.left + 4, b.top + 1, sys_color(16));
                    p.hline(b.left + 8, b.left + 10, b.top + 1, sys_color(16));
                    p.vline(b.left, b.top + 4, b.top + 8, sys_color(16));
                    p.vline(b.left + 1, b.top + 2, b.top + 4, sys_color(16));
                    p.vline(b.left + 1, b.top + 8, b.top + 10, sys_color(16));
                    p.hline(b.left + 4, b.left + 8, b.top + 11, sys_color(20));
                    p.vline(b.left + 11, b.top + 4, b.top + 8, sys_color(20));
                    if check != 0 {
                        p.fill(
                            Rect::sized(b.left + 4, b.top + 4, 4, 4),
                            if disabled { sys_color(16) } else { 0 },
                        );
                        p.hline(
                            b.left + 5,
                            b.left + 7,
                            b.top + 3,
                            if disabled { sys_color(16) } else { 0 },
                        );
                        p.hline(
                            b.left + 5,
                            b.left + 7,
                            b.top + 8,
                            if disabled { sys_color(16) } else { 0 },
                        );
                    }
                } else {
                    p.fill(
                        b,
                        if pressed || disabled {
                            sys_color(15)
                        } else {
                            sys_color(5)
                        },
                    );
                    p.sunken(b);
                    if check != 0 {
                        let color = if disabled || check == 2 {
                            sys_color(16)
                        } else {
                            0
                        };
                        for i in 0..3 {
                            p.vline(b.left + 3 + i, b.top + 5 + i, b.top + 8 + i, color);
                        }
                        for i in 0..4 {
                            p.vline(b.left + 6 + i, b.top + 6 - i, b.top + 9 - i, color);
                        }
                    }
                }
            });
            lines.paint(ctx, memory, hwnd, hdc, focused, disabled);
        }
        0xB => {
            // Owner-draw: WM_DRAWITEM to the parent.
            let state = (window.control.pressed as u32)
                | if focused { 0x10 } else { 0 }
                | if disabled { 0x4 } else { 0 };
            send_draw_item(ctx, memory, window.parent, [4, window.id, 0, 1, state, hwnd, hdc], (cw, ch));
        }
        _ => {}
    }
}

/// Whether a button of style `kind` shows the pointer over it: in a
/// themed program (comctl32 6), push buttons, check boxes, radio buttons
/// and command links do (PBS_HOT, CBS_*HOT, RBS_*HOT), as Windows'.
fn hot_tracks(kind: u32) -> bool {
    matches!(kind, 0..=6 | 9 | 0xE | 0xF)
}

/// The pointer moved over a button without the button pressed: a themed
/// one turns hot and asks for WM_MOUSELEAVE (TrackMouseEvent TME_LEAVE, as
/// Windows' buttons do) to turn back.
fn hot_track(ctx: &ApiContext, hwnd: u32, kind: u32) {
    if !crate::win32::uxtheme::themed(ctx) || !hot_tracks(kind) {
        return;
    }
    let turned = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let Some(w) = gui.window_mut(hwnd) else { return };
        if w.disabled || w.control.hot {
            false
        } else {
            w.control.hot = true;
            gui.mouse_leave = hwnd;
            true
        }
    };
    if turned {
        redraw(ctx, hwnd);
    }
}

/// The theme's push button state (BP_PUSHBUTTON): disabled, pressed,
/// defaulted (the default button, or the focused one), normal.
pub fn themed_push_state(disabled: bool, pressed: bool, default: bool, hot: bool) -> i32 {
    if disabled {
        4
    } else if pressed {
        3
    } else if hot {
        2
    } else if default {
        5
    } else {
        1
    }
}

/// The theme's check box or radio button state: unchecked, checked, mixed
/// (check boxes only) x normal, hot, pressed, disabled.
pub fn themed_check_state(check: u32, pressed: bool, disabled: bool, radio: bool, hot: bool) -> i32 {
    let base = match check & 3 {
        0 => 0,
        2 if !radio => 8,
        _ => 4,
    };
    base + if disabled {
        4
    } else if pressed {
        3
    } else if hot {
        2
    } else {
        1
    }
}

pub(super) fn focus_rect(p: &mut Painter<'_>, rect: Rect) {
    for x in rect.left..rect.right {
        if (x + rect.top) % 2 == 0 {
            p.pixel(x, rect.top, 0);
        }
        if (x + rect.bottom - 1) % 2 == 0 {
            p.pixel(x, rect.bottom - 1, 0);
        }
    }
    for y in rect.top..rect.bottom {
        if (rect.left + y) % 2 == 0 {
            p.pixel(rect.left, y, 0);
        }
        if (rect.right - 1 + y) % 2 == 0 {
            p.pixel(rect.right - 1, y, 0);
        }
    }
}

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BM_GETSTATE: u32 = 0x00F2;
const BM_SETSTATE: u32 = 0x00F3;
const BM_SETSTYLE: u32 = 0x00F4;
const BM_CLICK: u32 = 0x00F5;

/// Send a message to `hwnd`, or call `button_proc` when a test made the
/// window without a procedure.
fn send_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if ctx.shared.borrow().gui.wndproc_for(hwnd).is_some() {
        send(ctx, memory, hwnd, msg, wparam, lparam)
    } else {
        button_proc(ctx, memory, hwnd, msg, wparam, lparam)
    }
}

fn button_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (style, parent, check) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| (w.style, w.parent, w.control.check & 3))
        .unwrap_or((0, 0, 0));
    match style & 0xF {
        3 => {
            // (The button's own state: it sends itself no BM_GETCHECK,
            // `bmclick2723.c`.)
            let next = u32::from(check == 0);
            send_button(ctx, memory, hwnd, BM_SETCHECK, next, 0);
        }
        6 => {
            let next = (check + 1) % 3;
            send_button(ctx, memory, hwnd, BM_SETCHECK, next, 0);
        }
        9 => {
            send_button(ctx, memory, hwnd, BM_SETCHECK, 1, 0);
            // Uncheck the other radio buttons of the group.
            for other in radio_group(ctx, parent, hwnd) {
                let radio = other != hwnd
                    && if ctx.shared.borrow().gui.wndproc_for(other).is_some() {
                        send(ctx, memory, other, WM_GETDLGCODE, 0, 0) & 0x40 != 0
                    } else {
                        ctx.shared.borrow().gui.window(other).is_some_and(|w| w.class.eq_ignore_ascii_case("button") && matches!(w.style & 0xF, 4 | 9))
                    };
                if radio {
                    send_button(ctx, memory, other, BM_SETCHECK, 0, 0);
                }
            }
        }
        _ => {}
    }
    redraw(ctx, hwnd);
    notify_parent(ctx, memory, hwnd, BN_CLICKED);
}

/// BM_SETDONTCLICK.
pub(super) const BM_SETDONTCLICK: u32 = 0x00F8;
const BS_NOTIFY: u32 = 0x4000;
const BN_SETFOCUS: u32 = 6;
const BN_KILLFOCUS: u32 = 7;

/// WM_SETFOCUS and WM_KILLFOCUS of a button, as Windows' (`radio2717.c`,
/// #2717): with BS_NOTIFY the parent is told of the focus, and a radio
/// button that is not checked says it was clicked when the focus reaches
/// it other than by the mouse (whose press says so itself). It is the
/// parent that then checks it: Inno Setup's licence page is accepted by
/// Alt+A so, its mnemonic only moving the focus.
fn focus_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, focused: bool) {
    let (style, clicks) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else { return };
        w.control.button.focused = focused;
        let radio = matches!(w.style & 0xF, 4 | 9) && w.control.check & 3 == 0;
        (w.style, focused && radio && !w.control.button.dont_click && !w.control.button.pressing)
    };
    redraw(ctx, hwnd);
    if style & BS_NOTIFY != 0 {
        notify_parent(ctx, memory, hwnd, if focused { BN_SETFOCUS } else { BN_KILLFOCUS });
    }
    if clicks {
        notify_parent(ctx, memory, hwnd, BN_CLICKED);
    }
}

/// A mouse press gives the button the focus; not in a disabled window,
/// behind a modal box (`bmclick2723.c`).
fn focus_by_mouse(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let shut = {
        let shared = ctx.shared.borrow();
        let mut above = shared.gui.window(hwnd).map_or(0, |w| w.parent);
        let mut shut = false;
        while let Some(w) = shared.gui.window(above).filter(|_| !shut) {
            shut = w.disabled;
            above = if w.style & WS_CHILD != 0 { w.parent } else { 0 };
        }
        shut
    };
    if shut {
        return;
    }
    let pressing = |on: bool| {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.button.pressing = on;
        }
    };
    pressing(true);
    set_focus(ctx, memory, hwnd);
    pressing(false);
}

/// Whether BM_CLICK is pressing the button.
fn clicking(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.button.clicking)
}

/// Whether a mouse press holds the capture for the button.
fn held(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.button.held)
}

fn set_held(ctx: &ApiContext, hwnd: u32, on: bool) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.button.held = on;
    }
}

/// The WS_GROUP-delimited group containing `hwnd` among its siblings.
pub(super) fn radio_group(ctx: &ApiContext, parent: u32, hwnd: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let siblings: Vec<u32> = user::children(&shared.gui, parent)
        .into_iter()
        .rev()
        .collect();
    let Some(position) = siblings.iter().position(|h| *h == hwnd) else {
        return vec![hwnd];
    };
    let style = |h: u32| shared.gui.window(h).map(|w| w.style).unwrap_or(0);
    let mut start = position;
    while start > 0 && style(siblings[start]) & WS_GROUP == 0 {
        start -= 1;
    }
    let mut end = position + 1;
    while end < siblings.len() && style(siblings[end]) & WS_GROUP == 0 {
        end += 1;
    }
    siblings[start..end].to_vec()
}

/// BCM_GETIDEALSIZE.
pub(super) const BCM_GETIDEALSIZE: u32 = 0x1601;
/// BCM_SETTEXTMARGIN and BCM_GETTEXTMARGIN (#2091).
pub(super) const BCM_SETTEXTMARGIN: u32 = 0x1604;
pub(super) const BCM_GETTEXTMARGIN: u32 = 0x1605;

/// The lines DrawText breaks `text` into in `room` pixels with
/// DT_WORDBREAK | DT_EDITCONTROL, as DT_CALCRECT measures them: the
/// widest line and how many. Windows' (#908, `taskdlg.c`, run
/// 50481261240, through BCM_GETIDEALSIZE of BS_MULTILINE buttons): a
/// line takes the words that fit; a word wider than the room is cut
/// into pieces of the characters that fit (one at least), and what is
/// left of it starts the next line, which goes on with the next words;
/// a line that ends where a word follows counts the blank after it when
/// that fits too ("nnnnn mm" and "nnnnnn" in 92 pixels: 90 wide, not
/// 85); a line feed ends a line. A blank that ends the text never
/// starts a line of its own: it counts when it fits and hangs past the
/// room when not (#1399, `lv1066.c` round lv1399, run 51094828104,
/// Segoe UI 9 and Tahoma 8: "Item 0 " in 33 to 35 one line 33 wide, in
/// 36 on 36). `width` measures a piece of a line.
pub fn wrapped_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> (i32, i32) {
    wrap_extent(width, text, room, true)
}

/// `wrapped_extent` with DT_CENTER as well (DT_WORDBREAK |
/// DT_EDITCONTROL | DT_CENTER, as a list view's large icon labels are
/// measured): a line broken at a blank never counts the blank, whether
/// it fits or not (#1399, `lv1066.c` round lv1399, run 51094828104, in
/// Segoe UI 9 and Tahoma 8, widths 20 to 80: "Item 0" in 27 to 32 is
/// "Item" / "0", 24 wide, where without DT_CENTER it is 27, "Item "; "aa
/// bb cc" in 29 to 43, 29 not 32). The blank that ends the text counts
/// when it fits, as without DT_CENTER.
pub fn centered_wrapped_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> (i32, i32) {
    wrap_extent(width, text, room, false)
}

fn wrap_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32, broken_blank: bool) -> (i32, i32) {
    let lines = wrapped_lines(width, text, room, broken_blank);
    (lines.iter().map(|(_, width)| *width).max().unwrap_or(0), lines.len() as i32)
}

/// The lines `wrapped_extent` (without `broken_blank`,
/// `centered_wrapped_extent`) counts: where each is in `text`, the blank
/// it was broken at left out, and the width it counts.
pub(super) fn wrapped_lines(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32, broken_blank: bool) -> Vec<(std::ops::Range<usize>, i32)> {
    let (newline, space) = (u16::from(b'\n'), u16::from(b' '));
    let mut lines = Vec::new();
    let mut next = 0;
    for paragraph in text.split(|u| *u == newline) {
        let mut at = next;
        next += paragraph.len() + 1;
        let paragraph = paragraph.strip_suffix(&[u16::from(b'\r')]).unwrap_or(paragraph);
        let end = at + paragraph.len();
        let mut line = at..at;
        for word in paragraph.split(|u| *u == space) {
            let word = at..at + word.len();
            at = word.end + 1;
            // (The words of a line follow each other in the text, a blank
            // between; the blanks a line starts with are left out.)
            let joined = if line.is_empty() { word.clone() } else { line.start..word.end };
            if width(&text[joined.clone()]) <= room {
                line = joined;
                continue;
            }
            if word.is_empty() && word.end == end {
                // The blank that ends the text hangs.
                break;
            }
            if !line.is_empty() {
                let with_blank = width(&text[line.start..line.end + 1]);
                let counted = if broken_blank && with_blank <= room { with_blank } else { width(&text[line.clone()]) };
                lines.push((line, counted));
            }
            // The word alone, cut where it does not fit.
            let mut rest = word;
            while rest.len() > 1 && width(&text[rest.clone()]) > room {
                let fits = (1..rest.len()).take_while(|&n| width(&text[rest.start..rest.start + n]) <= room).last().unwrap_or(1);
                let piece = rest.start..rest.start + fits;
                lines.push((piece.clone(), width(&text[piece])));
                rest.start += fits;
            }
            line = rest;
        }
        let counted = width(&text[line.clone()]);
        lines.push((line, counted));
    }
    lines
}

/// The lines DrawText breaks `text` into in `room` pixels with
/// DT_WORDBREAK alone (no DT_EDITCONTROL), and the widest, as a command
/// link measures its title and note (#959; `taskdlg.c` round 959, run
/// 50496667160, the "command link wrapping" lines): unlike
/// `wrapped_extent` a word wider than the room is not cut but has a
/// line of its own, counted whole; the text's last word, though, counts
/// only the characters of it that fit (two at least: "nnnnnnnnnnnnnnnnnnnnnnnn"
/// alone in 20 pixels is 18 wide, in 16 as wide as it is). A line's
/// blank before the break counts when it fits.
pub fn word_wrapped_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> (i32, i32) {
    let (newline, space) = (u16::from(b'\n'), u16::from(b' '));
    let (mut widest, mut lines) = (0, 0);
    let paragraphs: Vec<&[u16]> = text.split(|u| *u == newline).collect();
    for (p, paragraph) in paragraphs.iter().enumerate() {
        let paragraph = paragraph.strip_suffix(&[u16::from(b'\r')]).unwrap_or(paragraph);
        let words: Vec<&[u16]> = paragraph.split(|u| *u == space).collect();
        let mut line: Vec<u16> = Vec::new();
        let close = |line: &[u16], last: bool| -> i32 {
            let full = width(line);
            if !last || full <= room || line.contains(&space) {
                return full;
            }
            // The last word, cut to the characters that fit.
            let fit = (1..=line.len()).rev().find(|n| width(&line[..*n]) <= room).unwrap_or(0);
            if fit >= 2 { width(&line[..fit]) } else { full }
        };
        for word in &words {
            let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
            if line.is_empty() || width(&joined) <= room {
                line = joined;
                continue;
            }
            let with_blank = width(&[line.as_slice(), &[space]].concat());
            widest = widest.max(if with_blank <= room { with_blank } else { width(&line) });
            lines += 1;
            line = word.to_vec();
        }
        widest = widest.max(close(&line, p + 1 == paragraphs.len()));
        lines += 1;
    }
    (widest, lines)
}

/// A command link's parts (#959; `taskdlg.c` round 959, run
/// 50496667160, the theme's BP_COMMANDLINK: content margins 7 7 10 10,
/// its arrow BP_COMMANDLINKGLYPH 20 x 20): the arrow, or the shield in
/// its place (16), 7 from the left and 6 before the texts; the texts 7
/// from the right; the title's lines 10 from the top in the theme's
/// font, "Segoe UI" 16 pixels (lines of 21), whatever font the button
/// was given; the note a pixel below them in "Segoe UI" 12 (lines of
/// 15), and 10 below the last line.
pub const LINK_MARGIN: i32 = 7;
pub const LINK_GLYPH: i32 = 20;
pub const LINK_SHIELD: i32 = 16;
pub const LINK_GAP: i32 = 6;
pub const LINK_TOP: i32 = 10;
pub const LINK_TITLE_LINE: i32 = 21;
pub const LINK_NOTE_LINE: i32 = 15;

/// What surrounds a command link's texts across: its margins, and its
/// arrow (or shield) and the gap after it (40, 36 with the shield, 14
/// without either: a task dialog's TDF_USE_COMMAND_LINKS_NO_ICON).
pub fn command_link_padding(shield: bool, glyph: bool) -> i32 {
    2 * LINK_MARGIN + match (glyph, shield) {
        (false, _) => 0,
        (true, true) => LINK_SHIELD + LINK_GAP,
        (true, false) => LINK_GLYPH + LINK_GAP,
    }
}

/// BCM_GETIDEALSIZE of a command link (#959; `taskdlg.c`, runs
/// 50481261240 and 50496667160, in five fonts given, all alike): given
/// a width more than what surrounds the texts (`padding`), the title and
/// the note break into the room left (`word_wrapped_extent`) and the
/// answer is the wider of them with that round it, no wider than the
/// width given; given less (0 among them), the texts stay on their own
/// lines and the answer is the width given. The height: 10, the title's
/// lines, a pixel and the note's lines when there is a note, 10; 41 at
/// least. A link without a title answers the width given.
/// `title_width` and `note_width` measure in the two fonts.
pub fn command_link_ideal(title: &[u16], note: &[u16], padding: i32, given: i32, title_width: &dyn Fn(&[u16]) -> i32, note_width: &dyn Fn(&[u16]) -> i32) -> (i32, i32) {
    let wrapping = given > padding;
    let room = if wrapping { given - padding } else { i32::MAX };
    let measure = |text: &[u16], width: &dyn Fn(&[u16]) -> i32| if text.is_empty() { (0, 0) } else { word_wrapped_extent(&|piece: &[u16]| if piece.is_empty() { 0 } else { width(piece) }, text, room) };
    let (title_w, title_lines) = measure(title, title_width);
    let (note_w, note_lines) = measure(note, note_width);
    let height = 2 * LINK_TOP + title_lines * LINK_TITLE_LINE + if note_lines > 0 { 1 + note_lines * LINK_NOTE_LINE } else { 0 };
    let width = if wrapping && !title.is_empty() { given.min(title_w.max(note_w) + padding) } else { given };
    (width, height.max(2 * LINK_TOP + LINK_TITLE_LINE))
}

/// The fonts of a command link's title and note: "Segoe UI" 16 and 12
/// pixels (the theme's BP_COMMANDLINK font, and its note's), made once
/// a process.
#[derive(Clone, Copy, Debug, Default)]
struct LinkFonts(u32, u32);

pub fn command_link_fonts(ctx: &ApiContext) -> (u32, u32) {
    let mut shared = ctx.shared.borrow_mut();
    let made = *shared.gui.ext.get::<LinkFonts>();
    if made.0 != 0 && shared.gdi.objects.contains_key(&made.0) && shared.gdi.objects.contains_key(&made.1) {
        return (made.0, made.1);
    }
    let font = |height: i32| GdiObject::Font(LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Segoe UI".to_vec() });
    let fonts = (shared.gdi.insert(font(-16)), shared.gdi.insert(font(-12)));
    *shared.gui.ext.get_mut::<LinkFonts>() = LinkFonts(fonts.0, fonts.1);
    fonts
}

/// What of a button's image is measured and drawn (#959): BM_SETIMAGE's
/// image (a push button's always, a check box's or a radio button's
/// with BS_ICON or BS_BITMAP), or BCM_SETIMAGELIST's list in its place:
/// its size, margins (left, top, right, bottom) and alignment.
pub fn button_image(ctx: &ApiContext, window: &crate::win32::GuestWindow) -> Option<((i32, i32), [i32; 4], u32)> {
    let extras = &window.control.button;
    if let Some(list) = extras.list.filter(|l| l.list != 0) {
        return Some((list.size, list.margins, list.align));
    }
    let (kind, handle) = extras.image;
    let push = matches!(window.style & 0xF, 0 | 1 | 0xC | 0xD) || window.style & 0x1000 != 0;
    if handle == 0 || !(push || window.style & (BS_ICON | BS_BITMAP) != 0) {
        return None;
    }
    let size = if kind == IMAGE_ICON {
        ctx.shared.borrow().gui.icons.get(&handle).map(|i| (i.large.width, i.large.height))
    } else {
        ctx.shared.borrow().gdi.bitmap_surface(handle).map(|s| (s.width, s.height))
    }?;
    Some((size, [0; 4], 0))
}

/// A button's ideal size with its image (#959; `taskdlg.c`, run
/// 50481261240, the "ideal image" lines): `plain` the size without it,
/// `push` whether the button is drawn as a push button (6 more round
/// the image then). Aligned left or right the image and its left and
/// right margins widen it, and it is as high as the image and its top
/// and bottom margins if that is more; on top or below they make it
/// higher and it is as wide as they are if that is more; centred the
/// image alone. (BM_SETIMAGE's image: no margins, at the left.)
pub fn ideal_with_image(plain: (i32, i32), image: (i32, i32), margins: [i32; 4], align: u32, push: bool) -> (i32, i32) {
    let pad = if push { 6 } else { 0 };
    let (across, down) = (image.0 + margins[0] + margins[2], image.1 + margins[1] + margins[3]);
    match align {
        2 | 3 => (plain.0.max(across + pad), plain.1 + down),
        4 => (across + pad, down + pad),
        _ => (plain.0 + across, plain.1.max(down + pad)),
    }
}

pub(super) const BS_MULTILINE: u32 = 0x2000;
/// Where a button's label stands (both of a pair: BS_CENTER, BS_VCENTER).
pub(super) const BS_LEFT: u32 = 0x100;
pub(super) const BS_RIGHT: u32 = 0x200;
pub(super) const BS_CENTER: u32 = 0x300;
pub(super) const BS_TOP: u32 = 0x400;
pub(super) const BS_BOTTOM: u32 = 0x800;
pub(super) const BS_ICON: u32 = 0x40;
pub(super) const BS_BITMAP: u32 = 0x80;
pub(super) const IMAGE_ICON: u32 = 1;

/// What BCM_GETTEXTMARGIN answers before any BCM_SETTEXTMARGIN: 1 on
/// each side, for every style (#2091, `btn2091.c`).
const DEFAULT_TEXT_MARGIN: [i32; 4] = [1; 4];

fn text_margin(window: &crate::win32::GuestWindow) -> [i32; 4] {
    window.control.button.text_margin.unwrap_or(DEFAULT_TEXT_MARGIN)
}

/// BCM_GETIDEALSIZE's answer (#887, #908): the size a button fits its
/// label in, of comctl32 version 6's button only (version 5's answers 0
/// and leaves the SIZE alone). `given` is the SIZE the program passed.
/// Windows' (LABELS6 guest, run 50394543470; `taskdlg.c`, run
/// 50481261240; in DejaVu Sans 16 and 24, lines of 19 and 28, a label
/// DT_CALCRECT measures 150 and 229 wide, "0" 10 and 15):
///
/// - a push button is its label and 8 each way (158 x 27, 237 x 36); a
///   split button its label and 40 wide (190 x 27, 269 x 36); a check
///   box or a radio button its label and 2, the 13 of its mark and half
///   a "0" wide, a line and 2 high (170 x 21, 251 x 30); a BS_PUSHLIKE
///   one both (176 x 27, 257 x 36); a three-state box, a group box and
///   any button without a label the size it has;
/// - a line feed in the label starts a line, BS_MULTILINE or not ("one"
///   and "two", 29 wide: a push button 37 x 46);
/// - a BS_MULTILINE button given a width (a SIZE that is not 0 x 0)
///   breaks its label into the room that width leaves beside what
///   surrounds the label (`wrapped_extent`), and answers the widest
///   line and the lines with the same surroundings, which may be
///   narrower than the width given: 60 given, 58 x 84 (four lines);
/// - given a width with no room for the label (8 or less for a push
///   button), it answers that width, and the height given or 6 if that
///   is more (13 with a mark, 19 push-like): -1 x 6, 0 x 500.
///
/// With an image or an image list, `ideal_with_image`; with the shield
/// (BCM_SETSHIELD) a push or split button is 16 wider (run 50496667160:
/// 158 x 27 is 174 x 27); a command link: `command_link_ideal` (#959).
pub fn button_ideal_size_given(ctx: &ApiContext, hwnd: u32, given: (i32, i32)) -> Option<(i32, i32)> {
    if !crate::win32::uxtheme::themed(ctx) {
        return None;
    }
    let window = ctx.shared.borrow().gui.window(hwnd).cloned()?;
    let units = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let (kind, push_like) = (window.style & 0xF, window.style & 0x1000 != 0);
    if matches!(kind, 0xE | 0xF) {
        return Some(command_link_size(ctx, &window, given.0));
    }
    let (mark, split) = (matches!(kind, 2 | 3 | 4 | 9), matches!(kind, 0xC | 0xD));
    if units.is_empty() || !(mark || split || matches!(kind, 0 | 1)) {
        return Some(client_size(&window));
    }
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    select_font(ctx, hwnd, hdc);
    let line = label_extent(ctx, hdc, &units).1;
    let zero = units_extent(ctx, hdc, &[u16::from(b'0')]).0;
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { gdi::draw_text_line_width(ctx, hdc, piece) };
    let beside = 13 + zero / 2;
    // What surrounds the label, and the least height.
    let (around, above, least) = match (mark, push_like, split) {
        (_, _, true) => (40, 8, 6),
        (false, ..) => (8, 8, 6),
        (true, true, _) => (8 + beside, 8, 19),
        (true, false, _) => (2 + beside, 2, 13),
    };
    // The text margins stand where the default 1 on each side was (#2091).
    let margin = text_margin(&window);
    let (around, above) = (around + margin[0] + margin[2] - 2, above + margin[1] + margin[3] - 2);
    let wrapping = window.style & BS_MULTILINE != 0 && given != (0, 0);
    let size = if wrapping && given.0 <= around {
        (given.0, given.1.max(least))
    } else {
        let (widest, lines) = wrapped_extent(&width, &units, if wrapping { given.0 - around } else { i32::MAX });
        (widest + around, (lines * line + above).max(if mark && !push_like { 13 } else { 0 }))
    };
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    let size = match button_image(ctx, &window) {
        Some((image, margins, align)) => ideal_with_image(size, image, margins, align, !mark || push_like),
        None => size,
    };
    let shield = window.control.button.shield && (split || matches!(kind, 0 | 1));
    Some((size.0 + if shield { LINK_SHIELD } else { 0 }, size.1))
}

/// A command link's ideal size given a width (`command_link_ideal`), in
/// its fonts (`command_link_fonts`).
pub fn command_link_size(ctx: &ApiContext, window: &crate::win32::GuestWindow, given: i32) -> (i32, i32) {
    let title = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let extras = &window.control.button;
    let (title_font, note_font) = command_link_fonts(ctx);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    let in_font = |font: u32, piece: &[u16]| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        label_extent(ctx, hdc, piece).0
    };
    let size = command_link_ideal(&title, &extras.note, command_link_padding(extras.shield, !extras.no_glyph), given, &|p| in_font(title_font, p), &|p| in_font(note_font, p));
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    size
}

/// [`button_ideal_size_given`] with a SIZE of 0 x 0: the label on its
/// own lines.
pub fn button_ideal_size(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    button_ideal_size_given(ctx, hwnd, (0, 0))
}

pub(super) const BM_GETIMAGE: u32 = 0x00F6;
pub(super) const BM_SETIMAGE: u32 = 0x00F7;
pub(super) const BCM_SETIMAGELIST: u32 = 0x1602;
pub(super) const BCM_GETIMAGELIST: u32 = 0x1603;
pub(super) const BCM_SETNOTE: u32 = 0x1609;
pub(super) const BCM_GETNOTE: u32 = 0x160A;
pub(super) const BCM_GETNOTELENGTH: u32 = 0x160B;
pub(super) const BCM_SETSHIELD: u32 = 0x160C;

/// A button's image, image list, note and shield (#959), as Windows'
/// version 6 button answers (`taskdlg.c` round 959, run 50496667160):
///
/// - BM_SETIMAGE keeps an IMAGE_BITMAP's or IMAGE_ICON's handle and
///   answers the one before (another type: 0, nothing kept); BM_GETIMAGE
///   answers the image of either type;
/// - BCM_SETIMAGELIST keeps the BUTTON_IMAGELIST (the list, its margins
///   and alignment) and answers 1; BCM_GETIMAGELIST writes it back;
/// - BCM_SETNOTE is a command link's only (others: 0 and
///   ERROR_NOT_SUPPORTED); BCM_GETNOTELENGTH its length; BCM_GETNOTE
///   copies it into a buffer of the size wParam points to, or as much
///   of it as fits with its NUL, says the size needed and answers 0 with
///   ERROR_INSUFFICIENT_BUFFER; without a note 0 and
///   ERROR_INVALID_PARAMETER;
/// - BCM_SETSHIELD shows or hides a push button's, a split button's or
///   a command link's shield and answers whether it was shown (Windows
///   answers the first 0, and nonzero values of no meaning after); other
///   buttons 0.
fn button_extras_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((style, extras)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.control.button.clone())) else { return 0 };
    let kind = style & 0xF;
    let set = |f: &dyn Fn(&mut crate::win32::ButtonExtras)| {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            f(&mut w.control.button);
        }
    };
    let x64 = memory.ptr_size() == 8;
    // (The BUTTON_IMAGELIST, the note and its size's DWORD whole: a 64-bit
    // program's may be above 4 GiB, #2082. BUTTON_IMAGELIST on x64:
    // himl 0, margin 8, uAlign 24; 32 bytes.)
    let (wide_w, wide_l) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
    let answer = match msg {
        BM_SETIMAGE if wparam <= IMAGE_ICON => {
            set(&|b| b.image = (wparam, lparam));
            extras.image.1
        }
        BM_SETIMAGE => return 0,
        BM_GETIMAGE => return extras.image.1,
        BCM_SETIMAGELIST => {
            if wide_l == 0 {
                return 0;
            }
            let at = if x64 { 8 } else { 4 };
            let list = memory.read_u32_at(wide_l).unwrap_or(0);
            let margins = [0, 1, 2, 3].map(|i| memory.read_u32_at(wide_l + at + 4 * i).unwrap_or(0) as i32);
            let align = memory.read_u32_at(wide_l + at + 16).unwrap_or(0);
            // The images' size, from the list (COMCTL32's).
            let out = user::scratch(ctx, 8);
            let _ = memory.write_u32(out, 0);
            let _ = memory.write_u32(out + 4, 0);
            let _ = crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName("ImageList_GetIconSize".into()), &[list, out, out + 4], 0);
            let size = (memory.read_u32(out).unwrap_or(0) as i32, memory.read_u32(out + 4).unwrap_or(0) as i32);
            user::free_scratch(ctx, out);
            set(&|b| b.list = Some(crate::win32::ButtonImageList { list, size, margins, align }));
            1
        }
        BCM_GETIMAGELIST => {
            if wide_l == 0 {
                return 0;
            }
            let list = extras.list.unwrap_or_default();
            let at = if x64 { 8 } else { 4 };
            let _ = memory.write_ptr_at(wide_l, u64::from(list.list));
            for (i, margin) in list.margins.iter().enumerate() {
                let _ = memory.write_u32_at(wide_l + at + 4 * i as u64, *margin as u32);
            }
            let _ = memory.write_u32_at(wide_l + at + 16, list.align);
            return 1;
        }
        BCM_SETNOTE if matches!(kind, 0xE | 0xF) => {
            let note = if wide_l == 0 { Vec::new() } else { crate::win32::unicode::read_wstr_at(memory, wide_l) };
            set(&|b| b.note = note.clone());
            1
        }
        BCM_SETNOTE => {
            ctx.shared.borrow_mut().last_error = 50; // ERROR_NOT_SUPPORTED
            return 0;
        }
        BCM_GETNOTELENGTH => return extras.note.len() as u32,
        BCM_GETNOTE => {
            let size = if wide_w == 0 { 0 } else { memory.read_u32_at(wide_w).unwrap_or(0) };
            if extras.note.is_empty() || wide_w == 0 || wide_l == 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return 0;
            }
            let needed = extras.note.len() as u32 + 1;
            let fits = size.min(needed);
            if fits > 0 {
                let bytes: Vec<u8> = extras.note.iter().take(fits as usize - 1).chain(core::iter::once(&0)).flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(wide_l, &bytes);
            }
            if size < needed {
                let _ = memory.write_u32_at(wide_w, needed);
                ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                return 0;
            }
            return 1;
        }
        BCM_SETSHIELD if matches!(kind, 0 | 1 | 0xC | 0xD | 0xE | 0xF) => {
            set(&|b| b.shield = lparam != 0);
            u32::from(extras.shield)
        }
        _ => return 0,
    };
    redraw(ctx, hwnd);
    answer
}

/// A split button's drop-down part held down (BST_DROPDOWNPUSHED).
fn dropdown_pushed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.button.dropdown)
}

pub(super) fn button_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let kind = window_style(ctx, hwnd) & 0xF;
    match msg {
        // (The SIZE whole: a 64-bit program's may be above 4 GiB, #2082.)
        BCM_GETIDEALSIZE => {
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            match (at != 0).then(|| (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32)).and_then(|given| button_ideal_size_given(ctx, hwnd, given)) {
                Some((cx, cy)) => {
                    let _ = memory.write_u32_at(at, cx as u32);
                    let _ = memory.write_u32_at(at + 4, cy as u32);
                    1
                }
                None => 0,
            }
        }
        // The margins' RECT whole (a 64-bit program's may be above 4 GiB,
        // #2082); comctl32 6's button only, and not without a RECT. Set
        // keeps the four values as they are (negative and huge ones
        // too, wParam unused) and answers 1; get writes them, 1 by
        // default (#2091, `btn2091.c`). The label's place ignores them.
        BCM_SETTEXTMARGIN | BCM_GETTEXTMARGIN => {
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if at == 0 || !crate::win32::uxtheme::themed(ctx) {
                return 0;
            }
            if msg == BCM_SETTEXTMARGIN {
                let margins = [0, 1, 2, 3].map(|i| memory.read_u32_at(at + 4 * i).unwrap_or(0) as i32);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.button.text_margin = Some(margins);
                }
            } else if let Some(margins) = ctx.shared.borrow().gui.window(hwnd).map(text_margin) {
                for (i, m) in margins.iter().enumerate() {
                    let _ = memory.write_u32_at(at + 4 * i as u64, *m as u32);
                }
            }
            1
        }
        BM_SETIMAGE | BM_GETIMAGE | BCM_SETIMAGELIST | BCM_GETIMAGELIST | BCM_SETNOTE | BCM_GETNOTE | BCM_GETNOTELENGTH | BCM_SETSHIELD => button_extras_message(ctx, memory, hwnd, msg, wparam, lparam),
        split_button::BCM_SETDROPDOWNSTATE | split_button::BCM_SETSPLITINFO | split_button::BCM_GETSPLITINFO => {
            split_button::message(ctx, memory, hwnd, msg, wparam, lparam).unwrap_or(0)
        }
        // A split button's drop-down part (#1867). (BM_CLICK's press at
        // (0, 0) is the button's, a part at the left too:
        // `bmclick2723.c`.)
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if split_button::on_part(ctx, hwnd, lo(lparam)) && !clicking(ctx, hwnd) => {
            set_focus(ctx, memory, hwnd);
            split_button::press_part(ctx, memory, hwnd, true);
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONUP if ctx.shared.borrow().gui.capture == hwnd && dropdown_pushed(ctx, hwnd) => {
            if msg == WM_LBUTTONUP {
                ctx.shared.borrow_mut().gui.capture = 0;
                split_button::release_part(ctx, hwnd);
            }
            0
        }
        WM_KEYDOWN if split_button::drops_down(ctx, hwnd, wparam) => {
            // (Whether Windows keeps BST_DROPDOWNPUSHED after the key is
            // not measured: it is set while the parent is told.)
            split_button::press_part(ctx, memory, hwnd, false);
            split_button::release_part(ctx, hwnd);
            0
        }
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            paint_button(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        // A group box passes the mouse on to what is under it, wherever it
        // is asked (#2710, `hit2710.c`).
        WM_NCHITTEST if kind == 7 => user::HTTRANSPARENT as u32,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            user::set_capture(ctx, memory, hwnd);
            set_held(ctx, hwnd, true);
            focus_by_mouse(ctx, memory, hwnd);
            // (The parent may have let the mouse go meanwhile, disabled
            // the button, moved the focus on or shown a message box: the
            // press is over, `bmclick2723.c`.)
            if held(ctx, hwnd) && ctx.shared.borrow().gui.capture == hwnd {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 1, 0);
            }
            0
        }
        // The press is over without a click (`bmclick2723.c`).
        user::WM_CAPTURECHANGED if held(ctx, hwnd) => {
            set_held(ctx, hwnd, false);
            if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.pressed) {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 0, 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            if ctx.shared.borrow().gui.capture != hwnd {
                hot_track(ctx, hwnd, kind);
                return 0;
            }
            let (cw, ch) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(client_size)
                .unwrap_or((0, 0));
            let inside = Rect::new(0, 0, cw, ch).contains(lo(lparam), hi(lparam));
            let pressed = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.pressed);
            if pressed != inside {
                send_button(ctx, memory, hwnd, BM_SETSTATE, u32::from(inside), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.shared.borrow().gui.capture != hwnd {
                return 0;
            }
            ctx.shared.borrow_mut().gui.capture = 0;
            set_held(ctx, hwnd, false);
            let pressed = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .is_some_and(|w| w.control.pressed);
            if pressed {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 0, 0);
                button_click(ctx, memory, hwnd);
            }
            0
        }
        WM_KEYDOWN if wparam == 0x20 => {
            if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| !w.control.pressed) {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 1, 0);
            }
            0
        }
        WM_KEYUP if wparam == 0x20 => {
            let pressed = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.pressed);
            if pressed {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 0, 0);
                button_click(ctx, memory, hwnd);
            }
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            // The focus leaves a button the mouse holds: it lets go, so
            // the window that has the focus now, a message box, gets the
            // clicks; no BN_CLICKED (`bmclick2723.c`).
            if msg == WM_KILLFOCUS && held(ctx, hwnd) {
                send_button(ctx, memory, hwnd, BM_SETSTATE, 0, 0);
                user::release_held_capture(ctx, memory, hwnd);
                set_held(ctx, hwnd, false);
            }
            focus_changed(ctx, memory, hwnd, msg == WM_SETFOCUS);
            0
        }
        // comctl32 6's button only (`radio2717.c`).
        BM_SETDONTCLICK => {
            if crate::win32::uxtheme::themed(ctx) {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.button.dont_click = wparam != 0;
                }
            }
            0
        }
        WM_ENABLE => {
            redraw(ctx, hwnd);
            0
        }
        // The pointer left a themed button that showed it over it.
        user::WM_MOUSELEAVE => {
            let was = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| core::mem::take(&mut w.control.hot));
            if was {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_GETDLGCODE => match kind {
            1 => 0x2000 | 0x10,
            0 => 0x2000 | 0x20,
            // Split buttons are push buttons that want the arrows (VK_DOWN
            // drops their part down; `split1867.c`, #1867).
            0xD => 0x2000 | 0x10 | 0x1,
            0xC => 0x2000 | 0x20 | 0x1,
            // Command links are push buttons too: Enter presses the
            // focused one (`entkey3022.c`, #3022).
            0xF => 0x2000 | 0x10,
            0xE => 0x2000 | 0x20,
            4 | 9 => 0x2000 | 0x40,
            7 => 0x100,
            _ => 0x2000,
        },
        BM_GETCHECK => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.check & 3)
            .unwrap_or(0),
        BM_SETCHECK => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.check = (w.control.check & !3) | (wparam & 3);
            }
            redraw(ctx, hwnd);
            0
        }
        BM_GETSTATE => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| {
                (w.control.check & 3)
                    | if w.control.pressed { 4 } else { 0 }
                    | if w.control.button.focused { 8 } else { 0 }
                    | if w.control.button.dropdown { split_button::BST_DROPDOWNPUSHED } else { 0 }
            })
            .unwrap_or(0),
        BM_SETSTATE => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = wparam != 0;
            }
            redraw(ctx, hwnd);
            0
        }
        BM_SETSTYLE => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.style = (w.style & !0xFFFF) | (wparam & 0xFFFF);
            }
            if lparam != 0 {
                redraw(ctx, hwnd);
            }
            0
        }
        BM_CLICK => {
            // BM_CLICK presses and releases the button with the mouse
            // messages, taking the focus on the way (`radio2717.c`, #2723).
            // (user32's own button does nothing while disabled, comctl32
            // 6's does: `bmclick2723.c`.)
            let disabled = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.disabled);
            if disabled && !crate::win32::uxtheme::themed(ctx) {
                return 0;
            }
            let already = ctx
                .shared
                .borrow_mut()
                .gui
                .window_mut(hwnd)
                .map(|w| core::mem::replace(&mut w.control.button.clicking, true))
                .unwrap_or(true);
            if !already {
                send_button(ctx, memory, hwnd, WM_LBUTTONDOWN, 0, 0);
                send_button(ctx, memory, hwnd, WM_LBUTTONUP, 0, 0);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.button.clicking = false;
                }
            }
            0
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            redraw(ctx, hwnd);
            result
        }
        WM_SETFONT => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.font = wparam;
            }
            if lparam != 0 {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_GETFONT => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.font)
            .unwrap_or(0),
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
