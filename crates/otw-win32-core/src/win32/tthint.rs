//! The TrueType instruction interpreter, for what GDI takes from it: a
//! glyph's advance width at a size (#888) and the grid-fitted outline its
//! rasteriser draws (#904), with the dropout rule the programs ask of it
//! (SCANCTRL, SCANTYPE).
//!
//! A hinted font carries three programs: `fpgm` (functions), `prep` (run
//! for each size: it scales and rounds the control values in `cvt `) and
//! one per glyph, which moves the glyph's points onto the pixel grid. The
//! glyph's origin and advance are two more points after its last (the
//! phantom points), and the program may move those too. GDI's advance is
//! the distance between them afterwards, in whole pixels: not the font's
//! design width scaled and rounded, but what the font's own program
//! decided for that size (DejaVu Sans at 16 pixels: `T` is 9, not the 10
//! of 9.77; `i` 3, not 4; `m` 15, not 16). Windows measures every
//! lfQuality but CLEARTYPE_NATURAL_QUALITY this way, ClearType included
//! (its "compatible widths"), and ignores `gasp` for it.
//!
//! This is the interpreter as Windows' rasteriser runs it (version 42 to
//! GETINFO), for black and white, for standard smoothing and for
//! ClearType (`Mode`, below), with the undocumented behaviour FreeType's authors
//! recorded from Microsoft's (twilight points in MIRP, MSIRP and MIAP,
//! IP with equal reference points, the cut-in only within a zone, ...).
//! Numbers are 26.6 fixed point, unit vectors 2.14. A program that goes
//! wrong (a bad opcode, a missing function, too many steps) stops; the
//! points keep what it did until then, as in FreeType.
//!
//! Checked against Windows for the fonts OTW ships:
//! `ttfont/testdata/fontadv-windows.txt` (scripts/windows-oracle/fontadv.c)
//! for the advances, `ttfont/testdata/fontoutline-windows.txt`
//! (scripts/windows-oracle/fontink.c: GetGlyphOutline(GGO_NATIVE)) for
//! the outlines. Three things there are Windows' and not the
//! specification's: a glyph's points and its distances in font units are
//! scaled with halves rounded up (`mul_fix`); what a component's program
//! writes to the control values and the storage is there for the
//! components after it and the composite's own program (`Carry`); and
//! GETINFO tells a program that asks whether the glyph is smoothed.
//!
//! The arithmetic is Windows' as `tthint/testdata/tthint966-windows.txt`
//! measured it (scripts/windows-oracle/tthint966.py, #966), where it is
//! not FreeType's: a unit vector from two points is rounded to the
//! nearest 2.14, SPVFS's and SFVFS's vectors are taken as given; a
//! projection rounds each product on its own (halves up) before adding;
//! a move along a freedom vector that is not the projection vector
//! divides by their product with x biased (`div_x`) and y to the nearest,
//! SHP's shift both to the nearest; a product of one (SFVTPV, too small a
//! product) multiplies instead; IUP interpolates in font units with one
//! rounded division; ALIGNPTS gives the first point the half rounded down.
//! SROUND and S45ROUND take the phase and the threshold as whole 64ths
//! of the period's nearest whole 64th; S45ROUND's period is 0x2D47 of
//! 2.14 pixels (not 0x2D41, the nearest to half the square root of two)
//! kept to 256ths of a 64th, and the reserved period is 999 (64ths for
//! SROUND, 256ths of one for S45ROUND) (#1034).
//!
//! Under ClearType (`Mode::ClearType`; #1113,
//! `tthint/testdata/tthint1113-windows.txt`: probes that report what
//! their program sees as the heights of boxes, read from GDI's
//! CLEARTYPE_QUALITY and CLEARTYPE_NATURAL_QUALITY pixels and
//! DirectWrite's GDI_CLASSIC and GDI_NATURAL textures, which agree)
//! the program sees the same coordinates and the same size, but where
//! the projection vector is not along y: RTG, RTHG, RTDG, RDTG and
//! RUTG round to sixteenths of a pixel (SROUND keeps the pixel); the
//! minimum distance is half of SMD's; MIRP's cut-in is a sixteenth of
//! SCVTCI's and, in a font made for black and white, holds without
//! rounding too; MSIRP keeps the point's unfitted distance instead of
//! the one given. DELTAP is taken only along y, for a point touched
//! along y, before IUP along y; DELTAC always. A font whose `prep`
//! says it knows ClearType (INSTCTRL 3) keeps the black-and-white
//! MSIRP, DELTAP and unrounded MIRP. The origin and the advance do not
//! start on whole pixels, and a component's offset is not rounded
//! across. GETINFO answers bit 13 (ClearType), bit 14 (the
//! black-and-white widths) and bit 18 (GDI draws). Not here yet (#1203): how
//! Windows fits a glyph into its black-and-white advance where the
//! two widths differ (the `X.p` and `Yf` probes, Liberation's
//! GDI_CLASSIC boxes).
//!
//! Whatever the mode (the same probes): MPS is the size in points at
//! 96 dpi, and SHC touches the points it moves (SHZ does not).
//!
//! A twilight point that MIAP, MIRP or MSIRP makes is put along the
//! projection vector, whatever the freedom vector, and MIRP's cut-in
//! holds between zones too (#1034). ISECT's crossing is not the exact
//! one: it goes by B's slope, with three rounded divisions on the way
//! (`crossing`).

#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The tables of a face the interpreter reads.
pub struct Source<'a> {
    pub upem: i32,
    pub glyf: &'a [u8],
    /// Each glyph's offset in `glyf`, and one past the last.
    pub loca: &'a [u32],
    pub advances: &'a [u16],
    pub bearings: &'a [i16],
    pub cvt: &'a [u8],
    pub fpgm: &'a [u8],
    pub prep: &'a [u8],
    pub maxp: &'a [u8],
    /// OS/2's typographic ascender and descender (the vertical phantom
    /// points of a font without vertical metrics).
    pub typo: (i32, i32),
}

type Point = (i32, i32);

const ON_CURVE: u8 = 1;
const TOUCH_X: u8 = 0x08;
const TOUCH_Y: u8 = 0x10;

/// A program may not run longer than this many instructions.
const STEP_LIMIT: u32 = 1_000_000;
const CALL_DEPTH: usize = 64;
const COMPONENT_DEPTH: u32 = 8;

fn be16(bytes: &[u8], at: usize) -> u16 {
    bytes.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

/// a × b / 65536, rounded (halves up: -1.5 is -1, as Windows scales a
/// glyph's points and its distances in font units).
fn mul_fix(a: i32, b: i32) -> i32 {
    ((a as i64 * b as i64 + 0x8000) >> 16) as i32
}

/// a × b / c, rounded (halves away from zero).
fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    let negative = (a < 0) ^ (b < 0) ^ (c < 0);
    let (a, b, c) = ((a as i64).abs(), (b as i64).abs(), (c as i64).abs());
    let d = if c > 0 { (a * b + (c >> 1)) / c } else { 0x7FFF_FFFF };
    (if negative { -d } else { d }) as i32
}

/// a × b / c, cut off.
fn mul_div_floor(a: i32, b: i32, c: i32) -> i32 {
    let negative = (a < 0) ^ (b < 0) ^ (c < 0);
    let (a, b, c) = ((a as i64).abs(), (b as i64).abs(), (c as i64).abs());
    let d = if c > 0 { a * b / c } else { 0x7FFF_FFFF };
    (if negative { -d } else { d }) as i32
}

/// a / b as 16.16, rounded.
fn div_fix(a: i32, b: i32) -> i32 {
    let negative = (a < 0) ^ (b < 0);
    let (a, b) = ((a as i64).abs(), (b as i64).abs());
    let q = if b > 0 { ((a << 16) + (b >> 1)) / b } else { 0x7FFF_FFFF };
    (if negative { -q } else { q }) as i32
}

/// a × b / 16384, rounded, halves up (Windows: a projection of -1 on a
/// vector of half a unit is 0, #966): a length by a 2.14 component.
fn mul_fix14(a: i32, b: i32) -> i32 {
    let c = a as i64 * b as i64;
    ((c + 0x2000) >> 14) as i32
}

/// The dot product of a vector and a 2.14 vector, as Windows takes it:
/// each product rounded on its own, then added (#966: GC and MD along a
/// slanted vector, `tthint/testdata/tthint966-windows.txt`).
fn dot14(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    mul_fix14(ax, bx).wrapping_add(mul_fix14(ay, by))
}

/// a / b, rounded as Windows rounds a move's x: half of b added, then
/// cut off towards zero, so that a negative quotient comes out a 64th
/// short of the rounded one (#966).
fn div_x(a: i64, b: i64) -> i32 {
    if b == 0 {
        return 0;
    }
    ((a + b.abs() / 2) / b) as i32
}

/// The unit vector along (x, y), in 2.14 rounded to the nearest (None:
/// no direction).
fn normalize(x: i32, y: i32) -> Option<Point> {
    if x == 0 && y == 0 {
        return None;
    }
    let (fx, fy) = (x as f64, y as f64);
    let length = sqrt(fx * fx + fy * fy);
    let unit = |v: f64| {
        let scaled = v / length * 16384.0;
        (if scaled < 0.0 { scaled - 0.5 } else { scaled + 0.5 }) as i32
    };
    Some((unit(fx), unit(fy)))
}

/// Where ISECT puts its point: the crossing of the line A (`a0` to
/// `a1`) and the line B, as Windows works it out (#1034; 5835 crossings
/// measured, `tthint/testdata/tthint966-windows.txt`). Not the exact
/// crossing: B's slope (its shorter side over its longer one) turns the
/// way from A's start to B's and A's own direction into two lengths in
/// 64ths, each a rounded division, and the point is A's start plus A's
/// direction times their ratio, rounded again. A short A so loses a
/// good part of the answer (A two 64ths long along x against a B that
/// climbs 4 in 9: the second length is 8/9 rounded to 1, and the point
/// lands at 73 where the lines cross at 83.25). A B along an axis has
/// no slope to round; lines that leave the second length at nothing
/// are parallel, and the point is the middle of the two lines'
/// middles, each halved rounding down.
fn crossing(a0: Point, a1: Point, b0: Point, b1: Point) -> Point {
    let wide = |p: Point| (p.0 as i64, p.1 as i64);
    let ((ax, ay), (bx, by)) = (wide(a0), wide(b0));
    let (dax, day) = (a1.0 as i64 - ax, a1.1 as i64 - ay);
    let (dbx, dby) = (b1.0 as i64 - bx, b1.1 as i64 - by);
    let (ex, ey) = (bx - ax, by - ay);
    // a x b / c to the nearest, halves away from zero.
    let ratio = |a: i64, b: i64, c: i64| {
        let (n, d) = (a as i128 * b as i128, c as i128);
        let q = (2 * n.abs() + d.abs()) / (2 * d.abs());
        (if (n < 0) != (d < 0) { -q } else { q }) as i64
    };
    // How far along A the crossing is: `along` over `whole`.
    let (along, whole) = if dby == 0 {
        // B along x, or of no length. (An upright A, or one of no
        // length, meets it at its own x.)
        if dax == 0 {
            return (a0.0, b0.1);
        }
        (-ey, -day)
    } else if dbx == 0 {
        if day == 0 {
            return (b0.0, a0.1);
        }
        (ex, dax)
    } else if dbx.abs() >= dby.abs() {
        (ratio(ex, dby, dbx) - ey, ratio(dax, dby, dbx) - day)
    } else {
        (ex - ratio(ey, dbx, dby), dax - ratio(day, dbx, dby))
    };
    if whole == 0 {
        let middle = |a: i64, b: i64| (a + b) >> 1;
        let (ma, mb) = ((middle(ax, a1.0 as i64), middle(ay, a1.1 as i64)), (middle(bx, b1.0 as i64), middle(by, b1.1 as i64)));
        return (middle(ma.0, mb.0) as i32, middle(ma.1, mb.1) as i32);
    }
    // (Nearly parallel lines cross further away than 64 bits count.)
    (ax.wrapping_add(ratio(dax, along, whole)) as i32, ay.wrapping_add(ratio(day, along, whole)) as i32)
}

/// A square root without the platform's (the kernel has no libm).
fn sqrt(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    // Start near (half the exponent), then Newton's steps.
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i64 - 1023;
    let mut guess = f64::from_bits((((exponent / 2 + 1023) as u64) << 52) | (bits & 0x000F_FFFF_FFFF_FFFF));
    for _ in 0..64 {
        let next = 0.5 * (guess + value / guess);
        if next == guess {
            break;
        }
        guess = next;
    }
    guess
}

#[derive(Clone, Default)]
struct Zone {
    /// The points as scaled, before the program.
    org: Vec<Point>,
    cur: Vec<Point>,
    /// The points in font units.
    orus: Vec<Point>,
    flags: Vec<u8>,
    /// Each contour's last point.
    ends: Vec<u16>,
}

impl Zone {
    fn sized(points: usize) -> Zone {
        Zone { org: vec![(0, 0); points], cur: vec![(0, 0); points], orus: vec![(0, 0); points], flags: vec![0; points], ends: Vec::new() }
    }
}

#[derive(Clone, Copy)]
struct Def {
    range: u8,
    start: usize,
}

#[derive(Clone, Copy)]
struct Call {
    range: u8,
    ip: usize,
    count: i32,
    def: Def,
}

