//! GDI32: device contexts, drawing objects and bitmaps.
//!
//! Every handle the guest sees is backed by host state here. Window DCs draw
//! into the backing surface of their top-level window (see `user.rs` for the
//! window geometry and visible regions); memory DCs draw into the bitmap they
//! have selected. DIB sections keep their pixels in guest memory and are
//! synchronised with the host surface around every operation that touches
//! them, so the guest can read and write the bits directly.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

pub mod cp;
pub mod duplicate;
pub mod ellipsis;
pub mod mapping;
pub mod mirror;
pub mod mixed;
pub mod more;
pub mod printer;
pub mod rtlrun;
pub mod scaled;
pub mod screen;
pub mod stretched;
mod colors;
mod compose;
pub mod dress;
pub mod drawn_parts;
mod dib;
mod dib_part;
pub mod reach;
mod dib_rows;
mod dib_view;
mod font;
mod enum_fonts;
mod shapes;
pub mod strikes;
pub mod fixed;
mod aspect;
mod text;
mod api;
mod objects;
mod dispatch;
mod blit;
mod blend;
pub(crate) use self::font::*;
pub use self::{colors::*, compose::*, dib::*, enum_fonts::*, shapes::*, text::*, api::*, objects::*, dispatch::*};
pub use self::reach::Reach;
use self::{blit::*, blend::*};
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod drawn_parts_tests;
#[cfg(test)]
mod whole_blit_tests;
#[cfg(test)]
mod dib_part_tests;
#[cfg(test)]
mod dib_random_tests;
#[cfg(test)]
mod dib_rows_tests;
#[cfg(test)]
mod colors_tests;
#[cfg(test)]
mod window_from_dc_tests;
#[cfg(test)]
mod text_tests;
#[cfg(test)]
mod ellipsis_tests;
#[cfg(test)]
mod out_precision_tests;
#[cfg(test)]
mod enum_fonts_tests;
#[cfg(test)]
mod raster_tests;
#[cfg(test)]
mod default_char_tests;
#[cfg(test)]
mod aspect_tests;
#[cfg(test)]
mod stretch_tests;
#[cfg(test)]
mod italic_tests;
#[cfg(test)]
mod overhang_tests;
#[cfg(test)]
mod mixed_scaled_tests;
#[cfg(test)]
mod truetype_scaled_tests;
#[cfg(test)]
mod mapping_tests;
#[cfg(test)]
mod compose_tests;
#[cfg(test)]
mod dib_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod printer_high_tests;
#[cfg(test)]
pub(crate) mod dib_view_tests;
#[cfg(test)]
mod dc_tests;
#[cfg(test)]
mod blit_tests;
#[cfg(test)]
mod region_tests;
#[cfg(test)]
mod alpha_tests;
#[cfg(test)]
mod bitfields_tests;
#[cfg(test)]
mod gradientfill_tests;

use crate::{
    kernel::pe::ImportName,
    win32::gfx::{
        self, colorref_to_rgb, rgb_to_colorref, BlitParams, Fill, FontFace, MonoColors,
        PatternPixel, Rect, Region, Rgb, Stroke, Surface, Target,
    },
    win32::gradient,
    win32::{gdipen, name_of, read_cstr_at, write_cstr_at, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, SharedState},
};

/// Handles of the stock objects returned by `GetStockObject(index)`.
pub const STOCK_BASE: u32 = 0x0001_0000;
/// `GetStockObject(DEFAULT_GUI_FONT)`: "MS Shell Dlg" 8.
pub const DEFAULT_GUI_FONT: u32 = STOCK_BASE + 17 * 4;
/// Brushes for system colours (`COLOR_* + 1` class backgrounds).
pub const SYSBRUSH_BASE: u32 = 0x0001_0100;
/// First dynamically allocated GDI handle.
const DYNAMIC_BASE: u32 = 0x0002_0000;
/// The 1x1 monochrome bitmap selected into new memory DCs.
pub const DEFAULT_BITMAP: u32 = STOCK_BASE + 0x80;

const WHITE_BRUSH: u32 = 0;
const BLACK_PEN: u32 = 7;
const NULL_PEN: u32 = STOCK_BASE + 8 * 4;
/// `GetStockObject(DC_BRUSH)` and `(DC_PEN)`: drawn in the DC's own
/// colours (SetDCBrushColor, SetDCPenColor, #303).
pub const DC_BRUSH: u32 = STOCK_BASE + 18 * 4;
pub const DC_PEN: u32 = STOCK_BASE + 19 * 4;
const SYSTEM_FONT: u32 = 13;
const DEFAULT_PALETTE: u32 = 15;

#[derive(Clone, Debug)]
pub struct Pen {
    /// The whole style: PS_* with, for an extended pen, its end cap,
    /// join and type (PS_GEOMETRIC).
    pub style: u32,
    pub width: i32,
    pub color: u32,
    /// What ExtCreatePen adds (an OBJ_EXTPEN; GetObject gives its
    /// EXTLOGPEN).
    pub ext: Option<Box<ExtPen>>,
}

impl Pen {
    /// A pen as CreatePen makes it.
    pub fn plain(style: u32, width: i32, color: u32) -> Pen {
        Pen { style, width, color, ext: None }
    }
}

/// An extended pen's brush and dashes (#304).
#[derive(Clone, Debug)]
pub struct ExtPen {
    /// elpBrushStyle: BS_SOLID, BS_HATCHED, BS_PATTERN or BS_DIBPATTERNPT.
    pub brush_style: u32,
    /// elpHatch, as the program gave it (a hatch style, a bitmap or a
    /// packed DIB).
    pub hatch: u32,
    /// The brush it paints with.
    pub brush: Brush,
    /// PS_USERSTYLE's dashes and gaps.
    pub entries: Vec<u32>,
}

#[derive(Clone, Debug)]
pub enum Brush {
    Null,
    Solid(u32),
    Hatch(u32, u32),
    Pattern(Surface),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFont {
    pub height: i32,
    pub width: i32,
    pub escapement: i32,
    pub weight: i32,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub charset: u8,
    pub pitch: u8,
    /// lfQuality: NONANTIALIASED_QUALITY (3) draws TrueType glyphs
    /// without smoothing.
    pub quality: u8,
    /// lfOrientation, lfOutPrecision and lfClipPrecision as the program
    /// gave them: GetObject gives every field back as it was (measured:
    /// scripts/windows-oracle/raster1290.c round out1415, #1415).
    /// OUT_TT_ONLY_PRECIS and OUT_PS_ONLY_PRECIS change the font the
    /// mapper gives (`tt_only`, `ps_only`).
    pub orientation: i32,
    pub out_precision: u8,
    pub clip_precision: u8,
    pub face: Vec<u8>,
}

/// lfOutPrecision OUT_TT_ONLY_PRECIS.
pub const OUT_TT_ONLY_PRECIS: u8 = 7;
/// lfOutPrecision OUT_PS_ONLY_PRECIS.
pub const OUT_PS_ONLY_PRECIS: u8 = 10;

/// Windows' raster fonts by name: the ones whose size at lfHeight 0 is
/// the one their cell of 16 selects (hfont1181.c: 16 high, Fixedsys 15).
/// Not the vector fonts (Modern, Roman, Script) nor MS Shell Dlg, which
/// are the 16 pixel em there as the TrueType fonts are.
pub const RASTER_FACES: [&str; 9] = ["System", "Fixedsys", "Terminal", "MS Sans Serif", "MS Serif", "Small Fonts", "Courier", "Helv", "Tms Rmn"];

/// The charsets Windows' mapper gives a raster font (`RASTER_FACES`) at
/// (measured: scripts/windows-oracle/raster1290.c round map1394, #1394):
/// ANSI_CHARSET and DEFAULT_CHARSET, MAC_CHARSET too for MS Sans Serif,
/// System and Small Fonts; Terminal DEFAULT_CHARSET and OEM_CHARSET
/// alone. None for a name that is not a raster font's.
fn raster_charsets(face: &[u8]) -> Option<&'static [u8]> {
    let name = crate::win32::unicode::ansi_to_string(face);
    let name = name.trim();
    let raster = RASTER_FACES.iter().find(|r| r.eq_ignore_ascii_case(name))?;
    Some(match *raster {
        "Terminal" => &[1, 255],
        "MS Sans Serif" | "System" | "Small Fonts" => &[0, 1, 77],
        _ => &[0, 1],
    })
}

/// The cell a raster font with no height asks for.
pub const DEFAULT_RASTER_CELL: i32 = 16;

impl LogFont {
    fn named(face: &[u8], height: i32, weight: i32) -> Self {
        Self {
            height,
            width: 0,
            escapement: 0,
            weight,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch: 0x22,
            quality: 0,
            orientation: 0,
            out_precision: 0,
            clip_precision: 0,
            face: face.to_vec(),
        }
    }

    /// A stock font: `named`, with the width, the output and clip
    /// precisions, the quality and the pitch and family GetObject gives
    /// for Windows' (measured: raster1290.c round out1415, #1415, #1425:
    /// OUT_STRING_PRECIS for OEM_FIXED_FONT, SYSTEM_FONT,
    /// DEVICE_DEFAULT_FONT and SYSTEM_FIXED_FONT, else OUT_DEFAULT_PRECIS;
    /// CLIP_STROKE_PRECIS and PROOF_QUALITY).
    fn stock(face: &[u8], height: i32, width: i32, weight: i32, out_precision: u8, pitch: u8) -> Self {
        Self { width, out_precision, clip_precision: 2, quality: 2, pitch, ..Self::named(face, height, weight) }
    }

    /// Cell height in pixels, following the Win32 sign convention: negative
    /// heights are character heights (excluding internal leading).
    ///
    /// No height (0) is what Windows gives it (measured:
    /// scripts/windows-oracle/hfont1181.c, #1181, #1227): a raster font
    /// (`RASTER_FACES`) is the size its cell of 16 selects, any other name,
    /// no name and a name no font has (Arial on Windows) the 16 pixel em
    /// lfHeight -16 selects (`ttfont::DEFAULT_EM`).
    pub fn cell_height(&self) -> i32 {
        match self.height {
            0 if self.raster() => DEFAULT_RASTER_CELL,
            0 => Self::em_cell(crate::win32::ttfont::DEFAULT_EM),
            h if h < 0 => Self::em_cell(-h),
            h => h,
        }
    }

    /// The LOGFONT as a DC realizes it. No height is 16 device pixels
    /// (the em of a TrueType or vector font, a raster font's cell), so
    /// where a logical unit is not a pixel high it is that many logical
    /// units, rounded to a whole height, which the font is then made at
    /// as if asked for (measured: scripts/windows-oracle/hfont1228.c,
    /// #1228: two device units a logical one are an em of 8, three of 5,
    /// MM_LOMETRIC's 0.378 of 42; by the length of a logical unit up the
    /// page on the device, so a world transform's scale counts, a turn
    /// does not, and x alone does not). Explicit heights are left alone.
    pub fn on_dc(mut self, attrs: &DcAttrs) -> LogFont {
        if self.height == 0 {
            let [_, _, xy, yy] = crate::win32::gdipath::linear(attrs);
            let up = f64::from(xy).hypot(f64::from(yy));
            if up.is_finite() && up > 0.0 && (up - 1.0).abs() > 1e-6 {
                let default = if self.raster() { DEFAULT_RASTER_CELL } else { crate::win32::ttfont::DEFAULT_EM };
                let units = (f64::from(default) / up).round().clamp(1.0, f64::from(i32::MAX / 2)) as i32;
                self.height = if self.raster() { units } else { -units };
            }
        }
        self
    }

