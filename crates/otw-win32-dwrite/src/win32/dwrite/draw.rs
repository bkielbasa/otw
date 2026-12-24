//! A text layout's clusters made from its fonts (#1948), and its Draw:
//! the program's IDWriteTextRenderer called for each glyph run, inline
//! object, underline and strikethrough, as Windows calls it
//! (`text1948.cpp`); and the ellipsis trimming sign, an inline object.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::layout::{Cluster, Params, CAN_WRAP, CARRIAGE, INLINE, MUST_BREAK, NEWLINE, SOFT_HYPHEN, TAB, WHITESPACE};
use super::text::{Built, Format, Item, Layout, Props};

/// The font a range of a layout is drawn in, and its sizes in DIPs.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Font {
    pub set: usize,
    pub face: usize,
    pub size: f32,
    /// DIPs per design unit.
    pub scale: f32,
    /// A line's part above the baseline (ascent and line gap) and below.
    pub above: f32,
    pub below: f32,
    /// DWRITE_UNDERLINE's offset (down from the baseline) and thickness,
    /// DWRITE_STRIKETHROUGH's (up is negative), the cap height.
    pub underline: (f32, f32),
    pub strike: (f32, f32),
    pub cap: f32,
}

/// A cluster's glyphs, their advances, and its range's font and properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Glyphs {
    pub glyphs: Vec<u16>,
    pub advances: Vec<f32>,
    pub font: Option<usize>,
    pub span: usize,
}

/// The font that best matches a range's family, weight, stretch and
/// style: in its collection, else the system's, else Arial, else any.
pub(super) fn resolve(ctx: &ApiContext, props: &Props, gdi: Option<(f32, bool)>) -> Option<Font> {
    let set = match object_in(ctx, props.collection) {
        Some((Object::Collection, set)) => set,
        _ => SYSTEM,
    };
    let own = db_of(ctx, set).family_index(&props.family).map(|f| (set, f));
    let found = own.or_else(|| {
        let system = db_of(ctx, SYSTEM);
        system.family_index(&props.family).or_else(|| system.family_index("Arial")).or((!system.families.is_empty()).then_some(0)).map(|f| (SYSTEM, f))
    });
    let (set, family) = found?;
    let db = db_of(ctx, set);
    let face = db.best_match(family, props.weight, props.stretch, props.style)?;
    let f = &db.faces[face];
    let units = f32::from(f.units_per_em.max(1));
    let scale = props.size / units;
    let gap = f32::from(f.line_gap.max(0));
    let (above, below) = match gdi {
        // GDI's: whole pixels at the whole size nearest the em's, up for
        // GDI_CLASSIC, rounded for GDI_NATURAL.
        Some((ppd, natural)) => {
            let ppem = (props.size * ppd + 0.5).floor();
            let px = |units_of: f32| {
                let v = units_of * ppem / units;
                if natural { v.round() } else { v.ceil() }
            };
            ((px(f32::from(f.ascent)) + px(gap)) / ppd, px(f32::from(f.descent)) / ppd)
        }
        None => ((f32::from(f.ascent) + gap) * scale, f32::from(f.descent) * scale),
    };
    let thickness = f32::from(f.underline_thickness);
    Some(Font {
        set,
        face,
        size: props.size,
        scale,
        above,
        below,
        underline: ((-f32::from(f.underline_position) + thickness / 2.0) * scale, thickness * scale),
        strike: (-f32::from(f.strikeout_position) * scale, f32::from(f.strikeout_thickness) * scale),
        cap: f32::from(f.cap_height) * scale,
    })
}

/// Code points that have no glyph in a run (controls, newlines, tabs).
fn unseen(code: u32) -> bool {
    matches!(code, 0..=0x1F | 0x7F..=0x9F | 0x2028 | 0x2029)
}

fn is_newline(code: u32, next: Option<u16>) -> bool {
    matches!(code, 0x0A | 0x0B | 0x0C | 0x85 | 0x2028 | 0x2029) || code == 0x0D && next != Some(0x0A)
}

