//! Drawing a part of the built-in style: its [`Look`] into a rectangle of
//! a surface, with OTW's own helpers (`theme::rounded`, `theme::chevron`,
//! `theme::caption_button`). Text is not drawn here: `DrawThemeText` goes
//! through GDI's text functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::{Glyph, Look};
use crate::win32::gfx::{self, Rect, Rgb};
use crate::win32::theme;
use crate::win32::user::Painter;

/// Draw part `part` of `class` in `state` into `rect`, if the style has
/// it: what OTW's own controls draw in a themed program (#488). The look
/// drawn, for its text colour.
pub fn part(p: &mut Painter<'_>, class: super::look::Class, part: i32, state: i32, rect: Rect) -> Option<Look> {
    let look = super::look::look(class, part, state.max(1))?;
    draw(p, &look, rect);
    Some(look)
}

/// Draw `look` into `rect` (device coordinates of `p`).
pub fn draw(p: &mut Painter<'_>, look: &Look, rect: Rect) {
    if rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    if look.round {
        circle(p, look, rect);
    } else if let (true, Some(fill)) = (look.through, look.fill) {
        // (Its border and glyph are opaque, on a surface with alpha too.)
        let opaque = |colour: Rgb| colour | 0xFF00_0000;
        let over = Look { fill: None, border: look.border.map(opaque), glyph_color: opaque(look.glyph_color), ..*look };
        see_through(p, look.radius, fill, rect);
        face(p, &over, rect);
        return glyph(p, &over, rect);
    } else {
        face(p, look, rect);
    }
    glyph(p, look, rect);
}

/// A box with cut corners that lets the ground through: `fill` is what it
/// makes of white ([`Look::overlay`]). A pixel's alpha, where the surface
/// has one, is blended with it.
fn see_through(p: &mut Painter<'_>, radius: i32, fill: Rgb, rect: Rect) {
    let (colour, alpha) = Look::overlay(fill);
    let blend = gfx::Blend { constant: 255, per_pixel: true };
    for row in 0..rect.height() {
        let inset = theme::corner_inset(radius, row.min(rect.height() - 1 - row));
        for x in rect.left + inset..rect.right - inset {
            let below = p.under_whole(x, rect.top + row);
            let (mixed, whole) = gfx::blend_pixel(below & 0xFF_FFFF, (below >> 24) as u8, colour, alpha, blend);
            p.pixel(x, rect.top + row, mixed | u32::from(whole) << 24);
        }
    }
}

/// A box: fill, then the border on its sides (rounded corners when it has
/// all four).
fn face(p: &mut Painter<'_>, look: &Look, rect: Rect) {
    let radius = look.radius.min(rect.width() / 2).min(rect.height() / 2);
    let all_sides = look.sides.iter().all(|side| *side);
    match (look.fill, look.border) {
        (fill, Some(border)) if all_sides && radius > 0 => match fill {
            Some(fill) => theme::rounded_box(p, rect, radius, fill, border),
            None => {
                // An outline only (a group box): the rounded box's ring.
                for row in 0..rect.height() {
                    let from_edge = row.min(rect.height() - 1 - row);
                    let inset = theme::corner_inset(radius, from_edge);
                    let y = rect.top + row;
                    if from_edge == 0 {
                        p.hline(rect.left + inset, rect.right - inset, y, border);
                    } else {
                        // Outside the inner box's span on this row.
                        let inner = theme::corner_inset((radius - 1).max(0), from_edge - 1);
                        let left_end = (rect.left + 1 + inner).max(rect.left + inset + 1);
                        let right_start = (rect.right - 1 - inner).min(rect.right - inset - 1);
                        p.hline(rect.left + inset, left_end, y, border);
                        p.hline(right_start, rect.right - inset, y, border);
                    }
                }
            }
        },
        (fill, border) => {
            if let Some(fill) = fill {
                if radius > 0 {
                    theme::rounded(p, rect, radius, fill);
                } else {
                    p.fill(rect, fill);
                }
            }
            if let Some(border) = border {
                let [left, top, right, bottom] = look.sides;
                if top {
                    p.hline(rect.left, rect.right, rect.top, border);
                }
                if bottom {
                    p.hline(rect.left, rect.right, rect.bottom - 1, border);
                }
                if left {
                    p.vline(rect.left, rect.top, rect.bottom, border);
                }
                if right {
                    p.vline(rect.right - 1, rect.top, rect.bottom, border);
                }
            }
        }
    }
}