    /// The cell of an em `em` pixels high in OTW's bitmap faces.
    fn em_cell(em: i32) -> i32 {
        (em as f32 * 1.2).round() as i32
    }

    /// Whether Windows' mapper gives this LOGFONT one of its raster fonts:
    /// a raster font's name (`raster_name`) at a charset the font has
    /// (`raster_charsets`). At any other charset Windows maps the name as
    /// one no font has (`ttfont::mapped_family`: Arial at GREEK_CHARSET,
    /// RUSSIAN_CHARSET, EASTEUROPE_CHARSET, its tmCharSet the asked one,
    /// TMPF_TRUETYPE; MS PGothic at SHIFTJIS_CHARSET), a TrueType font
    /// (measured: scripts/windows-oracle/raster1290.c round map1394,
    /// #1394, the same on Server 2025 and 2022 and whatever the height,
    /// weight, italic, quality and output precision). Under
    /// OUT_TT_ONLY_PRECIS (`tt_only`) never: the name is a name no font
    /// has at every charset (round out1415, #1415).
    pub fn raster(&self) -> bool {
        !self.tt_only() && self.raster_charset()
    }

    /// The charset Windows' TEXTMETRIC gives the raster font this LOGFONT
    /// is (`raster`): the font's own whatever charset was asked, 0 but
    /// Terminal's OEM_CHARSET-like 255 (measured: raster1290.c round
    /// out1415, #1428). None where it is no raster font.
    pub fn own_charset(&self) -> Option<u8> {
        if !self.raster() {
            return None;
        }
        let name = crate::win32::unicode::ansi_to_string(&self.face);
        Some(if name.trim().eq_ignore_ascii_case("Terminal") { 255 } else { 0 })
    }

    /// Whether the charset is one Windows gives the raster font named at.
    fn raster_charset(&self) -> bool {
        raster_charsets(&self.face).is_some_and(|sets| sets.contains(&self.charset))
    }

    /// lfOutPrecision OUT_TT_ONLY_PRECIS: Windows gives no raster or
    /// vector font for it, their names are names no font has (Arial at
    /// ANSI, DEFAULT and EASTEUROPE_CHARSET, Tms Rmn too where it is
    /// itself without it), a TrueType name its own font (measured:
    /// scripts/windows-oracle/raster1290.c round out1415, #1415, every
    /// other value 0 to 9 the same as OUT_DEFAULT_PRECIS).
    pub fn tt_only(&self) -> bool {
        self.out_precision == OUT_TT_ONLY_PRECIS
    }

    /// lfOutPrecision OUT_PS_ONLY_PRECIS: on the screen (no PostScript
    /// font) Windows gives the System font itself (SYSTEM_FONT's: its
    /// cell of 16, bold, ANSI_CHARSET) whatever the name, height, weight
    /// and charset (measured: round out1415, #1415).
    pub fn ps_only(&self) -> bool {
        self.out_precision == OUT_PS_ONLY_PRECIS
    }

    /// The font the mapper realizes for this LOGFONT where it is not the
    /// LOGFONT itself: under OUT_PS_ONLY_PRECIS the System font
    /// (`ps_only`).
    pub fn realized(self) -> LogFont {
        if self.ps_only() {
            LogFont::stock(b"System", 16, 7, 700, 1, 0x22)
        } else {
            self
        }
    }

    /// The font Windows' mapper gives a raster font's name at a charset it
    /// does not give the raster font at (`raster`): the one it maps a
    /// name no font has to (`ttfont::mapped_family`), but Times New Roman
    /// for Tms Rmn where that is Arial (measured: scripts/windows-oracle/
    /// raster1290.c round map1394, #1394: Tms Rmn at MAC_CHARSET, the
    /// European charsets and OEM_CHARSET; MS Serif is Arial there). Not at
    /// the charsets it is itself at (ANSI, DEFAULT_CHARSET): there
    /// OUT_TT_ONLY_PRECIS makes it Arial (round out1415, #1415).
    pub fn raster_elsewhere(&self) -> &'static str {
        let family = crate::win32::ttfont::mapped_family(self.pitch, self.charset);
        let tms_rmn = crate::win32::unicode::ansi_to_string(&self.face).trim().eq_ignore_ascii_case("Tms Rmn");
        if tms_rmn && family == "Arial" && !self.raster_charset() {
            "Times New Roman"
        } else {
            family
        }
    }

    /// Whether the font's name is one of Windows' raster fonts, whatever
    /// its charset.
    pub fn raster_name(&self) -> bool {
        raster_charsets(&self.face).is_some()
    }

    /// The bitmap face GDI draws this font with: the System font's own
    /// face for "System" (it has one size, 16 pixels at 96 dpi, which
    /// Windows' font mapper picks for any height up to it), else the face
    /// nearest its cell height (at least `smallest_cell`) and weight; a
    /// raster font the mapper stretches is its strike stretched
    /// (`stretched`, #1269), one asked italic that sheared (#1476).
    pub fn face(&self) -> &'static FontFace {
        let upright = self.upright_face();
        if !(self.italic && self.raster()) {
            return upright;
        }
        gfx::italic_face(upright, gfx::italic_top(upright))
    }

    /// `face` drawn upright.
    fn upright_face(&self) -> &'static FontFace {
        if let Some(fixed) = self.fixed_face() {
            return fixed;
        }
        if let Some(stretched) = self.stretched() {
            return stretched;
        }
        // (The System font is its one strike at any height the mapper
        // gives a raster font: hfont1255.c, #1269; a stock one, which it
        // does not stretch, up to 16.)
        if self.face.eq_ignore_ascii_case(b"System") && (self.cell_height() <= 16 || self.stretch().is_some()) {
            return gfx::system_face();
        }
        self.own_default(gfx::pick_face(self.drawn_cell(), self.weight >= 600))
    }

    /// `face` with this raster family's own default character where it
    /// has one at the face's cell (MS Serif, Small Fonts:
    /// `gfx::default_glyph::family_face`, #1514), where the face is the
    /// strike Windows' mapper gives (MS Serif at 19 is its own strike of
    /// 19, OTW's face of 20 keeps its default character).
    fn own_default(&self, face: &'static FontFace) -> &'static FontFace {
        if !self.stretch().is_some_and(|s| s.strike.cell == face.height) {
            return face;
        }
        gfx::default_glyph::family_face(face, &crate::win32::unicode::ansi_to_string(&self.face))
    }

    /// The cell height the bitmap face is picked by: `cell_height`, but
    /// at least 13 for MS Sans Serif and Courier, their smallest size,
    /// which any lfHeight from -12 to 13 picks (measured:
    /// scripts/windows-oracle/hfont1255.c, #1255; ANSI_VAR_FONT and
    /// ANSI_FIXED_FONT, 12 high, and a font made of their LOGFONT are the
    /// cell of 13: raster1290.c round stock1425, #1425).
    pub fn drawn_cell(&self) -> i32 {
        let name = crate::win32::unicode::ansi_to_string(&self.face);
        let smallest = self.raster() && ["MS Sans Serif", "Courier"].iter().any(|n| n.eq_ignore_ascii_case(name.trim()));
        if smallest { self.cell_height().max(13) } else { self.cell_height() }
    }

    /// The strike and stretch Windows' mapper gives this raster font for
    /// its height and width (`strikes::pick`, Terminal's
    /// `fixed::pick_terminal`, #1455); None for no raster font, one whose
    /// strikes are not in the table, or one of
    /// PROOF_QUALITY, which Windows never stretches (the stock fonts:
    /// ANSI_VAR_FONT, MS Sans Serif 12 by 9, is the cell of 13 and 5 wide,
    /// raster1290.c round stock1425, #1425, where at DEFAULT_QUALITY 12 by
    /// 9 is the cell of 16, hfont1255.c round wid1269).
    pub fn stretch(&self) -> Option<strikes::Stretch> {
        if !self.raster() || self.quality == 2 {
            return None;
        }
        let name = crate::win32::unicode::ansi_to_string(&self.face);
        if fixed::is_terminal(&name) {
            return Some(fixed::pick_terminal(self.height, self.width, self.weight >= 600, true));
        }
        strikes::strikes(&name).map(|strikes| strikes::pick(strikes, self.height, self.width))
    }

    /// The strike and stretch of a fixed-pitch raster font (Terminal,
    /// Fixedsys, Courier: `fixed`), `stretch`'s, but under PROOF_QUALITY
    /// the strike unstretched (the stock fonts: OEM_FIXED_FONT, Terminal
    /// 12 by 8, is its 12 by 8, ANSI_FIXED_FONT, Courier 12 by 9, its cell
    /// of 13: raster1290.c round stock1425, #1425). None for another font.
    pub fn fixed_stretch(&self) -> Option<strikes::Stretch> {
        let name = crate::win32::unicode::ansi_to_string(&self.face);
        if !self.raster() || !fixed::is_fixed(&name) {
            return None;
        }
        if self.quality != 2 {
            return self.stretch();
        }
        if fixed::is_terminal(&name) {
            return Some(fixed::pick_terminal(self.height, self.width, self.weight >= 600, false));
        }
        strikes::strikes(&name).map(|strikes| strikes::pick_unstretched(strikes, self.height, self.width))
    }

    /// The face of a fixed-pitch raster font (`fixed_stretch`): its
    /// strike's (`gfx::fixed_face`), emboldened where asked bold (as
    /// Windows: an average and greatest width a pixel more, an overhang of
    /// 1, but Terminal's 8 by 6, bold of its own), stretched as the mapper
    /// stretches it (`gfx::stretched_face`).
    fn fixed_face(&self) -> Option<&'static FontFace> {
        let stretch = self.fixed_stretch()?;
        let strike = fixed::face_of(&crate::win32::unicode::ansi_to_string(&self.face), stretch.strike)?;
        let bold = self.weight >= 600;
        if (stretch.along, stretch.up) == (1, 1) {
            return Some(gfx::fixed_face::fixed_face(strike, bold));
        }
        let emboldened = (bold && !strike.heavy).then(|| gfx::fixed_face::fixed_face(strike, true));
        Some(gfx::stretched_face(gfx::fixed_face::fixed_face(strike, false), stretch.along, stretch.up, emboldened))
    }

    /// The face of a raster font the mapper stretches: OTW's face of the
    /// strike's cell stretched as Windows stretches the strike, pixel for
    /// pixel (`gfx::stretched_face`; MS Sans Serif at 32 is the cell of
    /// 16 twice up and along, at no height and a width of 14 twice
    /// along). None where it is not stretched, or OTW has no face of the
    /// strike's cell (its are 11, 13, 16, 20, 24, 32, 40 and 52 high and
    /// the System font's 16, not Windows' strikes, #1455): there the face
    /// nearest the cell height, as for the others.
    fn stretched(&self) -> Option<&'static FontFace> {
        let stretch = self.stretch().filter(|s| (s.along, s.up) != (1, 1))?;
        let cell = stretch.strike.cell;
        let system = self.face.eq_ignore_ascii_case(b"System");
        let face = if system { gfx::system_face() } else { self.own_default(gfx::pick_face(cell, false)) };
        let bold = if self.weight >= 600 && !system {
            Some(self.own_default(gfx::pick_face(cell, true))).filter(|bold| bold.height == cell)
        } else {
            None
        };
        if face.height != cell || (self.weight >= 600 && !system && bold.is_none()) {
            return None;
        }
        Some(gfx::stretched_face(face, stretch.along, stretch.up, bold))
    }

    /// The raster font a DC with these attributes draws this LOGFONT (as
    /// selected, before `on_dc`) in. Windows realizes a raster font on
    /// the device: the LOGFONT's height in device pixels (by the length
    /// of a logical unit up the page, rounded, at least 1; no height
    /// stays the device's default) and its width in device pixels (along
    /// the page) select the font MM_TEXT selects for them, which is drawn
    /// at its device size, and its metrics, extents and widths are that
    /// font's scaled back to logical units, halves up (measured:
    /// scripts/windows-oracle/hfont1255.c, #1255: 1477 lines of seven
    /// raster fonts in eleven modes, the ink of each drawn string as
    /// MM_TEXT's at the device height). Where a logical unit is a pixel
    /// both ways it is the LOGFONT itself.
    pub fn on_device(self, attrs: &DcAttrs) -> DeviceFont {
        let [xx, yx, xy, yy] = crate::win32::gdipath::linear(attrs);
        let usable = |v: f64| if v.is_finite() && v > 0.0 && (v - 1.0).abs() > 1e-6 { v } else { 1.0 };
        let across = usable(f64::from(xx).hypot(f64::from(yx)));
        let up = usable(f64::from(xy).hypot(f64::from(yy)));
        let mut font = self;
        let device = |v: i32, scale: f64| {
            if v == 0 || scale == 1.0 {
                return v;
            }
            let pixels = f64::from(half_up(f64::from(v.unsigned_abs()) * scale)).clamp(1.0, f64::from(i32::MAX / 2)) as i32;
            pixels * v.signum()
        };
        font.height = device(font.height, up);
        font.width = device(font.width, across);
        let face = font.face();
        DeviceFont { font, face, across, up }
    }
}

