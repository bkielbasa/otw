//! IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography and the
//! ellipsis trimming sign (#1948): what CreateTextFormat, CreateTextLayout,
//! CreateGdiCompatibleTextLayout, CreateTypography and
//! CreateEllipsisTrimmingSign make, their properties and the errors of
//! bad ones, as Windows answers them (`text1948.cpp`). The layout's
//! typesetting is `layout`'s, its clusters and drawing `draw`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::layout::{Cluster, Params, Typeset};

/// A text format's properties (a layout's, copied from its format).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Format {
    pub family: String,
    pub collection: u64,
    pub weight: u32,
    pub style: u32,
    pub stretch: u32,
    pub size: f32,
    pub locale: String,
    pub align: u32,
    pub paragraph: u32,
    pub wrapping: u32,
    pub reading: u32,
    pub flow: u32,
    /// None: four times the font's size.
    pub tab_stop: Option<f32>,
    /// DWRITE_TRIMMING (granularity, delimiter, count) and its sign.
    pub trimming: [u32; 3],
    pub sign: u64,
    /// DWRITE_LINE_SPACING: method, height, baseline, leading before,
    /// font line gap usage.
    pub spacing: (u32, f32, f32),
    pub leading_before: f32,
    pub gap_usage: u32,
    pub vertical: u32,
    pub last_line_wrapping: bool,
    pub optical: u32,
    pub fallback: u64,
    pub automatic_axes: u32,
}

impl Format {
    fn new(family: String, collection: u64, weight: u32, style: u32, stretch: u32, size: f32, locale: String) -> Format {
        Format {
            family,
            collection,
            weight,
            style,
            stretch,
            size,
            locale,
            align: 0,
            paragraph: 0,
            wrapping: 0,
            reading: 0,
            flow: 0,
            tab_stop: None,
            trimming: [0; 3],
            sign: 0,
            spacing: (0, 0.0, 0.0),
            leading_before: 0.0,
            gap_usage: 0,
            vertical: 0,
            last_line_wrapping: true,
            optical: 0,
            fallback: 0,
            automatic_axes: 0,
        }
    }

    pub(super) fn tab_stop(&self) -> f32 {
        self.tab_stop.unwrap_or(self.size * 4.0)
    }

    pub(super) fn props(&self) -> Props {
        Props {
            family: self.family.clone(),
            collection: self.collection,
            weight: self.weight,
            style: self.style,
            stretch: self.stretch,
            size: self.size,
            locale: self.locale.clone(),
            underline: false,
            strikethrough: false,
            effect: 0,
            inline: 0,
            typography: 0,
            kerning: false,
            character_spacing: [0.0; 3],
        }
    }
}

/// The properties of a range of a layout's text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Props {
    pub family: String,
    pub collection: u64,
    pub weight: u32,
    pub style: u32,
    pub stretch: u32,
    pub size: f32,
    pub locale: String,
    pub underline: bool,
    pub strikethrough: bool,
    pub effect: u64,
    pub inline: u64,
    pub typography: u64,
    pub kerning: bool,
    pub character_spacing: [f32; 3],
}

/// A layout: its format's properties, its text (and the copy of it in the
/// program's memory its glyph runs point into), its box, its ranges'
/// properties (each from its start to the next's, the last's to the end
/// of all positions), and what it was typeset into.
#[derive(Clone)]
pub(super) struct Layout {
    pub format: Format,
    pub text: Vec<u16>,
    pub text_va: u32,
    pub max_width: f32,
    pub max_height: f32,
    pub spans: Vec<(u32, Props)>,
    /// CreateGdiCompatibleTextLayout's pixels per DIP and natural mode.
    pub gdi: Option<(f32, bool)>,
    pub built: Option<std::sync::Arc<Built>>,
}

/// A layout typeset: its clusters (with the glyphs `draw` draws them
/// with) and lines.
pub(super) struct Built {
    pub clusters: Vec<Cluster>,
    pub glyphs: Vec<draw::Glyphs>,
    pub fonts: Vec<Option<draw::Font>>,
    pub params: Params,
    pub typeset: Typeset,
}

impl Layout {
    /// The range a position is in: its properties, start and length (to
    /// the end of all positions for the last).
    pub(super) fn span_at(&self, position: u32) -> (&Props, u32, u32) {
        let k = self.spans.iter().rposition(|(start, _)| *start <= position).unwrap_or(0);
        let start = self.spans[k].0;
        let end = self.spans.get(k + 1).map_or(u32::MAX, |s| s.0);
        (&self.spans[k].1, start, end - start)
    }