/// An inline object's DWRITE_INLINE_OBJECT_METRICS width, height and
/// baseline: OTW's sign's, else the program's GetMetrics (slot 4).
fn inline_metrics(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> (f32, f32, f32) {
    if let Ok(ours) = u32::try_from(object) {
        if let Some(Item::Sign(sign)) = ctx.shared.borrow().ext.get::<State>().items.get(&ours) {
            return (sign.width, 0.0, 0.0);
        }
    }
    let out = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    if out == 0 {
        return (0.0, 0.0, 0.0);
    }
    let _ = memory.write_bytes(out, &[0; 16]);
    program_call(memory, object, 4, &[u64::from(out)]);
    let f = |memory: &mut dyn GuestMemory, k: u32| f32::from_bits(memory.read_u32(out + 4 * k).unwrap_or(0));
    let metrics = (f(memory, 0), f(memory, 1), f(memory, 2));
    ctx.shared.borrow_mut().heap.free(out);
    metrics
}

/// A layout's clusters, each range shaped in its font.
pub(super) fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, layout: &Layout) -> Built {
    let text = &layout.text;
    let n = text.len() as u32;
    let breaks = analyzer::line_breakpoints(text, true, true);
    let (mut clusters, mut glyphs, mut fonts) = (Vec::new(), Vec::new(), Vec::new());
    for (k, (start, props)) in layout.spans.iter().enumerate() {
        let (s, e) = (*start, layout.spans.get(k + 1).map_or(n, |next| next.0.min(n)));
        if s >= e {
            continue;
        }
        let font = resolve(ctx, props, layout.gdi);
        fonts.push(font.clone());
        let font_index = fonts.len() - 1;
        let (above, below) = font.as_ref().map_or((0.0, 0.0), |f| (f.above, f.below));
        let after = |unit: u32| (breaks.get(unit as usize).copied().unwrap_or(0) >> 2) & 3;
        let wrap_flags = |unit: u32| match after(unit) {
            analyzer::CAN_BREAK => CAN_WRAP,
            analyzer::MUST_BREAK => CAN_WRAP | MUST_BREAK,
            _ => 0,
        };
        if props.inline != 0 {
            // The range is one cluster, the object.
            let (width, height, baseline) = inline_metrics(ctx, memory, props.inline);
            clusters.push(Cluster { start: s, length: e - s, width, flags: INLINE | wrap_flags(e - 1), above: baseline, below: height - baseline, ink: None });
            glyphs.push(Glyphs { glyphs: Vec::new(), advances: Vec::new(), font: Some(font_index), span: k });
            continue;
        }
        let segment = &text[s as usize..e as usize];
        let data = font.as_ref().map(|f| face_data(ctx, &db_of(ctx, f.set), f.face));
        let shaped = analyzer::shape(segment, false, |c| data.as_ref().map_or(0, |d| d.glyph_index(c)));
        let mut u = 0usize;
        while u < segment.len() {
            let g0 = shaped.clusters[u];
            let mut v = u + 1;
            while v < segment.len() && shaped.clusters[v] == g0 {
                v += 1;
            }
            let g1 = if v < segment.len() { shaped.clusters[v] } else { shaped.glyphs.len() as u16 };
            let code = analyzer::code_points(&segment[u..v]).first().map_or(0, |p| p.1);
            let (unit, end_unit) = (s + u as u32, s + v as u32);
            let mut flags = wrap_flags(end_unit - 1);
            if analyzer::is_whitespace(code) {
                flags |= WHITESPACE;
            }
            if is_newline(code, text.get(end_unit as usize).copied()) {
                flags |= NEWLINE;
            }
            if code == 0x0D {
                flags |= CARRIAGE;
            }
            if code == 0x09 {
                flags |= TAB;
            }
            if code == 0xAD {
                flags |= SOFT_HYPHEN;
            }
            let mut cluster = Glyphs { font: Some(font_index), span: k, ..Glyphs::default() };
            let mut ink: Option<[f32; 4]> = None;
            let mut width = 0.0f32;
            if let (Some(data), Some(font), false) = (&data, &font, unseen(code)) {
                for g in g0 as usize..(g1 as usize).min(shaped.glyphs.len()) {
                    let glyph = shaped.glyphs[g];
                    let design = data.advance_at(glyph, &data.coords);
                    let advance = if analyzer::zero_width(shaped.glyph_props[g]) {
                        0.0
                    } else if let Some((ppd, natural)) = layout.gdi {
                        gdi_advance_pixels(data, glyph, design, font.size * ppd, natural, true).map_or(design as f32 * font.scale, |(px, _)| px as f32 / ppd)
                    } else {
                        design as f32 * font.scale
                    };
                    let (x0, y0, x1, y1) = data.bounds(glyph);
                    if x1 > x0 && y1 > y0 {
                        let b = [width + f32::from(x0) * font.scale, -f32::from(y1) * font.scale, width + f32::from(x1) * font.scale, -f32::from(y0) * font.scale];
                        ink = Some(ink.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
                    }
                    cluster.glyphs.push(glyph);
                    cluster.advances.push(advance);
                    width += advance;
                }
            }
            clusters.push(Cluster { start: unit, length: end_unit - unit, width, flags, above, below, ink });
            glyphs.push(cluster);
            u = v;
        }
    }
    let f = &layout.format;
    let sign = (f.trimming[0] != 0 && f.sign != 0).then(|| sign_metrics(ctx, memory, f.sign));
    let empty = resolve(ctx, layout.span_at(n).0, layout.gdi).map_or((0.0, 0.0), |font| (font.above, font.below));
    let params = Params {
        max_width: layout.max_width,
        max_height: layout.max_height,
        wrapping: f.wrapping,
        align: f.align,
        paragraph: f.paragraph,
        tab_stop: f.tab_stop(),
        spacing: f.spacing,
        trimming: f.trimming[0],
        sign,
        empty,
    };
    let typeset = layout::typeset(&clusters, &params);
    Built { clusters, glyphs, fonts, params, typeset }
}

/// A trimming sign's width and ink.
fn sign_metrics(ctx: &ApiContext, memory: &mut dyn GuestMemory, sign: u64) -> (f32, Option<[f32; 4]>) {
    if let Ok(ours) = u32::try_from(sign) {
        if let Some(Item::Sign(sign)) = ctx.shared.borrow().ext.get::<State>().items.get(&ours) {
            return (sign.width, sign.ink);
        }
    }
    (inline_metrics(ctx, memory, sign).0, None)
}

// ── Draw ──

/// IDWritePixelSnapping's and IDWriteTextRenderer's methods.
const IS_PIXEL_SNAPPING_DISABLED: u32 = 3;
const GET_CURRENT_TRANSFORM: u32 = 4;
const GET_PIXELS_PER_DIP: u32 = 5;
const DRAW_GLYPH_RUN: u32 = 6;
const DRAW_UNDERLINE: u32 = 7;
const DRAW_STRIKETHROUGH: u32 = 8;
const DRAW_INLINE_OBJECT: u32 = 9;

/// Method `slot` of the program's renderer called with `args` after
/// `this`, `floats` marking the FLOAT ones: its HRESULT (S_OK when there
/// is nothing to call).
fn renderer_call(memory: &mut dyn GuestMemory, renderer: u64, slot: u32, args: &[u64], floats: &[bool]) -> u32 {
    let table = read_ptr(memory, renderer);
    let size = memory.ptr_size();
    let method = if table == 0 { 0 } else { read_ptr(memory, table + u64::from(slot * size)) };
    if method == 0 {
        return 0;
    }
    let mut with_this = vec![renderer];
    with_this.extend_from_slice(args);
    let mut marks = vec![false];
    marks.extend_from_slice(floats);
    memory.call_guest_float(method, &with_this, &marks).map_or(0, |(value, _)| value as u32)
}

fn bits(value: f32) -> u64 {
    u64::from(value.to_bits())
}

/// Bytes laid out for the program's memory, its pointers its width.
struct Bytes {
    data: Vec<u8>,
    ptr: usize,
}

impl Bytes {
    fn new(size: usize, ptr: u32) -> Bytes {
        Bytes { data: vec![0; size], ptr: ptr as usize }
    }

    fn u32(&mut self, at: usize, value: u32) {
        self.data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, at: usize, value: f32) {
        self.u32(at, value.to_bits());
    }

    fn ptr(&mut self, at: usize, value: u64) {
        self.data[at..at + self.ptr].copy_from_slice(&value.to_le_bytes()[..self.ptr]);
    }
}

/// A glyph run drawn: its DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION
/// and arrays in one block of the program's memory (freed after the call).
#[allow(clippy::too_many_arguments)]
fn glyph_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, renderer: u64, client: u64, origin: (f32, f32), mode: u32, face: u64, em: f32, glyphs: &[u16], advances: &[f32], clusters: &[u16], string: u64, position: u32, locale: &str, effect: u64) -> u32 {
    let p = memory.ptr_size();
    let (run_size, desc_size) = if p == 8 { (48, 40) } else { (32, 20) };
    let n = glyphs.len();
    let locale = wide(locale);
    let at_desc = run_size;
    let at_indices = at_desc + desc_size;
    let at_advances = (at_indices + 2 * n + 3) & !3;
    let at_offsets = at_advances + 4 * n;
    let at_clusters = at_offsets + 8 * n;
    let at_locale = at_clusters + 2 * clusters.len();
    let size = at_locale + 2 * (locale.len() + 1);
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(size as u32) else { return 0 };
    let base = u64::from(block);
    let mut b = Bytes::new(size, p);
    let w = p as usize;
    // DWRITE_GLYPH_RUN
    b.ptr(0, face);
    b.f32(w, em);
    b.u32(w + 4, n as u32);
    b.ptr(w + 8, base + at_indices as u64);
    b.ptr(2 * w + 8, base + at_advances as u64);
    b.ptr(3 * w + 8, base + at_offsets as u64);
    // DWRITE_GLYPH_RUN_DESCRIPTION
    b.ptr(at_desc, base + at_locale as u64);
    b.ptr(at_desc + w, string);
    b.u32(at_desc + 2 * w, clusters.len() as u32);
    b.ptr(at_desc + if p == 8 { 24 } else { 12 }, base + at_clusters as u64);
    b.u32(at_desc + if p == 8 { 32 } else { 16 }, position);
    for (k, g) in glyphs.iter().enumerate() {
        b.data[at_indices + 2 * k..at_indices + 2 * k + 2].copy_from_slice(&g.to_le_bytes());
    }
    for (k, a) in advances.iter().enumerate() {
        b.f32(at_advances + 4 * k, *a);
    }
    for (k, c) in clusters.iter().enumerate() {
        b.data[at_clusters + 2 * k..at_clusters + 2 * k + 2].copy_from_slice(&c.to_le_bytes());
    }
    for (k, u) in locale.iter().enumerate() {
        b.data[at_locale + 2 * k..at_locale + 2 * k + 2].copy_from_slice(&u.to_le_bytes());
    }
    let _ = memory.write_bytes(block, &b.data);
    let args = [client, bits(origin.0), bits(origin.1), u64::from(mode), base, base + at_desc as u64, effect];
    let hr = renderer_call(memory, renderer, DRAW_GLYPH_RUN, &args, &[false, true, true, false, false, false, false]);
    ctx.shared.borrow_mut().heap.free(block);
    hr
}

