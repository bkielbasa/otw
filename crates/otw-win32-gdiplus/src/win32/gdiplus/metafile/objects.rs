//! EMF+ objects (paths, regions, fonts, string formats, custom caps, brushes, pens, images) read from and written as their records.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── EMF+ objects ─────────────────────────────────────────────────────────

pub(super) fn parse_path(b: &[u8]) -> Option<Path> {
    let (count, flags) = (u32_at(b, 4) as usize, u32_at(b, 8));
    if count > 1 << 20 || flags & 0x0800 != 0 || flags & 0x1000 != 0 {
        return None;
    }
    let compressed = flags & 0x4000 != 0;
    let size = if compressed { 4 } else { 8 };
    let points: Vec<Pt> = (0..count).map(|i| if compressed { (u16_at(b, 12 + 4 * i) as i16 as f32, u16_at(b, 14 + 4 * i) as i16 as f32) } else { (f32_at(b, 12 + 8 * i), f32_at(b, 16 + 8 * i)) }).collect();
    let types = b.get(12 + size * count..12 + size * count + count)?.to_vec();
    let mut path = Path::new(false);
    path.points = points;
    path.types = types;
    path.new_figure = true;
    Some(path)
}

pub(super) fn path_bytes(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [PLUS_VERSION, path.points.len() as u32, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for &(x, y) in &path.points {
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
    }
    out.extend_from_slice(&path.types);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// A region object: its tree of nodes.
pub fn parse_region(b: &[u8]) -> Option<Region> {
    fn node(b: &[u8], at: &mut usize, depth: u32) -> Option<Region> {
        if depth > 64 {
            return None;
        }
        let kind = u32_at(b, *at);
        *at += 4;
        Some(match kind {
            1..=5 => {
                let left = node(b, at, depth + 1)?;
                let right = node(b, at, depth + 1)?;
                Region::Op(kind, Box::new(left), Box::new(right))
            }
            0x1000_0000 => {
                let r = RectF::new(f32_at(b, *at), f32_at(b, *at + 4), f32_at(b, *at + 8), f32_at(b, *at + 12));
                *at += 16;
                Region::Rect(r)
            }
            0x1000_0001 => {
                let size = u32_at(b, *at) as usize;
                let path = parse_path(b.get(*at + 4..*at + 4 + size)?)?;
                *at += 4 + size;
                Region::Path(path)
            }
            0x1000_0002 => Region::Empty,
            0x1000_0003 => Region::Infinite,
            _ => return None,
        })
    }
    let mut at = 8;
    node(b, &mut at, 0)
}

pub fn region_bytes(region: &Region) -> Vec<u8> {
    fn node(r: &Region, out: &mut Vec<u8>) -> u32 {
        let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        match r {
            Region::Op(mode, a, b) => {
                put(out, *mode);
                1 + node(a, out) + node(b, out)
            }
            Region::Rect(rect) => {
                put(out, 0x1000_0000);
                for v in [rect.x, rect.y, rect.w, rect.h] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                1
            }
            Region::Path(p) => {
                put(out, 0x1000_0001);
                let bytes = path_bytes(p);
                put(out, bytes.len() as u32);
                out.extend(bytes);
                1
            }
            Region::Empty => {
                put(out, 0x1000_0002);
                1
            }
            Region::Infinite => {
                put(out, 0x1000_0003);
                1
            }
        }
    }
    let mut nodes = Vec::new();
    let count = node(region, &mut nodes);
    let mut out = PLUS_VERSION.to_le_bytes().to_vec();
    out.extend_from_slice(&(count - 1).to_le_bytes());
    out.extend(nodes);
    out
}

/// A font object: (version, em size, unit, style, reserved, length,
/// family name).
pub(super) fn parse_font(b: &[u8]) -> Option<FontObj> {
    let length = (u32_at(b, 20) as usize).min(32);
    let name: Vec<u16> = (0..length).map(|i| u16_at(b, 24 + 2 * i)).take_while(|&c| c != 0).collect();
    let size = f32_at(b, 4);
    (size > 0.0 && size.is_finite()).then(|| FontObj { family: String::from_utf16_lossy(&name), size, style: u32_at(b, 12) & 0xF, unit: u32_at(b, 8) })
}

/// An EMF+ font object (recordings draw text as glyph outlines; the
/// tests write font records to play).
#[cfg(test)]
pub(super) fn font_bytes(font: &FontObj) -> Vec<u8> {
    let name: Vec<u16> = font.family.encode_utf16().take(32).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&PLUS_VERSION.to_le_bytes());
    out.extend_from_slice(&font.size.to_le_bytes());
    for v in [font.unit, font.style, 0, name.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(name.iter().flat_map(|c| c.to_le_bytes()));
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// A string format object: flags, language, alignments, digits, tabs,
/// hotkey prefix, margins, trimming and character ranges.
pub(super) fn parse_format(b: &[u8]) -> StringFormat {
    let (tabs, ranges) = ((u32_at(b, 52) as usize).min(256), (u32_at(b, 56) as usize).min(256));
    let mut at = 60;
    let tab_stops = (0..tabs).map(|i| f32_at(b, at + 4 * i)).collect();
    at += 4 * tabs;
    let ranges = (0..ranges).map(|i| (i32_at(b, at + 8 * i), i32_at(b, at + 8 * i + 4))).collect();
    StringFormat {
        flags: u32_at(b, 4),
        language: u32_at(b, 8),
        align: u32_at(b, 12),
        line_align: u32_at(b, 16),
        digits: u32_at(b, 20),
        tab_first: f32_at(b, 28),
        hotkey: u32_at(b, 32),
        typographic: f32_at(b, 36) == 0.0,
        trimming: u32_at(b, 48),
        tabs: tab_stops,
        ranges,
    }
}

/// The margin GDI+ leaves around text (a sixth of the em; none for
/// typographic formats), as a string format object stores it.
#[cfg(test)]
pub(super) fn format_bytes(format: &StringFormat) -> Vec<u8> {
    let margin = if format.typographic { 0.0f32 } else { 1.0 / 6.0 };
    let mut out = Vec::new();
    for v in [PLUS_VERSION, format.flags, format.language, format.align, format.line_align, format.digits, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&format.tab_first.to_le_bytes());
    out.extend_from_slice(&format.hotkey.to_le_bytes());
    for v in [margin, margin, 0.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in [format.trimming, format.tabs.len() as u32, format.ranges.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for t in &format.tabs {
        out.extend_from_slice(&t.to_le_bytes());
    }
    for (first, length) in &format.ranges {
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&length.to_le_bytes());
    }
    out
}

/// A custom line cap object (EmfPlusCustomLineCap): an adjustable arrow
/// by its settings, else its fill or stroke path with its base cap,
/// inset, stroke caps and join, and width scale.
fn parse_cap(b: &[u8]) -> Option<geom::CustomCap> {
    let data = b.get(8..)?;
    if u32_at(b, 4) == geom::CUSTOM_CAP_ARROW {
        let mut cap = geom::CustomCap::arrow(f32_at(data, 4), f32_at(data, 0), u32_at(data, 12) != 0);
        if let Some(a) = cap.arrow.as_mut() {
            a.middle_inset = f32_at(data, 8);
        }
        cap.update_arrow();
        cap.width_scale = f32_at(data, 32);
        return Some(cap);
    }
    let flags = u32_at(data, 0);
    let mut cap = geom::CustomCap::new(None, None, u32_at(data, 4), f32_at(data, 8));
    (cap.stroke_start, cap.stroke_end, cap.stroke_join) = (u32_at(data, 12), u32_at(data, 16), u32_at(data, 20));
    cap.width_scale = f32_at(data, 28);
    let mut at = 48;
    for (flag, fill) in [(1, true), (2, false)] {
        if flags & flag != 0 {
            let size = u32_at(data, at) as usize;
            let path = parse_path(data.get(at + 4..at + 4 + size)?)?;
            at += 4 + size;
            if fill {
                cap.fill = Some(path);
            } else {
                cap.stroke = Some(path);
            }
        }
    }
    Some(cap)
}

fn cap_bytes(cap: &geom::CustomCap) -> Vec<u8> {
    let mut out = Vec::new();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let putf = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    put(&mut out, PLUS_VERSION);
    put(&mut out, cap.kind());
    if let Some(a) = cap.arrow {
        for v in [a.width, a.height, a.middle_inset] {
            putf(&mut out, v);
        }
        for v in [u32::from(a.filled), cap.stroke_start, cap.stroke_end, cap.stroke_join] {
            put(&mut out, v);
        }
        for v in [10.0, cap.width_scale, 0.0, 0.0, 0.0, 0.0] {
            putf(&mut out, v);
        }
        return out;
    }
    let flags = u32::from(cap.fill.is_some()) | u32::from(cap.stroke.is_some()) << 1;
    put(&mut out, flags);
    put(&mut out, cap.base_cap);
    putf(&mut out, cap.base_inset);
    for v in [cap.stroke_start, cap.stroke_end, cap.stroke_join] {
        put(&mut out, v);
    }
    for v in [10.0, cap.width_scale, 0.0, 0.0, 0.0, 0.0] {
        putf(&mut out, v);
    }
    for path in [&cap.fill, &cap.stroke].into_iter().flatten() {
        let bytes = path_bytes(path);
        put(&mut out, bytes.len() as u32);
        out.extend(bytes);
    }
    out
}

/// A brush object; the bytes it took.
fn parse_brush_at(b: &[u8]) -> Option<(Brush, usize)> {
    let kind = u32_at(b, 4);
    Some(match kind {
        0 => (Brush::Solid(u32_at(b, 8)), 12),
        1 => (Brush::Hatch { style: u32_at(b, 8), fore: u32_at(b, 12), back: u32_at(b, 16) }, 20),
        2 => {
            let (flags, wrap) = (u32_at(b, 8), u32_at(b, 12));
            let mut at = 16;
            let mut transform = IDENTITY;
            if flags & 0x02 != 0 {
                transform = matrix_at(b, at);
                at += 24;
            }
            let image = parse_image(b.get(at..)?)?;
            (Brush::Texture { image, wrap, transform }, b.len())
        }
        3 => {
            let (flags, wrap, center_color) = (u32_at(b, 8), u32_at(b, 12), u32_at(b, 16));
            let center = (f32_at(b, 20), f32_at(b, 24));
            let n = u32_at(b, 28).min(1 << 16) as usize;
            let surround = (0..n).map(|i| u32_at(b, 32 + 4 * i)).collect();
            let mut at = 32 + 4 * n;
            let points: Vec<Pt> = if flags & 0x01 != 0 {
                let size = u32_at(b, at) as usize;
                let path = parse_path(b.get(at + 4..at + 4 + size)?)?;
                at += 4 + size;
                path.flatten(&IDENTITY, 0.25).into_iter().flat_map(|(p, _)| p).collect()
            } else {
                let count = u32_at(b, at).min(1 << 16) as usize;
                let pts = (0..count).map(|i| (f32_at(b, at + 4 + 8 * i), f32_at(b, at + 8 + 8 * i))).collect();
                at += 4 + 8 * count;
                pts
            };
            let transform = if flags & 0x02 != 0 { matrix_at(b, at) } else { IDENTITY };
            (Brush::PathGradient(PathGradient { points, boundary: Vec::new(), center, center_color, surround, wrap, transform, blend: vec![], preset: vec![], focus: (0.0, 0.0), gamma: flags & 0x80 != 0 }), b.len())
        }
        4 => {
            let (flags, wrap) = (u32_at(b, 8), u32_at(b, 12));
            let rect = RectF::new(f32_at(b, 16), f32_at(b, 20), f32_at(b, 24), f32_at(b, 28));
            let colors = [u32_at(b, 32), u32_at(b, 36)];
            let mut at = 48;
            let mut transform = IDENTITY;
            if flags & 0x02 != 0 {
                transform = matrix_at(b, at);
                at += 24;
            }
            let mut preset = Vec::new();
            let mut blend = Vec::new();
            if flags & 0x04 != 0 {
                let n = u32_at(b, at).min(1 << 12) as usize;
                preset = (0..n).map(|i| (f32_at(b, at + 4 + 4 * i), u32_at(b, at + 4 + 4 * n + 4 * i))).collect();
                at += 4 + 8 * n;
            }
            if flags & 0x08 != 0 {
                let n = u32_at(b, at).min(1 << 12) as usize;
                blend = (0..n).map(|i| (f32_at(b, at + 4 + 4 * i), f32_at(b, at + 4 + 4 * n + 4 * i))).collect();
                at += 4 + 8 * n;
            }
            let w = if rect.w == 0.0 { 1.0 } else { rect.w };
            let to_t = Matrix([1.0 / w, 0.0, 0.0, 0.0, -rect.x / w, 0.0]);
            (Brush::Linear(Linear { rect, colors, to_t, wrap, transform, blend, preset, gamma: flags & 0x80 != 0 }), at)
        }
        _ => return None,
    })
}

pub(super) fn parse_brush(b: &[u8]) -> Option<Brush> {
    parse_brush_at(b).map(|(brush, _)| brush)
}

pub(super) fn brush_bytes(brush: &Brush) -> Vec<u8> {
    let mut out = PLUS_VERSION.to_le_bytes().to_vec();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let put_matrix = |out: &mut Vec<u8>, m: &Matrix| {
        for v in m.0 {
            out.extend_from_slice(&v.to_le_bytes());
        }
    };
    match brush {
        Brush::Solid(c) => {
            put(&mut out, 0);
            put(&mut out, *c);
        }
        Brush::Hatch { style, fore, back } => {
            put(&mut out, 1);
            for v in [*style, *fore, *back] {
                put(&mut out, v);
            }
        }
        Brush::Texture { image, wrap, transform } => {
            put(&mut out, 2);
            let has = !transform.is_identity();
            put(&mut out, if has { 0x02 } else { 0 });
            put(&mut out, *wrap);
            if has {
                put_matrix(&mut out, transform);
            }
            out.extend(image_bytes(image));
        }
        Brush::PathGradient(g) => {
            put(&mut out, 3);
            let has = !g.transform.is_identity();
            put(&mut out, if has { 0x02 } else { 0 } | if g.gamma { 0x80 } else { 0 });
            put(&mut out, g.wrap);
            put(&mut out, g.center_color);
            out.extend_from_slice(&g.center.0.to_le_bytes());
            out.extend_from_slice(&g.center.1.to_le_bytes());
            put(&mut out, g.surround.len() as u32);
            for &c in &g.surround {
                put(&mut out, c);
            }
            put(&mut out, g.points.len() as u32);
            for &(x, y) in &g.points {
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            if has {
                put_matrix(&mut out, &g.transform);
            }
        }
        Brush::Linear(l) => {
            // EMF+ gradients run across their rectangle; the direction
            // goes in the transform: one whose inverse takes a point to
            // x = rect.x + t·rect.w.
            let [a, _, c, _, e, _] = l.to_t.0;
            let w = if l.rect.w == 0.0 { 1.0 } else { l.rect.w };
            let m = Matrix([w * a, -c, w * c, a, l.rect.x + w * e, 0.0]);
            let inverse = l.transform.invert().unwrap_or(IDENTITY).then(&m);
            let transform = inverse.invert().unwrap_or(IDENTITY);
            put(&mut out, 4);
            let mut flags = 0x02 | if l.gamma { 0x80 } else { 0 };
            if l.preset.len() >= 2 {
                flags |= 0x04;
            } else if !l.blend.is_empty() {
                flags |= 0x08;
            }
            put(&mut out, flags);
            put(&mut out, l.wrap);
            for v in [l.rect.x, l.rect.y, w, l.rect.h] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in [l.colors[0], l.colors[1], 0, 0] {
                put(&mut out, v);
            }
            put_matrix(&mut out, &transform);
            if flags & 0x04 != 0 {
                put(&mut out, l.preset.len() as u32);
                for (p, _) in &l.preset {
                    out.extend_from_slice(&p.to_le_bytes());
                }
                for (_, c) in &l.preset {
                    put(&mut out, *c);
                }
            } else if flags & 0x08 != 0 {
                put(&mut out, l.blend.len() as u32);
                for (p, _) in &l.blend {
                    out.extend_from_slice(&p.to_le_bytes());
                }
                for (_, f) in &l.blend {
                    out.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
    }
    out
}

/// A pen object: its data by flags, then its brush.
pub fn parse_pen(b: &[u8]) -> Option<Pen> {
    let (flags, unit, width) = (u32_at(b, 8), u32_at(b, 12), f32_at(b, 16));
    let mut at = 20;
    let mut stroke = Stroke { width, ..Stroke::default() };
    let mut transform = IDENTITY;
    let mut take = |n: usize| {
        let a = at;
        at += n;
        a
    };
    if flags & 0x01 != 0 {
        transform = matrix_at(b, take(24));
    }
    if flags & 0x02 != 0 {
        stroke.start_cap = u32_at(b, take(4));
    }
    if flags & 0x04 != 0 {
        stroke.end_cap = u32_at(b, take(4));
    }
    if flags & 0x08 != 0 {
        stroke.join = u32_at(b, take(4));
    }
    if flags & 0x10 != 0 {
        stroke.miter_limit = f32_at(b, take(4));
    }
    if flags & 0x20 != 0 {
        stroke.dash_style = u32_at(b, take(4));
    }
    if flags & 0x40 != 0 {
        stroke.dash_cap = u32_at(b, take(4));
    }
    if flags & 0x80 != 0 {
        stroke.dash_offset = f32_at(b, take(4));
    }
    if flags & 0x100 != 0 {
        let n = (u32_at(b, take(4)) as usize).min(1024);
        let start = take(4 * n);
        stroke.dashes = (0..n).map(|i| f32_at(b, start + 4 * i)).collect();
        stroke.dash_style = geom::DASH_CUSTOM;
    }
    if flags & 0x200 != 0 {
        stroke.alignment = u32_at(b, take(4));
    }
    if flags & 0x400 != 0 {
        let n = (u32_at(b, take(4)) as usize).min(1024);
        let start = take(4 * n);
        stroke.compound = (0..n).map(|i| f32_at(b, start + 4 * i)).collect();
    }
    for flag in [0x800, 0x1000] {
        if flags & flag != 0 {
            let size = u32_at(b, take(4)) as usize;
            let start = take(size);
            let cap = b.get(start..start + size).and_then(parse_cap);
            if flag == 0x800 {
                stroke.custom_start = cap;
                stroke.start_cap = geom::CAP_CUSTOM;
            } else {
                stroke.custom_end = cap;
                stroke.end_cap = geom::CAP_CUSTOM;
            }
        }
    }
    let (brush, _) = parse_brush_at(b.get(at..)?)?;
    Some(Pen { stroke, brush, unit, transform })
}

pub fn pen_bytes(pen: &Pen) -> Vec<u8> {
    let s = &pen.stroke;
    let mut flags = 0u32;
    let mut data = Vec::new();
    let mut put = |flag: u32, bytes: &[u8], data: &mut Vec<u8>| {
        flags |= flag;
        data.extend_from_slice(bytes);
    };
    if !pen.transform.is_identity() {
        let m: Vec<u8> = pen.transform.0.iter().flat_map(|v| v.to_le_bytes()).collect();
        put(0x01, &m, &mut data);
    }
    // A custom cap is the custom cap data below; the cap says flat.
    let plain = |cap: u32| if cap == geom::CAP_CUSTOM { geom::CAP_FLAT } else { cap };
    if plain(s.start_cap) != 0 {
        put(0x02, &plain(s.start_cap).to_le_bytes(), &mut data);
    }
    if plain(s.end_cap) != 0 {
        put(0x04, &plain(s.end_cap).to_le_bytes(), &mut data);
    }
    if s.join != 0 {
        put(0x08, &s.join.to_le_bytes(), &mut data);
    }
    if s.miter_limit != 10.0 {
        put(0x10, &s.miter_limit.to_le_bytes(), &mut data);
    }
    if s.dash_style != 0 && s.dash_style != geom::DASH_CUSTOM {
        put(0x20, &s.dash_style.to_le_bytes(), &mut data);
    }
    if s.dash_cap != 0 {
        put(0x40, &s.dash_cap.to_le_bytes(), &mut data);
    }
    if s.dash_offset != 0.0 {
        put(0x80, &s.dash_offset.to_le_bytes(), &mut data);
    }
    if s.dash_style == geom::DASH_CUSTOM {
        let mut d = (s.dashes.len() as u32).to_le_bytes().to_vec();
        d.extend(s.dashes.iter().flat_map(|v| v.to_le_bytes()));
        put(0x100, &d, &mut data);
    }
    if s.alignment != 0 {
        put(0x200, &s.alignment.to_le_bytes(), &mut data);
    }
    if !s.compound.is_empty() {
        let mut d = (s.compound.len() as u32).to_le_bytes().to_vec();
        d.extend(s.compound.iter().flat_map(|v| v.to_le_bytes()));
        put(0x400, &d, &mut data);
    }
    for (flag, kind, cap) in [(0x800, s.start_cap, &s.custom_start), (0x1000, s.end_cap, &s.custom_end)] {
        if let (geom::CAP_CUSTOM, Some(cap)) = (kind, cap) {
            let bytes = cap_bytes(cap);
            let mut d = (bytes.len() as u32).to_le_bytes().to_vec();
            d.extend(bytes);
            put(flag, &d, &mut data);
        }
    }
    let mut out = Vec::new();
    for v in [PLUS_VERSION, 0, flags, pen.unit] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&s.width.to_le_bytes());
    out.extend(data);
    out.extend(brush_bytes(&pen.brush));
    out
}

pub(super) fn parse_image(b: &[u8]) -> Option<Bitmap> {
    match u32_at(b, 4) {
        1 => {
            let (w, h, stride, format, kind) = (u32_at(b, 8), u32_at(b, 12), i32_at(b, 16), u32_at(b, 20), u32_at(b, 24));
            let data = b.get(28..)?;
            if kind == 1 {
                return image::decode(data);
            }
            if w == 0 || h == 0 || w > 16384 || h > 16384 || !image::lockable(format) {
                return None;
            }
            // (The record's sizes: 16384 x 16384 was gigabytes of pixels
            // and as many again of rows, #352. A row at a time.)
            let row = image::stride_of(w, format);
            let mut bitmap = Bitmap::try_blank(w, h, format)?;
            for y in 0..h {
                let start = y as usize * stride.unsigned_abs() as usize;
                let mut r = data.get(start..start + row).unwrap_or_default().to_vec();
                r.resize(row, 0);
                bitmap.decode_rows((0, y, w, 1), format, row, &r);
            }
            Some(bitmap)
        }
        2 => {
            let size = u32_at(b, 12) as usize;
            decode(b.get(16..16 + size)?)
        }
        _ => None,
    }
}

/// An image object: a bitmap kept as PNG ("compressed").
pub(super) fn image_bytes(bitmap: &Bitmap) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [PLUS_VERSION, 1, bitmap.width, bitmap.height, 0, bitmap.format, 1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(image::encode_png(bitmap));
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}