    /// `change` made to the properties of `start..start + length`.
    fn set(&mut self, start: u32, length: u32, change: impl Fn(&mut Props)) {
        if length == 0 {
            return;
        }
        let end = start + length;
        for at in [start, end] {
            if end == u32::MAX && at == end {
                continue;
            }
            let (props, from, _) = self.span_at(at);
            if from != at {
                let props = props.clone();
                let k = self.spans.iter().position(|(s, _)| *s > at).unwrap_or(self.spans.len());
                self.spans.insert(k, (at, props));
            }
        }
        for (s, props) in &mut self.spans {
            if *s >= start && *s < end {
                change(props);
            }
        }
        // Neighbours alike are one range.
        let mut k = 1;
        while k < self.spans.len() {
            if self.spans[k].1 == self.spans[k - 1].1 {
                self.spans.remove(k);
            } else {
                k += 1;
            }
        }
        self.built = None;
    }
}

/// What a text object of OTW's is.
pub(super) enum Item {
    Format(Format),
    Layout(Box<Layout>),
    Typography(Vec<(u32, u32)>),
    Sign(draw::Sign),
}

// ── Arguments ──

/// A FLOAT argument at `index` (`this` is 0), `s` its S register in ARM64
/// code: XMM`index` for the first four of x64 code, else its stack
/// slot's low half (as 32-bit code has it).
pub(super) fn float_at(memory: &mut dyn GuestMemory, a: &[u64], index: usize, s: usize) -> f32 {
    if memory.ptr_size() == 4 || (!memory.is_arm64() && index >= 4) {
        f32::from_bits(a.get(index).copied().unwrap_or(0) as u32)
    } else {
        float_arg(memory, a, index, s)
    }
}

/// A DWRITE_TEXT_RANGE passed by value: (start, length).
fn range_arg(value: u64) -> (u32, u32) {
    (value as u32, (value >> 32) as u32)
}

fn put_range(memory: &mut dyn GuestMemory, at: u64, start: u32, length: u32) {
    put32(memory, at, start);
    if at != 0 {
        put32(memory, at + 4, length);
    }
}

fn put_f32(memory: &mut dyn GuestMemory, at: u64, value: f32) {
    put32(memory, at, value.to_bits());
}

fn read_units(memory: &mut dyn GuestMemory, at: u64, count: u32) -> Vec<u16> {
    let bytes = memory.read_bytes_at(at, count as usize * 2).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// A name copied into a buffer of `size` units: E_NOT_SUFFICIENT_BUFFER
/// without room for its terminator.
fn put_name(memory: &mut dyn GuestMemory, at: u64, size: u32, name: &str) -> u64 {
    let units = wide(name);
    if (size as usize) <= units.len() {
        if size > 0 {
            let _ = memory.write_bytes_at(at, &[0, 0]);
        }
        return E_NOT_SUFFICIENT_BUFFER;
    }
    put_wide(memory, at, &units);
    S_OK
}

/// An object's reference counted up: OTW's own, or the program's.
pub(super) fn add_ref(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if object == 0 {
        return;
    }
    if let Ok(ours) = u32::try_from(object) {
        if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&ours) {
            entry.1 += 1;
            return;
        }
    }
    program_call(memory, object, ADD_REF, &[]);
}

fn valid_font(weight: u32, style: u32, stretch: u32) -> bool {
    (1..=999).contains(&weight) && style <= 2 && (1..=9).contains(&stretch)
}

fn valid_size(size: f32) -> bool {
    size > 0.0 && size.is_finite()
}

// ── The factory's methods ──

fn new_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object, item: Item) -> u32 {
    let va = new_object(ctx, memory, SYSTEM, object);
    ctx.shared.borrow_mut().ext.get_mut::<State>().items.insert(va, item);
    va
}

/// The format of OTW's at `va` (a layout is one too).
fn format_of(ctx: &ApiContext, va: u64) -> Option<Format> {
    let va = u32::try_from(va).ok()?;
    match ctx.shared.borrow().ext.get::<State>().items.get(&va)? {
        Item::Format(f) => Some(f.clone()),
        Item::Layout(l) => Some(l.format.clone()),
        _ => None,
    }
}