#[derive(Clone, Copy)]
struct Gs {
    rp0: usize,
    rp1: usize,
    rp2: usize,
    dual: Point,
    proj: Point,
    free: Point,
    loop_count: i32,
    minimum_distance: i32,
    round_state: u8,
    auto_flip: bool,
    control_value_cutin: i32,
    single_width_cutin: i32,
    single_width_value: i32,
    delta_base: i32,
    delta_shift: i32,
    instruct_control: u8,
    gep0: usize,
    gep1: usize,
    gep2: usize,
    /// SCANCTRL: the scan converter looks for dropouts; SCANTYPE: how.
    scan_control: bool,
    scan_type: i32,
}

const X_AXIS: Point = (0x4000, 0);
const Y_AXIS: Point = (0, 0x4000);

const DEFAULT_GS: Gs = Gs {
    rp0: 0,
    rp1: 0,
    rp2: 0,
    dual: X_AXIS,
    proj: X_AXIS,
    free: X_AXIS,
    loop_count: 1,
    minimum_distance: 64,
    round_state: 1,
    auto_flip: true,
    control_value_cutin: 68,
    single_width_cutin: 0,
    single_width_value: 0,
    delta_base: 9,
    delta_shift: 3,
    instruct_control: 0,
    gep0: 1,
    gep1: 1,
    gep2: 1,
    scan_control: false,
    scan_type: 0,
};

const FPGM: u8 = 0;
const PREP: u8 = 1;
const GLYPH: u8 = 2;

/// Why an instruction did not finish: the program ends (`Stop`: a bad
/// opcode, a missing function, the stack full), or this instruction alone
/// is left out (`Skip`: it named a point or zone that is not there; the
/// interpreter is lenient there, as Microsoft's and FreeType's are).
enum Halt {
    Stop,
    Skip,
}
use Halt::{Skip, Stop};

struct Exec<'a> {
    ppem: i32,
    /// What the outline is fitted for (GETINFO says so).
    mode: Mode,
    /// Font units to 26.6 for the control values (16.16).
    font_scale: i32,
    /// The same for the glyph's points: 1 for a composite, whose
    /// "unscaled" points are its components' hinted ones.
    scale: i32,
    stack: Vec<i32>,
    stack_limit: usize,
    cvt: Vec<i32>,
    storage: Vec<i32>,
    fdefs: Vec<Option<Def>>,
    idefs: Vec<(u8, Def)>,
    gs: Gs,
    /// The twilight zone and the glyph's.
    zones: [Zone; 2],
    code: [&'a [u8]; 3],
    /// The program started (FPGM, PREP or GLYPH) and the one running.
    started: u8,
    range: u8,
    ip: usize,
    calls: Vec<Call>,
    period: i32,
    phase: i32,
    threshold: i32,
    f_dot_p: i32,
    steps: u32,
    /// IUP along y ran in this glyph's program.
    iup_y: bool,
}

impl<'a> Exec<'a> {
    fn pop(&mut self) -> i32 {
        self.stack.pop().unwrap_or(0)
    }

    fn push(&mut self, value: i32) -> Result<(), Halt> {
        if self.stack.len() >= self.stack_limit {
            return Err(Stop);
        }
        self.stack.push(value);
        Ok(())
    }

    fn compute_funcs(&mut self) {
        let (proj, free) = (self.gs.proj, self.gs.free);
        self.f_dot_p = if free.0 == 0x4000 {
            proj.0
        } else if free.1 == 0x4000 {
            proj.1
        } else {
            dot14(proj.0, proj.1, free.0, free.1)
        };
        // Too small a product would throw points far away: a whole one
        // instead, of the same sign (Windows, #966).
        if self.f_dot_p.abs() < 0x400 {
            self.f_dot_p = if self.f_dot_p < 0 { -0x4000 } else { 0x4000 };
        }
    }

    fn project(&self, dx: i32, dy: i32) -> i32 {
        dot14(dx, dy, self.gs.proj.0, self.gs.proj.1)
    }

    fn dual_project(&self, dx: i32, dy: i32) -> i32 {
        dot14(dx, dy, self.gs.dual.0, self.gs.dual.1)
    }

    fn cur(&self, zone: usize, point: usize) -> Result<Point, Halt> {
        self.zones[zone].cur.get(point).copied().ok_or(Skip)
    }

    fn org(&self, zone: usize, point: usize) -> Result<Point, Halt> {
        self.zones[zone].org.get(point).copied().ok_or(Skip)
    }

    fn orus(&self, zone: usize, point: usize) -> Result<Point, Halt> {
        self.zones[zone].orus.get(point).copied().ok_or(Skip)
    }

    fn has(&self, zone: usize, point: usize) -> bool {
        point < self.zones[zone].cur.len()
    }

    /// How far a point goes in x and y along the freedom vector for its
    /// projection to change by `distance`, as Windows works it out
    /// (#966): where the product of the two vectors is one (SFVTPV, an
    /// axis along itself, or a product too small, made one), the
    /// distance times the freedom vector; else divided by the product, x
    /// rounded as `div_x` and y to the nearest. Where the freedom
    /// vector's x is the product itself (the projection vector along x,
    /// or along y with a freedom vector at 45 degrees), x is the
    /// distance, not `div_x`'s 64th short of it when it is negative
    /// (#1204: 4190 moves along slanted freedom vectors,
    /// `tthint/testdata/tthint1204-windows.txt`).
    fn shift(&self, distance: i32) -> Point {
        let (free, f_dot_p) = (self.gs.free, self.f_dot_p);
        if f_dot_p == 0x4000 {
            return (mul_fix14(distance, free.0), mul_fix14(distance, free.1));
        }
        let x = if free.0 == f_dot_p { distance } else { div_x(distance as i64 * free.0 as i64, f_dot_p as i64) };
        (x, mul_div(distance, free.1, f_dot_p))
    }

    /// The same for SHP's, SHC's and SHZ's shift by a reference point's
    /// displacement: both x and y divided to the nearest (#966).
    fn displacement_shift(&self, distance: i32) -> Point {
        let (free, f_dot_p) = (self.gs.free, self.f_dot_p);
        if f_dot_p == 0x4000 {
            return (mul_fix14(distance, free.0), mul_fix14(distance, free.1));
        }
        (mul_div(distance, free.0, f_dot_p), mul_div(distance, free.1, f_dot_p))
    }

    /// Move a point along the freedom vector so that its projection
    /// changes by `distance`.
    fn move_point(&mut self, zone: usize, point: usize, distance: i32) -> Result<(), Halt> {
        let free = self.gs.free;
        let (dx, dy) = self.shift(distance);
        let z = &mut self.zones[zone];
        let (Some(p), Some(flags)) = (z.cur.get_mut(point), z.flags.get_mut(point)) else { return Err(Skip) };
        if free.0 != 0 {
            p.0 = p.0.wrapping_add(dx);
            *flags |= TOUCH_X;
        }
        if free.1 != 0 {
            p.1 = p.1.wrapping_add(dy);
            *flags |= TOUCH_Y;
        }
        Ok(())
    }

    /// Where a twilight point is made `distance` from `from`: along the
    /// projection vector, each part rounded on its own, not along the
    /// freedom vector (Windows, #1034: MIAP, MIRP and MSIRP with the
    /// freedom vector along x and a slanted projection vector).
    fn along_projection(&self, from: Point, distance: i32) -> Point {
        let proj = self.gs.proj;
        (from.0.wrapping_add(mul_fix14(distance, proj.0)), from.1.wrapping_add(mul_fix14(distance, proj.1)))
    }

    /// Shift a point of zone 2 by (dx, dy) where the freedom vector lets it.
    fn move_zp2(&mut self, point: usize, dx: i32, dy: i32, touch: bool) -> Result<(), Halt> {
        let free = self.gs.free;
        let z = &mut self.zones[self.gs.gep2];
        let (Some(p), Some(flags)) = (z.cur.get_mut(point), z.flags.get_mut(point)) else { return Err(Skip) };
        if free.0 != 0 {
            p.0 = p.0.wrapping_add(dx);
            if touch {
                *flags |= TOUCH_X;
            }
        }
        if free.1 != 0 {
            p.1 = p.1.wrapping_add(dy);
            if touch {
                *flags |= TOUCH_Y;
            }
        }
        Ok(())
    }

    /// ClearType's rules for a rounding or a distance hold: the mode is
    /// ClearType and the projection vector is not along y (along x,
    /// slanted, whatever the freedom vector: #1113's `M`, `S` and `N`
    /// probes).
    fn across(&self) -> bool {
        matches!(self.mode, Mode::ClearType { .. }) && self.gs.proj.0 != 0
    }

    /// ClearType fits a font made for black and white: the font's
    /// `prep` did not say it knows ClearType (INSTCTRL 3, value 4).
    /// Such a font's MSIRP, DELTAP and unrounded MIRP are the
    /// black-and-white ones (the probes in the font made `native`).
    fn backward(&self) -> bool {
        matches!(self.mode, Mode::ClearType { .. }) && self.gs.instruct_control & 4 == 0
    }

    fn round_with(&self, state: u8, distance: i32) -> i32 {
        let positive = distance >= 0;
        let d = distance.wrapping_abs();
        // Across, ClearType's grid is a sixteenth of a pixel (#1113's
        // `r` probes: RTG to the nearest 4 64ths, halves up, RTHG to 2
        // more than a multiple, RTDG to the nearest 2); the super
        // roundings keep the pixel.
        let grid = if self.across() { 4 } else { 64 };
        let value = match state {
            // To half grid.
            0 => (d & -grid) + grid / 2,
            // To grid.
            1 => d.wrapping_add(grid / 2) & -grid,
            // To double grid.
            2 => d.wrapping_add(grid / 4) & -(grid / 2),
            // Down to grid.
            3 => d & -grid,
            // Up to grid.
            4 => d.wrapping_add(grid - 1) & -grid,
            // Super rounding: SROUND's period is whole 64ths, a power of
            // two or the reserved one, and the distance is masked with
            // it; S45ROUND's is in 256ths of a 64th and divides. A
            // result on the other side of zero becomes the phase, but
            // not for a distance of zero.
            6 | 7 => {
                let lowered = d.wrapping_sub(self.phase).wrapping_add(self.threshold);
                let value = if state == 6 {
                    (lowered & -(self.period >> 8).max(1)).wrapping_add(self.phase)
                } else {
                    let period = self.period.max(1) as i64;
                    let steps = (lowered as i64 * 256).div_euclid(period);
                    ((steps * period + self.phase as i64 * 256 + 128) >> 8) as i32
                };
                let value = if value < 0 && d != 0 { self.phase } else { value };
                return if positive { value } else { value.wrapping_neg() };
            }
            // Off.
            _ => return distance,
        };
        if state == 0 {
            // Half grid never rounds to nothing.
            return if positive { value } else { value.wrapping_neg() };
        }
        // (A program may round any number, i32::MIN too, #2473.)
        if positive {
            value.max(0)
        } else {
            value.wrapping_neg().min(0)
        }
    }

    /// SMD's distance; across, ClearType keeps half of it (#1113's `N`
    /// probes: 32 for the default pixel, 64 for 128, 15 for 30).
    fn minimum_distance(&self) -> i32 {
        if self.across() { self.gs.minimum_distance >> 1 } else { self.gs.minimum_distance }
    }