/// `v` rounded to a whole number, halves up, a millionth of it either
/// way taken as exact. For logical sizes taken to the device (a font's
/// height there); device measures come back by `mapping::Back`, which
/// does Windows' single precision arithmetic (#1441).
pub fn half_up(v: f64) -> i32 {
    (v + 0.5 + v.abs() * 1e-6).floor() as i32
}

/// A raster font as a DC realizes it (`LogFont::on_device`): the LOGFONT
/// in device pixels, the bitmap face that selects, and how many device
/// pixels a logical unit is along the page and up it.
#[derive(Clone)]
pub struct DeviceFont {
    pub font: LogFont,
    pub face: &'static FontFace,
    pub across: f64,
    pub up: f64,
}

impl DeviceFont {
    /// How device measures come back to logical units here.
    fn to_logical(&self) -> mapping::Back {
        mapping::Back::new(self.across as f32, self.up as f32)
    }

    /// An extent or width of device pixels along the page in logical
    /// units (`mapping::Back::x`).
    pub fn logical_x(&self, pixels: i32) -> i32 {
        if self.face.system && self.font.height == 0 {
            // (The stock System font's widths, realized with no height
            // (`GdiState::dc_raster`), go back as TEXTMETRIC's: its
            // GetCharWidthFloat of 'X', 9 pixels, at 2/3 along the page
            // and 1/3 up it is 13.499999 units, at 2/3 by 2/3 13.5, where
            // MS Sans Serif's 7 is 10.5 in both (ext1454.c round 1487,
            // #1488); CreateFont's System of 16 there is 14 (ext1405.c
            // round scale1436).)
            return self.metric_x(pixels);
        }
        if self.across == 1.0 {
            return pixels;
        }
        self.to_logical().x(f64::from(pixels))
    }

    /// An extent of device pixels up the page in logical units
    /// (GetTextExtentPoint32's height: `mapping::Back::y`).
    pub fn logical_y(&self, pixels: i32) -> i32 {
        if self.up == 1.0 {
            return pixels;
        }
        self.to_logical().y(f64::from(pixels))
    }

    /// A TEXTMETRIC measure of device pixels along the page in logical
    /// units (`mapping::Back::metric_x`).
    pub fn metric_x(&self, pixels: i32) -> i32 {
        if self.across == 1.0 && self.up == 1.0 {
            return pixels;
        }
        self.to_logical().metric_x(f64::from(pixels))
    }

    /// A TEXTMETRIC measure of device pixels up the page in logical units
    /// (`mapping::Back::metric_y`).
    pub fn metric_y(&self, pixels: i32) -> i32 {
        if self.across == 1.0 && self.up == 1.0 {
            return pixels;
        }
        self.to_logical().metric_y(f64::from(pixels))
    }

    /// The extent's height in logical units: the cell's, as an extent.
    pub fn extent_height(&self) -> i32 {
        self.logical_y(self.face.height)
    }

    /// A device place in logical units over the single precision
    /// reciprocal of the single precision scale, halves up.
    fn place_back(pixels: i64, scale: f64) -> i32 {
        let inverse = f64::from(1.0f32 / scale as f32);
        (pixels as f64 * inverse + 0.5).floor().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    }

    /// The width of `text` in logical units: the device face's, scaled
    /// back as a whole (GetTextExtentPoint32).
    pub fn text_width(&self, text: &[u8]) -> i32 {
        self.logical_x(self.face.text_width(text))
    }

    /// A character's advance in logical units (GetCharWidth).
    pub fn advance(&self, byte: u8) -> i32 {
        self.logical_x(self.face.advance(byte))
    }

    /// The default glyph's advance in logical units (`FontFace::default_glyph`).
    pub fn default_advance(&self) -> i32 {
        self.logical_x(self.face.default_glyph().advance)
    }

    /// The cell's height and ascent in logical units, as TEXTMETRIC's.
    pub fn cell(&self) -> (i32, i32) {
        (self.metric_y(self.face.height), self.metric_y(self.face.ascent))
    }

    /// tmOverhang in device pixels: a raster font's emboldening and shear
    /// (`FontFace::overhang`), 0 for any other face.
    pub fn overhang_pixels(&self) -> i32 {
        if self.font.raster() { self.face.overhang() } else { 0 }
    }

    /// The italic shear's part of `overhang_pixels` (`FontFace::shear_overhang`).
    pub fn shear_pixels(&self) -> i32 {
        if self.font.raster() { self.face.shear_overhang() } else { 0 }
    }

    /// tmOverhang in logical units (#1476).
    pub fn overhang(&self) -> i32 {
        self.logical_x(self.overhang_pixels())
    }

    /// Device advances as logical ones whose sums are the device sums
    /// scaled back, halves up: each place along the line the device
    /// place scaled back (a line's width the device width scaled back as
    /// a whole, as `text_width`). Scaled back over the single precision
    /// reciprocal of the single precision scale (`place_back`): where a
    /// unit is 4/7 of a pixel that is 1.7499999, so a place of 10 pixels
    /// is 17, not 18, while at 2/3 it is 1.5 and 21 pixels are 32
    /// (usp1289.c round 1437, #1437: ScriptStringAnalyse's widths of MS
    /// Sans Serif at 7/4, 7/2, 13/8, 13/4, 15/8, 15/4 and 15/2 go down at
    /// a half, at 9/2, 11/2, 11/4, 9/8, 3/2 and 5/4 up).
    pub fn logical_advances(&self, pixels: &[i32]) -> Vec<i32> {
        if self.across == 1.0 {
            return pixels.to_vec();
        }
        let (mut place, mut before) = (0i64, 0);
        pixels
            .iter()
            .map(|&p| {
                place += i64::from(p);
                let at = Self::place_back(place, self.across);
                let step = at - before;
                before = at;
                step
            })
            .collect()
    }

    /// Logical advances as the places they reach snapped to the device's
    /// pixels: each sum along the line taken to the device and back,
    /// halves up both ways, the advances the steps between. Where a
    /// pixel is finer than a unit nothing moves; where a unit is finer
    /// (window 3, viewport 2) a run of 5s is 5 6 4, as ScriptPlace gives
    /// a raster font's glyphs (usp1289.c 1366b, #1366).
    pub fn snapped_advances(&self, advances: &[i32]) -> Vec<i32> {
        if self.across == 1.0 {
            return advances.to_vec();
        }
        let (mut sum, mut before) = (0i64, 0);
        advances
            .iter()
            .map(|&a| {
                sum += i64::from(a);
                let at = half_up(f64::from(half_up(sum as f64 * self.across)) / self.across);
                let step = at - before;
                before = at;
                step
            })
            .collect()
    }

    /// Logical advances (ExtTextOut's lpDx) as device ones: each
    /// character's logical place along the page in device pixels.
    pub fn device_advances(&self, advances: &[i32]) -> Vec<i32> {
        if self.across == 1.0 {
            return advances.to_vec();
        }
        let mut place = 0i64;
        let mut before = 0;
        advances
            .iter()
            .map(|&a| {
                place += i64::from(a);
                let at = half_up(place as f64 * self.across);
                let step = at - before;
                before = at;
                step
            })
            .collect()
    }

    /// SetTextCharacterExtra's `extra` (logical) after each of `count`
    /// characters, in device pixels: the extra builds up in logical
    /// units and each running sum is scaled to the device in sixteenths
    /// of a pixel (nearest) and rounded to the pixel, halves up, as
    /// lpDx's places are (`dx_places`), so the error does not build up.
    /// Measured (cell1360.c, #1499): MS Sans Serif's "Hello" with an
    /// extra of 3 on MM_LOMETRIC (1.134 pixels a character) puts the 'o'
    /// 5 pixels right (4.54) and ends its cell 6 right (5.67), not 4 and
    /// 5; at a world scale of 1.5 the 'o' 18 and the cell 23 (22.5); at
    /// 2, 6 a character. Where a unit is a pixel along the run, `extra`
    /// each.
    pub fn extra_steps(&self, extra: i32, count: usize) -> Vec<i32> {
        if self.across == 1.0 || extra == 0 {
            return vec![extra; count];
        }
        let at = |k: usize| {
            let sixteenths = (k as f64 * f64::from(extra) * self.across * 16.0 + 0.5).floor() as i64;
            (sixteenths + 8).div_euclid(16) as i32
        };
        (0..count).map(|k| at(k + 1) - at(k)).collect()
    }

    /// SetTextCharacterExtra's `extra` (logical) after one character on
    /// the device, in sixteenths of a pixel (the nearest): what a run's
    /// extent, its OPAQUE cell and TA_UPDATECP's move add up
    /// (`text::run_sixteenths`, #1512). On MM_LOMETRIC (0.378 pixels a
    /// unit) an extra of 1 is 6 (0.375), of 3 18, of -2 -12.
    pub fn extra_sixteenths(&self, extra: i32) -> i64 {
        (f64::from(extra) * self.across * 16.0).round() as i64
    }

    /// Sixteenths of a device pixel along the page in logical units: a
    /// run's extent with SetTextCharacterExtra's extra (#1512), the
    /// device width scaled back as a whole (`logical_x`).
    pub fn logical_x_sixteenths(&self, sixteenths: i64) -> i32 {
        if sixteenths % 16 == 0 {
            return self.logical_x((sixteenths / 16) as i32);
        }
        if self.across == 1.0 {
            return half_up(sixteenths as f64 / 16.0);
        }
        self.to_logical().x(sixteenths as f64 / 16.0)
    }
}

#[derive(Clone, Debug)]
pub struct Bitmap {
    pub surface: Surface,
    /// Guest address of DIB section bits, with the DIB layout.
    pub dib: Option<DibSection>,
}