/// CreateTextFormat, CreateTextFormat6, CreateTextLayout,
/// CreateGdiCompatibleTextLayout, CreateTypography and
/// CreateEllipsisTrimmingSign: their HRESULT.
pub(super) fn factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "CreateTextFormat" | "CreateTextFormat6" => {
            // (family, collection, weight, style, stretch, size, locale,
            // &format) or (family, collection, axis values, count, size,
            // locale, &format): the size a FLOAT.
            let six = method == "CreateTextFormat6";
            let (size_at, family, collection) = (if six { 5 } else { 6 }, arg(1), arg(2));
            let size = float_at(memory, a, size_at, 0);
            let (locale, out) = (arg(int_at(memory, size_at + 1, 1)), arg(int_at(memory, size_at + 2, 1)));
            let (weight, style, stretch) = if six { (400, 0, 5) } else { (arg(3) as u32, arg(4) as u32, arg(5) as u32) };
            put_ptr(memory, out, 0);
            if family == 0 || locale == 0 || !valid_size(size) || !valid_font(weight, style, stretch) {
                return E_INVALIDARG;
            }
            let format = Format::new(wide_at(memory, family), collection, weight, style, stretch, size, wide_at(memory, locale));
            if trace() {
                eprintln!("[dwrite] CreateTextFormat {:?} {weight} {style} {stretch} {size} {:?}", format.family, format.locale);
            }
            let object = new_item(ctx, memory, Object::TextFormat, Item::Format(format));
            put_ptr(memory, out, object);
            S_OK
        }
        "CreateTextLayout" | "CreateGdiCompatibleTextLayout" => {
            // (string, length, format, FLOAT width, FLOAT height, &layout)
            // or (..., FLOAT pixels per dip, transform, natural, &layout).
            let gdi = method == "CreateGdiCompatibleTextLayout";
            let floats = if gdi { 3 } else { 2 };
            let (string, length, format) = (arg(1), arg(2) as u32, arg(3));
            let (width, height) = (float_at(memory, a, 4, 0), float_at(memory, a, 5, 1));
            let ppd = if gdi { float_at(memory, a, 6, 2) } else { 1.0 };
            let natural = gdi && arg(int_at(memory, 8, floats)) as u32 != 0;
            let out = arg(int_at(memory, if gdi { 9 } else { 6 }, floats));
            put_ptr(memory, out, 0);
            let Some(format) = format_of(ctx, format) else { return E_INVALIDARG };
            if string == 0 || !(width >= 0.0) || !(height >= 0.0) {
                return E_INVALIDARG;
            }
            let text = read_units(memory, string, length.min(1 << 24));
            let layout = new_layout(ctx, memory, format, text, width, height, gdi.then(|| (if ppd > 0.0 { ppd } else { 1.0 }, natural)));
            let object = new_item(ctx, memory, Object::TextLayout, Item::Layout(Box::new(layout)));
            put_ptr(memory, out, object);
            S_OK
        }
        "CreateTypography" => {
            let object = new_item(ctx, memory, Object::Typography, Item::Typography(Vec::new()));
            put_ptr(memory, arg(1), object);
            S_OK
        }
        "CreateEllipsisTrimmingSign" => {
            // (format, &sign)
            put_ptr(memory, arg(2), 0);
            let Some(format) = format_of(ctx, arg(1)) else { return E_INVALIDARG };
            let sign = draw::sign(ctx, &format);
            let object = new_item(ctx, memory, Object::InlineObject, Item::Sign(sign));
            put_ptr(memory, arg(2), object);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

fn new_layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, format: Format, text: Vec<u16>, max_width: f32, max_height: f32, gdi: Option<(f32, bool)>) -> Layout {
    // The text, terminated, where glyph runs' descriptions point.
    let text_va = ctx.shared.borrow_mut().heap.alloc((text.len() as u32 + 1) * 2).unwrap_or(0);
    put_wide(memory, u64::from(text_va), &text);
    let props = format.props();
    Layout { format, text, text_va, max_width, max_height, spans: vec![(0, props)], gdi, built: None }
}

/// Release's end of a text object: its memory freed.
pub(super) fn released(ctx: &ApiContext, this: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let item = shared.ext.get_mut::<State>().items.remove(&this);
    shared.ext.get_mut::<State>().objects.remove(&this);
    if let Some(Item::Layout(layout)) = item {
        if layout.text_va != 0 {
            shared.heap.free(layout.text_va);
        }
    }
    shared.heap.free(this);
}

// ── The objects' methods ──

/// The methods that return a FLOAT.
pub(super) fn float_result(method: &str) -> bool {
    matches!(method, "GetIncrementalTabStop" | "GetFontSize" | "GetMaxWidth" | "GetMaxHeight")
}

/// What a method answers: an HRESULT or other integer, or a FLOAT.
pub(super) enum Answer {
    Value(u64),
    Float(f32),
}