    /// The distance between two points of the unfitted outline, given
    /// in font units, along the dual projection vector.
    fn unfitted(&self, a: Point, b: Point) -> i32 {
        let (dx, dy) = (a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1));
        mul_fix(self.dual_project(dx, dy), self.scale)
    }

    fn round(&self, distance: i32) -> i32 {
        self.round_with(self.gs.round_state, distance)
    }

    /// SROUND's and S45ROUND's state from their selector, as measured
    /// on Windows (#1034): the period in 256ths of a 64th (half, one or
    /// two pixels; of S45ROUND's diagonal 0x2D47 of 2.14 for one, and
    /// its half cut off; 999 for the reserved period, which SROUND
    /// takes for 999 64ths), and the phase and the threshold as parts
    /// of the period in whole 64ths, each to the nearest, halves up.
    fn set_super_round(&mut self, diagonal: bool, selector: i32) {
        let grid = if diagonal { 0x2D47 } else { 0x4000 };
        self.period = match selector & 0xC0 {
            0 => grid >> 1,
            0x40 => grid,
            0x80 => grid * 2,
            _ if diagonal => 999,
            _ => 999 << 8,
        };
        let whole = (self.period + 128) >> 8;
        self.phase = (whole * ((selector >> 4) & 3) + 2) >> 2;
        self.threshold = if selector & 0x0F == 0 { whole - 1 } else { (whole * ((selector & 0x0F) - 4) + 4) >> 3 };
    }

    /// The length of the instruction at `ip`, its pushed bytes included.
    fn length_at(&self, ip: usize) -> Result<usize, Halt> {
        let code = self.code[self.range as usize];
        let op = *code.get(ip).ok_or(Stop)?;
        let length = match op {
            0x40 => 2 + *code.get(ip + 1).ok_or(Stop)? as usize,
            0x41 => 2 + 2 * *code.get(ip + 1).ok_or(Stop)? as usize,
            0xB0..=0xB7 => 2 + (op - 0xB0) as usize,
            0xB8..=0xBF => 3 + 2 * (op - 0xB8) as usize,
            _ => 1,
        };
        if ip + length > code.len() {
            return Err(Stop);
        }
        Ok(length)
    }

    /// An instruction goes over `n` points or stack entries: that counts
    /// towards the program's steps, 16 of them as one (a loop of IUP
    /// over a glyph of 65,000 points would run for minutes, #2473).
    fn charge(&mut self, n: usize) {
        self.steps = self.steps.saturating_add((n / 16) as u32);
    }

    /// Step to the next instruction; its opcode.
    fn skip(&mut self) -> Result<u8, Halt> {
        self.steps = self.steps.saturating_add(1);
        self.ip += self.length_at(self.ip)?;
        self.length_at(self.ip)?;
        Ok(self.code[self.range as usize][self.ip])
    }

    fn call(&mut self, def: Def, count: i32, back: usize) -> Result<(), Halt> {
        if self.calls.len() >= CALL_DEPTH {
            return Err(Stop);
        }
        self.calls.push(Call { range: self.range, ip: back, count, def });
        self.range = def.range;
        self.ip = def.start;
        Ok(())
    }

    /// An instruction repeated SLOOP times needs that many points on the
    /// stack (and `extra` values): without them it is left out.
    fn loop_arguments(&mut self, extra: usize) -> Result<(), Halt> {
        if self.stack.len() < self.gs.loop_count as usize + extra {
            self.gs.loop_count = 1;
            return Err(Skip);
        }
        Ok(())
    }

    /// How far zone `zp`'s reference point moved, along the freedom vector.
    fn point_displacement(&self, op: u8) -> Result<(i32, i32, usize, usize), Halt> {
        let (zone, point) = if op & 1 != 0 { (self.gs.gep0, self.gs.rp1) } else { (self.gs.gep1, self.gs.rp2) };
        let (cur, org) = (self.cur(zone, point)?, self.org(zone, point)?);
        let d = self.project(cur.0.wrapping_sub(org.0), cur.1.wrapping_sub(org.1));
        let (dx, dy) = self.displacement_shift(d);
        Ok((dx, dy, zone, point))
    }

    fn run(&mut self, range: u8) -> Result<(), Halt> {
        self.started = range;
        self.range = range;
        self.ip = 0;
        self.calls.clear();
        self.stack.clear();
        self.gs.gep0 = 1;
        self.gs.gep1 = 1;
        self.gs.gep2 = 1;
        self.gs.proj = X_AXIS;
        self.gs.free = X_AXIS;
        self.gs.dual = X_AXIS;
        self.gs.round_state = 1;
        self.gs.loop_count = 1;
        self.compute_funcs();
        loop {
            let code = self.code[self.range as usize];
            if self.ip >= code.len() {
                return if self.calls.is_empty() { Ok(()) } else { Err(Stop) };
            }
            self.steps = self.steps.saturating_add(1);
            if self.steps > STEP_LIMIT {
                return Err(Stop);
            }
            let op = code[self.ip];
            let length = self.length_at(self.ip)?;
            let next = self.ip + length;
            match self.step(op, next, code) {
                // An instruction that jumps has set `self.ip`.
                Ok(true) => {}
                Ok(false) | Err(Skip) => self.ip = next,
                Err(Stop) => return Err(Stop),
            }
        }
    }

    /// One instruction; whether it jumped.
    fn step(&mut self, op: u8, next: usize, code: &[u8]) -> Result<bool, Halt> {
        let mut jumped = false;
        {
            match op {
                // SVTCA, SPVTCA, SFVTCA
                0x00..=0x05 => {
                    let axis = if op & 1 != 0 { X_AXIS } else { Y_AXIS };
                    if op < 4 {
                        self.gs.proj = axis;
                        self.gs.dual = axis;
                    }
                    if op < 2 || op >= 4 {
                        self.gs.free = axis;
                    }
                    self.compute_funcs();
                }
                // SPVTL, SFVTL
                0x06..=0x09 => {
                    let (top, under) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    let (p1, p2) = (self.cur(self.gs.gep1, under)?, self.cur(self.gs.gep2, top)?);
                    let (mut a, mut b) = (p1.0.wrapping_sub(p2.0), p1.1.wrapping_sub(p2.1));
                    let mut perpendicular = op & 1 != 0;
                    if a == 0 && b == 0 {
                        a = 0x4000;
                        perpendicular = false;
                    }
                    if perpendicular {
                        (a, b) = (b.wrapping_neg(), a);
                    }
                    if let Some(v) = normalize(a, b) {
                        if op < 8 {
                            self.gs.proj = v;
                            self.gs.dual = v;
                        } else {
                            self.gs.free = v;
                        }
                    }
                    self.compute_funcs();
                }
                // SPVFS, SFVFS
                // (Windows takes the vector as it is: GPV gives back what
                // SPVFS set, not a unit vector, #966.)
                0x0A | 0x0B => {
                    let (y, x) = (self.pop() as i16 as i32, self.pop() as i16 as i32);
                    if op == 0x0A {
                        self.gs.proj = (x, y);
                        self.gs.dual = (x, y);
                    } else {
                        self.gs.free = (x, y);
                    }
                    self.compute_funcs();
                }
                // GPV, GFV
                0x0C | 0x0D => {
                    let v = if op == 0x0C { self.gs.proj } else { self.gs.free };
                    self.push(v.0)?;
                    self.push(v.1)?;
                }
                // SFVTPV
                // (The product of the two is then one, not the product
                // worked out, which can be a 16384th either side, #966.)
                0x0E => {
                    self.gs.free = self.gs.proj;
                    self.f_dot_p = 0x4000;
                }
                // ISECT
                0x0F => {
                    let b1 = self.pop() as u32 as usize;
                    let b0 = self.pop() as u32 as usize;
                    let a1 = self.pop() as u32 as usize;
                    let a0 = self.pop() as u32 as usize;
                    let point = self.pop() as u32 as usize;
                    let (pa0, pa1) = (self.cur(self.gs.gep1, a0)?, self.cur(self.gs.gep1, a1)?);
                    let (pb0, pb1) = (self.cur(self.gs.gep0, b0)?, self.cur(self.gs.gep0, b1)?);
                    let at = crossing(pa0, pa1, pb0, pb1);
                    let z = &mut self.zones[self.gs.gep2];
                    let (Some(p), Some(flags)) = (z.cur.get_mut(point), z.flags.get_mut(point)) else { return Err(Skip) };
                    *p = at;
                    *flags |= TOUCH_X | TOUCH_Y;
                }
                // SRP0, SRP1, SRP2
                0x10 => self.gs.rp0 = self.pop() as u32 as usize,
                0x11 => self.gs.rp1 = self.pop() as u32 as usize,
                0x12 => self.gs.rp2 = self.pop() as u32 as usize,
                // SZP0, SZP1, SZP2, SZPS
                0x13..=0x16 => {
                    let zone = self.pop();
                    if !(0..=1).contains(&zone) {
                        return Err(Skip);
                    }
                    let zone = zone as usize;
                    if op == 0x13 || op == 0x16 {
                        self.gs.gep0 = zone;
                    }
                    if op == 0x14 || op == 0x16 {
                        self.gs.gep1 = zone;
                    }
                    if op == 0x15 || op == 0x16 {
                        self.gs.gep2 = zone;
                    }
                }
                // SLOOP
                0x17 => {
                    let count = self.pop();
                    if count < 0 {
                        return Err(Stop);
                    }
                    self.gs.loop_count = count.min(0xFFFF);
                }
                // RTG, RTHG
                0x18 => self.gs.round_state = 1,
                0x19 => self.gs.round_state = 0,
                // SMD
                0x1A => self.gs.minimum_distance = self.pop(),
                // ELSE: the taken branch ended; skip to its EIF.
                0x1B => {
                    let mut depth = 1;
                    while depth != 0 {
                        match self.skip()? {
                            0x58 => depth += 1,
                            0x59 => depth -= 1,
                            _ => {}
                        }
                    }
                    self.ip += 1;
                    jumped = true;
                }
                // JMPR
                0x1C => {
                    let offset = self.pop();
                    if offset == 0 {
                        return Err(Stop);
                    }
                    self.ip = (self.ip as i64 + offset as i64).try_into().map_err(|_| Stop)?;
                    jumped = true;
                }
                // SCVTCI, SSWCI, SSW
                0x1D => self.gs.control_value_cutin = self.pop(),
                0x1E => self.gs.single_width_cutin = self.pop(),
                0x1F => {
                    let value = self.pop();
                    self.gs.single_width_value = mul_fix(value, self.font_scale);
                }
                // DUP, POP, CLEAR, SWAP, DEPTH, CINDEX, MINDEX
                0x20 => {
                    let v = self.pop();
                    self.push(v)?;
                    self.push(v)?;
                }
                0x21 => {
                    self.pop();
                }
                0x22 => self.stack.clear(),
                0x23 => {
                    let (b, a) = (self.pop(), self.pop());
                    self.push(b)?;
                    self.push(a)?;
                }
                0x24 => {
                    let depth = self.stack.len() as i32;
                    self.push(depth)?;
                }
                0x25 => {
                    let index = self.pop();
                    let v = if index <= 0 || index as usize > self.stack.len() { 0 } else { self.stack[self.stack.len() - index as usize] };
                    self.push(v)?;
                }
                0x26 => {
                    let index = self.pop();
                    if index <= 0 || index as usize > self.stack.len() {
                        return Err(Skip);
                    }
                    self.charge(index as usize);
                    let at = self.stack.len() - index as usize;
                    let v = self.stack.remove(at);
                    self.stack.push(v);
                }
                // ALIGNPTS
                0x27 => {
                    let (p2, p1) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    let (a, b) = (self.cur(self.gs.gep0, p2)?, self.cur(self.gs.gep1, p1)?);
                    // Each goes half the way; the first the half rounded
                    // down, the second the rest (Windows, #966).
                    let distance = self.project(a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1));
                    let half = distance >> 1;
                    self.move_point(self.gs.gep1, p1, half)?;
                    self.move_point(self.gs.gep0, p2, half.wrapping_sub(distance))?;
                }
                // UTP
                0x29 => {
                    let point = self.pop() as u32 as usize;
                    let mut mask = 0xFF;
                    if self.gs.free.0 != 0 {
                        mask &= !TOUCH_X;
                    }
                    if self.gs.free.1 != 0 {
                        mask &= !TOUCH_Y;
                    }
                    *self.zones[self.gs.gep0].flags.get_mut(point).ok_or(Skip)? &= mask;
                }
                // LOOPCALL, CALL
                0x2A | 0x2B => {
                    let function = self.pop();
                    let count = if op == 0x2A { self.pop() } else { 1 };
                    let def = self.fdefs.get(function as u32 as usize).copied().flatten().ok_or(Stop)?;
                    if count > 0 {
                        self.call(def, count, next)?;
                        jumped = true;
                    }
                }
                // FDEF, IDEF
                0x2C | 0x89 => {
                    let number = self.pop();
                    if self.started == GLYPH || !(0..=0xFFFF).contains(&number) {
                        return Err(Stop);
                    }
                    let def = Def { range: self.range, start: next };
                    if op == 0x2C {
                        let number = number as usize;
                        if self.fdefs.len() <= number {
                            self.fdefs.resize(number + 1, None);
                        }
                        self.fdefs[number] = Some(def);
                    } else {
                        self.idefs.retain(|(opcode, _)| *opcode != number as u8);
                        self.idefs.push((number as u8, def));
                    }
                    // Skip the body: definitions do not nest.
                    loop {
                        match self.skip()? {
                            0x2C | 0x89 => return Err(Stop),
                            0x2D => break,
                            _ => {}
                        }
                    }
                    self.ip += 1;
                    jumped = true;
                }
                // ENDF
                0x2D => {
                    let mut call = self.calls.pop().ok_or(Stop)?;
                    call.count -= 1;
                    if call.count > 0 {
                        self.ip = call.def.start;
                        self.calls.push(call);
                    } else {
                        self.range = call.range;
                        self.ip = call.ip;
                    }
                    jumped = true;
                }
                // MDAP
                0x2E | 0x2F => {
                    let point = self.pop() as u32 as usize;
                    let p = self.cur(self.gs.gep0, point)?;
                    let distance = if op & 1 != 0 {
                        let current = self.project(p.0, p.1);
                        self.round(current).wrapping_sub(current)
                    } else {
                        0
                    };
                    self.move_point(self.gs.gep0, point, distance)?;
                    self.gs.rp0 = point;
                    self.gs.rp1 = point;
                }
                // IUP
                0x30 | 0x31 => {
                    self.iup_y |= op & 1 == 0;
                    self.charge(self.zones[1].cur.len() + self.zones[1].ends.len());
                    self.interpolate_untouched(op & 1 != 0)
                }
                // SHP
                0x32 | 0x33 => {
                    self.loop_arguments(0)?;
                    let (dx, dy, _, _) = self.point_displacement(op)?;
                    for _ in 0..self.gs.loop_count {
                        let point = self.pop() as u32 as usize;
                        if self.has(self.gs.gep2, point) {
                            self.move_zp2(point, dx, dy, true)?;
                        }
                    }
                    self.gs.loop_count = 1;
                }
                // SHC, SHZ
                0x34..=0x37 => {
                    let argument = self.pop();
                    let (dx, dy, zone, reference) = self.point_displacement(op)?;
                    let z2 = self.gs.gep2;
                    let points = self.zones[z2].cur.len();
                    let (start, limit) = if op < 0x36 {
                        let contours = if z2 == 0 { 1 } else { self.zones[z2].ends.len() };
                        if argument < 0 || argument as usize >= contours {
                            return Err(Skip);
                        }
                        let contour = argument as usize;
                        let start = if contour == 0 { 0 } else { self.zones[z2].ends[contour - 1] as usize + 1 };
                        (start, if z2 == 0 { points } else { self.zones[z2].ends[contour] as usize + 1 })
                    } else {
                        if !(0..=1).contains(&argument) {
                            return Err(Skip);
                        }
                        // The glyph's own points, not its phantom points.
                        (0, if z2 == 0 { points } else { self.zones[z2].ends.last().map_or(0, |&e| e as usize + 1) })
                    };
                    self.charge(limit.min(points).saturating_sub(start));
                    for point in start..limit.min(points) {
                        if zone != z2 || reference != point {
                            // SHC's points are touched, SHZ's are
                            // not (#1113's `Eshc` and `Eshz` probes:
                            // IUP then leaves a contour SHC moved).
                            self.move_zp2(point, dx, dy, op < 0x36)?;
                        }
                    }
                }
                // SHPIX
                0x38 => {
                    self.loop_arguments(1)?;
                    let amount = self.pop();
                    let (dx, dy) = (mul_fix14(amount, self.gs.free.0), mul_fix14(amount, self.gs.free.1));
                    for _ in 0..self.gs.loop_count {
                        let point = self.pop() as u32 as usize;
                        if self.has(self.gs.gep2, point) {
                            self.move_zp2(point, dx, dy, true)?;
                        }
                    }
                    self.gs.loop_count = 1;
                }
                // IP
                0x39 => {
                    self.loop_arguments(0)?;
                    let twilight = self.gs.gep0 == 0 || self.gs.gep1 == 0 || self.gs.gep2 == 0;
                    let (rp1, rp2) = (self.gs.rp1, self.gs.rp2);
                    let valid = self.has(self.gs.gep0, rp1) && self.has(self.gs.gep1, rp2);
                    let base = |this: &Self, zone: usize, point: usize| if twilight { this.org(zone, point) } else { this.orus(zone, point) };
                    let (org_base, cur_base, old_range, cur_range) = if valid {
                        let (org_base, cur_base) = (base(self, self.gs.gep0, rp1)?, self.cur(self.gs.gep0, rp1)?);
                        let (o2, c2) = (base(self, self.gs.gep1, rp2)?, self.cur(self.gs.gep1, rp2)?);
                        (
                            org_base,
                            cur_base,
                            self.dual_project(o2.0.wrapping_sub(org_base.0), o2.1.wrapping_sub(org_base.1)),
                            self.project(c2.0.wrapping_sub(cur_base.0), c2.1.wrapping_sub(cur_base.1)),
                        )
                    } else {
                        ((0, 0), (0, 0), 0, 0)
                    };
                    for _ in 0..self.gs.loop_count {
                        let point = self.pop() as u32 as usize;
                        if !valid || !self.has(self.gs.gep2, point) {
                            continue;
                        }
                        let (o, c) = (base(self, self.gs.gep2, point)?, self.cur(self.gs.gep2, point)?);
                        let org_dist = self.dual_project(o.0.wrapping_sub(org_base.0), o.1.wrapping_sub(org_base.1));
                        let cur_dist = self.project(c.0.wrapping_sub(cur_base.0), c.1.wrapping_sub(cur_base.1));
                        let new_dist = if org_dist == 0 {
                            0
                        } else if old_range != 0 {
                            mul_div(org_dist, cur_range, old_range)
                        } else {
                            org_dist
                        };
                        self.move_point(self.gs.gep2, point, new_dist.wrapping_sub(cur_dist))?;
                    }
                    self.gs.loop_count = 1;
                }
                // MSIRP
                0x3A | 0x3B => {
                    let (distance, point) = (self.pop(), self.pop() as u32 as usize);
                    let (z0, z1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
                    if !self.has(z1, point) || !self.has(z0, rp0) {
                        return Err(Skip);
                    }
                    if z1 == 0 {
                        // A twilight point is made that far from the
                        // reference point along the projection vector,
                        // whatever the freedom vector (Windows, #1034).
                        let origin = self.org(z0, rp0)?;
                        let at = self.along_projection(origin, distance);
                        self.zones[0].org[point] = at;
                        self.zones[0].cur[point] = at;
                    }
                    let (p, r) = (self.cur(z1, point)?, self.cur(z0, rp0)?);
                    let current = self.project(p.0.wrapping_sub(r.0), p.1.wrapping_sub(r.1));
                    // Across, ClearType does not take the distance given:
                    // the point keeps the distance it had from the
                    // reference point in the unfitted outline, and is
                    // touched (#1113's `M` probes: a point 23 64ths from
                    // one that moved 40 follows it, and IUP leaves both).
                    let distance = if self.across() && self.backward() && z0 != 0 && z1 != 0 {
                        self.unfitted(self.orus(z1, point)?, self.orus(z0, rp0)?)
                    } else {
                        distance
                    };
                    self.move_point(z1, point, distance.wrapping_sub(current))?;
                    self.gs.rp1 = self.gs.rp0;
                    self.gs.rp2 = point;
                    if op & 1 != 0 {
                        self.gs.rp0 = point;
                    }
                }
                // ALIGNRP
                0x3C => {
                    self.loop_arguments(0)?;
                    for _ in 0..self.gs.loop_count {
                        let point = self.pop() as u32 as usize;
                        if !self.has(self.gs.gep1, point) || !self.has(self.gs.gep0, self.gs.rp0) {
                            continue;
                        }
                        let (p, r) = (self.cur(self.gs.gep1, point)?, self.cur(self.gs.gep0, self.gs.rp0)?);
                        let distance = self.project(p.0.wrapping_sub(r.0), p.1.wrapping_sub(r.1));
                        self.move_point(self.gs.gep1, point, distance.wrapping_neg())?;
                    }
                    self.gs.loop_count = 1;
                }
                // RTDG
                0x3D => self.gs.round_state = 2,
                // MIAP
                0x3E | 0x3F => {
                    let (entry, point) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    let z0 = self.gs.gep0;
                    // The reference points are set even when the move is left out.
                    self.gs.rp0 = point;
                    self.gs.rp1 = point;
                    if !self.has(z0, point) {
                        return Err(Skip);
                    }
                    let mut distance = self.cvt.get(entry).copied().ok_or(Skip)?;
                    if z0 == 0 {
                        // Along the projection vector (Windows, #1034).
                        let at = self.along_projection((0, 0), distance);
                        self.zones[0].org[point] = at;
                        self.zones[0].cur[point] = at;
                    }
                    let p = self.cur(z0, point)?;
                    let current = self.project(p.0, p.1);
                    if op & 1 != 0 {
                        if (distance.wrapping_sub(current)).wrapping_abs() > self.gs.control_value_cutin {
                            distance = current;
                        }
                        distance = self.round(distance);
                    }
                    self.move_point(z0, point, distance.wrapping_sub(current))?;
                }
                // NPUSHB, PUSHB
                0x40 | 0xB0..=0xB7 => {
                    let first = if op == 0x40 { self.ip + 2 } else { self.ip + 1 };
                    for at in first..next {
                        self.push(code[at] as i32)?;
                    }
                }
                // NPUSHW, PUSHW
                0x41 | 0xB8..=0xBF => {
                    let first = if op == 0x41 { self.ip + 2 } else { self.ip + 1 };
                    for at in (first..next).step_by(2) {
                        self.push(be16(code, at) as i16 as i32)?;
                    }
                }
                // WS, RS
                0x42 => {
                    let (value, index) = (self.pop(), self.pop() as u32 as usize);
                    if let Some(slot) = self.storage.get_mut(index) {
                        *slot = value;
                    }
                }
                0x43 => {
                    let index = self.pop() as u32 as usize;
                    let value = self.storage.get(index).copied().unwrap_or(0);
                    self.push(value)?;
                }
                // WCVTP, WCVTF, RCVT
                0x44 | 0x70 => {
                    let (value, index) = (self.pop(), self.pop() as u32 as usize);
                    let value = if op == 0x70 { mul_fix(value, self.font_scale) } else { value };
                    if let Some(slot) = self.cvt.get_mut(index) {
                        *slot = value;
                    }
                }
                0x45 => {
                    let index = self.pop() as u32 as usize;
                    let value = self.cvt.get(index).copied().unwrap_or(0);
                    self.push(value)?;
                }
                // GC
                0x46 | 0x47 => {
                    let point = self.pop() as u32 as usize;
                    let value = if !self.has(self.gs.gep2, point) {
                        0
                    } else if op & 1 != 0 {
                        let p = self.org(self.gs.gep2, point)?;
                        self.dual_project(p.0, p.1)
                    } else {
                        let p = self.cur(self.gs.gep2, point)?;
                        self.project(p.0, p.1)
                    };
                    self.push(value)?;
                }
                // SCFS
                0x48 => {
                    let (value, point) = (self.pop(), self.pop() as u32 as usize);
                    let z2 = self.gs.gep2;
                    let p = self.cur(z2, point)?;
                    let current = self.project(p.0, p.1);
                    self.move_point(z2, point, value.wrapping_sub(current))?;
                    if z2 == 0 {
                        let cur = self.cur(0, point)?;
                        self.zones[0].org[point] = cur;
                    }
                }
                // MD
                0x49 | 0x4A => {
                    let (k, l) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    let (z0, z1) = (self.gs.gep0, self.gs.gep1);
                    let distance = if !self.has(z0, l) || !self.has(z1, k) {
                        0
                    } else if op & 1 != 0 {
                        let (a, b) = (self.cur(z0, l)?, self.cur(z1, k)?);
                        self.project(a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1))
                    } else if z0 == 0 || z1 == 0 {
                        let (a, b) = (self.org(z0, l)?, self.org(z1, k)?);
                        self.dual_project(a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1))
                    } else {
                        self.unfitted(self.orus(z0, l)?, self.orus(z1, k)?)
                    };
                    self.push(distance)?;
                }
                // MPPEM
                0x4B => self.push(self.ppem)?,
                // MPS: the size in points of a 96 dpi device, whatever
                // the mode (#1113's `m` probes: 24 at 32 pixels per em,
                // 10 at 13).
                0x4C => self.push((self.ppem * 72 + 48) / 96)?,
                // FLIPON, FLIPOFF
                0x4D => self.gs.auto_flip = true,
                0x4E => self.gs.auto_flip = false,
                // DEBUG
                0x4F => return Err(Stop),
                // LT, LTEQ, GT, GTEQ, EQ, NEQ
                0x50..=0x55 => {
                    let (b, a) = (self.pop(), self.pop());
                    let result = match op {
                        0x50 => a < b,
                        0x51 => a <= b,
                        0x52 => a > b,
                        0x53 => a >= b,
                        0x54 => a == b,
                        _ => a != b,
                    };
                    self.push(result as i32)?;
                }
                // ODD, EVEN
                0x56 | 0x57 => {
                    let value = self.pop();
                    let odd = self.round(value) & 127 == 64;
                    self.push((odd == (op == 0x56)) as i32)?;
                }
                // IF: a false one skips to its ELSE or EIF.
                0x58 => {
                    if self.pop() == 0 {
                        let mut depth = 1;
                        loop {
                            match self.skip()? {
                                0x58 => depth += 1,
                                0x1B if depth == 1 => break,
                                0x59 => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        self.ip += 1;
                        jumped = true;
                    }
                }
                // EIF
                0x59 => {}
                // AND, OR, NOT
                0x5A | 0x5B => {
                    let (b, a) = (self.pop(), self.pop());
                    self.push(if op == 0x5A { a != 0 && b != 0 } else { a != 0 || b != 0 } as i32)?;
                }
                0x5C => {
                    let a = self.pop();
                    self.push((a == 0) as i32)?;
                }
                // DELTAP1, DELTAP2, DELTAP3
                0x5D | 0x71 | 0x72 => {
                    // ClearType takes a point's exception only along y
                    // (the projection vector; the freedom vector may
                    // slant), for a point a move along y touched, and
                    // before IUP along y (#1113's `vdeltap` and `D`
                    // probes). DELTAC's are taken as they are.
                    let clear = self.backward();
                    let refused = clear && (self.across() || self.iup_y);
                    for (point, amount) in self.deltas(if op == 0x5D { 0 } else if op == 0x71 { 16 } else { 32 }) {
                        let touched = self.zones[self.gs.gep0 & 1].flags.get(point).is_some_and(|f| f & TOUCH_Y != 0);
                        if self.has(self.gs.gep0, point) && !refused && (touched || !clear) {
                            self.move_point(self.gs.gep0, point, amount)?;
                        }
                    }
                }
                // DELTAC1, DELTAC2, DELTAC3
                0x73..=0x75 => {
                    for (entry, amount) in self.deltas((op - 0x73) as i32 * 16) {
                        if let Some(slot) = self.cvt.get_mut(entry) {
                            *slot = slot.wrapping_add(amount);
                        }
                    }
                }
                // SDB, SDS
                0x5E => self.gs.delta_base = self.pop(),
                0x5F => {
                    let shift = self.pop();
                    if !(0..=6).contains(&shift) {
                        return Err(Stop);
                    }
                    self.gs.delta_shift = shift;
                }
                // ADD, SUB, DIV, MUL
                0x60..=0x63 => {
                    let (b, a) = (self.pop(), self.pop());
                    let value = match op {
                        0x60 => a.wrapping_add(b),
                        0x61 => a.wrapping_sub(b),
                        0x62 => {
                            if b == 0 {
                                return Err(Stop);
                            }
                            mul_div_floor(a, 64, b)
                        }
                        _ => mul_div(a, b, 64),
                    };
                    self.push(value)?;
                }
                // ABS, NEG, FLOOR, CEILING
                0x64..=0x67 => {
                    let a = self.pop();
                    let value = match op {
                        0x64 => a.wrapping_abs(),
                        0x65 => a.wrapping_neg(),
                        0x66 => a & -64,
                        _ => a.wrapping_add(63) & -64,
                    };
                    self.push(value)?;
                }
                // ROUND, NROUND
                0x68..=0x6F => {
                    let a = self.pop();
                    let value = if op < 0x6C { self.round(a) } else { a };
                    self.push(value)?;
                }
                // SROUND, S45ROUND
                0x76 | 0x77 => {
                    let selector = self.pop();
                    self.set_super_round(op == 0x77, selector);
                    self.gs.round_state = if op == 0x76 { 6 } else { 7 };
                }
                // JROT, JROF
                0x78 | 0x79 => {
                    let (condition, offset) = (self.pop(), self.pop());
                    if (condition != 0) == (op == 0x78) {
                        if offset == 0 {
                            return Err(Stop);
                        }
                        self.ip = (self.ip as i64 + offset as i64).try_into().map_err(|_| Stop)?;
                        jumped = true;
                    }
                }
                // ROFF, RUTG, RDTG
                0x7A => self.gs.round_state = 5,
                0x7C => self.gs.round_state = 4,
                0x7D => self.gs.round_state = 3,
                // SANGW, AA
                0x7E | 0x7F => {
                    self.pop();
                }
                // FLIPPT
                0x80 => {
                    self.loop_arguments(0)?;
                    for _ in 0..self.gs.loop_count {
                        let point = self.pop() as u32 as usize;
                        if let Some(flags) = self.zones[self.gs.gep1].flags.get_mut(point) {
                            *flags ^= ON_CURVE;
                        }
                    }
                    self.gs.loop_count = 1;
                }
                // FLIPRGON, FLIPRGOFF
                0x81 | 0x82 => {
                    let (last, first) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    self.charge(last.saturating_sub(first).min(self.zones[self.gs.gep1].flags.len()));
                    let flags = &mut self.zones[self.gs.gep1].flags;
                    if first < flags.len() && last < flags.len() {
                        for point in first..=last {
                            if op == 0x81 {
                                flags[point] |= ON_CURVE;
                            } else {
                                flags[point] &= !ON_CURVE;
                            }
                        }
                    }
                }
                // SCANCTRL: whether the scan converter fills dropouts: at
                // every size (255), never (0), or up to the size in the
                // low byte (bit 8; bit 11 turns it off above it). The
                // glyph is never rotated or stretched here.
                0x85 => {
                    let value = self.pop();
                    let size = value & 0xFF;
                    if size == 0xFF {
                        self.gs.scan_control = true;
                    } else if size == 0 {
                        self.gs.scan_control = false;
                    } else {
                        if value & 0x100 != 0 && self.ppem <= size {
                            self.gs.scan_control = true;
                        }
                        if value & 0x800 != 0 && self.ppem > size {
                            self.gs.scan_control = false;
                        }
                    }
                }
                // SCANTYPE: the dropout rule.
                0x8D => {
                    let value = self.pop();
                    if value >= 0 {
                        self.gs.scan_type = value & 0xFFFF;
                    }
                }
                // SDPVTL
                0x86 | 0x87 => {
                    let (top, under) = (self.pop() as u32 as usize, self.pop() as u32 as usize);
                    let (z1, z2) = (self.gs.gep1, self.gs.gep2);
                    let vector = |a: Point, b: Point| {
                        let (mut x, mut y) = (a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1));
                        let mut perpendicular = op & 1 != 0;
                        if x == 0 && y == 0 {
                            x = 0x4000;
                            perpendicular = false;
                        }
                        if perpendicular {
                            (x, y) = (y.wrapping_neg(), x);
                        }
                        normalize(x, y)
                    };
                    if let Some(v) = vector(self.org(z1, under)?, self.org(z2, top)?) {
                        self.gs.dual = v;
                    }
                    if let Some(v) = vector(self.cur(z1, under)?, self.cur(z2, top)?) {
                        self.gs.proj = v;
                    }
                    self.compute_funcs();
                }
                // GETINFO: Windows' rasteriser is version 42; it answers
                // bit 10 and bit 11 (selectors 8 and 16) whatever the font
                // (#966's probes); not rotated, not stretched, no
                // ClearType; with standard smoothing where the outline is
                // fitted for it.
                0x88 => {
                    let selector = self.pop();
                    let mut info = if selector & 1 != 0 { 42 } else { 0 };
                    if selector & 8 != 0 {
                        info |= 0x400;
                    }
                    if selector & 16 != 0 {
                        info |= 0x800;
                    }
                    // Asked whether the glyph is smoothed: bit 12.
                    if selector & 32 != 0 && self.mode == Mode::Gray {
                        info |= 0x1000;
                    }
                    // ClearType (#1113's `i` probes, each of GDI's
                    // qualities and DirectWrite's modes): bit 13 for
                    // ClearType, bit 14 with the black-and-white
                    // widths, bit 18 where GDI draws; selectors 256,
                    // 512 and 4096 get nothing (bit 17, selector 1024,
                    // is DirectWrite's natural modes', which are not
                    // fitted here).
                    if let Mode::ClearType { widths, gdi } = self.mode {
                        if selector & 64 != 0 {
                            info |= 0x2000;
                        }
                        if selector & 128 != 0 && widths {
                            info |= 0x4000;
                        }
                        if selector & 2048 != 0 && gdi {
                            info |= 0x40000;
                        }
                    }
                    self.push(info)?;
                }
                // ROLL
                0x8A => {
                    let (a, b, c) = (self.pop(), self.pop(), self.pop());
                    self.push(b)?;
                    self.push(a)?;
                    self.push(c)?;
                }
                // MAX, MIN
                0x8B | 0x8C => {
                    let (b, a) = (self.pop(), self.pop());
                    self.push(if op == 0x8B { a.max(b) } else { a.min(b) })?;
                }
                // INSTCTRL
                0x8E => {
                    let (selector, value) = (self.pop(), self.pop());
                    if !(1..=3).contains(&selector) {
                        return Err(Skip);
                    }
                    let flag = 1i32 << (selector - 1);
                    if value != 0 && value != flag {
                        return Err(Skip);
                    }
                    // Only `prep` may set it. Selector 3 (value 4): the
                    // font knows ClearType (`backward`).
                    if self.started == PREP {
                        self.gs.instruct_control = (self.gs.instruct_control & !(flag as u8)) | value as u8;
                    }
                }
                // MDRP
                0xC0..=0xDF => {
                    let point = self.pop() as u32 as usize;
                    let (z0, z1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
                    // The reference points are set even when the move is left out.
                    self.gs.rp1 = rp0;
                    self.gs.rp2 = point;
                    if op & 16 != 0 {
                        self.gs.rp0 = point;
                    }
                    if !self.has(z1, point) || !self.has(z0, rp0) {
                        return Err(Skip);
                    }
                    let mut org_dist = if z0 == 0 || z1 == 0 {
                        let (a, b) = (self.org(z1, point)?, self.org(z0, rp0)?);
                        self.dual_project(a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1))
                    } else {
                        self.unfitted(self.orus(z1, point)?, self.orus(z0, rp0)?)
                    };
                    if (org_dist.wrapping_sub(self.gs.single_width_value)).wrapping_abs() < self.gs.single_width_cutin {
                        org_dist = if org_dist >= 0 { self.gs.single_width_value } else { self.gs.single_width_value.wrapping_neg() };
                    }
                    let mut distance = if op & 4 != 0 { self.round(org_dist) } else { org_dist };
                    if op & 8 != 0 {
                        let minimum = self.minimum_distance();
                        if org_dist >= 0 {
                            distance = distance.max(minimum);
                        } else {
                            distance = distance.min(minimum.wrapping_neg());
                        }
                    }
                    let (p, r) = (self.cur(z1, point)?, self.cur(z0, rp0)?);
                    let current = self.project(p.0.wrapping_sub(r.0), p.1.wrapping_sub(r.1));
                    self.move_point(z1, point, distance.wrapping_sub(current))?;
                }
                // MIRP
                0xE0..=0xFF => {
                    let (entry, point) = (self.pop(), self.pop() as u32 as usize);
                    let (z0, z1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
                    // The reference points are set even when the move is left out.
                    self.gs.rp1 = rp0;
                    if op & 16 != 0 {
                        self.gs.rp0 = point;
                    }
                    self.gs.rp2 = point;
                    if !self.has(z1, point) || !self.has(z0, rp0) {
                        return Err(Skip);
                    }
                    // Entry -1 is 0.
                    let mut cvt_dist = if entry == -1 { 0 } else { self.cvt.get(entry as u32 as usize).copied().ok_or(Skip)? };
                    if (cvt_dist.wrapping_sub(self.gs.single_width_value)).wrapping_abs() < self.gs.single_width_cutin {
                        cvt_dist = if cvt_dist >= 0 { self.gs.single_width_value } else { self.gs.single_width_value.wrapping_neg() };
                    }
                    if z1 == 0 {
                        // A twilight point is made that far from the reference point.
                        // Along the projection vector (Windows, #1034).
                        let r = self.org(z0, rp0)?;
                        let at = self.along_projection(r, cvt_dist);
                        self.zones[0].org[point] = at;
                        self.zones[0].cur[point] = at;
                    }
                    let (po, ro) = (self.org(z1, point)?, self.org(z0, rp0)?);
                    let org_dist = self.dual_project(po.0.wrapping_sub(ro.0), po.1.wrapping_sub(ro.1));
                    let (pc, rc) = (self.cur(z1, point)?, self.cur(z0, rp0)?);
                    let cur_dist = self.project(pc.0.wrapping_sub(rc.0), pc.1.wrapping_sub(rc.1));
                    if self.gs.auto_flip && (org_dist ^ cvt_dist) < 0 {
                        cvt_dist = cvt_dist.wrapping_neg();
                    }
                    // Across, ClearType's cut-in is a sixteenth of SCVTCI's
                    // (#1113's `C` probes: a control value 4 64ths off is
                    // taken, one 6 off is not, one 10 off with a cut-in of
                    // 200 is) and holds without rounding too, in a font
                    // made for black and white.
                    let across = self.across();
                    if across && (op & 4 != 0 || self.backward()) && (cvt_dist.wrapping_sub(org_dist)).wrapping_abs() > self.gs.control_value_cutin >> 4 {
                        cvt_dist = org_dist;
                    }
                    let mut distance = if op & 4 != 0 {
                        // The cut-in between zones too: a glyph point placed
                        // from a twilight point keeps its own distance when
                        // the control value is too far from it (Windows,
                        // #1034's `t` probes).
                        if !across && (cvt_dist.wrapping_sub(org_dist)).wrapping_abs() > self.gs.control_value_cutin {
                            cvt_dist = org_dist;
                        }
                        self.round(cvt_dist)
                    } else {
                        cvt_dist
                    };
                    if op & 8 != 0 {
                        let minimum = self.minimum_distance();
                        if org_dist >= 0 {
                            distance = distance.max(minimum);
                        } else {
                            distance = distance.min(minimum.wrapping_neg());
                        }
                    }
                    self.move_point(z1, point, distance.wrapping_sub(cur_dist))?;
                }
                // An instruction the font defined, else an error.
                _ => {
                    let def = self.idefs.iter().find(|(opcode, _)| *opcode == op).map(|&(_, def)| def).ok_or(Stop)?;
                    self.call(def, 1, next)?;
                    jumped = true;
                }
            }
        }
        Ok(jumped)
    }

    /// Pop a DELTA instruction's pairs; those for this size, as (point or
    /// control value, amount). Windows reads the pairs from the lowest on
    /// the stack up and expects them sorted by size: it halves its way
    /// towards the first pair of this size (looking at the pair in the
    /// middle of what is left), then goes pair by pair and stops at the
    /// first one for a larger size. A list that is not sorted loses
    /// pairs that FreeType, which applies every pair, does not: DejaVu
    /// Sans Oblique's `l` has "16 then 14" for its advance, and at 14
    /// pixels Windows leaves the advance alone; its `j` has "16, 15, 14,
    /// 13", and Windows applies none of them at any size.
    fn deltas(&mut self, base: i32) -> Vec<(usize, i32)> {
        let count = self.pop().max(0) as usize;
        let taken = (count * 2).min(self.stack.len() & !1);
        let pairs = self.stack.split_off(self.stack.len() - taken);
        if taken < count * 2 {
            self.stack.clear();
        }
        let size = (self.ppem - base).wrapping_sub(self.gs.delta_base);
        let mut found = Vec::new();
        if !(0..16).contains(&size) {
            return found;
        }
        let mut first = 0;
        let mut half = (pairs.len() >> 1) & !1;
        while half > 2 {
            if (pairs[first + half] & 0xF0) >> 4 < size {
                first += half;
            }
            half = (half >> 1) & !1;
        }
        for pair in pairs[first..].chunks_exact(2) {
            let (argument, target) = (pair[0], pair[1]);
            let at = (argument & 0xF0) >> 4;
            if at > size {
                break;
            }
            if at == size {
                let mut steps = (argument & 0xF) - 8;
                if steps >= 0 {
                    steps += 1;
                }
                found.push((target as u32 as usize, steps * (1 << (6 - self.gs.delta_shift))));
            }
        }
        found
    }

    /// IUP: the points the program left alone follow their touched
    /// neighbours on the contour.
    fn interpolate_untouched(&mut self, x: bool) {
        let mask = if x { TOUCH_X } else { TOUCH_Y };
        let zone = &mut self.zones[1];
        let get = |p: &Point| if x { p.0 } else { p.1 };
        let orgs: Vec<i32> = zone.org.iter().map(get).collect();
        let orus: Vec<i32> = zone.orus.iter().map(get).collect();
        let mut curs: Vec<i32> = zone.cur.iter().map(get).collect();
        let points = curs.len();
        let mut point = 0usize;
        for &end in &zone.ends {
            let end = (end as usize).min(points.saturating_sub(1));
            let first = point;
            while point <= end && zone.flags[point] & mask == 0 {
                point += 1;
            }
            if point <= end {
                let first_touched = point;
                let mut touched = point;
                point += 1;
                while point <= end {
                    if zone.flags[point] & mask != 0 {
                        interpolate(&orgs, &orus, &mut curs, touched + 1, point as isize - 1, touched, point);
                        touched = point;
                    }
                    point += 1;
                }
                if touched == first_touched {
                    let shift = curs[touched].wrapping_sub(orgs[touched]);
                    if shift != 0 {
                        for (i, value) in curs.iter_mut().enumerate().take(end + 1).skip(first) {
                            if i != touched {
                                *value = value.wrapping_add(shift);
                            }
                        }
                    }
                } else {
                    interpolate(&orgs, &orus, &mut curs, touched + 1, end as isize, touched, first_touched);
                    if first_touched > 0 {
                        interpolate(&orgs, &orus, &mut curs, first, first_touched as isize - 1, touched, first_touched);
                    }
                }
            }
            point = point.max(end + 1);
        }
        for (p, value) in zone.cur.iter_mut().zip(curs) {
            if x {
                p.0 = value;
            } else {
                p.1 = value;
            }
        }
    }
}