/// DrawUnderline or DrawStrikethrough of a run: (width, thickness,
/// offset) and, for an underline, its run's height.
#[allow(clippy::too_many_arguments)]
fn line_over(ctx: &ApiContext, memory: &mut dyn GuestMemory, renderer: u64, client: u64, origin: (f32, f32), underline: bool, sizes: [f32; 4], locale: &str, mode: u32, effect: u64) -> u32 {
    let p = memory.ptr_size();
    let locale = wide(locale);
    let size = 40 + 2 * (locale.len() + 1);
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(size as u32) else { return 0 };
    let base = u64::from(block);
    let mut b = Bytes::new(size, p);
    for (k, v) in sizes.iter().take(if underline { 4 } else { 3 }).enumerate() {
        b.f32(4 * k, *v);
    }
    // The reading and flow directions are 0 (left to right, top to
    // bottom); a strikethrough has no locale.
    let (at_locale, at_mode) = match (underline, p) {
        (true, 8) => (24, 32),
        (true, _) => (24, 28),
        (false, 8) => (24, 32),
        (false, _) => (20, 24),
    };
    if underline {
        b.ptr(at_locale, base + 40);
        for (k, u) in locale.iter().enumerate() {
            b.data[40 + 2 * k..42 + 2 * k].copy_from_slice(&u.to_le_bytes());
        }
    }
    b.u32(at_mode, mode);
    let _ = memory.write_bytes(block, &b.data);
    let slot = if underline { DRAW_UNDERLINE } else { DRAW_STRIKETHROUGH };
    let hr = renderer_call(memory, renderer, slot, &[client, bits(origin.0), bits(origin.1), base, effect], &[false, true, true, false, false]);
    ctx.shared.borrow_mut().heap.free(block);
    hr
}