/// A typeset layout, typeset now if it changed.
pub(super) fn built(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) -> Option<(std::sync::Arc<Built>, Layout)> {
    let layout = match ctx.shared.borrow().ext.get::<State>().items.get(&this)? {
        Item::Layout(l) => (**l).clone(),
        _ => return None,
    };
    if let Some(built) = layout.built.clone() {
        return Some((built, layout));
    }
    let built = std::sync::Arc::new(draw::build(ctx, memory, &layout));
    if let Some(Item::Layout(l)) = ctx.shared.borrow_mut().ext.get_mut::<State>().items.get_mut(&this) {
        l.built = Some(built.clone());
    }
    Some((built, layout))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, a: &[u64]) -> Answer {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let this = arg(0) as u32;
    let value = Answer::Value;
    match kind {
        Kind::Typography => return value(typography(ctx, memory, this, method, a)),
        Kind::InlineObject => return value(draw::sign_call(ctx, memory, this, method, a)),
        _ => {}
    }
    // The format's own properties (a layout's included).
    let snapshot = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().items.get(&this) {
            Some(Item::Format(f)) => Some(f.clone()),
            Some(Item::Layout(l)) => Some(l.format.clone()),
            _ => None,
        }
    };
    let Some(f) = snapshot else { return value(E_INVALIDARG) };
    let set = |change: &dyn Fn(&mut Format) -> bool| -> u64 {
        let mut shared = ctx.shared.borrow_mut();
        let format = match shared.ext.get_mut::<State>().items.get_mut(&this) {
            Some(Item::Format(f)) => f,
            Some(Item::Layout(l)) => {
                l.built = None;
                &mut l.format
            }
            _ => return E_INVALIDARG,
        };
        if change(format) {
            S_OK
        } else {
            E_INVALIDARG
        }
    };
    let n = p32(arg(1));
    match method {
        "SetTextAlignment" => value(set(&|f| n <= 3 && { f.align = n; true })),
        "SetParagraphAlignment" => value(set(&|f| n <= 2 && { f.paragraph = n; true })),
        "SetWordWrapping" => value(set(&|f| n <= 4 && { f.wrapping = n; true })),
        "SetReadingDirection" => value(set(&|f| n <= 3 && { f.reading = n; true })),
        "SetFlowDirection" => value(set(&|f| n <= 3 && { f.flow = n; true })),
        "SetIncrementalTabStop" => {
            let stop = float_at(memory, a, 1, 0);
            value(set(&|f| stop > 0.0 && stop.is_finite() && { f.tab_stop = Some(stop); true }))
        }
        "SetTrimming" => {
            // (&trimming, sign)
            if arg(1) == 0 {
                return value(E_INVALIDARG);
            }
            let t = [u32_at(memory, arg(1)).unwrap_or(0), u32_at(memory, arg(1) + 4).unwrap_or(0), u32_at(memory, arg(1) + 8).unwrap_or(0)];
            let sign = arg(2);
            let hr = set(&|f| t[0] <= 2 && { f.trimming = t; f.sign = sign; true });
            if hr == S_OK {
                add_ref(ctx, memory, sign);
            }
            value(hr)
        }
        "SetLineSpacing" => {
            // (method, FLOAT spacing, FLOAT baseline)
            let (spacing, baseline) = (float_at(memory, a, 2, 0), float_at(memory, a, 3, 1));
            value(set(&|f| n <= 2 && spacing >= 0.0 && { f.spacing = (n, spacing, baseline); true }))
        }
        "SetLineSpacing2" | "SetLineSpacing3" => {
            // (&DWRITE_LINE_SPACING)
            let at = arg(1);
            if at == 0 {
                return value(E_INVALIDARG);
            }
            let word = |memory: &mut dyn GuestMemory, k: u64| u32_at(memory, at + 4 * k).unwrap_or(0);
            let (m, h, b, before, usage) = (word(memory, 0), f32::from_bits(word(memory, 1)), f32::from_bits(word(memory, 2)), f32::from_bits(word(memory, 3)), word(memory, 4));
            value(set(&|f| m <= 2 && h >= 0.0 && usage <= 2 && { f.spacing = (m, h, b); f.leading_before = before; f.gap_usage = usage; true }))
        }
        "GetTextAlignment" => value(u64::from(f.align)),
        "GetParagraphAlignment" => value(u64::from(f.paragraph)),
        "GetWordWrapping" => value(u64::from(f.wrapping)),
        "GetReadingDirection" => value(u64::from(f.reading)),
        "GetFlowDirection" => value(u64::from(f.flow)),
        "GetIncrementalTabStop" => Answer::Float(f.tab_stop()),
        "GetTrimming" => {
            for (k, v) in f.trimming.iter().enumerate() {
                put32(memory, if arg(1) == 0 { 0 } else { arg(1) + 4 * k as u64 }, *v);
            }
            add_ref(ctx, memory, f.sign);
            if arg(2) != 0 {
                write_ptr(memory, arg(2), f.sign);
            }
            value(S_OK)
        }
        "GetLineSpacing" => {
            put32(memory, arg(1), f.spacing.0);
            put_f32(memory, arg(2), f.spacing.1);
            put_f32(memory, arg(3), f.spacing.2);
            value(S_OK)
        }
        "GetLineSpacing2" | "GetLineSpacing3" => {
            let at = arg(1);
            if at == 0 {
                return value(E_INVALIDARG);
            }
            for (k, v) in [f.spacing.0, f.spacing.1.to_bits(), f.spacing.2.to_bits(), f.leading_before.to_bits(), f.gap_usage].into_iter().enumerate() {
                put32(memory, at + 4 * k as u64, v);
            }
            value(S_OK)
        }
        "GetFontCollection" => value(put_collection(ctx, memory, f.collection, arg(1))),
        "GetFontFamilyNameLength" => value(wide(&f.family).len() as u64),
        "GetFontFamilyName" => value(put_name(memory, arg(1), p32(arg(2)), &f.family)),
        "GetFontWeight" => value(u64::from(f.weight)),
        "GetFontStyle" => value(u64::from(f.style)),
        "GetFontStretch" => value(u64::from(f.stretch)),
        "GetFontSize" => Answer::Float(f.size),
        "GetLocaleNameLength" => value(wide(&f.locale).len() as u64),
        "GetLocaleName" => value(put_name(memory, arg(1), p32(arg(2)), &f.locale)),
        // IDWriteTextFormat1 (IDWriteTextLayout2's too).
        "SetVerticalGlyphOrientation" => value(set(&|f| n <= 1 && { f.vertical = n; true })),
        "GetVerticalGlyphOrientation" => value(u64::from(f.vertical)),
        "SetLastLineWrapping" => value(set(&|f| { f.last_line_wrapping = n != 0; true })),
        "GetLastLineWrapping" => value(u64::from(f.last_line_wrapping)),
        "SetOpticalAlignment" => value(set(&|f| n <= 1 && { f.optical = n; true })),
        "GetOpticalAlignment" => value(u64::from(f.optical)),
        "SetFontFallback" => {
            let fallback = arg(1);
            add_ref(ctx, memory, fallback);
            value(set(&|f| { f.fallback = fallback; true }))
        }
        "GetFontFallback" => {
            add_ref(ctx, memory, f.fallback);
            if arg(1) != 0 {
                write_ptr(memory, arg(1), f.fallback);
            }
            value(S_OK)
        }
        // IDWriteTextFormat3 and IDWriteTextLayout4: no font axes are set
        // (OTW's fonts are drawn at their instances).
        "GetFontAxisValueCount" => value(0),
        "GetAutomaticFontAxes" => value(u64::from(f.automatic_axes)),
        "SetAutomaticFontAxes" => value(set(&|f| n <= 1 && { f.automatic_axes = n; true })),
        "SetFontAxisValues" => value(S_OK),
        "GetFontAxisValues" => value(S_OK),
        _ if kind == Kind::TextLayout => layout_call(ctx, memory, this, method, a),
        _ => value(E_NOTIMPL),
    }
}