/// Points `first..=last` between two touched ones: outside them they
/// shift with the nearer, between them they keep their share of the way.
fn interpolate(orgs: &[i32], orus: &[i32], curs: &mut [i32], first: usize, last: isize, ref1: usize, ref2: usize) {
    if last < first as isize || ref1 >= curs.len() || ref2 >= curs.len() {
        return;
    }
    let last = (last as usize).min(curs.len() - 1);
    let (mut ref1, mut ref2) = (ref1, ref2);
    if orus[ref1] > orus[ref2] {
        core::mem::swap(&mut ref1, &mut ref2);
    }
    let (orus1, orus2) = (orus[ref1], orus[ref2]);
    let (org1, org2, cur1, cur2) = (orgs[ref1], orgs[ref2], curs[ref1], curs[ref2]);
    let (delta1, delta2) = (cur1.wrapping_sub(org1), cur2.wrapping_sub(org2));
    let flat = cur1 == cur2 || orus1 == orus2;
    for i in first..=last {
        let x = orgs[i];
        curs[i] = if x <= org1 {
            x.wrapping_add(delta1)
        } else if x >= org2 {
            x.wrapping_add(delta2)
        } else if flat {
            cur1
        } else {
            // Its share of the way in font units, at full precision
            // (Windows: not through a 16.16 scale, #966).
            cur1.wrapping_add(mul_div(orus[i].wrapping_sub(orus1), cur2.wrapping_sub(cur1), orus2.wrapping_sub(orus1)))
        };
    }
}