#[derive(Clone, Debug)]
pub struct DibSection {
    pub bits: u32,
    pub bpp: u16,
    pub width: i32,
    /// Signed DIB height: positive is bottom-up.
    pub height: i32,
    pub colors: Vec<Rgb>,
    pub masks: Option<(u32, u32, u32)>,
}

/// Where a DIB section made on a file mapping (CreateDIBSection's
/// hSection) has its bits: a view of the mapping from `offset` rounded
/// down to the allocation granularity, the bits `offset % 64 KiB` into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DibView {
    /// The program's mapping handle (GetObject's dshSection); it stays
    /// the program's.
    pub section: u32,
    /// dwOffset (dsOffset).
    pub offset: u32,
    /// The view's base, for UnmapViewOfFile.
    pub view: u32,
    /// DeleteObject was called: the view goes once no DC holds it.
    pub deleted: bool,
}

#[derive(Clone, Debug)]
pub enum GdiObject {
    Pen(Pen),
    Brush(Brush),
    Font(LogFont),
    Bitmap(Bitmap),
    Region(Region),
    Palette(Vec<Rgb>),
    /// A Windows metafile: its bytes from the METAHEADER on (see `wmf`).
    MetaFile(Vec<u8>),
    /// An enhanced metafile: its EMF file (see `emfdc`).
    EnhMetaFile(Vec<u8>),
}

/// Where a DC's drawing lands.
#[derive(Clone, Debug)]
pub enum DcTarget {
    /// A window DC. `client` DCs start at the client origin; `paint` is the
    /// BeginPaint clip in top-level surface coordinates.
    Window {
        hwnd: u32,
        client: bool,
        paint: Option<Region>,
    },
    /// A memory DC drawing into its selected bitmap.
    Memory,
    /// The whole screen (GetDC(NULL)). Drawing is discarded.
    Screen,
    /// An information context or printer DC with no surface.
    Info,
}

#[derive(Clone, Debug)]
pub struct DcAttrs {
    pub pen: u32,
    pub brush: u32,
    pub font: u32,
    pub bitmap: u32,
    pub palette: u32,
    pub region: u32,
    pub text_color: u32,
    pub bk_color: u32,
    pub bk_mode: u32,
    pub rop2: u32,
    pub poly_fill: u32,
    pub stretch_mode: u32,
    pub text_align: u32,
    pub map_mode: u32,
    pub window_org: (i32, i32),
    pub window_ext: (i32, i32),
    pub viewport_org: (i32, i32),
    pub viewport_ext: (i32, i32),
    pub pos: (i32, i32),
    pub brush_org: (i32, i32),
    /// Clip region in device coordinates relative to the DC origin.
    pub clip: Option<Region>,
    pub char_extra: i32,
    pub arc_direction: u32,
    /// GM_ADVANCED (SetGraphicsMode), rather than GM_COMPATIBLE.
    pub advanced: bool,
    /// The world transform was at some time set to something else than
    /// the identity. Windows then keeps the right and bottom edges of
    /// a path's shapes and of a drawn ellipse on this DC, back in
    /// GM_COMPATIBLE too (#1102, measured: caps1102 "mode1102").
    pub world_was_set: bool,
    /// An enhanced metafile is being played: GM_ADVANCED for its
    /// transform, its rectangles still as GM_COMPATIBLE draws them, a
    /// pixel short at the right and bottom (#1036).
    pub compat_shapes: bool,
    /// The world transform (XFORM: eM11, eM12, eM21, eM22, eDx, eDy),
    /// logical to page space; SetWorldTransform, in GM_ADVANCED.
    pub world: [f32; 6],
    /// SetDCBrushColor, SetDCPenColor: what DC_BRUSH and DC_PEN draw in.
    pub dc_brush_color: u32,
    pub dc_pen_color: u32,
    /// SetMiterLimit.
    pub miter_limit: f32,
    /// SetLayout: LAYOUT_RTL mirrors the DC (`mirror`), and
    /// LAYOUT_BITMAPORIENTATIONPRESERVED keeps BitBlt from reflecting.
    pub layout: u32,
    /// The width a mirrored DC is mirrored in: its window's client area
    /// (or whole window), its bitmap's or the screen's (`mirror::width`).
    pub layout_width: i32,
    /// For one text call `rtlrun::rewrite` hands on in visual order: the
    /// code units (glyphs, once `ttfont::run_contours` has them) where its
    /// logically first and last characters are drawn (`mirror::
    /// logical_ends`, #1407).
    pub logical_ends: Option<(usize, usize)>,
    /// The meta region, bounds rectangle and colour space (`more`).
    pub more: more::DcMore,
}

impl Default for DcAttrs {
    fn default() -> Self {
        Self {
            pen: STOCK_BASE + BLACK_PEN * 4,
            brush: STOCK_BASE + WHITE_BRUSH * 4,
            font: STOCK_BASE + SYSTEM_FONT * 4,
            bitmap: DEFAULT_BITMAP,
            palette: STOCK_BASE + DEFAULT_PALETTE * 4,
            region: 0,
            text_color: 0x000000,
            bk_color: 0xFFFFFF,
            bk_mode: 2,
            rop2: gfx::R2_COPYPEN,
            poly_fill: 1,
            stretch_mode: 1,
            text_align: 0,
            map_mode: 1,
            window_org: (0, 0),
            window_ext: (1, 1),
            viewport_org: (0, 0),
            viewport_ext: (1, 1),
            pos: (0, 0),
            brush_org: (0, 0),
            clip: None,
            char_extra: 0,
            arc_direction: 1,
            advanced: false,
            world_was_set: false,
            compat_shapes: false,
            world: IDENTITY,
            dc_brush_color: 0xFFFFFF,
            dc_pen_color: 0,
            miter_limit: 10.0,
            layout: 0,
            layout_width: 0,
            logical_ends: None,
            more: more::DcMore::default(),
        }
    }
}

/// `v * num / den` to the nearest whole number, a half up (floor of
/// the value plus a half): how Windows maps a logical point to a device
/// one, so a point 20 of a 24-unit window on a 1-pixel viewport is at
/// pixel 1, not 0 (measured with scripts/windows-oracle/clip658.c, #658).
pub fn scale_round(v: i32, num: i32, den: i32) -> i32 {
    let (mut n, mut d) = (i64::from(v) * i64::from(num), i64::from(den));
    if d < 0 {
        (n, d) = (-n, -d);
    }
    (2 * n + d).div_euclid(2 * d) as i32
}

/// The identity world transform.
pub const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

impl DcAttrs {
    /// Logical to device-relative coordinates: a mirrored DC's
    /// (SetLayout(LAYOUT_RTL)) x is `width - 1 - x` of the mapping's.
    pub fn lp_to_dp(&self, x: i32, y: i32) -> (i32, i32) {
        let (x, y) = self.lp_to_dp_ltr(x, y);
        (self.mirror_x(x), y)
    }

    /// [`lp_to_dp`](Self::lp_to_dp) without the DC's mirroring.
    pub fn lp_to_dp_ltr(&self, x: i32, y: i32) -> (i32, i32) {
        let (x, y) = if self.world == IDENTITY {
            (x, y)
        } else {
            let w = &self.world;
            let (fx, fy) = (x as f32, y as f32);
            ((fx * w[0] + fy * w[2] + w[4]).round() as i32, (fx * w[1] + fy * w[3] + w[5]).round() as i32)
        };
        if self.map_mode == 1 {
            return (
                x - self.window_org.0 + self.viewport_org.0,
                y - self.window_org.1 + self.viewport_org.1,
            );
        }
        let wx = if self.window_ext.0 == 0 {
            1
        } else {
            self.window_ext.0
        };
        let wy = if self.window_ext.1 == 0 {
            1
        } else {
            self.window_ext.1
        };
        let dx = scale_round(x - self.window_org.0, self.viewport_ext.0, wx);
        let dy = scale_round(y - self.window_org.1, self.viewport_ext.1, wy);
        (dx + self.viewport_org.0, dy + self.viewport_org.1)
    }

    pub fn dp_to_lp(&self, x: i32, y: i32) -> (i32, i32) {
        let (x, y) = self.dp_to_page(self.mirror_x(x), y);
        if self.world == IDENTITY {
            return (x, y);
        }
        // The world transform's inverse.
        let w = &self.world;
        let det = w[0] * w[3] - w[1] * w[2];
        if det.abs() < 1e-12 {
            return (x, y);
        }
        let (px, py) = (x as f32 - w[4], y as f32 - w[5]);
        (((px * w[3] - py * w[2]) / det).round() as i32, ((py * w[0] - px * w[1]) / det).round() as i32)
    }

    /// Device-relative to page coordinates (the mapping mode's inverse).
    fn dp_to_page(&self, x: i32, y: i32) -> (i32, i32) {
        if self.map_mode == 1 {
            return (
                x - self.viewport_org.0 + self.window_org.0,
                y - self.viewport_org.1 + self.window_org.1,
            );
        }
        let vx = if self.viewport_ext.0 == 0 {
            1
        } else {
            self.viewport_ext.0
        };
        let vy = if self.viewport_ext.1 == 0 {
            1
        } else {
            self.viewport_ext.1
        };
        let lx = ((x - self.viewport_org.0) as i64 * self.window_ext.0 as i64 / vx as i64) as i32;
        let ly = ((y - self.viewport_org.1) as i64 * self.window_ext.1 as i64 / vy as i64) as i32;
        (lx + self.window_org.0, ly + self.window_org.1)
    }

    /// Scale a logical width to device units (absolute).
    /// A pen `width` wide in device pixels across and down (the world
    /// transform's and the mapping's scale), each rounded half up and at
    /// least 1: Windows' wide pen at 1.5 times is 2 wide, at 2.5 times 3,
    /// at 1.25 or 0.75 times 1 (#1032, #1036). It is the width in
    /// sixteenths ([`Self::pen_sixteenths`]) that is rounded: a pen
    /// 23.5 sixteenths wide (1.47 pixels) is 24 and so 2 pixels (#1104,
    /// measured: caps1104-pen, the polygon changes at 376/256).
    pub fn pen_size(&self, width: i32) -> (i32, i32) {
        let (dx, dy) = self.pen_sixteenths(width);
        (((dx + 8) >> 4).max(1), ((dy + 8) >> 4).max(1))
    }

    /// A pen `width` wide's device width as it decides whether the pen is
    /// drawn a pixel wide or widened (`PenDraw::width`): under a world
    /// transform the longer of its logical axes on the device counts,
    /// without one (GM_COMPATIBLE, or GM_ADVANCED's identity, whatever
    /// the mapping) x alone (measured, caps1032 `inside1372`, #1385: a pen
    /// of 1 scaled by 1 across and 2 down is 1 across and 2 down, 140
    /// pixels round Rectangle(6,7,26,22), where a mapping of 0.5 across
    /// and 1.5 down leaves a pen of 2 a pixel wide).
    pub fn pen_width(&self, width: i32) -> i32 {
        let (dx, dy) = self.pen_size(width);
        if self.world_scales() { dx.max(dy) } else { dx }
    }

    /// Whether GM_ADVANCED's world transform is other than the identity
    /// in its linear part.
    pub fn world_scales(&self) -> bool {
        self.advanced && self.world[..4] != [1.0, 0.0, 0.0, 1.0]
    }

