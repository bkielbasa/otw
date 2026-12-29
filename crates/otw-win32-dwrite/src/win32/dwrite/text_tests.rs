//! Text formats and layouts (#1948), replaying what Windows' DirectWrite
//! answered `text1948.cpp` (Server 2025 and 2022 alike, run 51614936382,
//! `testdata/text1948-windows.txt`): the vtable slots, a new format's and
//! layout's properties, the errors of bad arguments, and the metrics,
//! line and cluster metrics, hit tests and renderer calls of a few
//! strings in Arial, Courier New and Times New Roman (OTW's metric
//! compatible Liberation fonts), from 32-bit, x64 and ARM64 code. The
//! probe's report is made here again, line for line, and compared with
//! Windows' (numbers to a hundredth).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{self, Sparse};

const WINDOWS: &str = include_str!("testdata/text1948-windows.txt");

/// The renderer's vtable entries: slot `n` at FUNCS + 16n.
const FUNCS: u64 = 0x6000_0000;
const RENDERER: u64 = 0x5000_0000;
const CTX: u64 = 0x1234;
const EFFECT_A: u64 = 0xA000;
const EFFECT_B: u64 = 0xB000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Abi {
    X86,
    X64,
    Arm64,
}

/// The program's memory and registers, and a renderer that writes what
/// it is called with as the probe's renderer prints it.
struct Guest {
    m: Sparse,
    abi: Abi,
    regs: [u64; 8],
    xmm0: u64,
    out: Vec<String>,
}

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.abi == Abi::X86 { 4 } else { 8 }
    }
    fn is_arm64(&self) -> bool {
        self.abi == Abi::Arm64
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.regs.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.xmm0 = bits;
    }
    fn call_guest_at(&mut self, _func: u64, _args: &[u64]) -> Option<u64> {
        Some(1)
    }
    fn call_guest_float(&mut self, func: u64, args: &[u64], _floats: &[bool]) -> Option<(u64, u64)> {
        self.render(func, args);
        Some((0, 0))
    }
}

fn effect_name(effect: u64) -> &'static str {
    match effect {
        0 => "none",
        EFFECT_A => "A",
        EFFECT_B => "B",
        _ => "other",
    }
}

/// UTF-16 as the probe prints it: quoted, all but printable ASCII as \uXXXX.
fn quoted(units: &[u16]) -> String {
    let mut s = String::from("\"");
    for &u in units {
        if (0x20..0x7F).contains(&u) && u != u16::from(b'"') && u != u16::from(b'\\') {
            s.push(u as u8 as char);
        } else {
            s.push_str(&format!("\\u{u:04x}"));
        }
    }
    s.push('"');
    s
}

impl Guest {
    fn ptr(&mut self, at: u64) -> u64 {
        read_ptr(self, at)
    }
    fn u32(&mut self, at: u64) -> u32 {
        self.read_u32(at as u32).unwrap_or(0)
    }
    fn f32(&mut self, at: u64) -> f32 {
        f32::from_bits(self.u32(at))
    }
    fn units(&mut self, at: u64, n: u32) -> Vec<u16> {
        (0..u64::from(n)).map(|k| self.read_bytes(at as u32 + 2 * k as u32, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))).collect()
    }
    fn string(&mut self, at: u64) -> Vec<u16> {
        let mut out = Vec::new();
        while at != 0 && out.len() < 256 {
            let u = self.units(at + 2 * out.len() as u64, 1)[0];
            if u == 0 {
                break;
            }
            out.push(u);
        }
        out
    }

    fn render(&mut self, func: u64, a: &[u64]) {
        let f = |v: u64| f32::from_bits(v as u32);
        let p = u64::from(self.ptr_size());
        let ctx = format!("ctx={:016X}", a[1]);
        match (func - FUNCS) / 16 {
            3 => {
                let _ = self.write_u32(a[2] as u32, 0);
                self.out.push(format!("draw IsPixelSnappingDisabled {ctx}"));
            }
            4 => {
                let identity: Vec<u8> = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = self.write_bytes(a[2] as u32, &identity);
                self.out.push(format!("draw GetCurrentTransform {ctx}"));
            }
            5 => {
                let _ = self.write_u32(a[2] as u32, 1.0f32.to_bits());
                self.out.push(format!("draw GetPixelsPerDip {ctx}"));
            }
            6 => {
                let (x, y, mode, run, desc, effect) = (f(a[2]), f(a[3]), a[4], a[5], a[6], a[7]);
                let face = self.ptr(run);
                let em = self.f32(run + p);
                let count = self.u32(run + p + 4);
                let advances = self.ptr(run + 2 * p + 8);
                let offsets = self.ptr(run + 3 * p + 8);
                let (sideways, bidi) = (self.u32(run + 4 * p + 8), self.u32(run + 4 * p + 12));
                self.out.push(format!(
                    "draw DrawGlyphRun {ctx} x={x} y={y} mode={mode} em={em} count={count} sideways={sideways} bidi={bidi} face={} effect={}",
                    if face != 0 { "set" } else { "null" },
                    effect_name(effect)
                ));
                let line: String = (0..u64::from(count)).map(|k| format!(" {}", self.f32(advances + 4 * k))).collect();
                self.out.push(format!("draw  advances{line}"));
                let line: String = (0..u64::from(count)).map(|k| format!(" {},{}", self.f32(offsets + 8 * k), self.f32(offsets + 8 * k + 4))).collect();
                self.out.push(format!("draw  offsets {}{line}", if offsets != 0 { "set" } else { "null" }));
                let locale = self.ptr(desc);
                let string = self.ptr(desc + p);
                let length = self.u32(desc + 2 * p);
                let clusters = self.ptr(desc + if p == 8 { 24 } else { 12 });
                let position = self.u32(desc + if p == 8 { 32 } else { 16 });
                let text = self.units(string, length);
                let locale = self.string(locale);
                let map: String = self.units(clusters, length).iter().map(|c| format!(" {c}")).collect();
                self.out.push(format!("draw  desc set position={position} length={length} {} locale={} clusters{map}", quoted(&text), quoted(&locale)));
            }
            7 | 8 => {
                let underline = (func - FUNCS) / 16 == 7;
                let (x, y, s, effect) = (f(a[2]), f(a[3]), a[4], a[5]);
                let (width, thickness, offset) = (self.f32(s), self.f32(s + 4), self.f32(s + 8));
                let line = if underline {
                    let (height, rd, fd) = (self.f32(s + 12), self.u32(s + 16), self.u32(s + 20));
                    let (locale, mode) = (self.ptr(s + 24), self.u32(s + if p == 8 { 32 } else { 28 }));
                    let locale = if locale != 0 { quoted(&self.string(locale)) } else { String::new() };
                    format!("draw DrawUnderline {ctx} x={x} y={y} width={width} thickness={thickness} offset={offset} runHeight={height} rd={rd} fd={fd} mode={mode} effect={} locale={locale}", effect_name(effect))
                } else {
                    let (rd, fd) = (self.u32(s + 12), self.u32(s + 16));
                    let (locale, mode) = (self.ptr(s + if p == 8 { 24 } else { 20 }), self.u32(s + if p == 8 { 32 } else { 24 }));
                    let locale = if locale != 0 { quoted(&self.string(locale)) } else { String::new() };
                    format!("draw DrawStrikethrough {ctx} x={x} y={y} width={width} thickness={thickness} offset={offset} rd={rd} fd={fd} mode={mode} effect={} locale={locale}", effect_name(effect))
                };
                self.out.push(line);
            }
            9 => {
                // The object's metrics are asked after Draw (`SIGN`).
                self.out.push(format!("draw DrawInlineObject {ctx} x={} y={} sideways={} rtl={} effect={} SIGN={}", f(a[2]), f(a[3]), a[5], a[6], effect_name(a[7]), a[4]));
            }
            slot => panic!("renderer slot {slot}"),
        }
    }
}