/// What an outline is fitted for: a font's programs may ask (GETINFO)
/// and the interpreter itself treats moves across differently under
/// ClearType.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Black-and-white pixels: the outline GDI's widths and
    /// GetGlyphOutline are from.
    BlackAndWhite,
    /// Standard smoothing (ANTIALIASED_QUALITY's gray levels).
    Gray,
    /// ClearType. `widths`: with the black-and-white outline's widths
    /// (GDI's CLEARTYPE_QUALITY, DirectWrite's GDI_CLASSIC; not
    /// CLEARTYPE_NATURAL_QUALITY or GDI_NATURAL). `gdi`: drawn by GDI
    /// (either quality), not measured by DirectWrite. GETINFO tells a
    /// program each.
    ClearType { widths: bool, gdi: bool },
}

/// A font's programs run for one size: what `fpgm` and `prep` left.
pub struct Size {
    ppem: i32,
    mode: Mode,
    scale: i32,
    cvt: Vec<i32>,
    storage: Vec<i32>,
    fdefs: Vec<Option<Def>>,
    idefs: Vec<(u8, Def)>,
    gs: Gs,
    twilight: Zone,
    stack_limit: usize,
    /// The glyph programs may run (`prep` ran and did not turn them off).
    usable: bool,
}

/// What a glyph's programs leave to those run after them for the same
/// glyph (a composite's components, then its own): the control values
/// and the storage. And what the glyph cost so far, its components
/// included: the steps its programs ran and how many it has.
struct Carry {
    cvt: Vec<i32>,
    storage: Vec<i32>,
    steps: u32,
    components: u32,
}