    /// The half axes U and V, in sixteenths, of a pen `width` wide under a
    /// world transform that neither keeps the axes nor only turns an even
    /// scale (a shear, or a scale uneven in x and y turned): the pen's
    /// logical circle through the DC's transform, U where its x axis goes
    /// and V where its up goes (`gdipen::fixed::ellipse_nib`, #1385). None
    /// under any other transform.
    pub fn pen_skew(&self, width: i32) -> Option<((f64, f64), (f64, f64))> {
        let w = &self.world;
        if !self.advanced || (w[1] == 0.0 && w[2] == 0.0) || self.pen_turn() != (1.0, 0.0) {
            return None;
        }
        let r = 8.0 * f64::from(width);
        let x = crate::win32::gdipath::vector_to_device(self, 1.0, 0.0);
        let y = crate::win32::gdipath::vector_to_device(self, 0.0, 1.0);
        Some(((r * x.0, r * x.1), (-r * y.0, -r * y.1)))
    }

    /// Half a pen's device width and height in sixteenths of a pixel, at
    /// least half a pixel: a pen of 16 under a world scale of 41/128 has
    /// 41 (#1081). Half the width in whole sixteenths
    /// ([`Self::pen_sixteenths`]), a half up: a pen 24.8 sixteenths
    /// wide is 25 and its radius 13, not the 12 of 12.4 (#1104,
    /// measured: caps1104-pen, radii of 51.75 to 60 sixteenths).
    pub fn pen_radius(&self, width: i32) -> (i32, i32) {
        let (dx, dy) = self.pen_sixteenths(width);
        (((dx + 1) >> 1).max(8), ((dy + 1) >> 1).max(8))
    }

    /// A pen's device width and height in sixteenths of a pixel, rounded
    /// half up.
    fn pen_sixteenths(&self, width: i32) -> (i32, i32) {
        let (sx, sy) = self.pen_scale();
        let d = |s: f64| ((width as f64 * s * 16.0 + 0.5).floor() as i32).clamp(0, i32::MAX - 16);
        (d(sx), d(sy))
    }

    /// How much the world transform and the mapping stretch a pen across
    /// and down.
    pub fn pen_scale(&self) -> (f64, f64) {
        let w = &self.world;
        let (mut sx, mut sy) = ((w[0] as f64).hypot(w[1] as f64), (w[2] as f64).hypot(w[3] as f64));
        if self.map_mode != 1 && self.window_ext.0 != 0 && self.window_ext.1 != 0 {
            sx *= (self.viewport_ext.0 as f64 / self.window_ext.0 as f64).abs();
            sy *= (self.viewport_ext.1 as f64 / self.window_ext.1 as f64).abs();
        }
        (sx, sy)
    }

    /// The world transform's turn as its cosine and sine when it only
    /// turns and scales the same both ways, (1, 0) otherwise.
    pub fn pen_turn(&self) -> (f64, f64) {
        let w = self.world.map(f64::from);
        let h = w[0].hypot(w[1]);
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * h;
        if w[1] == 0.0 || h == 0.0 || !near(w[0], w[3]) || !near(w[1], -w[2]) {
            return (1.0, 0.0);
        }
        (w[0] / h, w[1] / h)
    }

    /// The world transform as points go through it: its floats, the move
    /// in MM_TEXT to the nearest sixteenth of a pixel, as Windows keeps it
    /// (measured, caps1233 `miter1233`: under a turn about 32,32, whose
    /// move is 20.287 by -11.713 pixels, every path point is where a move
    /// of 325 by -187 sixteenths puts it, not the exact one).
    pub fn world_fixed(&self) -> [f64; 6] {
        let mut w = self.world.map(f64::from);
        if self.map_mode == 1 {
            for v in &mut w[4..] {
                *v = (*v * 16.0 + 0.5).floor() / 16.0;
            }
        }
        w
    }

    /// Logical to device-relative coordinates without rounding: the
    /// world transform, then the mapping.
    pub fn lp_to_dp_exact(&self, x: i32, y: i32) -> (f64, f64) {
        // The transform's floats, multiplied out in double precision
        // (measured, caps1081-world: a pen's outline under 48/31 by 24/23
        // is where the double products put it, not the float ones).
        let w = self.world_fixed();
        let (fx, fy) = (x as f64, y as f64);
        let (x, y) = (fx * w[0] + fy * w[2] + w[4], fx * w[1] + fy * w[3] + w[5]);
        if self.map_mode == 1 {
            return (x - self.window_org.0 as f64 + self.viewport_org.0 as f64, y - self.window_org.1 as f64 + self.viewport_org.1 as f64);
        }
        let wx = if self.window_ext.0 == 0 { 1 } else { self.window_ext.0 } as f64;
        let wy = if self.window_ext.1 == 0 { 1 } else { self.window_ext.1 } as f64;
        (
            (x - self.window_org.0 as f64) * self.viewport_ext.0 as f64 / wx + self.viewport_org.0 as f64,
            (y - self.window_org.1 as f64) * self.viewport_ext.1 as f64 / wy + self.viewport_org.1 as f64,
        )
    }

    pub fn scale_x(&self, length: i32) -> i32 {
        if self.map_mode == 1 || self.window_ext.0 == 0 {
            return length;
        }
        ((length as i64 * self.viewport_ext.0.abs() as i64) / self.window_ext.0.abs().max(1) as i64)
            as i32
    }

    /// Fix up extents for MM_ISOTROPIC so both axes use the same scale.
    fn fix_isotropic(&mut self) {
        if self.map_mode != 7 {
            return;
        }
        let (wx, wy) = (
            self.window_ext.0.abs().max(1) as i64,
            self.window_ext.1.abs().max(1) as i64,
        );
        let (vx, vy) = (
            self.viewport_ext.0.abs() as i64,
            self.viewport_ext.1.abs() as i64,
        );
        // The smaller scale, kept exactly (window 3 by 3 to viewport 4
        // by 2 is 2 by 2, not 1 by 2: ext1454.c round 1441, #1441).
        let (sx, sy) = (vx * wy, vy * wx);
        if sx < sy {
            let value = (wy * vx / wx) as i32;
            self.viewport_ext.1 = if self.viewport_ext.1 < 0 {
                -value
            } else {
                value
            };
        } else if sy < sx {
            let value = (wx * vy / wy) as i32;
            self.viewport_ext.0 = if self.viewport_ext.0 < 0 {
                -value
            } else {
                value
            };
        }
    }
}

#[derive(Clone, Debug)]
pub struct Dc {
    pub attrs: DcAttrs,
    pub saved: Vec<DcAttrs>,
    pub target: DcTarget,
    /// Made by CreateIC: an information context.
    pub ic: bool,
    /// Made for one monitor's device name (`\\.\DISPLAY1`), not `"DISPLAY"`.
    pub monitor: bool,
}

/// Host state behind every GDI handle.
#[derive(Debug)]
pub struct GdiState {
    pub objects: HashMap<u32, GdiObject>,
    pub dcs: HashMap<u32, Dc>,
    next: u32,
    /// Backing surfaces of top-level windows, keyed by HWND.
    pub surfaces: HashMap<u32, Surface>,
    /// Where in them the last pictures were drawn (#2525).
    pub drawn_parts: drawn_parts::DrawnParts,
    /// The screen DC's surface (GetDC(NULL), CreateDC("DISPLAY")): the
    /// screen as shown where a call last read from that DC or drew on it
    /// ([`read_screen`], #919, #956).
    pub screen: Surface,
    /// What the program drew on the screen DC, over the screen as shown
    /// (#955): the desktop puts it over what it shows, the headless
    /// runner over its screenshots.
    pub ink: screen::ScreenInk,
    /// How the host gives the screen as shown (every program's windows
    /// and the desktop, without the pointer), for reading from the screen
    /// DC: it makes the surface the screen's size and fills the rows
    /// asked for (GetPixel reads one). None (the headless runner): the
    /// program's own windows on the desktop's colour, as the runner's
    /// screenshots are.
    pub shown: Option<fn(&mut Surface, core::ops::Range<i32>)>,
    /// Big OpenGL frames over top-level windows' surfaces, by HWND
    /// (`present_layer`): what the desktop shows above the surface.
    pub layers: HashMap<u32, GlLayer>,
    /// The DIB sections whose bits are in a view of a file mapping, by
    /// HBITMAP: the view goes once the section is deleted and no DC
    /// holds it (#1367).
    pub dib_views: HashMap<u32, DibView>,
    /// Metafile DCs' recordings, by HDC (`emfdc`).
    pub emf: HashMap<u32, crate::win32::emfdc::Recorder>,
    /// Metafiles being played, by the guest address of their handle
    /// table (`emfdc`).
    pub emf_play: HashMap<u64, crate::win32::emfdc::Playback>,
    /// The printer's DCs and the page each was made for (#644).
    pub printers: HashMap<u32, printer::Page>,
    /// Windows metafile DCs' recordings, by HDC (`wmf`).
    pub wmf: HashMap<u32, crate::win32::wmf::Recorder>,
    /// Deleted DIB sections still selected into a DC, (handle, bits):
    /// their bits go back to the heap once no DC holds the handle
    /// ([`GdiState::free_orphan_bits`], #1365).
    pub orphan_bits: Vec<(u32, u32)>,
    /// lfItalic, lfUnderline and lfStrikeOut as the program gave them,
    /// by HFONT, for the fonts CreateFont* made: GetObject gives the
    /// bytes back as they were (#1424). The `LogFont` keeps only whether
    /// each is set; no entry (stock fonts, OTW's own): that.
    pub font_styles: HashMap<u32, [u8; 3]>,
    /// Colour spaces, the gamma ramp and adapter handles (`more`).
    pub more: more::GdiMore,
}