/// A circle as large as fits in `rect`, centred: the border's ring, the
/// fill inside.
fn circle(p: &mut Painter<'_>, look: &Look, rect: Rect) {
    let size = rect.width().min(rect.height());
    let square = Rect::sized(
        rect.left + (rect.width() - size) / 2,
        rect.top + (rect.height() - size) / 2,
        size,
        size,
    );
    let radius = size / 2;
    match (look.fill, look.border) {
        (Some(fill), Some(border)) => theme::rounded_box(p, square, radius, fill, border),
        (Some(fill), None) => theme::rounded(p, square, radius, fill),
        (None, Some(border)) => theme::rounded(p, square, radius, border),
        (None, None) => {}
    }
}

fn glyph(p: &mut Painter<'_>, look: &Look, rect: Rect) {
    let color = look.glyph_color;
    let cx = rect.left + rect.width() / 2;
    let cy = rect.top + rect.height() / 2;
    match look.glyph {
        Glyph::None => {}
        Glyph::Check => {
            // A tick: a short stroke down to the right, a long one up,
            // two pixels thick, scaled to the box.
            let s = (rect.width().min(rect.height()) - 4).max(5);
            let x0 = cx - s / 2;
            let y0 = cy - s / 2;
            let short = s * 2 / 5;
            for i in 0..=short {
                p.fill(Rect::sized(x0 + i, y0 + s / 2 + i - 1, 1, 2), color);
            }
            let long = s - short;
            for i in 0..=long {
                p.fill(Rect::sized(x0 + short + i, y0 + s / 2 + short - i - 1, 1, 2), color);
            }
        }
        Glyph::Dash => {
            let half = (rect.width() / 2 - 3).max(1);
            p.fill(Rect::new(cx - half, cy - 1, cx + half + 1, cy + 1), color);
        }
        Glyph::Dot => {
            let size = (rect.width().min(rect.height()) - 6).max(3) | 1;
            let dot = Rect::sized(cx - size / 2, cy - size / 2, size, size);
            theme::rounded(p, dot, size / 2, color);
        }
        Glyph::Chevron(direction) => theme::chevron(p, cx, cy, direction, color),
        Glyph::Triangle(direction) => triangle(p, rect, direction, color),
        Glyph::Plus | Glyph::Minus => {
            let half = (rect.width().min(rect.height()) / 2 - 2).max(1);
            p.hline(cx - half, cx + half + 1, cy, color);
            if look.glyph == Glyph::Plus {
                p.vline(cx, cy - half, cy + half + 1, color);
            }
        }
        Glyph::TopLine => p.fill(Rect::new(rect.left, rect.top, rect.right, rect.top + 2), color),
        Glyph::Separator(vertical) => {
            if vertical {
                p.vline(cx, rect.top + 2, rect.bottom - 2, color);
            } else {
                p.hline(rect.left + 2, rect.right - 2, cy, color);
            }
        }
        Glyph::Gripper(vertical) => {
            if vertical {
                let mut y = rect.top + 3;
                while y + 2 <= rect.bottom - 2 {
                    p.fill(Rect::sized(cx - 1, y, 2, 2), color);
                    y += 4;
                }
            } else {
                let mut x = rect.left + 3;
                while x + 2 <= rect.right - 2 {
                    p.fill(Rect::sized(x, cy - 1, 2, 2), color);
                    x += 4;
                }
            }
        }
        Glyph::SizeGrip => {
            // Dots in a triangle in the bottom-right corner.
            for row in 0..3 {
                for col in 0..=row {
                    let x = rect.right - 3 - col * 4;
                    let y = rect.bottom - 3 - (2 - row) * 4;
                    p.fill(Rect::sized(x - 1, y - 1, 2, 2), color);
                }
            }
        }
        Glyph::Thumb(vertical) => {
            let bar = if vertical {
                Rect::new(rect.left + 4, rect.top + 1, rect.right - 4, rect.bottom - 1)
            } else {
                Rect::new(rect.left + 1, rect.top + 4, rect.right - 1, rect.bottom - 4)
            };
            if bar.width() > 0 && bar.height() > 0 {
                theme::rounded(p, bar, 2, color);
            }
        }
        Glyph::Caption(kind) => {
            let pressed = look.fill == Some(theme::button_pressed());
            theme::caption_button(p, rect, kind, true, pressed);
        }
    }
}