/// The most glyphs one is made of, components of components included
/// (nested eight deep, a few each make billions, #2473).
const COMPONENT_LIMIT: u32 = 256;
/// The furthest a point of a fitted outline is from the origin, in 26.6
/// pixels: what is thrown further is not an outline (the largest size
/// fitted is 4096 pixels per em).
const FURTHEST: i32 = 1 << 22;

/// A glyph loaded and hinted: its points and the four phantom points.
struct Loaded {
    points: Vec<Point>,
    flags: Vec<u8>,
    ends: Vec<u16>,
    phantom: [Point; 4],
    /// SCANCTRL's and SCANTYPE's state after the last program that ran
    /// for the glyph (none ran: the size's).
    scan: Option<(bool, i32)>,
}

/// A glyph as its program leaves it at a size: the outline Windows'
/// rasteriser draws (#904) and the advance GDI gives it (#888).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The points in 26.6 pixels, x from the glyph's origin (its first
    /// phantom point, wherever the program left it), y up from the
    /// baseline.
    pub points: Vec<(i32, i32)>,
    /// Whether each point is on the curve.
    pub on: Vec<bool>,
    /// Each contour's last point.
    pub ends: Vec<u16>,
    /// The advance width in whole pixels.
    pub advance: i32,
    /// The advance as the program left it, in 26.6 pixels (ClearType's
    /// is not whole).
    pub width: i32,
    /// The dropout rule the font's programs ask of the black-and-white
    /// scan converter (SCANTYPE's 0, 1, 4 or 5), where SCANCTRL turned
    /// dropout control on.
    pub dropout: Option<u8>,
}

impl Outline {
    /// The contours: each point in 26.6 pixels and whether it is on the
    /// curve.
    pub fn contours(&self) -> Vec<Vec<(i32, i32, bool)>> {
        let mut start = 0;
        let mut contours = Vec::with_capacity(self.ends.len());
        for &end in &self.ends {
            let end = (end as usize + 1).min(self.points.len());
            if end > start {
                contours.push((start..end).map(|i| (self.points[i].0, self.points[i].1, self.on[i])).collect());
            }
            start = end.max(start);
        }
        contours
    }
}

impl Size {
    /// Run the font's `fpgm` and `prep` for `ppem` pixels per em.
    /// `gray`: for standard smoothing. A font's programs may ask
    /// (GETINFO) and fit the outline otherwise (Liberation Sans rounds
    /// its stems to quarters of a pixel then); Windows draws smoothed
    /// text from that outline and still measures with the other.
    pub fn new(source: &Source, ppem: i32, mode: Mode) -> Size {
        let scale = div_fix(ppem << 6, source.upem.max(1));
        let entries = source.cvt.len() / 2;
        let mut size = Size {
            ppem,
            mode,
            scale,
            cvt: (0..entries).map(|i| mul_fix(be16(source.cvt, i * 2) as i16 as i32, scale)).collect(),
            storage: vec![0; be16(source.maxp, 18) as usize],
            fdefs: Vec::new(),
            idefs: Vec::new(),
            gs: DEFAULT_GS,
            twilight: Zone::sized(be16(source.maxp, 16) as usize + 4),
            stack_limit: be16(source.maxp, 24) as usize + 32,
            usable: false,
        };
        if source.glyf.is_empty() || !(1..=4096).contains(&ppem) {
            return size;
        }
        let mut exec = size.exec(source, &[], Zone::default(), scale, &mut Carry { cvt: size.cvt.clone(), storage: size.storage.clone(), steps: 0, components: 0 });
        // A font program that stops early leaves the functions it defined.
        let _ = exec.run(FPGM);
        exec.gs = DEFAULT_GS;
        let ran = exec.run(PREP).is_ok();
        // The glyphs start from prep's graphics state, but for these.
        exec.gs.dual = X_AXIS;
        exec.gs.proj = X_AXIS;
        exec.gs.free = X_AXIS;
        exec.gs.rp0 = 0;
        exec.gs.rp1 = 0;
        exec.gs.rp2 = 0;
        exec.gs.gep0 = 1;
        exec.gs.gep1 = 1;
        exec.gs.gep2 = 1;
        exec.gs.loop_count = 1;
        let Exec { cvt, storage, fdefs, idefs, gs, zones: [twilight, _], .. } = exec;
        size.cvt = cvt;
        size.storage = storage;
        size.fdefs = fdefs;
        size.idefs = idefs;
        size.twilight = twilight;
        size.usable = ran && gs.instruct_control & 1 == 0;
        size.gs = if gs.instruct_control & 2 != 0 { Gs { instruct_control: gs.instruct_control, ..DEFAULT_GS } } else { gs };
        size
    }

    fn exec<'a>(&self, source: &'a Source, glyph_code: &'a [u8], zone: Zone, scale: i32, carry: &mut Carry) -> Exec<'a> {
        Exec {
            ppem: self.ppem,
            font_scale: self.scale,
            scale,
            stack: Vec::new(),
            stack_limit: self.stack_limit,
            mode: self.mode,
            cvt: core::mem::take(&mut carry.cvt),
            storage: core::mem::take(&mut carry.storage),
            fdefs: self.fdefs.clone(),
            idefs: self.idefs.clone(),
            gs: self.gs,
            zones: [self.twilight.clone(), zone],
            code: [source.fpgm, source.prep, glyph_code],
            started: GLYPH,
            range: GLYPH,
            ip: 0,
            calls: Vec::new(),
            period: 64 << 8,
            phase: 0,
            threshold: 0,
            f_dot_p: 0x4000,
            steps: carry.steps,
            iup_y: false,
        }
    }

    /// The glyph's advance width in pixels, as its program leaves it
    /// (None: the font's programs do not run at this size).
    pub fn advance(&self, source: &Source, glyph: u16) -> Option<i32> {
        self.outline(source, glyph).map(|outline| outline.advance)
    }

    /// The glyph as its program leaves it: its grid-fitted outline, its
    /// advance and the dropout rule (None: the font's programs do not
    /// run at this size).
    pub fn outline(&self, source: &Source, glyph: u16) -> Option<Outline> {
        if !self.usable {
            return None;
        }
        let mut carry = Carry { cvt: self.cvt.clone(), storage: self.storage.clone(), steps: 0, components: 0 };
        let loaded = self.load(source, glyph, 0, &mut carry)?;
        let near = |p: &Point| p.0.unsigned_abs() <= FURTHEST as u32 && p.1.unsigned_abs() <= FURTHEST as u32;
        if !loaded.points.iter().chain(&loaded.phantom[..2]).all(near) {
            return None;
        }
        let origin = loaded.phantom[0].0;
        let (control, kind) = loaded.scan.unwrap_or((self.gs.scan_control, self.gs.scan_type));
        Some(Outline {
            points: loaded.points.iter().map(|p| (p.0.wrapping_sub(origin), p.1)).collect(),
            on: loaded.flags.iter().map(|f| f & ON_CURVE != 0).collect(),
            ends: loaded.ends,
            advance: (loaded.phantom[1].0.wrapping_sub(origin).wrapping_add(32)) >> 6,
            width: loaded.phantom[1].0.wrapping_sub(origin),
            dropout: (control && matches!(kind, 0 | 1 | 4 | 5)).then_some(kind as u8),
        })
    }