impl Default for GdiState {
    fn default() -> Self {
        let mut objects = HashMap::new();
        let stock: [(u32, GdiObject); 19] = [
            (0, GdiObject::Brush(Brush::Solid(0xFFFFFF))),
            (1, GdiObject::Brush(Brush::Solid(0xC0C0C0))),
            (2, GdiObject::Brush(Brush::Solid(0x808080))),
            (3, GdiObject::Brush(Brush::Solid(0x404040))),
            (4, GdiObject::Brush(Brush::Solid(0x000000))),
            (5, GdiObject::Brush(Brush::Null)),
            (6, GdiObject::Pen(Pen::plain(0, 0, 0xFFFFFF))),
            (7, GdiObject::Pen(Pen::plain(0, 0, 0x000000))),
            (8, GdiObject::Pen(Pen::plain(5, 1, 0))),
            // The stock fonts' LOGFONTs as GetObject gives them on Windows
            // (measured: scripts/windows-oracle/raster1290.c rounds out1415
            // and stock1425, #1415, #1425). OEM_FIXED_FONT: Terminal at
            // OEM_CHARSET (hfont1181.c). ANSI_FIXED_FONT and ANSI_VAR_FONT
            // say 12 high and realize as the 13 pixel cell
            // (`LogFont::smallest_cell`).
            (10, GdiObject::Font(LogFont { charset: 255, ..LogFont::stock(b"Terminal", 12, 8, 400, 1, 0x31) })),
            (11, GdiObject::Font(LogFont::stock(b"Courier", 12, 9, 400, 0, 0x01))),
            (12, GdiObject::Font(LogFont::stock(b"MS Sans Serif", 12, 9, 400, 0, 0x02))),
            (13, GdiObject::Font(LogFont::stock(b"System", 16, 7, 700, 1, 0x22))),
            (14, GdiObject::Font(LogFont::stock(b"System", 16, 7, 700, 1, 0x22))),
            (15, GdiObject::Palette(default_palette())),
            (16, GdiObject::Font(LogFont::stock(b"Fixedsys", 15, 8, 400, 1, 0x31))),
            // DEFAULT_GUI_FONT: "MS Shell Dlg" 8, every byte field 0, as on
            // Windows XP and later (FontSubstitutes makes it Microsoft Sans
            // Serif, TrueType: Liberation Sans with its advances and
            // cells here, `ttfont::measured`, #1261).
            (17, GdiObject::Font(LogFont { pitch: 0, ..LogFont::named(b"MS Shell Dlg", -11, 400) })),
            // DC_BRUSH and DC_PEN: drawn in the DC's colours.
            (18, GdiObject::Brush(Brush::Solid(0xFFFFFF))),
            (19, GdiObject::Pen(Pen::plain(0, 0, 0))),
        ];
        for (index, object) in stock {
            objects.insert(STOCK_BASE + index * 4, object);
        }
        for index in 0..31 {
            objects.insert(
                SYSBRUSH_BASE + index * 4,
                GdiObject::Brush(Brush::Solid(rgb_to_colorref(sys_color(index)))),
            );
        }
        let mut default_bitmap = Surface::new(1, 1, 1);
        default_bitmap.put(0, 0, 0);
        objects.insert(
            DEFAULT_BITMAP,
            GdiObject::Bitmap(Bitmap {
                surface: default_bitmap,
                dib: None,
            }),
        );
        Self {
            objects,
            dcs: HashMap::new(),
            next: DYNAMIC_BASE,
            surfaces: HashMap::new(),
            drawn_parts: drawn_parts::DrawnParts::default(),
            screen: Surface::new(1, 1, 24),
            ink: screen::ScreenInk::default(),
            shown: None,
            layers: HashMap::new(),
            dib_views: HashMap::new(),
            emf: HashMap::new(),
            emf_play: HashMap::new(),
            printers: HashMap::new(),
            wmf: HashMap::new(),
            orphan_bits: Vec::new(),
            font_styles: HashMap::new(),
            more: more::GdiMore::default(),
        }
    }
}

/// The System font's cell and average width above 96 DPI (#1773): the
/// "large" set of Windows' system fonts, made for 120 DPI (8514sys.fon,
/// 8514fix.fon, 8514oem.fon; measured: scripts/windows-oracle/dpi23.c
/// round fonts1773, run 51446012072: System 20 high, its letters' average
/// 10, so dialog base units of 10 x 20; Fixedsys and Terminal 20 by 10).
/// At 96 DPI the "small" set: System 16 by 7 (base units 8 x 16),
/// Fixedsys 15 by 8, Terminal 12 by 8.
pub const LARGE_SYSTEM_FONT: (i32, i32) = (20, 9);
/// The large set's System font's dialog base units (`LARGE_SYSTEM_FONT`).
pub const LARGE_BASE_UNITS: (i32, i32) = (10, 20);

/// The stock font `index` (OEM_FIXED_FONT 10, SYSTEM_FONT 13,
/// DEVICE_DEFAULT_FONT 14, SYSTEM_FIXED_FONT 16, DEFAULT_GUI_FONT 17) as a
/// program at `dpi` is told it (#1773): DEFAULT_GUI_FONT's "MS Shell Dlg"
/// 8 points at the DPI (-11 at 96, -13 at 120, -16 at 144), as Microsoft
/// documents it ("DEFAULT_GUI_FONT, which gets bigger as the DPI grows");
/// the system fonts from the large set above 96 DPI (`LARGE_SYSTEM_FONT`).
/// None: a stock font that stays as at 96 (ANSI_FIXED_FONT and
/// ANSI_VAR_FONT, whose larger raster fonts were not measured).
pub fn stock_font(index: u32, dpi: u32) -> Option<LogFont> {
    let large = dpi > crate::win32::dpi::BASE_DPI;
    let font = match index {
        10 if large => LogFont { charset: 255, ..LogFont::stock(b"Terminal", 20, 10, 400, 1, 0x31) },
        10 => LogFont { charset: 255, ..LogFont::stock(b"Terminal", 12, 8, 400, 1, 0x31) },
        13 | 14 if large => LogFont::stock(b"System", LARGE_SYSTEM_FONT.0, LARGE_SYSTEM_FONT.1, 700, 1, 0x22),
        13 | 14 => LogFont::stock(b"System", 16, 7, 700, 1, 0x22),
        16 if large => LogFont::stock(b"Fixedsys", 20, 10, 400, 1, 0x31),
        16 => LogFont::stock(b"Fixedsys", 15, 8, 400, 1, 0x31),
        17 => LogFont { pitch: 0, ..LogFont::named(b"MS Shell Dlg", -((8 * dpi as i32 + 36) / 72), 400) },
        _ => return None,
    };
    Some(font)
}

impl GdiState {
    /// The stock fonts as a process at `dpi` is told them (`stock_font`):
    /// its DPI when it becomes DPI aware, 96 while it is not.
    pub fn set_stock_dpi(&mut self, dpi: u32) {
        for index in [10, 13, 14, 16, 17] {
            if let Some(font) = stock_font(index, dpi) {
                self.objects.insert(STOCK_BASE + index * 4, GdiObject::Font(font));
            }
        }
    }

    fn alloc(&mut self) -> u32 {
        self.next = self.next.wrapping_add(4);
        if self.next < DYNAMIC_BASE {
            self.next = DYNAMIC_BASE;
        }
        self.next
    }

    /// Give back to `heap` the bits of the deleted DIB sections no DC has
    /// selected any more: a section deleted while selected lives on until
    /// it is deselected or its DC deleted (#1365).
    pub fn free_orphan_bits(&mut self, heap: &crate::win32::GuestHeap) {
        let dcs = &self.dcs;
        self.orphan_bits.retain(|&(handle, bits)| {
            if dcs.values().any(|dc| dc.attrs.bitmap == handle) {
                return true;
            }
            heap.free(bits);
            false
        });
    }

    pub fn insert(&mut self, object: GdiObject) -> u32 {
        let handle = self.alloc();
        self.objects.insert(handle, object);
        handle
    }

    pub fn new_dc(&mut self, target: DcTarget) -> u32 {
        let handle = self.alloc();
        let mut attrs = DcAttrs::default();
        if matches!(target, DcTarget::Window { .. }) {
            attrs.bitmap = 0;
        }
        self.dcs.insert(
            handle,
            Dc {
                attrs,
                saved: Vec::new(),
                target,
                ic: false,
                monitor: false,
            },
        );
        handle
    }

    pub fn is_stock(handle: u32) -> bool {
        (STOCK_BASE..DYNAMIC_BASE).contains(&handle)
    }

    /// The font a DC with `handle` selected measures and draws in: the
    /// LOGFONT as the mapper realizes it (`LogFont::realized`; GetObject
    /// reads the object itself).
    pub fn font(&self, handle: u32) -> LogFont {
        match self.objects.get(&handle) {
            Some(GdiObject::Font(font)) => font.clone().realized(),
            _ => LogFont::named(b"MS Sans Serif", -11, 400),
        }
    }

    /// The font selected into a DC with these attributes, as the DC
    /// realizes it (`LogFont::on_dc`): what its text is measured and
    /// drawn in.
    pub fn dc_font(&self, attrs: &DcAttrs) -> LogFont {
        self.font(attrs.font).on_dc(attrs)
    }

    /// The bitmap face a DC with these attributes draws its font in, on
    /// the device (`LogFont::on_device`).
    ///
    /// The stock System fonts (SYSTEM_FONT, DEVICE_DEFAULT_FONT) are
    /// realized with no height and width, though GetObject says 16 by 7:
    /// on Windows they are 16 device pixels high at every scale, 5 where
    /// a logical unit is 3 pixels up, never stretched as CreateFont's 16
    /// is (measured: scripts/windows-oracle/ext1405.c round scale1436,
    /// #1436; in MM_TEXT both are the cell of 16).
    pub fn dc_raster(&self, attrs: &DcAttrs) -> DeviceFont {
        let mut font = self.font(attrs.font);
        if Self::is_stock(attrs.font) && font.face.eq_ignore_ascii_case(b"System") {
            (font.height, font.width) = (0, 0);
        }
        font.on_device(attrs)
    }

    fn palette_of(&self, dc: &DcAttrs) -> Vec<Rgb> {
        match self.objects.get(&dc.palette) {
            Some(GdiObject::Palette(entries)) => entries.clone(),
            _ => default_palette(),
        }
    }

    /// Resolve a COLORREF, including PALETTEINDEX and PALETTERGB forms.
    pub fn color(&self, dc: &DcAttrs, color: u32) -> Rgb {
        match color >> 24 {
            1 => {
                let palette = self.palette_of(dc);
                palette.get((color & 0xFFFF) as usize).copied().unwrap_or(0)
            }
            _ => colorref_to_rgb(color & 0xFF_FFFF),
        }
    }

    pub fn bitmap_surface(&self, handle: u32) -> Option<&Surface> {
        match self.objects.get(&handle) {
            Some(GdiObject::Bitmap(bitmap)) => Some(&bitmap.surface),
            _ => None,
        }
    }

    /// Bits per pixel of the surface a DC draws on.
    pub fn dc_bpp(&self, hdc: u32) -> u16 {
        match self.dcs.get(&hdc) {
            Some(Dc {
                target: DcTarget::Memory,
                attrs,
                ..
            }) => self
                .bitmap_surface(attrs.bitmap)
                .map(|surface| surface.bits_per_pixel)
                .unwrap_or(1),
            _ => crate::win32::adapter::BITS as u16,
        }
    }

    /// The DC's pen: what it draws with, its device width, and its colour
    /// (DC_PEN's is the DC's).
    fn pen_of(&self, dc: &DcAttrs) -> (Pen, i32, u32) {
        let pen = match self.objects.get(&dc.pen) {
            Some(GdiObject::Pen(pen)) => pen.clone(),
            _ => Pen::plain(0, 1, 0),
        };
        let color = if dc.pen == DC_PEN { dc.dc_pen_color } else { pen.color };
        // An extended cosmetic pen is always one pixel wide.
        let cosmetic_ext = cosmetic_ext(&pen);
        // A pen of width 0 is a pixel wide whatever the scale (#1036).
        let width = if cosmetic_ext || pen.width <= 0 { 1 } else { dc.pen_width(pen.width) };
        (pen, width, color)
    }

    fn stroke(&self, dc: &DcAttrs) -> Stroke {
        let (pen, width, color) = self.pen_of(dc);
        Stroke {
            color: self.color(dc, color),
            width,
            style: pen.style & 0xF,
            mode: dc.rop2,
        }
    }