/// An up-down's arrow as Windows draws it (spin1080: SPNP_* in 16 x 11 and
/// 17 x 12): a solid triangle three pixels deep, five across its base,
/// placed where Windows' sits in a rectangle of that size.
fn triangle(p: &mut Painter<'_>, rect: Rect, direction: u8, color: Rgb) {
    let (x, y, w, h) = (rect.left, rect.top, rect.width(), rect.height());
    for i in 0..3 {
        match direction {
            // Up: the tip on top, its row h / 2 - 1.
            0 => p.hline(x + (w - 1) / 2 - i, x + (w - 1) / 2 + i + 1, y + h / 2 - 1 + i, color),
            // Down: the base on top, its row h / 2 - 2.
            1 => p.hline(x + (w - 1) / 2 - 2 + i, x + (w - 1) / 2 + 3 - i, y + h / 2 - 2 + i, color),
            // Left: the tip at w / 2 - 1.
            2 => p.vline(x + w / 2 - 1 + i, y + (h - 1) / 2 - i, y + (h - 1) / 2 + i + 1, color),
            // Right: the base at w / 2 - 2.
            _ => p.vline(x + w / 2 - 2 + i, y + (h - 1) / 2 - 2 + i, y + (h - 1) / 2 + 3 - i, color),
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::look::{self, Class};
    use super::*;
    use crate::win32::gfx::{Region, Surface};

    const BACK: u32 = 0x123456;

    fn surface(w: i32, h: i32) -> Surface {
        let mut surface = Surface::new(w, h, 24);
        surface.pixels.fill(0);
        let mut p = painter(&mut surface);
        p.fill(Rect::new(0, 0, w, h), BACK);
        surface
    }

    fn painter(surface: &mut Surface) -> Painter<'_> {
        let clip = Region::from_rect(surface.bounds());
        Painter {
            surface,
            clip,
            ox: 0,
            oy: 0,
            mirror: None,
            zoom: Default::default(),
        }
    }

    fn part(class: Class, part: i32, state: i32, w: i32, h: i32) -> Surface {
        let mut s = surface(w, h);
        let look = look::look(class, part, state).unwrap();
        draw(&mut painter(&mut s), &look, Rect::new(0, 0, w, h));
        s
    }

    #[test]
    fn a_push_button_is_a_rounded_face_with_an_outline() {
        let s = part(Class::Button, 1, 1, 75, 23);
        assert_eq!(s.get(0, 0), Some(BACK), "the corner shows what is behind");
        assert_eq!(s.get(37, 0), Some(look::LINE), "top edge");
        assert_eq!(s.get(0, 11), Some(look::LINE), "left edge");
        assert_eq!(s.get(74, 11), Some(look::LINE), "right edge");
        assert_eq!(s.get(37, 22), Some(look::LINE), "bottom edge");
        assert_eq!(s.get(37, 11), Some(look::FACE), "the face");
        let hot = part(Class::Button, 1, 2, 75, 23);
        assert_eq!(hot.get(37, 11), Some(look::FACE_HOT));
        assert_eq!(hot.get(37, 0), Some(theme::accent()));
        let default = part(Class::Button, 1, 5, 75, 23);
        assert_eq!(default.get(37, 0), Some(theme::accent_strong()));
    }

    #[test]
    fn a_checked_check_box_has_a_white_tick_on_the_accent() {
        let s = part(Class::Button, 3, 5, 13, 13);
        assert_eq!(s.get(1, 1), Some(theme::accent_strong()));
        let white = (0..13).flat_map(|y| (0..13).map(move |x| (x, y))).filter(|&(x, y)| s.get(x, y) == Some(look::FIELD)).count();
        assert!(white >= 12, "a tick of {white} pixels");
        let unchecked = part(Class::Button, 3, 1, 13, 13);
        assert_eq!(unchecked.get(6, 6), Some(look::FIELD));
        assert_eq!(unchecked.get(6, 0), Some(look::LINE));
        let mixed = part(Class::Button, 3, 9, 13, 13);
        assert_eq!(mixed.get(6, 6), Some(look::FIELD), "the dash");
        assert_eq!(mixed.get(6, 3), Some(theme::accent_strong()));
    }

    #[test]
    fn a_radio_button_is_a_ring_with_a_dot() {
        let s = part(Class::Button, 2, 5, 13, 13);
        assert_eq!(s.get(0, 0), Some(BACK), "round");
        assert_eq!(s.get(6, 0), Some(theme::accent_strong()), "the ring");
        assert_eq!(s.get(6, 6), Some(theme::accent_strong()), "the dot");
        assert_eq!(s.get(6, 2), Some(look::FIELD), "between ring and dot");
        let unchecked = part(Class::Button, 2, 1, 13, 13);
        assert_eq!(unchecked.get(6, 6), Some(look::FIELD));
    }

    #[test]
    fn an_edit_field_is_white_with_an_outline_that_turns_accent_with_focus() {
        let s = part(Class::Edit, 1, 1, 100, 20);
        assert_eq!(s.get(0, 0), Some(look::LINE), "square corners");
        assert_eq!(s.get(50, 10), Some(look::FIELD));
        let focused = part(Class::Edit, 1, 5, 100, 20);
        assert_eq!(focused.get(50, 19), Some(theme::accent()));
    }

    #[test]
    fn a_group_box_is_an_outline_only() {
        let s = part(Class::Button, 4, 1, 60, 40);
        assert_eq!(s.get(30, 20), Some(BACK), "the inside shows through");
        assert_eq!(s.get(30, 0), Some(look::LINE));
        assert_eq!(s.get(0, 20), Some(look::LINE));
        assert_eq!(s.get(59, 20), Some(look::LINE));
        assert_eq!(s.get(1, 20), Some(BACK));
    }

    #[test]
    fn a_selected_tab_is_white_with_an_accent_line_and_no_bottom_edge() {
        let s = part(Class::Tab, 1, 3, 60, 20);
        assert_eq!(s.get(30, 0), Some(theme::accent()));
        assert_eq!(s.get(30, 1), Some(theme::accent()));
        assert_eq!(s.get(30, 10), Some(look::FIELD));
        assert_eq!(s.get(30, 19), Some(look::FIELD), "open below");
        assert_eq!(s.get(0, 10), Some(look::LINE));
        let normal = part(Class::Tab, 1, 1, 60, 20);
        assert_eq!(normal.get(30, 10), Some(look::TAB));
    }

    #[test]
    fn scroll_bar_parts_are_light_with_chevrons_and_a_slim_thumb() {
        // (A program's bars: light while the shell is dark, #2252.)
        let bars = &theme::LIGHT;
        let arrow = part(Class::ScrollBar, 1, 1, 17, 17);
        assert_eq!(arrow.get(0, 0), Some(bars.scroll_track));
        let lit = (0..17).flat_map(|y| (0..17).map(move |x| (x, y))).filter(|&(x, y)| arrow.get(x, y) == Some(bars.text_dim)).count();
        assert!(lit >= 6, "a chevron of {lit} pixels");
        let thumb = part(Class::ScrollBar, 3, 1, 17, 60);
        assert_eq!(thumb.get(8, 30), Some(bars.scroll_thumb));
        assert_eq!(thumb.get(1, 30), Some(bars.scroll_track));
        let track = part(Class::ScrollBar, 6, 1, 17, 60);
        assert_eq!(track.get(8, 30), Some(bars.scroll_track));
    }

    #[test]
    fn progress_bars_fill_with_the_accent_on_a_light_track() {
        let bar = part(Class::Progress, 1, 1, 100, 16);
        assert_eq!(bar.get(50, 8), Some(look::TRACK));
        assert_eq!(bar.get(0, 8), Some(look::LINE_DISABLED));
        let fill = part(Class::Progress, 5, 1, 50, 14);
        assert_eq!(fill.get(25, 7), Some(theme::accent_strong()));
    }

    #[test]
    fn flat_toolbar_buttons_show_only_when_hovered() {
        let normal = part(Class::Toolbar, 1, 1, 24, 22);
        assert_eq!(normal.get(12, 11), Some(BACK));
        let hot = part(Class::Toolbar, 1, 2, 24, 22);
        // (It lets the ground through: bar_tests has it on white, #2953.)
        assert_eq!((hot.get(12, 11), hot.get(0, 11)), (Some(0x11_3762), Some(0xA9_C4F5)));
        let separator = part(Class::Toolbar, 5, 1, 6, 22);
        assert_eq!(separator.get(3, 11), Some(look::LINE));
    }

    #[test]
    fn tree_glyphs_show_plus_and_minus() {
        let closed = part(Class::TreeView, 2, 1, 9, 9);
        let opened = part(Class::TreeView, 2, 2, 9, 9);
        assert_eq!(closed.get(4, 2), Some(look::GLYPH), "the plus's upright");
        assert_eq!(opened.get(4, 2), Some(look::FIELD), "no upright");
        assert_eq!(opened.get(2, 4), Some(look::GLYPH), "the minus");
    }

    #[test]
    fn header_items_have_lines_on_the_right_and_below() {
        let s = part(Class::Header, 1, 1, 80, 20);
        assert_eq!(s.get(40, 10), Some(look::FIELD));
        assert_eq!(s.get(79, 10), Some(0xE0E0E5));
        assert_eq!(s.get(40, 19), Some(0xE0E0E5));
        assert_eq!(s.get(0, 10), Some(look::FIELD), "no line on the left");
    }

    #[test]
    fn caption_buttons_are_otws_own() {
        let s = part(Class::Window, 18, 1, 26, 17);
        assert_eq!(s.get(1, 1), Some(theme::caption_active()));
        assert_eq!(s.get(13, 8), Some(theme::caption_text_active()), "the cross");
    }

    #[test]
    fn nothing_is_drawn_outside_the_rectangle_or_into_an_empty_one() {
        let mut s = surface(40, 40);
        let look = look::look(Class::Button, 1, 1).unwrap();
        draw(&mut painter(&mut s), &look, Rect::new(10, 10, 30, 30));
        assert_eq!(s.get(9, 20), Some(BACK));
        assert_eq!(s.get(30, 20), Some(BACK));
        assert_eq!(s.get(20, 9), Some(BACK));
        assert_eq!(s.get(20, 30), Some(BACK));
        assert_eq!(s.get(20, 10), Some(look::LINE));
        draw(&mut painter(&mut s), &look, Rect::new(10, 10, 10, 30));
        assert_eq!(s.get(10, 20), Some(look::LINE), "unchanged");
    }

    /// spin1080 (Server 2022): an up-down's arrows (SPIN's SPNP_UP, DOWN,
    /// UPHORZ, DOWNHORZ) in each state, drawn into 16 x 11 and 17 x 12, are
    /// solid triangles of nine pixels, black (#6D6D6D disabled). OTW's
    /// face is its own; its arrow is Windows', pixel for pixel, in Windows'
    /// colour.
    #[test]
    fn an_up_downs_arrows_are_windows_triangles() {
        const WINDOWS: &str = include_str!("../testdata/spin1080-windows.txt");
        let mut lines = WINDOWS.lines();
        let mut seen = 0;
        while let Some(line) = lines.next() {
            let Some(rest) = line.strip_prefix("part ") else { continue };
            let words: Vec<&str> = rest.split(' ').collect();
            let (id, state): (i32, i32) = (words[0].parse().unwrap(), words[2].parse().unwrap());
            let (w, h) = words[5].split_once('x').unwrap();
            let (w, h): (i32, i32) = (w.parse().unwrap(), h.parse().unwrap());
            let mut windows = Vec::new();
            let mut ink = None;
            for y in 0..h {
                for (x, pixel) in lines.next().unwrap().split_whitespace().enumerate() {
                    let pixel = u32::from_str_radix(pixel, 16).unwrap();
                    if pixel == 0 || pixel == 0x6D6D6D {
                        windows.push((x as i32, y));
                        ink = Some(pixel);
                    }
                }
            }
            let s = part(Class::Spin, id, state, w, h);
            let look = look::look(Class::Spin, id, state).unwrap();
            let ours: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| s.get(x, y) == Some(look.glyph_color)).collect();
            assert_eq!(ours, windows, "part {id} state {state} in {w} x {h}");
            assert_eq!((windows.len(), Some(look.glyph_color)), (9, ink), "part {id} state {state}");
            seen += 1;
        }
        assert_eq!(seen, 32);
    }
}