    /// Run a glyph's program over its points (the phantom points last);
    /// what it left of SCANCTRL and SCANTYPE, where there is a program.
    fn hint(&self, source: &Source, zone: &mut Zone, code: &[u8], composite: bool, carry: &mut Carry) -> Option<(bool, i32)> {
        let points = zone.cur.len();
        zone.org = zone.cur.clone();
        if composite {
            zone.orus = zone.cur.clone();
        }
        // The origin and the advance start on whole pixels, but under
        // ClearType (#1113's `ph0` and `Q0`: an advance of 96.875 pixels
        // is 97 to a black-and-white program and 96.875 to ClearType's).
        if !matches!(self.mode, Mode::ClearType { .. }) {
            zone.cur[points - 4].0 = zone.cur[points - 4].0.wrapping_add(32) & -64;
            zone.cur[points - 3].0 = zone.cur[points - 3].0.wrapping_add(32) & -64;
        }
        zone.cur[points - 2].1 = zone.cur[points - 2].1.wrapping_add(32) & -64;
        zone.cur[points - 1].1 = zone.cur[points - 1].1.wrapping_add(32) & -64;
        if code.is_empty() {
            return None;
        }
        let mut exec = self.exec(source, code, core::mem::take(zone), if composite { 0x10000 } else { self.scale }, carry);
        // A program that stops on an error leaves what it did until then.
        let _ = exec.run(GLYPH);
        carry.cvt = core::mem::take(&mut exec.cvt);
        carry.storage = core::mem::take(&mut exec.storage);
        carry.steps = exec.steps;
        let scan = (exec.gs.scan_control, exec.gs.scan_type);
        let [_, hinted] = exec.zones;
        *zone = hinted;
        Some(scan)
    }

    fn load(&self, source: &Source, glyph: u16, depth: u32, carry: &mut Carry) -> Option<Loaded> {
        carry.components += 1;
        if carry.components > COMPONENT_LIMIT {
            return None;
        }
        let g = glyph as usize;
        let (start, end) = (*source.loca.get(g)? as usize, *source.loca.get(g + 1)? as usize);
        let advance = source.advances.get(g).copied().unwrap_or(0) as i32;
        let bearing = source.bearings.get(g).copied().unwrap_or(0) as i32;
        let data = if end > start { source.glyf.get(start..end)? } else { &[] };
        let scale = |v: i32| mul_fix(v, self.scale);
        let x_min = if data.len() >= 10 { be16(data, 2) as i16 as i32 } else { 0 };
        let origin = x_min - bearing;
        let units = [(origin, 0), (origin + advance, 0), (0, source.typo.0), (0, source.typo.1)];
        let scaled = units.map(|(x, y)| (scale(x), scale(y)));
        let contours = if data.len() >= 10 { be16(data, 0) as i16 } else { 0 };
        if contours == 0 {
            return Some(Loaded { points: Vec::new(), flags: Vec::new(), ends: Vec::new(), phantom: scaled, scan: None });
        }
        if contours > 0 {
            let contours = contours as usize;
            let ends: Vec<u16> = (0..contours).map(|i| be16(data, 10 + i * 2)).collect();
            if ends.windows(2).any(|e| e[1] < e[0]) {
                return None;
            }
            let count = *ends.last()? as usize + 1;
            let mut at = 10 + contours * 2;
            let code_length = be16(data, at) as usize;
            let code = data.get(at + 2..at + 2 + code_length)?;
            at += 2 + code_length;
            let mut flags = Vec::with_capacity(count + 4);
            while flags.len() < count {
                let flag = *data.get(at)?;
                at += 1;
                flags.push(flag);
                if flag & 8 != 0 {
                    let repeat = *data.get(at)?;
                    at += 1;
                    for _ in 0..repeat {
                        if flags.len() < count {
                            flags.push(flag);
                        }
                    }
                }
            }
            let mut zone = Zone::sized(count + 4);
            for (axis, short, same) in [(0, 2u8, 0x10u8), (1, 4, 0x20)] {
                let mut value = 0i32;
                for (i, &flag) in flags.iter().enumerate() {
                    if flag & short != 0 {
                        let byte = *data.get(at)? as i32;
                        at += 1;
                        value += if flag & same != 0 { byte } else { -byte };
                    } else if flag & same == 0 {
                        value += be16(data.get(at..at + 2)?, 0) as i16 as i32;
                        at += 2;
                    }
                    if axis == 0 {
                        zone.orus[i].0 = value;
                    } else {
                        zone.orus[i].1 = value;
                    }
                }
            }
            for (i, flag) in flags.iter().enumerate() {
                zone.flags[i] = flag & ON_CURVE;
            }
            zone.orus[count..].copy_from_slice(&units);
            for i in 0..count + 4 {
                zone.cur[i] = (scale(zone.orus[i].0), scale(zone.orus[i].1));
            }
            zone.ends = ends;
            let scan = self.hint(source, &mut zone, code, false, carry);
            let phantom = [zone.cur[count], zone.cur[count + 1], zone.cur[count + 2], zone.cur[count + 3]];
            zone.cur.truncate(count);
            zone.flags.truncate(count);
            return Some(Loaded { points: zone.cur, flags: zone.flags, ends: zone.ends, phantom, scan });
        }
        // A composite: its components, each hinted by its own program,
        // placed, and then the composite's own program over them all.
        if depth >= COMPONENT_DEPTH {
            return None;
        }
        let mut zone = Zone::default();
        let mut phantom = scaled;
        let mut at = 10;
        let mut instructions = false;
        let mut scan = None;
        loop {
            let flags = be16(data.get(at..at + 4)?, 0);
            let component = be16(data, at + 2);
            at += 4;
            let (arg1, arg2) = if flags & 1 != 0 {
                let args = (be16(data.get(at..at + 4)?, 0), be16(data, at + 2));
                at += 4;
                if flags & 2 != 0 {
                    (args.0 as i16 as i32, args.1 as i16 as i32)
                } else {
                    (args.0 as i32, args.1 as i32)
                }
            } else {
                let args = (*data.get(at)?, *data.get(at + 1)?);
                at += 2;
                if flags & 2 != 0 {
                    (args.0 as i8 as i32, args.1 as i8 as i32)
                } else {
                    (args.0 as i32, args.1 as i32)
                }
            };
            // The transform, 2.14 as 16.16: xx, yx, xy, yy.
            let fixed = |at: usize| be16(data, at) as i16 as i32 * 4;
            let mut matrix = [0x10000, 0, 0, 0x10000];
            let has_scale = flags & (8 | 0x40 | 0x80) != 0;
            if flags & 8 != 0 {
                data.get(at..at + 2)?;
                matrix = [fixed(at), 0, 0, fixed(at)];
                at += 2;
            } else if flags & 0x40 != 0 {
                data.get(at..at + 4)?;
                matrix = [fixed(at), 0, 0, fixed(at + 2)];
                at += 4;
            } else if flags & 0x80 != 0 {
                data.get(at..at + 8)?;
                matrix = [fixed(at), fixed(at + 2), fixed(at + 4), fixed(at + 6)];
                at += 8;
            }
            let loaded = self.load(source, component, depth + 1, carry)?;
            scan = loaded.scan.or(scan);
            // USE_MY_METRICS: the composite's origin and advance are this
            // component's.
            if flags & 0x200 != 0 {
                phantom = loaded.phantom;
            }
            let base = zone.cur.len();
            if !loaded.points.is_empty() {
                let mut points = loaded.points;
                if has_scale {
                    for p in &mut points {
                        *p = (mul_fix(p.0, matrix[0]).wrapping_add(mul_fix(p.1, matrix[2])), mul_fix(p.0, matrix[1]).wrapping_add(mul_fix(p.1, matrix[3])));
                    }
                }
                let (dx, dy) = if flags & 2 == 0 {
                    // The component's point arg2 lands on point arg1 of those before it.
                    let (anchor, own) = (*zone.cur.get(arg1 as usize)?, *points.get(arg2 as usize)?);
                    (anchor.0.wrapping_sub(own.0), anchor.1.wrapping_sub(own.1))
                } else {
                    let (mut x, mut y) = (arg1, arg2);
                    if has_scale && flags & 0x800 != 0 {
                        let hypot = |a: i32, b: i32| sqrt(a as f64 * a as f64 + b as f64 * b as f64) as i32;
                        x = mul_fix(x, hypot(matrix[0], matrix[2]));
                        y = mul_fix(y, hypot(matrix[3], matrix[1]));
                    }
                    let (mut x, mut y) = (scale(x), scale(y));
                    // ROUND_XY_TO_GRID
                    if flags & 4 != 0 {
                        // (Not across under ClearType: #967's boxes of
                        // Gelasio's and Inconsolata's `:`, `;` and `"`.)
                        if !matches!(self.mode, Mode::ClearType { .. }) {
                            x = x.wrapping_add(32) & -64;
                        }
                        y = y.wrapping_add(32) & -64;
                    }
                    (x, y)
                };
                for p in &mut points {
                    *p = (p.0.wrapping_add(dx), p.1.wrapping_add(dy));
                }
                zone.cur.extend(points);
                // (Contours end at 16-bit point numbers.)
                if zone.cur.len() > 0xFFFF {
                    return None;
                }
                zone.flags.extend(loaded.flags.iter().map(|f| f & ON_CURVE));
                zone.ends.extend(loaded.ends.iter().map(|&e| e.wrapping_add(base as u16)));
            }
            if flags & 0x100 != 0 {
                instructions = true;
            }
            if flags & 0x20 == 0 {
                break;
            }
        }
        let code = if instructions {
            let length = be16(data.get(at..at + 2)?, 0) as usize;
            data.get(at + 2..at + 2 + length).unwrap_or(&[])
        } else {
            &[]
        };
        if !code.is_empty() {
            let count = zone.cur.len();
            zone.cur.extend(phantom);
            zone.flags.extend([0; 4]);
            zone.org = Vec::new();
            zone.orus = Vec::new();
            scan = self.hint(source, &mut zone, code, true, carry).or(scan);
            phantom = [zone.cur[count], zone.cur[count + 1], zone.cur[count + 2], zone.cur[count + 3]];
            zone.cur.truncate(count);
            zone.flags.truncate(count);
        }
        Some(Loaded { points: zone.cur, flags: zone.flags, ends: zone.ends, phantom, scan })
    }
}

#[cfg(test)]
mod cleartype_tests;
#[cfg(test)]
mod windows_tests;

#[cfg(test)]
mod tests {
    //! The interpreter on a font made here: one triangle, 1024 units wide
    //! of 2048 per em, whose program is the test's. Its points are 0 to
    //! 2, its origin point 3 and its advance point 4. (The fonts OTW
    //! ships are checked against Windows in `ttfont/advance_tests.rs`.)
    use super::*;

    const SHPIX: u8 = 0x38;
    const DELTAP1: u8 = 0x5D;
    const ADVANCE: u8 = 4;

    /// A simple glyph: one contour of these points, and its program.
    fn glyph(points: &[(i16, i16)], code: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        let word = |data: &mut Vec<u8>, v: i16| data.extend(v.to_be_bytes());
        word(&mut data, 1);
        let x_min = points.iter().map(|p| p.0).min().unwrap();
        for v in [x_min, 0, 0, 0, points.len() as i16 - 1, code.len() as i16] {
            word(&mut data, v);
        }
        data.extend(code);
        data.extend(points.iter().map(|_| 1u8));
        let mut last = 0;
        for p in points {
            word(&mut data, p.0 - last);
            last = p.0;
        }
        last = 0;
        for p in points {
            word(&mut data, p.1 - last);
            last = p.1;
        }
        data
    }

    const TRIANGLE: [(i16, i16); 3] = [(100, 0), (900, 0), (500, 1400)];