    /// The DC's pen as it is drawn (#304), with the DC's brush origin
    /// at `origin` on the surface.
    pub fn pen_draw(&self, dc: &DcAttrs, origin: (i32, i32)) -> gdipen::PenDraw {
        let (pen, width, color) = self.pen_of(dc);
        let ext = pen.ext.as_deref();
        let style = pen.style;
        let geometric = ext.is_some() && style & gdipen::PS_TYPE_MASK == gdipen::PS_GEOMETRIC;
        let fill = match ext.map(|e| &e.brush) {
            Some(brush @ (Brush::Hatch(..) | Brush::Pattern(_))) => self.brush_fill(dc, brush),
            _ => Fill::Solid(self.color(dc, color)),
        };
        let dashes = gdipen::PenDraw::dash_pattern(style, width, ext.is_some(), ext.map_or(&[][..], |e| &e.entries));
        let region = geometric || width > 1;
        let gap = (ext.is_none() && !region && !dashes.is_empty() && dc.bk_mode == 2).then(|| self.color(dc, dc.bk_color));
        gdipen::PenDraw {
            null: style & gdipen::PS_STYLE_MASK == gdipen::PS_NULL,
            width,
            style: style & gdipen::PS_STYLE_MASK,
            endcap: style & gdipen::PS_ENDCAP_MASK,
            join: style & gdipen::PS_JOIN_MASK,
            region,
            fill,
            mode: dc.rop2,
            gap,
            dashes,
            dash_units: if geometric { gdipen::PenDraw::dash_units(style, pen.width, ext.map_or(&[][..], |e| &e.entries)) } else { Vec::new() },
            origin: (dc.brush_org.0 + origin.0, dc.brush_org.1 + origin.1),
            mono: self.mono_colors(dc),
            miter: dc.miter_limit,
            nib: if cosmetic_ext(&pen) || pen.width <= 0 { (1, 1) } else { dc.pen_size(pen.width) },
            radius: if cosmetic_ext(&pen) || pen.width <= 0 { (8, 8) } else { dc.pen_radius(pen.width) },
            unit: dc.pen_scale(),
            turn: dc.pen_turn(),
            skew: if cosmetic_ext(&pen) || pen.width <= 0 { None } else { dc.pen_skew(pen.width) },
        }
    }

    pub fn fill_of(&self, dc: &DcAttrs, brush: u32) -> Fill {
        // DC_BRUSH: the DC's colour.
        if brush == DC_BRUSH {
            return Fill::Solid(self.color(dc, dc.dc_brush_color));
        }
        match self.objects.get(&brush) {
            Some(GdiObject::Brush(brush)) => self.brush_fill(dc, brush),
            _ => Fill::Null,
        }
    }

    fn brush_fill(&self, dc: &DcAttrs, brush: &Brush) -> Fill {
        match brush {
            Brush::Null => Fill::Null,
            Brush::Solid(color) => Fill::Solid(self.color(dc, *color)),
            Brush::Hatch(style, color) => Fill::hatch(
                *style,
                self.color(dc, *color),
                Some(self.color(dc, dc.bk_color)),
            ),
            Brush::Pattern(surface) => {
                let mono = surface.is_mono();
                Fill::Pattern {
                    width: surface.width,
                    height: surface.height,
                    pixels: surface
                        .pixels
                        .iter()
                        .map(|pixel| {
                            if mono {
                                PatternPixel::Mono(*pixel & 0xFF_FFFF == 0xFF_FFFF)
                            } else {
                                PatternPixel::Color(*pixel)
                            }
                        })
                        .collect(),
                }
            }
        }
    }

    fn mono_colors(&self, dc: &DcAttrs) -> MonoColors {
        MonoColors {
            foreground: self.color(dc, dc.text_color),
            background: self.color(dc, dc.bk_color),
        }
    }
}

/// Which surface an operation draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceKey {
    Window(u32),
    Bitmap(u32),
    Screen,
}

/// Everything needed to execute one drawing call on a DC.
pub struct DrawCtx {
    pub attrs: DcAttrs,
    /// Device origin of the DC within its surface.
    pub origin: (i32, i32),
    pub stroke: Stroke,
    /// The pen as lines are drawn with it (#304).
    pub pen: gdipen::PenDraw,
    pub fill: Fill,
    pub mono: MonoColors,
    /// The bitmap face text is drawn in, on the device (`raster.face`).
    pub face: &'static FontFace,
    pub font: LogFont,
    /// The DC's font as a raster font on the device (`LogFont::on_device`).
    pub raster: DeviceFont,
}

impl DrawCtx {
    /// Logical point to surface coordinates.
    pub fn pt(&self, x: i32, y: i32) -> (i32, i32) {
        let (dx, dy) = self.attrs.lp_to_dp(x, y);
        (dx + self.origin.0, dy + self.origin.1)
    }

    /// A logical rectangle on the surface (a mirrored DC's mirrored).
    pub fn rect(&self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        self.attrs.rect_to_dp(left, top, right, bottom).offset(self.origin.0, self.origin.1)
    }

    /// A logical rectangle on the surface as FillRect fills it: each
    /// corner where the transform puts it in sixteenths of a pixel,
    /// rounded to the nearest pixel, halves up (31 x 23 onto 48 x 24:
    /// 11 is 11.48, 11.5 in sixteenths, so 12; #1036), and ExtTextOut
    /// its ETO_OPAQUE and ETO_CLIPPED rectangle (-4.5 is -4, #1389).
    pub fn rect_rounded(&self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        if self.attrs.mirrored() || (!self.attrs.advanced && self.attrs.map_mode == 1) {
            return self.rect(left, top, right, bottom);
        }
        let px = |v: f64| ((v * 16.0).round() as i32 + 8).div_euclid(16);
        let (l, t) = self.attrs.lp_to_dp_exact(left, top);
        let (r, b) = self.attrs.lp_to_dp_exact(right, bottom);
        Rect::new(px(l), px(t), px(r), px(b)).normalized().offset(self.origin.0, self.origin.1)
    }

    pub fn brush_origin(&self) -> (i32, i32) {
        (
            self.attrs.brush_org.0 + self.origin.0,
            self.attrs.brush_org.1 + self.origin.1,
        )
    }

    pub fn text_color(&self) -> Rgb {
        self.mono.foreground
    }

    pub fn bk_color(&self) -> Rgb {
        self.mono.background
    }
}

struct Resolved {
    key: SurfaceKey,
    origin: (i32, i32),
    clip: Region,
    ctx: DrawCtx,
    dib: Option<u32>,
}

/// The window a window DC draws into.
pub fn window_of_dc(shared: &SharedState, hdc: u32) -> Option<u32> {
    match &shared.gdi.dcs.get(&hdc)?.target {
        DcTarget::Window { hwnd, .. } => Some(*hwnd),
        _ => None,
    }
}

/// The screen DCs GetDC(NULL) and GetWindowDC(NULL) gave and ReleaseDC
/// has not taken back: the desktop's, where CreateDC's of the display is
/// no window's.
#[derive(Default)]
pub struct DesktopDcs(pub std::collections::BTreeSet<u32>);

/// WindowFromDC (`wfdc1851.c`, Server 2025 and 2022, 32- and 64-bit): the
/// window a DC from GetDC, GetWindowDC, GetDCEx or BeginPaint draws on,
/// the desktop for GetDC(NULL)'s; 0 for a memory DC, CreateDC's of the
/// display, a DC released, ended or of a window destroyed, and a handle
/// that is no DC. The last error is left as it was.
pub fn window_from_dc(shared: &SharedState, hdc: u32) -> u32 {
    match shared.gdi.dcs.get(&hdc).map(|dc| &dc.target) {
        Some(DcTarget::Window { hwnd, .. }) if shared.gui.window(*hwnd).is_some() => *hwnd,
        Some(DcTarget::Screen) if shared.ext.get::<DesktopDcs>().0.contains(&hdc) => crate::win32::user::DESKTOP_HWND,
        _ => 0,
    }
}

/// Whether `EnumDisplayMonitors` on non-null `hdc` enumerates the display's
/// monitors (`monitordc2697.c`, `enummon2815.c`, #2815): a whole-screen DC
/// (`GetDC(NULL)`, `CreateDC("DISPLAY", ...)`), or a live window's DC; false
/// for a monitor's own DC (`\\.\DISPLAY1`), any `CreateIC` DC, a memory,
/// printer or metafile DC, or a handle that is no DC.
pub fn lists_monitors(shared: &SharedState, hdc: u32) -> bool {
    let Some(dc) = shared.gdi.dcs.get(&hdc) else {
        return false;
    };
    if dc.ic || dc.monitor {
        return false;
    }
    match &dc.target {
        DcTarget::Screen => true,
        DcTarget::Window { hwnd, .. } => shared.gui.window(*hwnd).is_some(),
        DcTarget::Memory | DcTarget::Info => false,
    }
}

/// A DC's system region (GetRandomRgn's SYSRGN): where it may draw on
/// its surface, in screen coordinates for a window's DC. None for a DC
/// without a surface.
pub fn system_region(shared: &SharedState, hdc: u32) -> Option<Region> {
    let dc = shared.gdi.dcs.get(&hdc)?;
    match &dc.target {
        DcTarget::Window { hwnd, client, paint } => {
            let (top, _, _, mut clip) = crate::win32::user::dc_geometry(&shared.gui, *hwnd, *client)?;
            if let Some(paint) = paint {
                clip = clip.intersect(paint);
            }
            let (x, y) = shared.gui.window(top).map(|w| (w.x, w.y)).unwrap_or((0, 0));
            clip.offset(x, y);
            Some(clip)
        }
        DcTarget::Memory => Some(Region::from_rect(shared.gdi.bitmap_surface(dc.attrs.bitmap)?.bounds())),
        DcTarget::Screen => Some(Region::from_rect(Rect::new(0, 0, shared.gui.screen.0, shared.gui.screen.1))),
        DcTarget::Info => None,
    }
}

fn resolve(shared: &SharedState, hdc: u32) -> Option<Resolved> {
    let gdi = &shared.gdi;
    let dc = gdi.dcs.get(&hdc)?;
    let (key, origin, base) = match &dc.target {
        DcTarget::Window {
            hwnd,
            client,
            paint,
        } => {
            let (top, ox, oy, mut clip) =
                crate::win32::user::dc_geometry(&shared.gui, *hwnd, *client)?;
            if let Some(paint) = paint {
                clip = clip.intersect(paint);
            }
            (SurfaceKey::Window(top), (ox, oy), clip)
        }
        DcTarget::Memory => {
            let surface = gdi.bitmap_surface(dc.attrs.bitmap)?;
            (
                SurfaceKey::Bitmap(dc.attrs.bitmap),
                (0, 0),
                Region::from_rect(surface.bounds()),
            )
        }
        DcTarget::Screen => (
            SurfaceKey::Screen,
            (0, 0),
            // (The screen's: its surface is 1 x 1 until first read.)
            Region::from_rect(gdi.screen.bounds().intersect(&Rect::new(0, 0, shared.gui.screen.0, shared.gui.screen.1))),
        ),
        DcTarget::Info => return None,
    };
    let mut clip = base;
    if let Some(dc_clip) = &dc.attrs.clip {
        let mut dc_clip = dc_clip.clone();
        dc_clip.offset(origin.0, origin.1);
        clip = clip.intersect(&dc_clip);
    }
    let dib = match key {
        SurfaceKey::Bitmap(handle) => match gdi.objects.get(&handle) {
            Some(GdiObject::Bitmap(Bitmap { dib: Some(_), .. })) => Some(handle),
            _ => None,
        },
        _ => None,
    };
    let font = gdi.dc_font(&dc.attrs);
    let raster = gdi.dc_raster(&dc.attrs);
    let mut attrs = dc.attrs.clone();
    if attrs.mirrored() {
        attrs.layout_width = mirror::width(shared, dc);
    }
    let ctx = DrawCtx {
        stroke: gdi.stroke(&dc.attrs),
        pen: gdi.pen_draw(&dc.attrs, origin),
        fill: gdi.fill_of(&dc.attrs, dc.attrs.brush),
        mono: gdi.mono_colors(&dc.attrs),
        face: raster.face,
        font,
        raster,
        attrs,
        origin,
    };
    Some(Resolved {
        key,
        origin,
        clip,
        ctx,
        dib,
    })
}