fn p32(value: u64) -> u32 {
    value as u32
}

/// A format's collection handed out: the system's for none.
fn put_collection(ctx: &ApiContext, memory: &mut dyn GuestMemory, collection: u64, out: u64) -> u64 {
    let collection = if collection == 0 { u64::from(singleton(ctx, memory, SYSTEM, Object::Collection)) } else { collection };
    add_ref(ctx, memory, collection);
    if out != 0 {
        write_ptr(memory, out, collection);
    }
    S_OK
}

/// The methods of IDWriteTextLayout and the ones after it.
fn layout_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, a: &[u64]) -> Answer {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = Answer::Value;
    let Some(layout) = (match ctx.shared.borrow().ext.get::<State>().items.get(&this) {
        Some(Item::Layout(l)) => Some((**l).clone()),
        _ => None,
    }) else {
        return value(E_INVALIDARG);
    };
    // A range setter: (value, range), the FLOAT ones' value in a vector
    // register.
    let with = |change: &dyn Fn(&mut Layout) -> bool| -> u64 {
        match ctx.shared.borrow_mut().ext.get_mut::<State>().items.get_mut(&this) {
            Some(Item::Layout(l)) => {
                if !change(l) {
                    return E_INVALIDARG;
                }
                l.built = None;
                S_OK
            }
            _ => E_INVALIDARG,
        }
    };
    let ranged = |range: u64, change: &dyn Fn(&mut Props)| -> u64 {
        let (start, length) = range_arg(range);
        if start.checked_add(length).is_none() {
            return E_INVALIDARG;
        }
        with(&|l| {
            l.set(start, length, change);
            true
        })
    };
    let n = arg(1) as u32;
    match method {
        "SetMaxWidth" | "SetMaxHeight" => {
            let v = float_at(memory, a, 1, 0);
            let width = method == "SetMaxWidth";
            value(with(&|l| v >= 0.0 && {
                if width { l.max_width = v } else { l.max_height = v }
                true
            }))
        }
        "GetMaxWidth" => Answer::Float(layout.max_width),
        "GetMaxHeight" => Answer::Float(layout.max_height),
        "SetFontCollection" => {
            let collection = arg(1);
            value(ranged(arg(2), &|p| p.collection = collection))
        }
        "SetFontFamilyName" | "SetLocaleName" => {
            if arg(1) == 0 {
                return value(E_INVALIDARG);
            }
            let name = wide_at(memory, arg(1));
            let family = method == "SetFontFamilyName";
            value(ranged(arg(2), &|p| if family { p.family = name.clone() } else { p.locale = name.clone() }))
        }
        "SetFontWeight" => {
            if !(1..=999).contains(&n) {
                return value(E_INVALIDARG);
            }
            value(ranged(arg(2), &|p| p.weight = n))
        }
        "SetFontStyle" => {
            if n > 2 {
                return value(E_INVALIDARG);
            }
            value(ranged(arg(2), &|p| p.style = n))
        }
        "SetFontStretch" => {
            if !(1..=9).contains(&n) {
                return value(E_INVALIDARG);
            }
            value(ranged(arg(2), &|p| p.stretch = n))
        }
        "SetFontSize" => {
            let size = float_at(memory, a, 1, 0);
            if !valid_size(size) {
                return value(E_INVALIDARG);
            }
            value(ranged(arg(int_at(memory, 2, 1)), &|p| p.size = size))
        }
        "SetUnderline" => value(ranged(arg(2), &|p| p.underline = n != 0)),
        "SetStrikethrough" => value(ranged(arg(2), &|p| p.strikethrough = n != 0)),
        "SetPairKerning" => value(ranged(arg(2), &|p| p.kerning = n != 0)),
        "SetDrawingEffect" | "SetInlineObject" | "SetTypography" => {
            // The object is kept: the program may release its own
            // reference before it draws.
            let object = arg(1);
            add_ref(ctx, memory, object);
            let field = method;
            value(ranged(arg(2), &|p| match field {
                "SetDrawingEffect" => p.effect = object,
                "SetInlineObject" => p.inline = object,
                _ => p.typography = object,
            }))
        }
        "SetCharacterSpacing" => {
            // (FLOAT leading, FLOAT trailing, FLOAT minimum advance, range)
            let s = [float_at(memory, a, 1, 0), float_at(memory, a, 2, 1), float_at(memory, a, 3, 2)];
            if s[2] < 0.0 {
                return value(E_INVALIDARG);
            }
            value(ranged(arg(int_at(memory, 4, 3)), &|p| p.character_spacing = s))
        }
        // The getters of a position: (position, &value, &range).
        "GetFontCollectionAt" | "GetFontFamilyNameLengthAt" | "GetFontWeightAt" | "GetFontStyleAt" | "GetFontStretchAt" | "GetFontSizeAt"
        | "GetUnderline" | "GetStrikethrough" | "GetDrawingEffect" | "GetInlineObject" | "GetTypography" | "GetLocaleNameLengthAt"
        | "GetPairKerning" => {
            let (props, start, length) = layout.span_at(n);
            let out = arg(2);
            let hr = match method {
                "GetFontCollectionAt" => put_collection(ctx, memory, props.collection, out),
                "GetFontFamilyNameLengthAt" => {
                    put32(memory, out, wide(&props.family).len() as u32);
                    S_OK
                }
                "GetLocaleNameLengthAt" => {
                    put32(memory, out, wide(&props.locale).len() as u32);
                    S_OK
                }
                "GetFontWeightAt" => {
                    put32(memory, out, props.weight);
                    S_OK
                }
                "GetFontStyleAt" => {
                    put32(memory, out, props.style);
                    S_OK
                }
                "GetFontStretchAt" => {
                    put32(memory, out, props.stretch);
                    S_OK
                }
                "GetFontSizeAt" => {
                    put_f32(memory, out, props.size);
                    S_OK
                }
                "GetUnderline" | "GetStrikethrough" | "GetPairKerning" => {
                    let on = match method {
                        "GetUnderline" => props.underline,
                        "GetStrikethrough" => props.strikethrough,
                        _ => props.kerning,
                    };
                    put32(memory, out, u32::from(on));
                    S_OK
                }
                _ => {
                    let object = match method {
                        "GetDrawingEffect" => props.effect,
                        "GetInlineObject" => props.inline,
                        _ => props.typography,
                    };
                    add_ref(ctx, memory, object);
                    if out != 0 {
                        write_ptr(memory, out, object);
                    }
                    S_OK
                }
            };
            put_range(memory, arg(3), start, length);
            value(hr)
        }
        "GetFontFamilyNameAt" | "GetLocaleNameAt" => {
            // (position, buffer, size, &range)
            let (props, start, length) = layout.span_at(n);
            let name = if method == "GetFontFamilyNameAt" { &props.family } else { &props.locale };
            let hr = put_name(memory, arg(2), arg(3) as u32, name);
            put_range(memory, arg(4), start, length);
            value(hr)
        }
        "GetCharacterSpacing" => {
            // (position, &leading, &trailing, &minimum, &range)
            let (props, start, length) = layout.span_at(n);
            for (k, v) in props.character_spacing.iter().enumerate() {
                put_f32(memory, arg(2 + k), *v);
            }
            put_range(memory, arg(5), start, length);
            value(S_OK)
        }
        "InvalidateLayout" => value(with(&|_| true)),
        _ => value(typeset_call(ctx, memory, this, method, a)),
    }
}