/// Direct2D's DrawTextLayout puts a layout's glyphs where the layout has
/// them, and D2D1_DRAW_TEXT_OPTIONS_CLIP keeps them in its box (#2909).
#[test]
fn a_direct2d_target_draws_a_layouts_text() {
    use crate::win32::dwrite::d2d;
    for abi in [Abi::X64, Abi::Arm64] {
        let mut probe = Probe::new(abi);
        let format = probe.format("Arial", 16.0);
        let layout = probe.layout("HHHH", format, 100.0, 30.0);
        let narrow = probe.layout("HHHH", format, 12.0, 30.0);
        probe.hr("DW_TextLayout_SetWordWrapping", &[I(narrow), I(1)]);
        let call = |probe: &mut Probe, name: &str, args: &[u64]| {
            let outcome = d2d::call(&probe.ctx, &mut probe.g, name, args).unwrap_or_else(|| panic!("{name}"));
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        let (out, properties, window, colour) = (probe.out(8), probe.out(32), probe.out(32), probe.out(16));
        let iid = probe.out(16);
        let _ = probe.g.write_bytes(iid as u32, &d2d::guid(d2d::IID_FACTORY));
        assert_eq!(call(&mut probe, "D2D1CreateFactory", &[0, iid, 0, out]), 0);
        let factory = probe.ptr(out);
        let _ = probe.g.write_bytes(window as u32, &[1u64.to_le_bytes(), (60u64 | 30 << 32).to_le_bytes()].concat());
        assert_eq!(call(&mut probe, "D2D_Factory_CreateHwndRenderTarget", &[factory, properties, window, out]), 0);
        let target = probe.ptr(out);
        let _ = probe.g.write_bytes(colour as u32, &[0.0f32, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        call(&mut probe, "D2D_HwndTarget_CreateSolidColorBrush", &[target, colour, 0, out]);
        let brush = probe.ptr(out);
        // The columns with ink, and the rows, after drawing on white.
        let draw = |probe: &mut Probe, layout: u64, options: u64| {
            call(probe, "D2D_HwndTarget_BeginDraw", &[target]);
            let _ = probe.g.write_bytes(colour as u32, &[1.0f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
            call(probe, "D2D_HwndTarget_Clear", &[target, colour]);
            let origin = u64::from(10.0f32.to_bits()) | u64::from(5.0f32.to_bits()) << 32;
            let args = if probe.g.abi == Abi::Arm64 {
                (probe.g.regs[0], probe.g.regs[1]) = (u64::from(10.0f32.to_bits()), u64::from(5.0f32.to_bits()));
                vec![target, layout, brush, options]
            } else {
                vec![target, origin, layout, brush, options]
            };
            call(probe, "D2D_HwndTarget_DrawTextLayout", &args);
            assert_eq!(call(probe, "D2D_HwndTarget_EndDraw", &[target, 0, 0]), 0);
            let shared = probe.ctx.shared.borrow();
            let pixels = &shared.ext.get::<d2d::State>().buffers[&(target as u32)];
            let ink: Vec<(usize, usize)> = pixels.chunks(4).enumerate().filter(|(_, px)| px[0] < 128).map(|(i, _)| (i % 60, i / 60)).collect();
            assert!(!ink.is_empty());
            let (xs, ys): (Vec<_>, Vec<_>) = ink.into_iter().unzip();
            (*xs.iter().min().unwrap(), *xs.iter().max().unwrap(), *ys.iter().min().unwrap(), *ys.iter().max().unwrap())
        };
        // Arial's "H" at 16: 11 1/2 DIPs a letter, caps 11 1/2 above a
        // baseline 14 1/2 below the layout's top.
        let (left, right, top, bottom) = draw(&mut probe, layout, 0);
        assert!((11..=12).contains(&left) && (52..=56).contains(&right), "{abi:?} {left} {right}");
        assert!((7..=9).contains(&top) && (18..=20).contains(&bottom), "{abi:?} {top} {bottom}");
        let (left, right, ..) = draw(&mut probe, narrow, 2);
        assert!((11..=12).contains(&left) && right < 22, "{abi:?} clipped: {left} {right}");
    }
}

#[derive(Clone, Copy)]
enum A {
    I(u64),
    F(f32),
}
use A::{F, I};

/// The probe again: a factory, scratch memory for the calls' outputs and
/// strings, and the report it prints.
struct Probe {
    ctx: ApiContext,
    g: Guest,
    factory: u64,
    next: u64,
    lines: Vec<String>,
}

impl Probe {
    fn new(abi: Abi) -> Probe {
        let (ctx, m) = if abi == Abi::X86 { testing::x86() } else { testing::x64() };
        let mut probe = Probe { ctx, g: Guest { m, abi, regs: [0; 8], xmm0: 0, out: Vec::new() }, factory: 0, next: 0x1_0000, lines: Vec::new() };
        let p = u64::from(probe.g.ptr_size());
        let table = RENDERER + 0x100;
        for slot in 0..10 {
            write_ptr(&mut probe.g, table + slot * p, FUNCS + slot * 16);
        }
        write_ptr(&mut probe.g, RENDERER, table);
        let out = probe.out(8);
        assert_eq!(probe.call("DWriteCreateFactory", &[I(0), I(0), I(out)]), S_OK);
        probe.factory = probe.ptr(out);
        probe
    }

    fn out(&mut self, size: u64) -> u64 {
        let at = self.next;
        self.next += (size + 15) & !15;
        let _ = self.g.write_bytes(at as u32, &vec![0; size as usize]);
        at
    }

    fn text(&mut self, text: &str) -> u64 {
        let bytes = testing::wide(text);
        let at = self.out(bytes.len() as u64);
        let _ = self.g.write_bytes(at as u32, &bytes);
        at
    }

    fn ptr(&mut self, at: u64) -> u64 {
        self.g.ptr(at)
    }

    fn outcome(&mut self, name: &str, args: &[A]) -> ApiOutcome {
        let bits = |a: &A| match *a {
            I(v) => v,
            F(f) => u64::from(f.to_bits()),
        };
        let wide: Vec<u64> = match self.g.abi {
            Abi::X86 => {
                let joined = joined(name);
                let mut slots = Vec::new();
                for (k, a) in args.iter().enumerate() {
                    slots.push(bits(a) as u32);
                    if joined.contains(&k) {
                        slots.push((bits(a) >> 32) as u32);
                    }
                }
                assert_eq!(arg_count32(name), Some(slots.len()), "{name}'s stack slots");
                widen32(name, &slots)
            }
            Abi::X64 => {
                for (k, a) in args.iter().enumerate() {
                    if let (F(_), true) = (a, k < 4) {
                        self.g.regs[k] = bits(a);
                    }
                }
                args.iter().map(bits).collect()
            }
            Abi::Arm64 => {
                let mut s = 0;
                let mut ints = Vec::new();
                for a in args {
                    match a {
                        F(_) => {
                            self.g.regs[s] = bits(a);
                            s += 1;
                        }
                        I(v) => ints.push(*v),
                    }
                }
                ints
            }
        };
        super::super::call(&self.ctx, &mut self.g, name, &wide).unwrap_or_else(|| panic!("{name} not handled"))
    }

    fn call(&mut self, name: &str, args: &[A]) -> u64 {
        let o = self.outcome(name, args);
        if self.g.abi == Abi::X86 { u64::from(o.value) } else { o.wide.unwrap_or(u64::from(o.value)) }
    }

    fn hr(&mut self, name: &str, args: &[A]) -> u32 {
        self.call(name, args) as u32
    }

    fn float(&mut self, name: &str, args: &[A]) -> f32 {
        let o = self.outcome(name, args);
        if self.g.abi == Abi::X86 { f32::from_bits(o.value) } else { f32::from_bits(self.g.xmm0 as u32) }
    }

    fn f32(&mut self, at: u64) -> f32 {
        self.g.f32(at)
    }

    fn u32(&mut self, at: u64) -> u32 {
        self.g.u32(at)
    }

    fn say(&mut self, line: String) {
        self.lines.push(line);
    }

    fn format(&mut self, family: &str, size: f32) -> u64 {
        let (family, locale, out) = (self.text(family), self.text("en-us"), self.out(8));
        let f = self.factory;
        assert_eq!(self.hr("DW_Factory_CreateTextFormat", &[I(f), I(family), I(0), I(400), I(0), I(5), F(size), I(locale), I(out)]), 0);
        self.ptr(out)
    }

    fn layout(&mut self, text: &str, format: u64, width: f32, height: f32) -> u64 {
        let (string, out) = (self.text(text), self.out(8));
        let n = text.encode_utf16().count() as u64;
        let f = self.factory;
        assert_eq!(self.hr("DW_Factory_CreateTextLayout", &[I(f), I(string), I(n), I(format), F(width), F(height), I(out)]), 0);
        self.ptr(out)
    }

    /// `format_props`: the format's (or layout's) properties.
    fn format_props(&mut self, tag: &str, kind: &str, f: u64) {
        let m = |name: &str| format!("DW_{kind}_{name}");
        for name in ["TextAlignment", "ParagraphAlignment", "WordWrapping", "ReadingDirection", "FlowDirection"] {
            let v = self.call(&m(&format!("Get{name}")), &[I(f)]);
            self.say(format!("{tag} {name}={v}"));
        }
        let stop = self.float(&m("GetIncrementalTabStop"), &[I(f)]);
        self.say(format!("{tag} IncrementalTabStop={stop}"));
        let (t, sign) = (self.out(12), self.out(8));
        let hr = self.hr(&m("GetTrimming"), &[I(f), I(t), I(sign)]);
        let (g, d, c) = (self.u32(t), self.u32(t + 4), self.u32(t + 8));
        let sign = if self.ptr(sign) != 0 { "set" } else { "null" };
        self.say(format!("{tag} Trimming=0x{hr:08x} {g} {d} {c} sign={sign}"));
        let (a, b, c) = (self.out(4), self.out(4), self.out(4));
        let hr = self.hr(&m("GetLineSpacing"), &[I(f), I(a), I(b), I(c)]);
        let (method, spacing, baseline) = (self.u32(a), self.f32(b), self.f32(c));
        self.say(format!("{tag} LineSpacing=0x{hr:08x} {method} {spacing} {baseline}"));
        let (out, system) = (self.out(8), self.out(8));
        let hr = self.hr(&m("GetFontCollection"), &[I(f), I(out)]);
        let factory = self.factory;
        self.call("DW_Factory_GetSystemFontCollection", &[I(factory), I(system), I(0)]);
        let same = if self.ptr(out) == self.ptr(system) { "system" } else { "other" };
        self.say(format!("{tag} FontCollection=0x{hr:08x} {same}"));
        for (name, length) in [("FontFamilyName", "FontFamilyNameLength"), ("LocaleName", "LocaleNameLength")] {
            let n = self.call(&m(&format!("Get{length}")), &[I(f)]);
            let buffer = self.out(128);
            let hr = self.hr(&m(&format!("Get{name}")), &[I(f), I(buffer), I(64)]);
            let text = self.g.string(buffer);
            self.say(format!("{tag} {name}={n} 0x{hr:08x} {}", quoted(&text)));
            if name == "FontFamilyName" {
                let hr = self.hr(&m("GetFontFamilyName"), &[I(f), I(buffer), I(n)]);
                self.say(format!("{tag} FontFamilyNameShort=0x{hr:08x}"));
                for prop in ["FontWeight", "FontStyle", "FontStretch"] {
                    let v = self.call(&m(&format!("Get{prop}")), &[I(f)]);
                    self.say(format!("{tag} {prop}={v}"));
                }
                let size = self.float(&m("GetFontSize"), &[I(f)]);
                self.say(format!("{tag} FontSize={size}"));
            }
        }
    }

    /// `layout_report`: metrics, overhang, lines, clusters, the narrowest
    /// width, and what Draw calls.
    fn report(&mut self, tag: &str, l: u64, draw: bool) {
        let at = self.out(36);
        let hr = self.hr("DW_TextLayout_GetMetrics", &[I(l), I(at)]);
        let v: Vec<f32> = (0..7).map(|k| self.f32(at + 4 * k)).collect();
        let (depth, lines) = (self.u32(at + 28), self.u32(at + 32));
        self.say(format!(
            "{tag} metrics=0x{hr:08x} left={} top={} width={} trailing={} height={} layoutWidth={} layoutHeight={} depth={depth} lines={lines}",
            v[0], v[1], v[2], v[3], v[4], v[5], v[6]
        ));
        let at = self.out(16);
        self.hr("DW_TextLayout_GetOverhangMetrics", &[I(l), I(at)]);
        let o: Vec<f32> = (0..4).map(|k| self.f32(at + 4 * k)).collect();
        self.say(format!("{tag} overhang left={} top={} right={} bottom={}", o[0], o[1], o[2], o[3]));
        let (at, count) = (self.out(24 * 32), self.out(4));
        self.hr("DW_TextLayout_GetLineMetrics", &[I(l), I(at), I(32), I(count)]);
        for k in 0..u64::from(self.u32(count)) {
            let b = at + 24 * k;
            let (length, trailing, newline, height, baseline, trimmed) = (self.u32(b), self.u32(b + 4), self.u32(b + 8), self.f32(b + 12), self.f32(b + 16), self.u32(b + 20));
            self.say(format!("{tag} line {k} length={length} trailing={trailing} newline={newline} height={height} baseline={baseline} trimmed={trimmed}"));
        }
        let (at, count) = (self.out(8 * 128), self.out(4));
        let hr = self.hr("DW_TextLayout_GetClusterMetrics", &[I(l), I(at), I(128), I(count)]);
        let n = self.u32(count);
        let mut line = format!("{tag} clusters=0x{hr:08x} {n}");
        for k in 0..u64::from(n) {
            let (width, word) = (self.f32(at + 8 * k), self.u32(at + 8 * k + 4));
            let flags: String = (0..5).map(|bit| if word >> (16 + bit) & 1 != 0 { '1' } else { '0' }).collect();
            line.push_str(&format!(" {width}/{}/{flags}", word & 0xFFFF));
        }
        self.say(line);
        let at = self.out(4);
        let hr = self.hr("DW_TextLayout_DetermineMinWidth", &[I(l), I(at)]);
        let min = self.f32(at);
        self.say(format!("{tag} minwidth=0x{hr:08x} {min}"));
        if draw {
            let hr = self.hr("DW_TextLayout_Draw", &[I(l), I(CTX), I(RENDERER), F(10.0), F(20.0)]);
            for line in std::mem::take(&mut self.g.out) {
                let line = match line.split_once(" SIGN=") {
                    Some((head, object)) => {
                        let object: u64 = object.parse().unwrap();
                        let at = self.out(16);
                        self.hr("DW_InlineObject_GetMetrics", &[I(object), I(at)]);
                        let (w, h, b) = (self.f32(at), self.f32(at + 4), self.f32(at + 8));
                        format!("{head} width={w} height={h} baseline={b}")
                    }
                    None => line,
                };
                self.say(line);
            }
            self.say(format!("hr draw result=0x{hr:08x}"));
        }
    }

    fn hit(&mut self, at: u64) -> String {
        let w: Vec<u32> = (0..9).map(|k| self.u32(at + 4 * k)).collect();
        let f = |k: usize| f32::from_bits(w[k]);
        format!("pos={} len={} left={} top={} width={} height={} bidi={} text={} trimmed={}", w[0], w[1], f(2), f(3), f(4), f(5), w[6], w[7], w[8])
    }

    /// `hit_tests`.
    fn hit_tests(&mut self, tag: &str, l: u64, length: u32) {
        let points = [(-5.0, 5.0), (0.0, 5.0), (3.0, 5.0), (10.0, 5.0), (30.0, 5.0), (33.0, 5.0), (70.0, 5.0), (500.0, 5.0), (10.0, -5.0), (10.0, 20.0), (10.0, 50.0), (10.0, 200.0)];
        for (x, y) in points {
            let (trailing, inside, m) = (self.out(4), self.out(4), self.out(36));
            let hr = self.hr("DW_TextLayout_HitTestPoint", &[I(l), F(x), F(y), I(trailing), I(inside), I(m)]);
            let (t, i, h) = (self.u32(trailing), self.u32(inside), self.hit(m));
            self.say(format!("{tag} point {x},{y}=0x{hr:08x} trailing={t} inside={i} {h}"));
        }
        for position in [0u32, 1, 5, 6, 10, 11, 12, 20, 100] {
            if position > length + 1 && position != 100 {
                continue;
            }
            for trailing in 0..2 {
                let (x, y, m) = (self.out(4), self.out(4), self.out(36));
                let hr = self.hr("DW_TextLayout_HitTestTextPosition", &[I(l), I(u64::from(position)), I(trailing), I(x), I(y), I(m)]);
                let (x, y, h) = (self.f32(x), self.f32(y), self.hit(m));
                self.say(format!("{tag} position {position},{trailing}=0x{hr:08x} x={x} y={y} {h}"));
            }
        }
        for (position, length) in [(0u64, 11u64), (3, 5), (0, 0), (5, 1), (0, 100), (200, 3), (6, 20)] {
            let (m, count) = (self.out(36 * 8), self.out(4));
            let hr = self.hr("DW_TextLayout_HitTestTextRange", &[I(l), I(position), I(length), F(100.0), F(200.0), I(m), I(8), I(count)]);
            let n = self.u32(count);
            let mut line = format!("{tag} range {position},{length}=0x{hr:08x} count={n}");
            for k in 0..u64::from(n.min(8)) {
                let h = self.hit(m + 36 * k);
                line.push_str(&format!(" [{h}]"));
            }
            self.say(line);
        }
        let (m, count) = (self.out(36), self.out(4));
        let hr = self.hr("DW_TextLayout_HitTestTextRange", &[I(l), I(0), I(u64::from(length)), F(0.0), F(0.0), I(m), I(0), I(count)]);
        let n = self.u32(count);
        self.say(format!("{tag} range none=0x{hr:08x} count={n}"));
    }

    /// `range_getters`.
    fn range_getters(&mut self, tag: &str, l: u64) {
        for position in [0u64, 3, 6, 10, 11, 50] {
            let (v, r) = (self.out(8), self.out(8));
            let range = |p: &mut Probe| format!("range={},{}", p.u32(r), p.u32(r + 4));
            let hr = self.hr("DW_TextLayout_GetFontWeightAt", &[I(l), I(position), I(v), I(r)]);
            let (w, rg) = (self.u32(v), range(self));
            self.say(format!("{tag} weight {position}=0x{hr:08x} {w} {rg}"));
            let hr = self.hr("DW_TextLayout_GetFontSizeAt", &[I(l), I(position), I(v), I(r)]);
            let (s, rg) = (self.f32(v), range(self));
            self.say(format!("{tag} size {position}=0x{hr:08x} {s} {rg}"));
            let name = self.out(128);
            let hr = self.hr("DW_TextLayout_GetFontFamilyNameAt", &[I(l), I(position), I(name), I(64), I(r)]);
            let (n, rg) = (self.g.string(name), range(self));
            self.say(format!("{tag} family {position}=0x{hr:08x} {} {rg}", quoted(&n)));
            let hr = self.hr("DW_TextLayout_GetUnderline", &[I(l), I(position), I(v), I(r)]);
            let (u, rg) = (self.u32(v), range(self));
            self.say(format!("{tag} underline {position}=0x{hr:08x} {u} {rg}"));
            let hr = self.hr("DW_TextLayout_GetDrawingEffect", &[I(l), I(position), I(v), I(r)]);
            let (e, rg) = (self.ptr(v), range(self));
            self.say(format!("{tag} effect {position}=0x{hr:08x} {} {rg}", effect_name(e)));
            let hr = self.hr("DW_TextLayout_GetLocaleNameLengthAt", &[I(l), I(position), I(v), I(r)]);
            let (n, rg) = (self.u32(v), range(self));
            self.say(format!("{tag} localelength {position}=0x{hr:08x} {n} {rg}"));
        }
    }
}

/// Windows' report lines that start with `prefix` (and the renderer's
/// lines after them).
fn windows_block(prefix: &str) -> Vec<String> {
    block(WINDOWS.lines(), prefix)
}

fn block<'a>(lines: impl Iterator<Item = &'a str>, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in lines {
        if line.starts_with(&format!("{prefix} ")) {
            inside = true;
        } else if inside && !(line.starts_with("draw") || line.starts_with("hr draw")) {
            inside = false;
        }
        if inside {
            out.push(line.to_string());
        }
    }
    out
}

/// Two report lines alike: their words the same, their numbers within
/// `tolerance` (the keys in `skip` not compared).
fn alike(ours: &str, theirs: &str, tolerance: f64, skip: &[&str]) -> bool {
    let words = |s: &str| -> Vec<String> { s.replace([',', '/', '[', ']', '='], " ").split_whitespace().map(str::to_string).collect() };
    let (a, b) = (words(ours), words(theirs));
    if a.len() != b.len() {
        return false;
    }
    let mut skipping = false;
    for (x, y) in a.iter().zip(&b) {
        if skipping {
            skipping = false;
            continue;
        }
        if skip.contains(&x.as_str()) && x == y {
            skipping = true;
            continue;
        }
        let same = x == y
            || match (x.parse::<f64>(), y.parse::<f64>()) {
                (Ok(p), Ok(q)) => (p - q).abs() <= tolerance,
                _ => x.strip_prefix("0x").zip(y.strip_prefix("0x")).is_some_and(|(p, q)| p.eq_ignore_ascii_case(q)),
            };
        if !same {
            return false;
        }
    }
    true
}

/// Our lines for `prefix` against Windows': one for one, alike. Lines
/// starting with any of `except` are left out of both.
fn compare(ours: &[String], prefix: &str, tolerance: f64, skip: &[&str], except: &[&str]) {
    let keep = |l: &&String| !except.iter().any(|e| l.starts_with(e)) && !l.starts_with("draw  face");
    let theirs: Vec<String> = windows_block(prefix).iter().filter(keep).cloned().collect();
    let ours: Vec<String> = block(ours.iter().map(String::as_str), prefix).iter().filter(keep).cloned().collect();
    assert!(!theirs.is_empty(), "no Windows lines for {prefix}");
    let diff: Vec<String> = ours
        .iter()
        .zip(&theirs)
        .filter(|(o, t)| !alike(o, t, tolerance, skip))
        .map(|(o, t)| format!("  ours:    {o}\n  windows: {t}"))
        .collect();
    assert!(diff.is_empty() && ours.len() == theirs.len(), "{prefix}: {} of our {} lines against {}:\n{}", diff.len(), ours.len(), theirs.len(), diff.join("\n"));
}

const ABIS: [Abi; 3] = [Abi::X86, Abi::X64, Abi::Arm64];

#[test]
fn each_method_sits_in_the_slot_msvc_calls() {
    // `slot format NAME=N`: IDWriteTextFormat3's and IDWriteTextLayout4's
    // methods in the order dwrite_3.h declares them.
    let mut seen = 0;
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("slot ")) {
        let (what, slot) = line.split_once('=').unwrap();
        let (interface, name) = what.split_once(' ').unwrap();
        let kind = match interface {
            "format" => Kind::TextFormat,
            "layout" => Kind::TextLayout,
            "typography" => Kind::Typography,
            _ => Kind::InlineObject,
        };
        let at = methods(kind).iter().position(|m| *m == name).unwrap_or_else(|| panic!("{interface} {name}"));
        assert_eq!(3 + at, slot.parse::<usize>().unwrap(), "{interface} {name}");
        seen += 1;
    }
    assert_eq!(seen, 111);
    assert_eq!(methods(Kind::TextLayout).len() + 3, 89);
}

#[test]
fn every_text_method_has_its_32_bit_stack_slots() {
    for kind in [Kind::TextFormat, Kind::TextLayout, Kind::Typography, Kind::InlineObject] {
        for method in methods(kind) {
            assert!(arg_count32(&format!("{}{method}", prefix(kind))).is_some(), "{kind:?} {method}");
        }
    }
    // A text range by value is two slots.
    assert_eq!(arg_count32("DW_TextLayout_SetFontWeight"), Some(4));
    assert_eq!(arg_count32("DW_TextLayout_SetCharacterSpacing"), Some(6));
    assert_eq!(arg_count32("DW_TextLayout_HitTestTextRange"), Some(8));
    assert_eq!(arg_count32("DW_Factory_CreateTextFormat"), Some(9));
    // The FLOAT getters' 32-bit code puts their result on the x87 stack.
    for name in ["DW_TextFormat_GetFontSize", "DW_TextLayout_GetMaxWidth", "DW_TextLayout_GetIncrementalTabStop"] {
        assert!(native32(name).is_some(), "{name}");
    }
    assert!(native32("DW_TextLayout_GetFontSizeAt").is_none());
}

#[test]
fn a_new_format_holds_what_it_was_given_and_bad_arguments_fail_as_on_windows() {
    for abi in ABIS {
        let mut p = Probe::new(abi);
        // create_errors
        let cases: [(&str, Option<&str>, u64, u64, u64, f32, Option<&str>); 18] = [
            ("ok", Some("Arial"), 400, 0, 5, 12.0, Some("en-us")),
            ("null_family", None, 400, 0, 5, 12.0, Some("en-us")),
            ("empty_family", Some(""), 400, 0, 5, 12.0, Some("en-us")),
            ("unknown_family", Some("No Such Family"), 400, 0, 5, 12.0, Some("en-us")),
            ("size_0", Some("Arial"), 400, 0, 5, 0.0, Some("en-us")),
            ("size_neg", Some("Arial"), 400, 0, 5, -1.0, Some("en-us")),
            ("size_tiny", Some("Arial"), 400, 0, 5, 0.001, Some("en-us")),
            ("size_huge", Some("Arial"), 400, 0, 5, 100000.0, Some("en-us")),
            ("weight_0", Some("Arial"), 0, 0, 5, 12.0, Some("en-us")),
            ("weight_1", Some("Arial"), 1, 0, 5, 12.0, Some("en-us")),
            ("weight_999", Some("Arial"), 999, 0, 5, 12.0, Some("en-us")),
            ("weight_1000", Some("Arial"), 1000, 0, 5, 12.0, Some("en-us")),
            ("style_3", Some("Arial"), 400, 3, 5, 12.0, Some("en-us")),
            ("stretch_0", Some("Arial"), 400, 0, 0, 12.0, Some("en-us")),
            ("stretch_9", Some("Arial"), 400, 0, 9, 12.0, Some("en-us")),
            ("stretch_10", Some("Arial"), 400, 0, 10, 12.0, Some("en-us")),
            ("null_locale", Some("Arial"), 400, 0, 5, 12.0, None),
            ("empty_locale", Some("Arial"), 400, 0, 5, 12.0, Some("")),
        ];
        for (what, family, weight, style, stretch, size, locale) in cases {
            let family = family.map_or(0, |f| p.text(f));
            let locale = locale.map_or(0, |l| p.text(l));
            let out = p.out(8);
            write_ptr(&mut p.g, out, 1);
            let f = p.factory;
            let hr = p.hr("DW_Factory_CreateTextFormat", &[I(f), I(family), I(0), I(weight), I(style), I(stretch), F(size), I(locale), I(out)]);
            let object = p.ptr(out);
            let state = if object == 1 { "untouched" } else if object != 0 { "object" } else { "null" };
            p.say(format!("create {what}=0x{hr:08x} {state}"));
            if hr == 0 && (weight != 400 || stretch != 5 || style != 0 || size != 12.0) {
                let (w, s, t) = (p.call("DW_TextFormat_GetFontWeight", &[I(object)]), p.call("DW_TextFormat_GetFontStyle", &[I(object)]), p.call("DW_TextFormat_GetFontStretch", &[I(object)]));
                let size = p.float("DW_TextFormat_GetFontSize", &[I(object)]);
                p.say(format!("create {what} props {w} {s} {t} {size}"));
            }
        }
        let lines = std::mem::take(&mut p.lines);
        compare(&lines, "create", 1e-6, &[], &[]);
        let f = p.format("Arial", 12.0);
        p.format_props("format", "TextFormat", f);
        let lines = std::mem::take(&mut p.lines);
        compare(&lines, "format", 1e-6, &[], &["format qi", "format set", "format after"]);
    }
}

#[test]
fn setters_take_what_windows_takes() {
    for abi in ABIS {
        let mut p = Probe::new(abi);
        let f = p.format("Arial", 12.0);
        let set = |p: &mut Probe, name: &str, args: &[A]| {
            let mut all = vec![I(f)];
            all.extend_from_slice(args);
            format!("0x{:08x}", p.hr(&format!("DW_TextFormat_{name}"), &all))
        };
        let (a, b, c) = (set(&mut p, "SetTextAlignment", &[I(3)]), set(&mut p, "SetTextAlignment", &[I(4)]), set(&mut p, "SetTextAlignment", &[I(0xFFFF_FFFF)]));
        p.say(format!("format set TextAlignment 3={a} 4={b} -1={c}"));
        let v = p.call("DW_TextFormat_GetTextAlignment", &[I(f)]);
        p.say(format!("format after TextAlignment={v}"));
        let (a, b) = (set(&mut p, "SetParagraphAlignment", &[I(2)]), set(&mut p, "SetParagraphAlignment", &[I(3)]));
        p.say(format!("format set ParagraphAlignment 2={a} 3={b}"));
        let (a, b) = (set(&mut p, "SetWordWrapping", &[I(4)]), set(&mut p, "SetWordWrapping", &[I(5)]));
        p.say(format!("format set WordWrapping 4={a} 5={b}"));
        for name in ["ReadingDirection", "FlowDirection"] {
            let v: Vec<String> = (1..5).map(|n| set(&mut p, &format!("Set{name}"), &[I(n)])).collect();
            p.say(format!("format set {name} 1={} 2={} 3={} 4={}", v[0], v[1], v[2], v[3]));
            set(&mut p, &format!("Set{name}"), &[I(0)]);
        }
        let (a, b, c) = (set(&mut p, "SetIncrementalTabStop", &[F(0.0)]), set(&mut p, "SetIncrementalTabStop", &[F(-1.0)]), set(&mut p, "SetIncrementalTabStop", &[F(10.0)]));
        p.say(format!("format set IncrementalTabStop 0={a} -1={b} 10={c}"));
        let stop = p.float("DW_TextFormat_GetIncrementalTabStop", &[I(f)]);
        p.say(format!("format after IncrementalTabStop={stop}"));
        let s: Vec<String> = [(1, 0.0, 0.0), (1, -1.0, 0.0), (3, 10.0, 8.0), (4, 10.0, 8.0)].iter().map(|&(m, s, b)| set(&mut p, "SetLineSpacing", &[I(m), F(s), F(b)])).collect();
        p.say(format!("format set LineSpacing uniform0={} uniformneg={} method3={} method4={}", s[0], s[1], s[2], s[3]));
        let u = set(&mut p, "SetLineSpacing", &[I(1), F(20.0), F(16.0)]);
        p.say(format!("format set LineSpacing uniform20={u}"));
        let (a, b, c) = (p.out(4), p.out(4), p.out(4));
        p.call("DW_TextFormat_GetLineSpacing", &[I(f), I(a), I(b), I(c)]);
        let (m, s, bl) = (p.u32(a), p.f32(b), p.f32(c));
        p.say(format!("format after LineSpacing={m} {s} {bl}"));
        let trimming = |p: &mut Probe, g: u32, d: u32, n: u32| {
            let at = p.out(12);
            for (k, v) in [g, d, n].iter().enumerate() {
                let _ = p.g.write_u32(at as u32 + 4 * k as u32, *v);
            }
            at
        };
        let (bad, word) = (trimming(&mut p, 3, 0, 0), trimming(&mut p, 2, u32::from(b'\\'), 1));
        let (x, y, z) = (set(&mut p, "SetTrimming", &[I(bad), I(0)]), set(&mut p, "SetTrimming", &[I(0), I(0)]), set(&mut p, "SetTrimming", &[I(word), I(0)]));
        p.say(format!("format set Trimming bad={x} null={y} word={z}"));
        let (t, sign) = (p.out(12), p.out(8));
        p.call("DW_TextFormat_GetTrimming", &[I(f), I(t), I(sign)]);
        let (g, d, n) = (p.u32(t), p.u32(t + 4), p.u32(t + 8));
        p.say(format!("format after Trimming={g} {d} {n}"));
        let lines = std::mem::take(&mut p.lines);
        let ours: Vec<String> = lines;
        let theirs: Vec<String> = WINDOWS.lines().filter(|l| l.starts_with("format set") || l.starts_with("format after")).map(str::to_string).collect();
        assert_eq!(ours, theirs, "{abi:?}");
        // The interfaces a format answers.
        for (iid, answers) in [("9c906818-31d7-4fd3-a151-7c5e225db55a", true), ("6d3b5641-e550-430d-a85b-b7bf48a93427", true), ("53737037-6d14-410b-9bfe-0b182bb70961", false)] {
            let (at, out) = (p.out(16), p.out(8));
            let _ = p.g.write_bytes(at as u32, &guid_bytes(iid));
            let hr = p.hr("DW_TextFormat_QueryInterface", &[I(f), I(at), I(out)]);
            assert_eq!(hr == 0, answers, "{iid}");
        }
    }
}

#[test]
fn a_layout_copies_its_format_and_keeps_ranges_of_properties() {
    for abi in ABIS {
        let mut p = Probe::new(abi);
        let f = p.format("Arial", 12.0);
        let factory = p.factory;
        // Creation errors: no string (even of no length), no format, a
        // box of negative size.
        let (abc, out) = (p.text("abc"), p.out(8));
        let create = |p: &mut Probe, s: u64, n: u64, format: u64, w: f32, h: f32| p.hr("DW_Factory_CreateTextLayout", &[I(factory), I(s), I(n), I(format), F(w), F(h), I(out)]);
        assert_eq!(create(&mut p, 0, 5, f, 100.0, 100.0), E_INVALIDARG as u32);
        assert_eq!(create(&mut p, 0, 0, f, 100.0, 100.0), E_INVALIDARG as u32);
        assert_eq!((create(&mut p, abc, 3, 0, 100.0, 100.0), p.ptr(out)), (E_INVALIDARG as u32, 0));
        assert_eq!(create(&mut p, abc, 3, f, -1.0, 100.0), E_INVALIDARG as u32);
        assert_eq!(create(&mut p, abc, 3, f, 100.0, -1.0), E_INVALIDARG as u32);
        let l = p.layout("Hello world", f, 200.0, 100.0);
        p.format_props("layout", "TextLayout", l);
        let (w, h) = (p.float("DW_TextLayout_GetMaxWidth", &[I(l)]), p.float("DW_TextLayout_GetMaxHeight", &[I(l)]));
        p.say(format!("layout MaxWidth={w} MaxHeight={h}"));
        let set = |p: &mut Probe, name: &str, args: &[A]| {
            let mut all = vec![I(l)];
            all.extend_from_slice(args);
            format!("0x{:08x}", p.hr(&format!("DW_TextLayout_{name}"), &all))
        };
        let (a, b, c) = (set(&mut p, "SetMaxWidth", &[F(-1.0)]), set(&mut p, "SetMaxWidth", &[F(0.0)]), set(&mut p, "SetMaxHeight", &[F(-1.0)]));
        p.say(format!("layout set MaxWidth -1={a} 0={b} MaxHeight -1={c}"));
        set(&mut p, "SetMaxWidth", &[F(200.0)]);
        set(&mut p, "SetMaxHeight", &[F(100.0)]);
        let range = |start: u64, length: u64| I(start | length << 32);
        let whole = range(0, 11);
        let v = [
            set(&mut p, "SetFontSize", &[F(0.0), whole]),
            set(&mut p, "SetFontSize", &[F(-1.0), whole]),
            set(&mut p, "SetFontWeight", &[I(0), whole]),
            set(&mut p, "SetFontWeight", &[I(1000), whole]),
            set(&mut p, "SetFontStyle", &[I(3), whole]),
            set(&mut p, "SetFontStretch", &[I(10), whole]),
            set(&mut p, "SetFontFamilyName", &[I(0), whole]),
            set(&mut p, "SetLocaleName", &[I(0), whole]),
        ];
        p.say(format!("layout set FontSize 0={} -1={} weight0={} weight1000={} style3={} stretch10={} family_null={} locale_null={}", v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]));
        let (a, b, c) = (set(&mut p, "SetFontWeight", &[I(700), range(3, 0)]), set(&mut p, "SetFontWeight", &[I(700), range(20, 5)]), set(&mut p, "SetFontWeight", &[I(400), range(5, 0xFFFF_FFFF)]));
        p.say(format!("layout set weight empty={a} past={b} huge={c}"));
        p.range_getters("layout.fresh", l);
        // Ranges.
        let l = p.layout("Hello world", f, 200.0, 100.0);
        let courier = p.text("Courier New");
        let set = |p: &mut Probe, name: &str, args: &[A]| {
            let mut all = vec![I(l)];
            all.extend_from_slice(args);
            assert_eq!(p.hr(&format!("DW_TextLayout_{name}"), &all), 0, "{name}");
        };
        let (world, hello) = (range(6, 5), range(0, 5));
        set(&mut p, "SetFontWeight", &[I(700), world]);
        set(&mut p, "SetFontSize", &[F(20.0), world]);
        set(&mut p, "SetFontFamilyName", &[I(courier), hello]);
        set(&mut p, "SetUnderline", &[I(1), hello]);
        set(&mut p, "SetDrawingEffect", &[I(EFFECT_A), hello]);
        set(&mut p, "SetDrawingEffect", &[I(EFFECT_B), world]);
        p.range_getters("layout.ranges", l);
        p.report("layout.ranges", l, true);
        let l = p.layout("Hello world", f, 200.0, 100.0);
        let set = |p: &mut Probe, name: &str, args: &[A]| {
            let mut all = vec![I(l)];
            all.extend_from_slice(args);
            p.hr(&format!("DW_TextLayout_{name}"), &all);
        };
        set(&mut p, "SetUnderline", &[I(1), hello]);
        set(&mut p, "SetStrikethrough", &[I(1), world]);
        p.report("layout.lines", l, true);
        let lines = std::mem::take(&mut p.lines);
        // Windows answers IDWriteTextFormat1 of a layout with another
        // object; OTW's layout is the format it answers.
        compare(&lines, "layout", 1e-6, &[], &["layout qi"]);
        // The ink is Liberation's (overhang), and the underline's run
        // height the cap height, a little less than Arial's and Courier
        // New's.
        compare(&lines, "layout.ranges", 0.01, &["runHeight"], &["layout.ranges overhang"]);
        compare(&lines, "layout.lines", 0.01, &["runHeight"], &["layout.lines overhang"]);
    }
}

#[test]
fn strings_at_widths_measure_wrap_hit_test_and_draw_as_on_windows() {
    let runs: [(&str, &str, f32, &str, f32, bool); 14] = [
        ("hello200", "Arial", 12.0, "Hello world", 200.0, true),
        ("hello40", "Arial", 12.0, "Hello world", 40.0, true),
        ("hello30", "Arial", 12.0, "Hello world", 30.0, false),
        ("hello0", "Arial", 12.0, "Hello world", 0.0, false),
        ("fox100", "Arial", 12.0, "The quick brown fox jumps over the lazy dog", 100.0, true),
        ("fox1000", "Arial", 12.0, "The quick brown fox jumps over the lazy dog", 1000.0, false),
        ("breaks", "Arial", 12.0, "a\r\nb\nc\r", 200.0, true),
        ("empty", "Arial", 12.0, "", 200.0, true),
        ("spaces200", "Arial", 12.0, "  lead and trail   ", 200.0, false),
        ("spaces50", "Arial", 12.0, "  lead and trail   ", 50.0, false),
        ("tab", "Arial", 12.0, "tab\there\tx", 200.0, false),
        ("hyphen", "Arial", 12.0, "well-known co-op", 40.0, false),
        ("courier", "Courier New", 10.0, "Hello world", 50.0, true),
        ("times", "Times New Roman", 16.0, "Hello world", 1000.0, false),
    ];
    for abi in ABIS {
        let mut p = Probe::new(abi);
        for (tag, family, size, text, width, hits) in runs {
            let f = p.format(family, size);
            let l = p.layout(text, f, width, 100.0);
            let tag = format!("run.{tag}");
            p.report(&tag, l, true);
            if hits {
                p.hit_tests(&tag, l, text.encode_utf16().count() as u32);
            }
            let lines = std::mem::take(&mut p.lines);
            // Windows gives Courier New's runs no glyph offsets (NULL),
            // Arial's and Times New Roman's zeros; OTW always zeros.
            let offsets = if tag == "run.courier" { "draw  offsets" } else { "-" };
            compare(&lines, &tag, 0.01, &[], &[&format!("{tag} overhang"), offsets]);
            // The ink is Liberation's: near Arial's, within a pixel of
            // Courier New's.
            let ours: Vec<String> = lines.iter().filter(|l| l.starts_with(&format!("{tag} overhang"))).cloned().collect();
            compare(&ours, &format!("{tag} overhang"), if tag == "run.courier" { 1.2 } else { 0.6 }, &[], &[]);
        }
    }
}

#[test]
fn alignment_wrapping_trimming_spacing_and_gdi_layouts_as_on_windows() {
    let fox = "The quick brown fox jumps over the lazy dog";
    for abi in ABIS {
        let mut p = Probe::new(abi);
        for align in 1..4u64 {
            let f = p.format("Arial", 12.0);
            p.hr("DW_TextFormat_SetTextAlignment", &[I(f), I(align)]);
            let l = p.layout(fox, f, 100.0, 100.0);
            let tag = format!("align{align}");
            p.report(&tag, l, true);
            p.hit_tests(&tag, l, 43);
        }
        for paragraph in 1..3u64 {
            let f = p.format("Arial", 12.0);
            p.hr("DW_TextFormat_SetParagraphAlignment", &[I(f), I(paragraph)]);
            let l = p.layout("Hello world", f, 200.0, 100.0);
            p.report(&format!("para{paragraph}"), l, true);
        }
        let f = p.format("Arial", 12.0);
        p.hr("DW_TextFormat_SetWordWrapping", &[I(f), I(1)]);
        let l = p.layout(fox, f, 100.0, 100.0);
        p.report("nowrap", l, true);
        p.hit_tests("nowrap", l, 43);
        let (factory, out) = (p.factory, p.out(8));
        assert_eq!(p.hr("DW_Factory_CreateEllipsisTrimmingSign", &[I(factory), I(f), I(out)]), 0);
        let sign = p.ptr(out);
        let (m, o, before, after) = (p.out(16), p.out(16), p.out(4), p.out(4));
        p.hr("DW_InlineObject_GetMetrics", &[I(sign), I(m)]);
        p.hr("DW_InlineObject_GetOverhangMetrics", &[I(sign), I(o)]);
        p.hr("DW_InlineObject_GetBreakConditions", &[I(sign), I(before), I(after)]);
        let v: Vec<f32> = [m, m + 4, m + 8, o, o + 4, o + 8, o + 12].iter().map(|&at| p.f32(at)).collect();
        let (sideways, b, a) = (p.u32(m + 12), p.u32(before), p.u32(after));
        p.say(format!("ellipsis metrics width={} height={} baseline={} sideways={sideways} overhang={},{},{},{} break={b},{a}", v[0], v[1], v[2], v[3], v[4], v[5], v[6]));
        for granularity in 1..3u32 {
            let t = p.out(12);
            let _ = p.g.write_u32(t as u32, granularity);
            p.hr("DW_TextFormat_SetTrimming", &[I(f), I(t), I(sign)]);
            let l = p.layout(fox, f, 100.0, 100.0);
            p.report(&format!("trim{granularity}"), l, true);
        }
        let t = p.out(12);
        let _ = p.g.write_u32(t as u32, 1);
        p.hr("DW_TextFormat_SetTrimming", &[I(f), I(t), I(0)]);
        let l = p.layout(fox, f, 100.0, 100.0);
        p.report("trimnosign", l, true);
        assert_eq!(p.hr("DW_Factory_CreateEllipsisTrimmingSign", &[I(factory), I(0), I(out)]), E_INVALIDARG as u32);
        let f = p.format("Arial", 12.0);
        p.hr("DW_TextFormat_SetLineSpacing", &[I(f), I(1), F(20.0), F(16.0)]);
        let l = p.layout(fox, f, 100.0, 100.0);
        p.report("spacing", l, true);
        // GDI-compatible layouts: whole pixels (GDI classic, 1 pixel a
        // DIP), and GDI natural at 1.25.
        let f = p.format("Arial", 12.0);
        for (tag, ppd, natural) in [("gdi1", 1.0f32, 0u64), ("gdi125natural", 1.25, 1)] {
            let (s, out) = (p.text("Hello world"), p.out(8));
            let hr = p.hr("DW_Factory_CreateGdiCompatibleTextLayout", &[I(factory), I(s), I(11), I(f), F(200.0), F(100.0), F(ppd), I(0), I(natural), I(out)]);
            assert_eq!(hr, 0);
            let l = p.ptr(out);
            p.report(tag, l, true);
        }
        let lines = std::mem::take(&mut p.lines);
        for tag in ["align1", "align2", "align3", "para1", "para2", "nowrap", "trim1", "trim2", "trimnosign", "spacing", "gdi1", "gdi125natural"] {
            let overhang = format!("{tag} overhang");
            compare(&lines, tag, 0.01, &[], &[&overhang]);
            compare(&lines, &overhang, 0.6, &[], &[]);
        }
        let ellipsis: Vec<String> = lines.iter().filter(|l| l.starts_with("ellipsis metrics")).cloned().collect();
        compare(&ellipsis, "ellipsis metrics", 0.3, &[], &[]);
    }
}

#[test]
fn typographies_keep_their_features_and_small_buffers_say_how_much_is_needed() {
    for abi in ABIS {
        let mut p = Probe::new(abi);
        let (factory, out) = (p.factory, p.out(8));
        assert_eq!(p.hr("DW_Factory_CreateTypography", &[I(factory), I(out)]), 0);
        let t = p.ptr(out);
        assert_eq!(p.call("DW_Typography_GetFontFeatureCount", &[I(t)]), 0);
        // DWRITE_FONT_FEATURE_TAG_KERNING ('kern'), parameter 0.
        assert_eq!(p.hr("DW_Typography_AddFontFeature", &[I(t), I(0x6e72656b)]), 0);
        let feature = p.out(8);
        assert_eq!(p.hr("DW_Typography_GetFontFeature", &[I(t), I(0), I(feature)]), 0);
        assert_eq!((p.u32(feature), p.u32(feature + 4)), (0x6e72656b, 0));
        assert_eq!(p.call("DW_Typography_GetFontFeatureCount", &[I(t)]), 1);
        assert_eq!(p.hr("DW_Typography_GetFontFeature", &[I(t), I(1), I(feature)]), E_INVALIDARG as u32);
        // Cluster and line buffers too small: the count needed.
        let f = p.format("Arial", 12.0);
        let l = p.layout("The quick brown fox jumps over the lazy dog", f, 100.0, 100.0);
        let (buffer, count) = (p.out(16 * 8), p.out(4));
        assert_eq!(p.hr("DW_TextLayout_GetClusterMetrics", &[I(l), I(buffer), I(2), I(count)]), E_NOT_SUFFICIENT_BUFFER as u32);
        assert_eq!(p.u32(count), 43);
        assert_eq!(p.hr("DW_TextLayout_GetClusterMetrics", &[I(l), I(0), I(0), I(count)]), E_NOT_SUFFICIENT_BUFFER as u32);
        assert_eq!(p.hr("DW_TextLayout_GetLineMetrics", &[I(l), I(buffer), I(1), I(count)]), E_NOT_SUFFICIENT_BUFFER as u32);
        assert_eq!((p.u32(count), p.u32(buffer)), (3, 0));
        // A layout's last Release frees it.
        let objects = p.ctx.shared.borrow().ext.get::<State>().items.len();
        assert_eq!(p.call("DW_TextLayout_Release", &[I(l)]), 0);
        assert_eq!(p.ctx.shared.borrow().ext.get::<State>().items.len(), objects - 1);
    }
}