/// Draw: the renderer's pixel snapping, pixels per DIP and transform
/// asked once; then, line by line, its glyph runs (split where the
/// ranges' properties change, before the trailing whitespace, around
/// tabs) and inline objects, the trimming sign, the underlines and the
/// strikethroughs. Baselines (and underlines' offsets) are snapped to
/// whole pixels unless the renderer turns that off.
pub(super) fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, layout: &Layout, b: &Built, client: u64, renderer: u64, origin: (f32, f32)) -> u64 {
    if renderer == 0 {
        return E_INVALIDARG;
    }
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(64) else { return E_FAIL };
    let s = u64::from(scratch);
    let identity: Vec<u8> = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(scratch, &[0; 64]);
    let _ = memory.write_bytes(scratch + 4, &1.0f32.to_le_bytes());
    let _ = memory.write_bytes(scratch + 8, &identity);
    renderer_call(memory, renderer, IS_PIXEL_SNAPPING_DISABLED, &[client, s], &[false, false]);
    renderer_call(memory, renderer, GET_PIXELS_PER_DIP, &[client, s + 4], &[false, false]);
    renderer_call(memory, renderer, GET_CURRENT_TRANSFORM, &[client, s + 8], &[false, false]);
    let word = |memory: &mut dyn GuestMemory, k: u32| memory.read_u32(scratch + 4 * k).unwrap_or(0);
    let disabled = word(memory, 0) != 0;
    let ppd = f32::from_bits(word(memory, 1));
    let m: Vec<f32> = (2..8).map(|k| f32::from_bits(word(memory, k))).collect();
    ctx.shared.borrow_mut().heap.free(scratch);
    let ppd = if ppd > 0.0 && ppd.is_finite() { ppd } else { 1.0 };
    let snaps = !disabled && m[1] == 0.0 && m[3] != 0.0;
    let snap = |v: f32, translate: f32| if snaps { (((v * m[3] + translate) * ppd).round() / ppd - translate) / m[3] } else { v };
    let mode = match layout.gdi {
        None => 0,
        Some((_, false)) => 1,
        Some((_, true)) => 2,
    };
    let props = |k: usize| &layout.spans[k].1;
    let mut hr: u32;
    for line in &b.typeset.lines {
        let baseline = origin.1 + line.top + line.baseline;
        let y = snap(baseline, m[5]);
        // The line's runs of clusters.
        let mut runs = Vec::new();
        let mut i = line.first;
        while i < line.shown {
            let alone = b.clusters[i].flags & (TAB | INLINE) != 0;
            let mut j = i + 1;
            while !alone && j < line.shown && j != line.trailing_from && b.glyphs[j].span == b.glyphs[i].span && b.clusters[j].flags & (TAB | INLINE) == 0 {
                j += 1;
            }
            runs.push((i, j));
            i = j;
        }
        for &(i, j) in &runs {
            let x = origin.0 + line.xs[i - line.first];
            let span = props(b.glyphs[i].span);
            if b.clusters[i].flags & INLINE != 0 {
                let (_, _, object_baseline) = inline_metrics(ctx, memory, span.inline);
                let args = [client, bits(x), bits(y - object_baseline), span.inline, 0, 0, span.effect];
                hr = renderer_call(memory, renderer, DRAW_INLINE_OBJECT, &args, &[false, true, true, false, false, false, false]);
            } else {
                let (mut glyphs, mut advances, mut map) = (Vec::new(), Vec::new(), Vec::new());
                // A newline's units, which draw no glyph, still count one
                // each in the map ("\r\n" maps 0 1, as on Windows).
                let mut hidden = 0;
                for c in i..j {
                    let g = &b.glyphs[c];
                    for _ in 0..b.clusters[c].length {
                        map.push((glyphs.len() + hidden) as u16);
                        if g.glyphs.is_empty() {
                            hidden += 1;
                        }
                    }
                    glyphs.extend_from_slice(&g.glyphs);
                    advances.extend_from_slice(&g.advances);
                    // A justified blank's room goes on its last glyph.
                    let extra = line.widths[c - line.first] - b.clusters[c].width;
                    if extra != 0.0 && b.clusters[c].flags & TAB == 0 {
                        if let Some(last) = advances.last_mut() {
                            *last += extra;
                        }
                    }
                }
                let font = b.glyphs[i].font.and_then(|f| b.fonts.get(f).cloned().flatten());
                let face = font.as_ref().map_or(0, |f| u64::from(face_object(ctx, memory, f.set, f.face, 0)));
                let string = u64::from(layout.text_va) + 2 * u64::from(b.clusters[i].start);
                hr = glyph_run(ctx, memory, renderer, client, (x, y), mode, face, span.size, &glyphs, &advances, &map, string, b.clusters[i].start, &span.locale, span.effect);
            }
            if hr & 0x8000_0000 != 0 {
                return u64::from(hr);
            }
        }
        if let (Some(x), true) = (line.sign_x, layout.format.sign != 0) {
            let args = [client, bits(origin.0 + x), bits(y), layout.format.sign, 0, 0, 0];
            hr = renderer_call(memory, renderer, DRAW_INLINE_OBJECT, &args, &[false, true, true, false, false, false, false]);
            if hr & 0x8000_0000 != 0 {
                return u64::from(hr);
            }
        }
        for underline in [true, false] {
            for &(i, j) in &runs {
                let span = props(b.glyphs[i].span);
                let on = if underline { span.underline } else { span.strikethrough };
                let Some(font) = b.glyphs[i].font.and_then(|f| b.fonts.get(f).cloned().flatten()) else { continue };
                if !on || b.clusters[i].flags & INLINE != 0 {
                    continue;
                }
                let x = origin.0 + line.xs[i - line.first];
                let width: f32 = line.widths[i - line.first..j - line.first].iter().sum();
                hr = if underline {
                    let offset = snap(font.underline.0, 0.0);
                    line_over(ctx, memory, renderer, client, (x, y), true, [width, font.underline.1, offset, font.cap], &span.locale, mode, span.effect)
                } else {
                    line_over(ctx, memory, renderer, client, (x, baseline), false, [width, font.strike.1, font.strike.0, 0.0], "", mode, span.effect)
                };
                if hr & 0x8000_0000 != 0 {
                    return u64::from(hr);
                }
            }
        }
    }
    S_OK
}