/// [`resolve`] to draw on the DC: not on a frame the DWM draws, which
/// shows nothing of it (`user::dwm_drawn`, #2602).
fn resolve_to_draw(shared: &SharedState, hdc: u32) -> Option<Resolved> {
    let mut resolved = resolve(shared, hdc)?;
    if let DcTarget::Window { hwnd, client: false, .. } = shared.gdi.dcs.get(&hdc)?.target {
        if let Some(inside) = shared.gui.window(hwnd).and_then(crate::win32::user::dwm_drawn::drawable) {
            resolved.clip = resolved.clip.intersect_rect(&inside);
        }
    }
    Some(resolved)
}

fn take_surface(shared: &mut SharedState, key: SurfaceKey) -> Option<Surface> {
    match key {
        SurfaceKey::Window(hwnd) => shared.gdi.surfaces.remove(&hwnd),
        SurfaceKey::Bitmap(handle) => match shared.gdi.objects.get_mut(&handle) {
            Some(GdiObject::Bitmap(bitmap)) => Some(std::mem::replace(
                &mut bitmap.surface,
                Surface::new(0, 0, 24),
            )),
            _ => None,
        },
        SurfaceKey::Screen => Some(std::mem::replace(
            &mut shared.gdi.screen,
            Surface::new(0, 0, 24),
        )),
    }
}

/// Put back a surface `take_surface` took only to read it: as
/// `put_surface`, without marking the windows changed.
fn put_back_surface(shared: &mut SharedState, key: SurfaceKey, surface: Surface) {
    match key {
        SurfaceKey::Window(hwnd) => {
            shared.gdi.surfaces.insert(hwnd, surface);
        }
        key => put_surface(shared, key, surface, None),
    }
}

/// Put back a surface `take_surface` took to draw on: inside `drawn` (in
/// its own coordinates) alone, or (None) anywhere. A window drawn in
/// nowhere (a picture put again that changed no pixel, one clipped away)
/// shows nothing new: the desktop is not woken for a frame (#1785).
fn put_surface(shared: &mut SharedState, key: SurfaceKey, surface: Surface, drawn: Option<Rect>) {
    match key {
        SurfaceKey::Window(hwnd) => {
            shared.gdi.surfaces.insert(hwnd, surface);
            if drawn.is_some_and(|rect| rect.is_empty()) {
                return;
            }
            let count = shared.gui.mark_drawn();
            if let Some(rect) = drawn {
                shared.gdi.drawn_parts.note(count, hwnd, rect);
            }
        }
        SurfaceKey::Bitmap(handle) => {
            if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
                bitmap.surface = surface;
            }
        }
        SurfaceKey::Screen => shared.gdi.screen = surface,
    }
}

/// Run `draw` on DC `hdc`'s surface. It draws, and reads what is there,
/// anywhere inside the DC's clip and nowhere else: of a DIB section only
/// that is read before and written back after. A call that knows better
/// where it draws tells ([`with_dc_in`]).
pub fn with_dc<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    draw: impl FnOnce(&mut Target<'_>, &DrawCtx) -> R,
) -> Option<R> {
    with_dc_in(ctx, memory, hdc, |_| None, draw)
}

/// [`with_dc`] of a `draw` whose `reach` tells from the DC's state where
/// it can draw (None: anywhere in the clip): of a DIB section as large as
/// a window only that part is decoded and encoded (#2997).
pub fn with_dc_in<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    reach: impl FnOnce(&DrawCtx) -> Option<Reach>,
    draw: impl FnOnce(&mut Target<'_>, &DrawCtx) -> R,
) -> Option<R> {
    with_dc_drawing(ctx, memory, hdc, reach, |target, dctx| (draw(target, dctx), None))
}

/// The clip of DC `hdc` on its surface (its bounds) and where the DC's
/// (0, 0) is there: what a drawing call would be let draw in, with nothing
/// read or drawn. None without a surface.
pub fn clip_on_surface(ctx: &ApiContext, hdc: u32) -> Option<(Rect, (i32, i32))> {
    let shared = ctx.shared.borrow();
    let resolved = resolve_to_draw(&shared, hdc)?;
    let (width, height, _) = surface_size(&shared, resolved.key)?;
    Some((resolved.clip.bounds().intersect(&Rect::new(0, 0, width, height)), resolved.ctx.pt(0, 0)))
}

/// [`with_dc_in`] of a `draw` that says too which rectangle of the surface
/// it drew inside (None: anywhere).
fn with_dc_drawing<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    reach: impl FnOnce(&DrawCtx) -> Option<Reach>,
    draw: impl FnOnce(&mut Target<'_>, &DrawCtx) -> (R, Option<Rect>),
) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    // (A drawing call may read what is there too: a GL window's layer
    // goes into the surface first.)
    flatten_for_dc(shared, hdc, false);
    let before = draw_on_screen(shared, hdc);
    let resolved = resolve_to_draw(shared, hdc)?;
    let told = (resolved.dib.is_some() || reach::CHECKED).then(|| reach(&resolved.ctx)).flatten();
    let held = resolved.dib.map(|handle| dib_part::Held::bring_in(memory, shared, handle, &resolved.clip, told));
    let mut surface = take_surface(shared, resolved.key)?;
    let work = |surface: &mut Surface| draw(&mut Target { surface, clip: &resolved.clip }, &resolved.ctx);
    let (result, drawn) = if held.is_some() || told.is_some() { reach::drawing(&mut surface, &resolved.clip, told, work) } else { work(&mut surface) };
    put_surface(shared, resolved.key, surface, drawn);
    drawn_on_screen(shared, before);
    if let Some(held) = held {
        held.write_back(memory, shared);
    }
    let _ = resolved.origin;
    Some(result)
}

/// GetPixel's pixel at logical (`x`, `y`) of DC `hdc`, if it is inside
/// the DC's clip: on the screen DC, what it reads is the caller's to
/// bring up to date ([`read_screen`]). Of a DIB section only the pixel's
/// row is read from the program's bits, and nothing is written back: a
/// program (or a test) that reads a picture a pixel at a time read and
/// decoded the whole section, and encoded and wrote it back, for each
/// pixel (150 us a GetPixel of a 64 x 64 section, against 5 for a
/// bitmap's; #937).
fn get_pixel(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32) -> Option<Rgb> {
    pixel_of(ctx, memory, hdc, (x, y), true)
}

/// [`get_pixel`], or (not `clipped`) the pixel wherever the clip is.
fn pixel_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, (x, y): (i32, i32), clipped: bool) -> Option<Rgb> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    flatten_for_dc(shared, hdc, false);
    let resolved = resolve(shared, hdc)?;
    let (x, y) = resolved.ctx.pt(x, y);
    if clipped && !resolved.clip.contains(x, y) {
        return None;
    }
    if let Some(handle) = resolved.dib {
        sync_in_rows(memory, shared, handle, y, y.saturating_add(1));
    }
    match resolved.key {
        SurfaceKey::Window(hwnd) => shared.gdi.surfaces.get(&hwnd)?.get(x, y),
        SurfaceKey::Bitmap(handle) => shared.gdi.bitmap_surface(handle)?.get(x, y),
        SurfaceKey::Screen => shared.gdi.screen.get(x, y),
    }
}

/// What GetPixel gives at each logical pixel of the `width` x `height`
/// from (0, 0) of DC `hdc`, row by row, read with one look at the DC:
/// for tests that compare pictures, where a GetPixel call a pixel (its
/// dispatch, 3-5 us) was most of their time (#937).
#[cfg(any(test, feature = "testing"))]
pub fn pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32) -> Vec<u32> {
    read_screen(&mut ctx.shared.borrow_mut(), hdc, (0, 0, width, height), 0);
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    flatten_for_dc(shared, hdc, false);
    let resolved = resolve(shared, hdc);
    if let Some(handle) = resolved.as_ref().and_then(|r| r.dib) {
        sync_in(memory, shared, handle);
    }
    let surface = resolved.as_ref().and_then(|r| match r.key {
        SurfaceKey::Window(hwnd) => shared.gdi.surfaces.get(&hwnd),
        SurfaceKey::Bitmap(handle) => shared.gdi.bitmap_surface(handle),
        SurfaceKey::Screen => Some(&shared.gdi.screen),
    });
    let mut out = Vec::with_capacity((width.max(0) * height.max(0)) as usize);
    for y in 0..height {
        for x in 0..width {
            let pixel = resolved.as_ref().zip(surface).and_then(|(resolved, surface)| {
                let (x, y) = resolved.ctx.pt(x, y);
                resolved.clip.contains(x, y).then(|| surface.get(x, y)).flatten()
            });
            out.push(pixel.map_or(u32::MAX, rgb_to_colorref));
        }
    }
    out
}

/// Where TA_UPDATECP leaves the current position after text `width`
/// wide drawn from it: past its end with TA_LEFT, at its start with
/// TA_RIGHT (the text ends at the position), where it was with
/// TA_CENTER. Mirrored DC or not, in logical units (Windows Server 2022
/// and 2025, the MIRROR guest's "leftovers", run 50497192720, #843).
pub fn updated_pos(align: u32, (x, y): (i32, i32), width: i32) -> (i32, i32) {
    match align & 6 {
        2 => (x - width, y),
        6 => (x, y),
        _ => (x + width, y),
    }
}

fn update_pos(ctx: &ApiContext, hdc: u32, pos: (i32, i32)) {
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.pos = pos;
    }
}

/// `count` POINTs at `va`, a whole address (#2028).
fn read_points(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<(i32, i32)> {
    let count = count.min(1 << 16) as usize;
    let bytes = memory.read_bytes_at(va, count * 8).unwrap_or_default();
    bytes
        .chunks_exact(8)
        .map(|c| {
            (
                i32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                i32::from_le_bytes([c[4], c[5], c[6], c[7]]),
            )
        })
        .collect()
}

pub fn read_rect(memory: &mut dyn GuestMemory, va: u32) -> Option<Rect> {
    read_rect_at(memory, u64::from(va))
}

pub fn write_rect(memory: &mut dyn GuestMemory, va: u32, rect: Rect) -> Option<()> {
    write_rect_at(memory, u64::from(va), rect)
}

/// The RECT at `va`, a whole address: a 64-bit program's may be above
/// 4 GiB (#2019).
pub fn read_rect_at(memory: &mut dyn GuestMemory, va: u64) -> Option<Rect> {
    if va == 0 {
        return None;
    }
    let bytes = memory.read_bytes_at(va, 16)?;
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    Some(Rect::new(v(0), v(4), v(8), v(12)))
}

/// `rect` as a RECT at `va`, a whole address (#2019).
pub fn write_rect_at(memory: &mut dyn GuestMemory, va: u64, rect: Rect) -> Option<()> {
    if va == 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(16);
    for value in [rect.left, rect.top, rect.right, rect.bottom] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    memory.write_bytes_at(va, &bytes)
}

/// A POINT at `va`, a whole address (#2028).
fn write_point(memory: &mut dyn GuestMemory, va: u64, point: (i32, i32)) {
    if va != 0 {
        let _ = memory.write_u32_at(va, point.0 as u32);
        let _ = memory.write_u32_at(va + 4, point.1 as u32);
    }
}