    /// The advance of the triangle with this program at `ppem`, in a font
    /// with these `fpgm` and `prep`.
    fn advance_in(fpgm: &[u8], prep: &[u8], code: &[u8], ppem: i32) -> Option<i32> {
        let glyf = glyph(&TRIANGLE, code);
        let loca = [0, glyf.len() as u32];
        let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[1024], bearings: &[100], cvt: &[0, 100], fpgm, prep, maxp: &[], typo: (1500, -500) };
        Size::new(&source, ppem, Mode::BlackAndWhite).advance(&source, 0)
    }

    fn advance(code: &[u8], ppem: i32) -> i32 {
        advance_in(&[], &[], code, ppem).unwrap()
    }

    #[test]
    fn a_glyph_without_a_program_has_its_design_width_rounded() {
        assert_eq!(advance(&[], 16), 8);
        assert_eq!(advance(&[], 13), 7);
        assert_eq!(advance(&[], 11), 6);
    }

    #[test]
    fn a_program_moves_the_advance_point() {
        // PUSHB[2] point, a pixel; SHPIX.
        assert_eq!(advance(&[0xB1, ADVANCE, 64, SHPIX], 16), 9);
        // The origin point the other way: wider too.
        assert_eq!(advance(&[0xB1, 3, 64, SHPIX], 16), 7);
        // Less than half a pixel is rounded away.
        assert_eq!(advance(&[0xB1, ADVANCE, 31, SHPIX], 16), 8);
        assert_eq!(advance(&[0xB1, ADVANCE, 32, SHPIX], 16), 9);
    }

    /// A DELTAP argument: a pixel less at `ppem` (delta base 9, shift 3).
    fn less_at(ppem: u8) -> u8 {
        (ppem - 9) << 4
    }

    #[test]
    fn delta_pairs_sorted_by_size_apply_at_their_sizes() {
        let code = [0xB4, less_at(14), ADVANCE, less_at(16), ADVANCE, 2, DELTAP1];
        assert_eq!([13, 14, 15, 16].map(|ppem| advance(&code, ppem)), [7, 6, 8, 7]);
    }

    /// Windows stops at the first pair for a larger size (DejaVu Sans
    /// Oblique's `l`: FreeType takes the pixel off at 14 as well).
    #[test]
    fn a_delta_pair_after_one_for_a_larger_size_is_not_applied() {
        let code = [0xB4, less_at(16), ADVANCE, less_at(14), ADVANCE, 2, DELTAP1];
        assert_eq!([14, 16].map(|ppem| advance(&code, ppem)), [7, 7]);
    }

    /// With four pairs or more Windows first halves its way into the
    /// list, taking it for sorted: of "16, 15, 14, 13" (DejaVu Sans
    /// Oblique's `j`) none is ever applied.
    #[test]
    fn a_long_delta_list_sorted_downwards_applies_nothing() {
        let code = [0x40, 9, less_at(16), ADVANCE, less_at(15), ADVANCE, less_at(14), ADVANCE, less_at(13), ADVANCE, 4, DELTAP1];
        assert_eq!([13, 14, 15, 16].map(|ppem| advance(&code, ppem)), [7, 7, 8, 8]);
        let sorted = [0x40, 9, less_at(13), ADVANCE, less_at(14), ADVANCE, less_at(15), ADVANCE, less_at(16), ADVANCE, 4, DELTAP1];
        assert_eq!([13, 14, 15, 16].map(|ppem| advance(&sorted, ppem)), [6, 6, 7, 7]);
    }

    #[test]
    fn functions_of_the_font_program_are_called_from_a_glyph() {
        // fpgm: PUSHB[0] 7 FDEF (PUSHB[2] point, two pixels; SHPIX) ENDF.
        let fpgm = [0xB0, 7, 0x2C, 0xB1, ADVANCE, 128, SHPIX, 0x2D];
        // PUSHB[0] 7 CALL; and LOOPCALL three times.
        assert_eq!(advance_in(&fpgm, &[], &[0xB0, 7, 0x2B], 16), Some(10));
        assert_eq!(advance_in(&fpgm, &[], &[0xB1, 3, 7, 0x2A], 16), Some(14));
        // A function nobody defined stops the program; what it did stays.
        assert_eq!(advance_in(&fpgm, &[], &[0xB1, ADVANCE, 64, SHPIX, 0xB0, 9, 0x2B, 0xB1, ADVANCE, 64, SHPIX], 16), Some(9));
    }

    #[test]
    fn the_control_values_are_scaled_for_the_size() {
        // PUSHB[1] point, entry 0 (100 units); MIAP without rounding: the
        // advance point goes to 100 units from the origin, 50/64 at 16
        // pixels, a pixel when rounded.
        assert_eq!(advance(&[0xB1, ADVANCE, 0, 0x3E], 16), 1);
        // At 64 pixels 100 units are 3.125 pixels.
        assert_eq!(advance(&[0xB1, ADVANCE, 0, 0x3E], 64), 3);
        // MPPEM, PUSHB[0] 16, GT, IF ... EIF: only above 16.
        let above = [0x4B, 0xB0, 16, 0x52, 0x58, 0xB1, ADVANCE, 64, SHPIX, 0x59];
        assert_eq!([16, 17].map(|ppem| advance(&above, ppem)), [8, 10]);
    }

    #[test]
    fn prep_may_turn_the_glyph_programs_off() {
        // PUSHB[1] 1 1 INSTCTRL: no instructions at this size.
        assert_eq!(advance_in(&[], &[0xB1, 1, 1, 0x8E], &[0xB1, ADVANCE, 64, SHPIX], 16), None);
        // MPPEM, PUSHB[0] 9, LT, IF ... EIF: only below 9 (Liberation Mono).
        let small = [0x4B, 0xB0, 9, 0x50, 0x58, 0xB1, 1, 1, 0x8E, 0x59];
        assert_eq!(advance_in(&[], &small, &[0xB1, ADVANCE, 64, SHPIX], 8), None);
        assert_eq!(advance_in(&[], &small, &[0xB1, ADVANCE, 64, SHPIX], 9), Some(6));
    }

    /// DejaVu Serif's long s at 21 pixels gives SHZ a zone 18: that
    /// instruction is left out and the program goes on.
    #[test]
    fn an_instruction_naming_what_is_not_there_is_left_out() {
        assert_eq!(advance(&[0xB0, 18, 0x37, 0xB1, ADVANCE, 64, SHPIX], 16), 9);
        // A point the glyph does not have.
        assert_eq!(advance(&[0xB1, 40, 64, SHPIX, 0xB1, ADVANCE, 64, SHPIX], 16), 9);
        // An opcode that is none stops the program.
        assert_eq!(advance(&[0xB1, ADVANCE, 64, SHPIX, 0x28, 0xB1, ADVANCE, 64, SHPIX], 16), 9);
        // A program that never ends is stopped.
        assert_eq!(advance(&[0xB8, 0xFF, 0xFD, 0x1C], 16), 8);
    }

    #[test]
    fn a_composite_takes_the_metrics_of_the_component_that_says_so() {
        // Glyph 0: the triangle, its program a pixel wider. Glyph 1: it
        // again, 300 units to the right, USE_MY_METRICS; glyph 2 without.
        let first = glyph(&TRIANGLE, &[0xB1, ADVANCE, 64, SHPIX]);
        let composite = |flags: u16| {
            let mut data = vec![0xFF, 0xFF, 0, 100, 0, 0, 0, 0, 0, 0];
            data.extend(flags.to_be_bytes());
            data.extend([0, 0, 1, 44, 0, 0]);
            data
        };
        let (second, third) = (composite(0x203), composite(0x003));
        let mut glyf = first.clone();
        glyf.extend(&second);
        glyf.extend(&third);
        let loca = [0, first.len() as u32, (first.len() + second.len()) as u32, glyf.len() as u32];
        let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[1024, 2048, 2048], bearings: &[100, 100, 100], cvt: &[], fpgm: &[], prep: &[], maxp: &[], typo: (1500, -500) };
        let size = Size::new(&source, 16, Mode::BlackAndWhite);
        assert_eq!([0, 1, 2].map(|g| size.advance(&source, g)), [Some(9), Some(9), Some(16)]);
        // A glyph the font does not have.
        assert_eq!(size.advance(&source, 3), None);
    }

    /// The triangle with this program at 16 pixels per em.
    fn outline_of(code: &[u8], ppem: i32, gray: bool) -> Outline {
        let glyf = glyph(&TRIANGLE, code);
        let loca = [0, glyf.len() as u32];
        let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[1024], bearings: &[100], cvt: &[0, 100], fpgm: &[], prep: &[], maxp: &[], typo: (1500, -500) };
        Size::new(&source, ppem, if gray { Mode::Gray } else { Mode::BlackAndWhite }).outline(&source, 0).unwrap()
    }

    #[test]
    fn the_outline_is_the_points_as_the_program_leaves_them() {
        // 100, 900, 500 and 1400 units at 16 pixels of 2048: 50, 450, 250
        // and 700 64ths.
        let plain = outline_of(&[], 16, false);
        assert_eq!((plain.points.clone(), plain.on.clone(), plain.ends.clone(), plain.advance, plain.dropout), (vec![(50, 0), (450, 0), (250, 700)], vec![true; 3], vec![2], 8, None));
        assert_eq!(plain.contours(), [vec![(50, 0, true), (450, 0, true), (250, 700, true)]]);
        // Point 2 a pixel up (the freedom vector along y).
        let moved = outline_of(&[0x00, 0xB1, 2, 64, SHPIX], 16, false);
        assert_eq!(moved.points, [(50, 0), (450, 0), (250, 764)]);
        // The points count from the origin, where the program left it:
        // the origin a pixel to the left puts them a pixel to the right.
        let shifted = outline_of(&[0xB9, 0, 3, 0xFF, 0xC0, SHPIX], 16, false);
        assert_eq!((shifted.points, shifted.advance), (vec![(114, 0), (514, 0), (314, 700)], 9));
    }

    #[test]
    fn scanctrl_and_scantype_say_how_dropouts_are_filled() {
        const SCANCTRL: u8 = 0x85;
        const SCANTYPE: u8 = 0x8D;
        // Nothing asked: no dropout control.
        assert_eq!(outline_of(&[0xB0, 5, SCANTYPE], 16, false).dropout, None);
        // At every size (255), rule 5.
        assert_eq!(outline_of(&[0xB0, 5, SCANTYPE, 0xB0, 255, SCANCTRL], 16, false).dropout, Some(5));
        // Up to 16 pixels per em (bit 8 with 16), the rule left at 0.
        let up_to_16 = [0xB8, 0x01, 16, SCANCTRL];
        assert_eq!(outline_of(&up_to_16, 16, false).dropout, Some(0));
        assert_eq!(outline_of(&up_to_16, 17, false).dropout, None);
        // Rules 2 and 3 are no dropout control.
        assert_eq!(outline_of(&[0xB0, 2, SCANTYPE, 0xB0, 255, SCANCTRL], 16, false).dropout, None);
        // Turned off again (0).
        assert_eq!(outline_of(&[0xB0, 255, SCANCTRL, 0xB0, 0, SCANCTRL], 16, false).dropout, None);
    }

    #[test]
    fn getinfo_says_whether_the_glyph_is_smoothed() {
        // GETINFO(32)'s answer is how far the advance point moves: bit
        // 12, 64 pixels, with standard smoothing; nothing without.
        let code = [0xB0, 32, 0x88, 0xB0, ADVANCE, 0x23, SHPIX];
        assert_eq!(outline_of(&code, 16, false).advance, 8);
        assert_eq!(outline_of(&code, 16, true).advance, 72);
        // The version is 35 either way.
        let version = [0xB0, 1, 0x88, 0xB0, ADVANCE, 0x23, SHPIX];
        assert_eq!(outline_of(&version, 64, true).advance, outline_of(&version, 64, false).advance);
    }

    /// Carlito's full stop is two components: a glyph of one point whose
    /// program changes a control value, and the dot that is fitted with
    /// it. The value lasts until the whole glyph is done, not longer.
    #[test]
    fn a_components_control_values_reach_the_next_component() {
        // Glyph 0 writes 64 to control value 0; glyph 1 moves its advance
        // by control value 0; glyph 2 is both, with glyph 1's metrics.
        let first = glyph(&TRIANGLE, &[0xB1, 0, 64, 0x44]);
        let second = glyph(&TRIANGLE, &[0xB1, ADVANCE, 0, 0x45, SHPIX]);
        let mut third = vec![0xFF, 0xFF, 0, 100, 0, 0, 0, 0, 0, 0];
        third.extend([0x00, 0x23, 0, 0, 0, 0, 0, 0]);
        third.extend([0x02, 0x03, 0, 1, 0, 0, 0, 0]);
        let mut glyf = first.clone();
        glyf.extend(&second);
        glyf.extend(&third);
        let loca = [0, first.len() as u32, (first.len() + second.len()) as u32, glyf.len() as u32];
        let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[1024, 1024, 1024], bearings: &[100, 100, 100], cvt: &[0, 0], fpgm: &[], prep: &[], maxp: &[], typo: (1500, -500) };
        let size = Size::new(&source, 16, Mode::BlackAndWhite);
        assert_eq!(size.advance(&source, 1), Some(8), "alone, the control value is the font's 0");
        assert_eq!(size.advance(&source, 2), Some(9), "after glyph 0's program it is a pixel");
        assert_eq!(size.advance(&source, 1), Some(8), "and the font's again for the next glyph");
    }

    #[test]
    fn fixed_point_rounds_halves_up_or_away_from_zero() {
        // Scaling: halves up, so that -1.5 is -1 (DejaVu Sans' 1 at 14
        // pixels: its flag 72 units under the top is -31.5 64ths there,
        // which rounds to the top's own pixel, not the one below).
        assert_eq!((mul_fix(3, 0x8000), mul_fix(-3, 0x8000), mul_fix(1, 0x7FFF), mul_fix(-72, 28672)), (2, -1, 0, -31));
        assert_eq!((mul_div(7, 1, 2), mul_div(-7, 1, 2), mul_div_floor(-7, 1, 2)), (4, -4, -3));
        assert_eq!(div_fix(1, 3), 0x5555);
        // A length by a 2.14 component: halves up (#966: -1 on a vector of
        // half a unit is 0, -3 is -1).
        assert_eq!((mul_fix14(1, 0x2000), mul_fix14(-1, 0x2000), mul_fix14(-3, 0x2000), mul_fix14(-5, 0x4000)), (1, 0, -1, -5));
        // A move's x: biased by half the divisor, then cut off, so that a
        // negative quotient comes out a 64th short of the nearest.
        assert_eq!((div_x(41 * 16384, 16384), div_x(-690_360, 16384), div_x(-682_167, -16384), div_x(5, 0)), (41, -41, 41, 0));
        assert_eq!(normalize(3, 4), Some((0x2666, 0x3333)));
        assert_eq!(normalize(0, -5), Some((0, -0x4000)));
        assert_eq!(normalize(0, 0), None);
        assert!((sqrt(25.0) - 5.0).abs() < 1e-12 && (sqrt(2.0) - 1.41421356237).abs() < 1e-9 && sqrt(0.0) == 0.0);
    }
}