// ── The ellipsis trimming sign ──

/// CreateEllipsisTrimmingSign's object: "…" in its format's font.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Sign {
    pub font: Option<Font>,
    pub glyphs: Vec<u16>,
    pub advances: Vec<f32>,
    pub width: f32,
    pub ink: Option<[f32; 4]>,
    pub locale: String,
}

pub(super) fn sign(ctx: &ApiContext, format: &Format) -> Sign {
    let props = format.props();
    let Some(font) = resolve(ctx, &props, None) else { return Sign { locale: format.locale.clone(), ..Sign::default() } };
    let data = face_data(ctx, &db_of(ctx, font.set), font.face);
    let ellipsis = data.glyph_index(0x2026);
    let glyphs = if ellipsis != 0 { vec![ellipsis] } else { vec![data.glyph_index(0x2E); 3] };
    let mut sign = Sign { glyphs, locale: format.locale.clone(), ..Sign::default() };
    for &glyph in &sign.glyphs.clone() {
        let advance = data.advance_at(glyph, &data.coords) as f32 * font.scale;
        let (x0, y0, x1, y1) = data.bounds(glyph);
        if x1 > x0 && y1 > y0 {
            let b = [sign.width + f32::from(x0) * font.scale, -f32::from(y1) * font.scale, sign.width + f32::from(x1) * font.scale, -f32::from(y0) * font.scale];
            sign.ink = Some(sign.ink.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
        }
        sign.advances.push(advance);
        sign.width += advance;
    }
    sign.font = Some(font);
    sign
}

/// The sign's IDWriteInlineObject methods.
pub(super) fn sign_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let sign = match ctx.shared.borrow().ext.get::<State>().items.get(&this) {
        Some(Item::Sign(sign)) => sign.clone(),
        _ => return E_INVALIDARG,
    };
    match method {
        "GetMetrics" => {
            // DWRITE_INLINE_OBJECT_METRICS: its width; no height, its
            // baseline at its top, not sideways.
            if arg(1) == 0 {
                return E_INVALIDARG;
            }
            let mut b = Bytes::new(16, 4);
            b.f32(0, sign.width);
            let _ = memory.write_bytes_at(arg(1), &b.data);
            S_OK
        }
        "GetOverhangMetrics" => {
            let ink = sign.ink.unwrap_or([0.0; 4]);
            let mut b = Bytes::new(16, 4);
            for (k, v) in [-ink[0], -ink[1], ink[2] - sign.width, ink[3]].iter().enumerate() {
                b.f32(4 * k, *v);
            }
            let _ = memory.write_bytes_at(arg(1), &b.data);
            S_OK
        }
        "GetBreakConditions" => {
            // DWRITE_BREAK_CONDITION_NEUTRAL before and after.
            put32(memory, arg(1), 0);
            put32(memory, arg(2), 0);
            S_OK
        }
        "Draw" => {
            // (context, renderer, FLOAT x, FLOAT y, sideways, right to
            // left, effect): its glyphs through the renderer's
            // DrawGlyphRun, on the baseline at its top.
            let (client, renderer) = (arg(1), arg(2));
            if renderer == 0 {
                return E_INVALIDARG;
            }
            let (x, y) = (text::float_at(memory, a, 3, 0), text::float_at(memory, a, 4, 1));
            let effect = arg(int_at(memory, 7, 2));
            let Some(font) = sign.font.clone() else { return S_OK };
            let face = u64::from(face_object(ctx, memory, font.set, font.face, 0));
            let Some(string) = ctx.shared.borrow_mut().heap.alloc(4) else { return E_FAIL };
            put_wide(memory, u64::from(string), &[0x2026]);
            let map = vec![0u16];
            let hr = glyph_run(ctx, memory, renderer, client, (x, y), 0, face, font.size, &sign.glyphs, &sign.advances, &map, u64::from(string), 0, &sign.locale, effect);
            ctx.shared.borrow_mut().heap.free(string);
            u64::from(hr)
        }
        _ => E_NOTIMPL,
    }
}