/// The methods that need the layout typeset.
fn typeset_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some((built, layout)) = built(ctx, memory, this) else { return E_INVALIDARG };
    let (b, t) = (&*built, &built.typeset);
    let put_hit = |memory: &mut dyn GuestMemory, at: u64, hit: &layout::Hit| {
        if at == 0 {
            return;
        }
        let words = [hit.position, hit.length, hit.left.to_bits(), hit.top.to_bits(), hit.width.to_bits(), hit.height.to_bits(), 0, 1, 0];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    };
    match method {
        "GetMetrics" | "GetMetrics2" => {
            // DWRITE_TEXT_METRICS (and METRICS1's height with the
            // trailing whitespace).
            let at = arg(1);
            if at == 0 {
                return E_INVALIDARG;
            }
            let mut words = vec![t.left.to_bits(), t.top.to_bits(), t.width.to_bits(), t.width_trailing.to_bits(), t.height.to_bits(), layout.max_width.to_bits(), layout.max_height.to_bits(), 1, t.lines.len() as u32];
            if method == "GetMetrics2" {
                words.push(t.height.to_bits());
            }
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(at, &bytes);
            S_OK
        }
        "GetLineMetrics" | "GetLineMetrics3" => {
            // (lines, max count, &count): DWRITE_LINE_METRICS (24 bytes)
            // or ..._METRICS1 (32: the leading before and after).
            let (at, max, count) = (arg(1), arg(2) as u32, arg(3));
            put32(memory, count, t.lines.len() as u32);
            if (max as usize) < t.lines.len() {
                return E_NOT_SUFFICIENT_BUFFER;
            }
            let stride = if method == "GetLineMetrics" { 24 } else { 32 };
            for (k, line) in t.lines.iter().enumerate() {
                let mut words = vec![line.length, line.trailing, line.newline, line.height.to_bits(), line.baseline.to_bits(), u32::from(line.trimmed)];
                if stride == 32 {
                    words.extend([0, 0]);
                }
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(at + (k * stride) as u64, &bytes);
            }
            S_OK
        }
        "GetOverhangMetrics" => {
            let o = t.overhang(&b.clusters, &b.params);
            for (k, v) in o.iter().enumerate() {
                put_f32(memory, if arg(1) == 0 { 0 } else { arg(1) + 4 * k as u64 }, *v);
            }
            S_OK
        }
        "GetClusterMetrics" => {
            // (metrics, max count, &count): DWRITE_CLUSTER_METRICS, a
            // FLOAT width, a UINT16 length and flags.
            let (at, max, count) = (arg(1), arg(2) as u32, arg(3));
            put32(memory, count, b.clusters.len() as u32);
            if (max as usize) < b.clusters.len() {
                return E_NOT_SUFFICIENT_BUFFER;
            }
            // The widths as laid out: a tab's to its stop, a justified
            // blank's widened.
            let mut widths: Vec<f32> = b.clusters.iter().map(|c| c.width).collect();
            for line in &b.typeset.lines {
                for (k, w) in line.widths.iter().enumerate() {
                    if let Some(slot) = widths.get_mut(line.first + k) {
                        *slot = *w;
                    }
                }
            }
            let mut bytes = Vec::with_capacity(b.clusters.len() * 8);
            for (c, width) in b.clusters.iter().zip(widths) {
                let has = |flag: u8| u16::from(c.flags & flag != 0);
                let flags = has(layout::CAN_WRAP) | has(layout::WHITESPACE) << 1 | has(layout::NEWLINE) << 2 | has(layout::SOFT_HYPHEN) << 3;
                bytes.extend_from_slice(&width.to_le_bytes());
                bytes.extend_from_slice(&(c.length as u16).to_le_bytes());
                bytes.extend_from_slice(&flags.to_le_bytes());
            }
            let _ = memory.write_bytes_at(at, &bytes);
            S_OK
        }
        "DetermineMinWidth" => {
            if arg(1) == 0 {
                return E_INVALIDARG;
            }
            put_f32(memory, arg(1), layout::min_width(&b.clusters, b.params.tab_stop));
            S_OK
        }
        "HitTestPoint" => {
            // (FLOAT x, FLOAT y, &trailing, &inside, &metrics)
            let (x, y) = (float_at(memory, a, 1, 0), float_at(memory, a, 2, 1));
            let (trailing, inside, hit) = t.hit_point(&b.clusters, x, y);
            let outs = [arg(int_at(memory, 3, 2)), arg(int_at(memory, 4, 2)), arg(int_at(memory, 5, 2))];
            put32(memory, outs[0], u32::from(trailing));
            put32(memory, outs[1], u32::from(inside));
            put_hit(memory, outs[2], &hit);
            S_OK
        }
        "HitTestTextPosition" => {
            // (position, trailing, &x, &y, &metrics)
            let (x, y, hit) = t.hit_position(&b.clusters, arg(1) as u32, arg(2) as u32 != 0);
            put_f32(memory, arg(3), x);
            put_f32(memory, arg(4), y);
            put_hit(memory, arg(5), &hit);
            S_OK
        }
        "HitTestTextRange" => {
            // (position, length, FLOAT x, FLOAT y, metrics, max, &count)
            let origin = (float_at(memory, a, 3, 0), float_at(memory, a, 4, 1));
            let (at, max, count) = (arg(int_at(memory, 5, 2)), arg(int_at(memory, 6, 2)) as u32, arg(int_at(memory, 7, 2)));
            let hits = t.hit_range(&b.clusters, arg(1) as u32, arg(2) as u32, origin);
            put32(memory, count, hits.len() as u32);
            if (max as usize) < hits.len() {
                return E_NOT_SUFFICIENT_BUFFER;
            }
            for (k, hit) in hits.iter().enumerate() {
                put_hit(memory, at + 36 * k as u64, hit);
            }
            S_OK
        }
        "Draw" => {
            // (context, renderer, FLOAT x, FLOAT y)
            let origin = (float_at(memory, a, 3, 0), float_at(memory, a, 4, 1));
            draw::draw(ctx, memory, &layout, b, arg(1), arg(2), origin)
        }
        _ => {
            if trace() || crate::win32::stub_missing() {
                eprintln!("[dwrite] TextLayout.{method} is not implemented");
            }
            E_NOTIMPL
        }
    }
}

/// IDWriteTypography: its features, (tag, parameter) each.
fn typography(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let mut shared = ctx.shared.borrow_mut();
    let Some(Item::Typography(features)) = shared.ext.get_mut::<State>().items.get_mut(&this) else { return E_INVALIDARG };
    match method {
        // (DWRITE_FONT_FEATURE by value: the tag, then the parameter)
        "AddFontFeature" => {
            features.push((arg(1) as u32, (arg(1) >> 32) as u32));
            S_OK
        }
        "GetFontFeatureCount" => features.len() as u64,
        "GetFontFeature" => match features.get(arg(1) as usize) {
            Some(&(tag, parameter)) => {
                put32(memory, arg(2), tag);
                if arg(2) != 0 {
                    put32(memory, arg(2) + 4, parameter);
                }
                S_OK
            }
            None => E_INVALIDARG,
        },
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
